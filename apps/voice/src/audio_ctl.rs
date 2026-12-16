//! Аудио-контроллер: управление стримами захвата/воспроизведения, мут, устройства.
//! Вынесено из lib.rs — отдельная область ответственности.

use anyhow::{Context, Result};
use cpal::Stream;
use mc_audio;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

/// Управление аудио-стримами (микрофон + динамики).
#[derive(Clone)]
pub struct AudioCtl {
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
    pub fn new(
        capture: Stream,
        output: Stream,
        mic_device: Option<String>,
        spk_device: Option<String>,
        pkt_tx: mpsc::Sender<Vec<u8>>,
        out_tx: Arc<Mutex<mpsc::Sender<Vec<f32>>>>,
        mute: Arc<AtomicBool>,
        level_tx: mpsc::Sender<f32>,
    ) -> Self {
        Self {
            capture: Arc::new(Mutex::new(Some(capture))),
            output: Arc::new(Mutex::new(Some(output))),
            mic_device: Arc::new(Mutex::new(mic_device)),
            spk_device: Arc::new(Mutex::new(spk_device)),
            pkt_tx,
            out_tx,
            mute,
            level_tx,
        }
    }

    pub fn set_mic_device(&self, name: Option<String>) -> Result<Option<String>> {
        drop(self.capture.lock().unwrap().take());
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
        crate::save_device("mic.txt", effective.as_deref());
        Ok(effective)
    }

    pub fn set_spk_device(&self, name: Option<String>) -> Result<Option<String>> {
        drop(self.output.lock().unwrap().take());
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
        crate::save_device("spk.txt", effective.as_deref());
        Ok(effective)
    }
}