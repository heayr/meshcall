//! Аудио meshcall: захват/воспроизведение (cpal) + Opus-кодек.

use anyhow::{Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Host, Stream, StreamConfig};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

pub const SAMPLE_RATE: u32 = 48_000;
pub const FRAME_MS: usize = 20;
pub const FRAME_SAMPLES: usize = (SAMPLE_RATE as usize * FRAME_MS) / 1000; // 960
pub const MAX_PACKET: usize = 4000;

/// Кодирование: f32 мономикрофон -> Opus-пакеты 20 мс.
pub struct OpusEncoder {
    inner: opus::Encoder,
}

impl OpusEncoder {
    pub fn new() -> Result<Self> {
        let mut inner = opus::Encoder::new(SAMPLE_RATE, opus::Channels::Mono, opus::Application::Voip)
            .context("opus encoder")?;
        inner.set_bitrate(opus::Bitrate::Bits(24_000)).ok();
        inner.set_vbr(true).ok();
        Ok(Self { inner })
    }

    pub fn encode(&mut self, input: &[f32]) -> Result<Vec<u8>> {
        self.inner
            .encode_vec_float(input, MAX_PACKET)
            .context("opus encode")
    }
}

/// Декодирование: Opus-пакет -> f32.
pub struct OpusDecoder {
    inner: opus::Decoder,
}

impl OpusDecoder {
    pub fn new() -> Result<Self> {
        Ok(Self {
            inner: opus::Decoder::new(SAMPLE_RATE, opus::Channels::Mono).context("opus decoder")?,
        })
    }

    pub fn decode(&mut self, packet: &[u8], out: &mut [f32]) -> Result<usize> {
        self.inner.decode_float(packet, out, false).context("opus decode")
    }
}

/// RMS-громкость буфера (0..1 примерно) — для индикатора в UI.
fn rms(data: &[f32]) -> f32 {
    if data.is_empty() {
        return 0.0;
    }
    let sum: f32 = data.iter().map(|s| s * s).sum();
    (sum / data.len() as f32).sqrt()
}

/// Захват с дефолтного микрофона: f32-страим -> буфер 20 мс -> Opus -> mpsc.
///
/// `mute` — при true кадры не кодируются и не отправляются (буфер сбрасывается).
/// `level_tx` — если задан, туда каждые 100 мс летит RMS-уровень (индикатор UI).
pub fn spawn_capture(
    tx: mpsc::Sender<Vec<u8>>,
    mute: Arc<AtomicBool>,
    level_tx: Option<mpsc::Sender<f32>>,
) -> Result<Stream> {
    spawn_capture_with_device(tx, mute, level_tx, None)
}

/// Захват с конкретным устройством (по имени) или дефолтным если `device_name` = None.
pub fn spawn_capture_with_device(
    tx: mpsc::Sender<Vec<u8>>,
    mute: Arc<AtomicBool>,
    level_tx: Option<mpsc::Sender<f32>>,
    device_name: Option<String>,
) -> Result<Stream> {
    let host = Host::default();
    let device = if let Some(name) = device_name {
        host.devices()?
            .find(|d| d.to_string() == name && d.supports_input())
            .context("устройство не найдено или не поддерживает ввод")?
    } else {
        host.default_input_device().context("нет входного аудиоустройства (микрофона)")?
    };
    let cfg: StreamConfig = device.default_input_config()?.config();
    tracing::info!(
        "микрофон: {} @ {}Hz, {} кан.",
        device,
        cfg.sample_rate,
        cfg.channels
    );
    // микрофон может быть стерео — даунмиксим в моно (Opus VoIP = моно)
    let ch = cfg.channels as usize;

    let state: Arc<Mutex<(Vec<f32>, OpusEncoder)>> = Arc::new(Mutex::new((
        Vec::with_capacity(FRAME_SAMPLES * 4),
        OpusEncoder::new().context("opus encoder")?,
    )));
    let last_level = Arc::new(Mutex::new(Instant::now()));
    let stream: Stream = device
        .build_input_stream::<f32, _, _>(
            cfg,
            {
                let state = state.clone();
                let tx = tx.clone();
                let mute = mute.clone();
                let level_tx = level_tx.clone();
                let last_level = last_level.clone();
                move |data: &[f32], _| {
                    // уровень для UI — всегда (throttled до 10 Гц)
                    if let Some(ltx) = &level_tx {
                        let mut last = last_level.lock().unwrap();
                        if last.elapsed() >= Duration::from_millis(100) {
                            *last = Instant::now();
                            let _ = ltx.try_send(rms(data));
                        }
                    }
                    if mute.load(Ordering::Relaxed) {
                        // при муте не копим старину — после unmute летит только живое
                        state.lock().unwrap().0.clear();
                        return;
                    }
                    // стерео -> моно: среднее по каналам каждого фрейма
                    let (buf, enc) = &mut *state.lock().unwrap();
                    if ch <= 1 {
                        buf.extend_from_slice(data);
                    } else {
                        for frame in data.chunks(ch) {
                            let sum: f32 = frame.iter().sum();
                            buf.push(sum / ch as f32);
                        }
                    }
                    while buf.len() >= FRAME_SAMPLES {
                        let frame: Vec<f32> = buf.drain(..FRAME_SAMPLES).collect();
                        if let Ok(pkt) = enc.encode(&frame) {
                            let _ = tx.try_send(pkt);
                        }
                    }
                }
            },
            |e| tracing::error!("ошибка захвата: {e}"),
            Some(Duration::from_secs(2)),
        )
        .context("input stream")?;
    stream.play()?;
    Ok(stream)
}

/// Воспроизведение: mpsc декодированных f32-семплов -> output stream.
pub fn spawn_output(rx: mpsc::Receiver<Vec<f32>>) -> Result<Stream> {
    spawn_output_with_device(rx, None)
}

/// Воспроизведение с конкретным устройством (по имени) или дефолтным если `device_name` = None.
pub fn spawn_output_with_device(rx: mpsc::Receiver<Vec<f32>>, device_name: Option<String>) -> Result<Stream> {
    let host = Host::default();
    let device = if let Some(name) = device_name {
        host.devices()?
            .find(|d| d.to_string() == name && d.supports_output())
            .context("устройство не найдено или не поддерживает вывод")?
    } else {
        host.default_output_device().context("нет выходного аудиоустройства (динамиков)")?
    };
    let cfg: StreamConfig = device.default_output_config()?.config();
    tracing::info!(
        "динамики: {} @ {}Hz, {} кан.",
        device,
        cfg.sample_rate,
        cfg.channels
    );
    // динамики могут быть стерео — апмиксим моно в N каналов (дублируем сэмпл)
    let ch = cfg.channels as usize;

    // очередь decoded-семплов между сетевым таском и аудио-колбэком
    let queue: Arc<Mutex<std::collections::VecDeque<f32>>> =
        Arc::new(Mutex::new(std::collections::VecDeque::new()));

    tokio::spawn({
        let queue = queue.clone();
        async move {
            let mut rx = rx;
            while let Some(samples) = rx.recv().await {
                let mut q = queue.lock().unwrap();
                q.extend(samples);
                // не копим больше секунды (+jitter-запас)
                let max = SAMPLE_RATE as usize + SAMPLE_RATE as usize / 4;
                let n = q.len();
                if n > max {
                    q.drain(..n - max);
                }
            }
        }
    });

    let stream: Stream = device
        .build_output_stream::<f32, _, _>(
            cfg,
            {
                let queue = queue.clone();
                move |data: &mut [f32], _| {
                    let mut q = queue.lock().unwrap();
                    // моно -> N каналов: каждый сэмпл дублируем во все каналы
                    for chunk in data.chunks_mut(ch) {
                        let v = q.pop_front().unwrap_or(0.0);
                        for s in chunk.iter_mut() {
                            *s = v;
                        }
                    }
                }
            },
            |e| tracing::error!("ошибка воспроизведения: {e}"),
            Some(Duration::from_secs(2)),
        )
        .context("output stream")?;
    stream.play()?;
    Ok(stream)
}

/// Перечисление устройств (имя, input, output) — для UI-выбора.
pub fn list_devices() -> Vec<(String, bool, bool)> {
    let host = Host::default();
    match host.devices() {
        Ok(iter) => iter
            .map(|d| (d.to_string(), d.supports_input(), d.supports_output()))
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// Имя дефолтного входного устройства (для UI-выбора).
pub fn input_device_name() -> Option<String> {
    Host::default().default_input_device().map(|d| d.to_string())
}

/// Имя дефолтного выходного устройства (для UI-выбора).
pub fn output_device_name() -> Option<String> {
    Host::default().default_output_device().map(|d| d.to_string())
}