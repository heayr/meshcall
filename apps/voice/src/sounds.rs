//! Звуки: бип уведомлений и рингтон (синусы, без файлов).

use crate::*;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

// ─────────────── звуки: бипи уведомлений и рингтон (синусы, без файлов) ───────────────

/// Мягкий «колокольчик» 48 кГц (моно): синус + тихая октава, плавная атака
/// и экспоненциальное затухание. Без этого резкие синусы звучат как пищалка.
pub(crate) fn bell_tone(freq: f32, dur: Duration, amp: f32) -> Vec<f32> {
    let sr = mc_audio::SAMPLE_RATE as f32;
    let n = (sr * dur.as_secs_f32()) as usize;
    let attack = (sr * 0.010).max(1.0); // 10 мс — не «щёлкает» в начале
    let release = (sr * 0.025).max(1.0); // 25 мс — не обрывается в конце
    let secs = dur.as_secs_f32().max(0.001);
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let rise = (i as f32 / attack).min(1.0);
            let fall = ((n - i) as f32 / release).min(1.0);
            let decay = (-3.0 * t / secs).exp(); // хвост гаснет, как у колокольчика
            let phase = t * freq * std::f32::consts::TAU;
            let s = phase.sin() + 0.18 * (phase * 2.0).sin(); // лёгкая октава — теплее
            s * rise * fall * decay * amp
        })
        .collect()
}

/// Тишина нужной длины (для пауз внутри мелодии).
pub(crate) fn silence(ms: u64) -> Vec<f32> {
    vec![0.0; (mc_audio::SAMPLE_RATE as u64 * ms / 1000) as usize]
}

/// Пинг «пришло сообщение»: тихое «динь-дон» вверх, не чаще раза в 1.5 с,
/// чтобы пачка сообщений не превращалась в трель (из update — главный поток).
pub(crate) fn notify_beep(out_tx: &Arc<Mutex<mpsc::Sender<Vec<f32>>>>) {
    static LAST: OnceLock<Mutex<Instant>> = OnceLock::new();
    let last = LAST.get_or_init(|| Mutex::new(Instant::now()));
    {
        let mut t = last.lock().unwrap();
        if t.elapsed() < Duration::from_millis(1500) {
            return;
        }
        *t = Instant::now();
    }
    if let Ok(tx) = out_tx.lock() {
        let mut melody = bell_tone(1318.5, Duration::from_millis(110), 0.16); // E6
        melody.extend(silence(40));
        melody.extend(bell_tone(1568.0, Duration::from_millis(150), 0.14)); // G6
        let _ = tx.blocking_send(melody);
    }
}

/// Рингтон: мягкое восходящее арпеджио (E5–G#5–B5) и пауза, по кругу;
/// пока incoming = Some — играет, иначе молча выходит. Отдельный std-поток.
pub(crate) fn spawn_ringtone(
    out_tx: Arc<Mutex<mpsc::Sender<Vec<f32>>>>,
    incoming: Arc<Mutex<Option<PeerId>>>,
) {
    std::thread::spawn(move || {
        loop {
            if incoming.lock().unwrap().is_none() {
                return;
            }
            // Мажорное арпеджио по 140 мс с короткими паузами — мелодично, не режет слух.
            for freq in [659.25f32, 830.61, 987.77] {
                let mut tone = bell_tone(freq, Duration::from_millis(140), 0.15);
                tone.extend(silence(60));
                if let Ok(tx) = out_tx.lock() {
                    let _ = tx.blocking_send(tone);
                }
            }
            // Пауза ~1.6 с шагами по 50 мс — ответ/отклонение заметно быстро.
            for _ in 0..32 {
                std::thread::sleep(Duration::from_millis(50));
                if incoming.lock().unwrap().is_none() {
                    return;
                }
            }
        }
    });
}
