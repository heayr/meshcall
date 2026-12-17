//! Аудио-контроллер: стримы захвата/воспроизведения, смена устройств.

use crate::*;
use anyhow::{Context, Result};
use cpal::Stream;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

/// Держит аудио-стримы живыми (важно: дропнутый cpal::Stream убивает захват!)
/// и умеет менять устройство на летку (respawn стрима).
/// `out_tx` шарится с Mesh — при смене динамиков канал заменяется, ридеры
/// продолжают слать в актуальный sender.
#[derive(Clone)]
pub(crate) struct AudioCtl {
    pub(crate) capture: Arc<Mutex<Option<Stream>>>,
    pub(crate) output: Arc<Mutex<Option<Stream>>>,
    pub(crate) mic_device: Arc<Mutex<Option<String>>>,
    pub(crate) spk_device: Arc<Mutex<Option<String>>>,
    pub(crate) pkt_tx: mpsc::Sender<Vec<u8>>,
    pub(crate) out_tx: Arc<Mutex<mpsc::Sender<Vec<f32>>>>,
    pub(crate) mute: Arc<AtomicBool>,
    pub(crate) level_tx: mpsc::Sender<f32>,
}

impl AudioCtl {
    /// `capture: None` — микрофон не открыт (например, Android без
    /// RECORD_AUDIO): приложение стартует, захват поднимется позже
    /// через `restart_capture()` после выдачи пермишена.
    pub(crate) fn new(
        capture: Option<Stream>,
        output: Stream,
        mic_device: Option<String>,
        spk_device: Option<String>,
        pkt_tx: mpsc::Sender<Vec<u8>>,
        out_tx: Arc<Mutex<mpsc::Sender<Vec<f32>>>>,
        mute: Arc<AtomicBool>,
        level_tx: mpsc::Sender<f32>,
    ) -> Self {
        Self {
            capture: Arc::new(Mutex::new(capture)),
            output: Arc::new(Mutex::new(Some(output))),
            mic_device: Arc::new(Mutex::new(mic_device)),
            spk_device: Arc::new(Mutex::new(spk_device)),
            pkt_tx,
            out_tx,
            mute,
            level_tx,
        }
    }

    /// Перезапуск захвата (Android: после выдачи RECORD_AUDIO — на старте без
    /// пермишена микрофон открыть было нельзя). Старый стрим дропается ПЕРЕД
    /// открытием нового; устройство — сохранённое (`mic_device`).
    pub(crate) fn restart_capture(&self) -> Result<()> {
        drop(self.capture.lock().unwrap().take()); // освобождаем устройство
        let stream = mc_audio::spawn_capture_with_device(
            self.pkt_tx.clone(),
            self.mute.clone(),
            Some(self.level_tx.clone()),
            self.mic_device.lock().unwrap().clone(),
        )
        .context("захват (после пермишена)")?;
        *self.capture.lock().unwrap() = Some(stream);
        Ok(())
    }

    /// Сменить микрофон: старый стрим дропается ПЕРЕД открытием нового
    /// (гарнитура = одно устройство, иначе busy). При ошибке фолбэк на
    /// дефолт. Возвращает имя фактически используемого устройства.
    pub(crate) fn set_mic_device(&self, name: Option<String>) -> Result<Option<String>> {
        drop(self.capture.lock().unwrap().take()); // освобождаем устройство
        let stream = match mc_audio::spawn_capture_with_device(
            self.pkt_tx.clone(),
            self.mute.clone(),
            Some(self.level_tx.clone()),
            name.clone(),
        ) {
            Ok(s) => (s, name.clone()),
            Err(e) => {
                tracing::warn!("микрофон '{:?}' не открылся ({e}) — фолбэк на дефолт", name);
                let s = mc_audio::spawn_capture(
                    self.pkt_tx.clone(),
                    self.mute.clone(),
                    Some(self.level_tx.clone()),
                )
                .context("захват (фолбэк)")?;
                (s, mc_audio::input_device_name())
            }
        };
        let (stream, effective) = stream;
        *self.mic_device.lock().unwrap() = effective.clone();
        *self.capture.lock().unwrap() = Some(stream);
        save_device("mic.txt", effective.as_deref());
        Ok(effective)
    }

    /// Сменить динамики: старый стрим дропается ПЕРЕД открытием нового
    /// (иначе PipeWire ругается "device temporarily busy"). При ошибке
    /// фолбэк на дефолтное устройство — звук не умирает. Возвращает имя
    /// фактически используемого устройства (для синхронизации UI).
    pub(crate) fn set_spk_device(&self, name: Option<String>) -> Result<Option<String>> {
        drop(self.output.lock().unwrap().take()); // освобождаем устройство
        let (tx, rx) = mpsc::channel::<Vec<f32>>(64);
        let (stream, tx, effective) = match mc_audio::spawn_output_with_device(rx, name.clone()) {
            Ok(s) => (s, tx, name.clone()),
            Err(e) => {
                tracing::warn!("динамики '{:?}' не открылись ({e}) — фолбэк на дефолт", name);
                let (tx2, rx2) = mpsc::channel::<Vec<f32>>(64);
                let s = mc_audio::spawn_output_with_device(rx2, None)
                    .context("воспроизведение (фолбэк)")?;
                (s, tx2, mc_audio::output_device_name())
            }
        };
        *self.out_tx.lock().unwrap() = tx;
        *self.spk_device.lock().unwrap() = effective.clone();
        *self.output.lock().unwrap() = Some(stream);
        save_device("spk.txt", effective.as_deref());
        Ok(effective)
    }
}
