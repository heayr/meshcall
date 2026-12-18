//! Видеозвонки: захват камеры и отправка кадров.
//!
//! Десктоп: ffmpeg (v4l2) пишет MJPEG в stdout — кадры уже JPEG, режем по
//! SOI/EOI и отдаём в сетевой цикл. Android: Java-мост `MeshActivity`
//! (Camera API + YuvImage.compressToJpeg) зовёт `nativeVideoFrame`.
//! Сетевой цикл (`spawn_video_loop`) шлёт свежий кадр чанками `Wire::VideoFrame`
//! текущему собеседнику в звонке, когда `mesh.video_on` включён.

use crate::*;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// Размер чанка видео в датаграмме (QUIC datagram ~1200 байт).
pub(crate) const VIDEO_CHUNK: usize = 1000;
/// Кадров в секунду (ffmpeg -r на десктопе; Android троттлит свой ~11 fps).
pub(crate) const VIDEO_FPS: u32 = 15;

/// Последний кадр с локальной камеры: (seq, JPEG-байты).
static CAMERA_FRAME: OnceLock<Mutex<Option<(u32, Vec<u8>)>>> = OnceLock::new();
static CAMERA_SEQ: AtomicU32 = AtomicU32::new(0);
/// Сколько кадров всего принято — для проверки живости захвата.
static CAMERA_FRAMES: AtomicU64 = AtomicU64::new(0);

fn frame_slot() -> &'static Mutex<Option<(u32, Vec<u8>)>> {
    CAMERA_FRAME.get_or_init(|| Mutex::new(None))
}

fn store_frame(jpeg: Vec<u8>) {
    // Защита от мусора: валидный JPEG-кадр. Верхняя граница поднята под
    // 1280x720 (q:v 4): типичный кадр 300–700 КБ, пик при движении — до ~1 МБ.
    // Согласовано с VideoRx (network.rs) и resync-порогом read_mjpeg (1.5 МБ).
    if jpeg.len() < 4 || jpeg.len() > 1_500_000 || jpeg[0] != 0xFF || jpeg[1] != 0xD8 {
        return;
    }
    CAMERA_FRAMES.fetch_add(1, Ordering::Relaxed);
    let seq = CAMERA_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    if let Ok(mut slot) = frame_slot().lock() {
        *slot = Some((seq, jpeg));
    }
}

fn latest_frame() -> Option<(u32, Vec<u8>)> {
    frame_slot().lock().ok().and_then(|g| g.clone())
}

fn clear_frame() {
    if let Ok(mut slot) = frame_slot().lock() {
        *slot = None;
    }
}

/// JNI-мост Android: Java отдаёт готовый JPEG-кадр.
#[cfg(target_os = "android")]
pub(crate) fn push_android_frame(jpeg: Vec<u8>) {
    store_frame(jpeg);
}

/// Включить камеру для сканирования QR-кода (онбординг): Java-мост
/// `MeshActivity.startQrScan` — задняя камера, превью покрупнее.
#[cfg(target_os = "android")]
pub(crate) fn start_qr_scan() {
    android::call_qr(true);
}

/// Выключить QR-скан (код отсканирован / пользователь ушёл с экрана).
#[cfg(target_os = "android")]
pub(crate) fn stop_qr_scan() {
    android::call_qr(false);
}

/// Декод QR из кадра камеры: NV21 → Y-план (luma) → поворот под экран →
/// rqrr. При успехе — `MeshEvent::QrScanned` в UI-шину (авто-активация кода).
#[cfg(target_os = "android")]
fn try_decode_qr(nv21: &[u8], w: usize, h: usize, rotation: i32) {
    if w == 0 || h == 0 || nv21.len() < w * h {
        return;
    }
    let deg = rotation.rem_euclid(360) as usize;
    let (plane, pw, ph) = rotate_luma(&nv21[..w * h], w, h, deg);
    if let Some(content) = decode_qr(&plane, pw, ph) {
        tracing::info!("qr: код отсканирован ({} байт)", content.len());
        emit(MeshEvent::QrScanned { text: content });
    }
}

/// Чистый декод rqrr по luma-плану (без JNI/шин) — общий для Android-пути
/// и хост-тестов.
#[cfg(any(target_os = "android", test))]
fn decode_qr(plane: &[u8], pw: usize, ph: usize) -> Option<String> {
    let mut prepared =
        rqrr::PreparedImage::prepare_from_greyscale(pw, ph, |x, y| plane[y * pw + x]);
    for grid in prepared.detect_grids() {
        if let Ok((_meta, content)) = grid.decode() {
            return Some(content);
        }
    }
    None
}

/// Поворот luma-плана по часовой — совпадает с семантикой Java
/// `Matrix.postRotate(degrees)` (стопенный кадр камеры → экран портретом).
#[cfg(any(target_os = "android", test))]
fn rotate_luma(src: &[u8], w: usize, h: usize, deg: usize) -> (Vec<u8>, usize, usize) {
    match deg {
        0 => (src.to_vec(), w, h),
        90 => {
            // (x, y) → (x·h + (h-1-y)); новый размер h×w.
            let mut out = vec![0u8; w * h];
            for y in 0..h {
                for x in 0..w {
                    out[x * h + (h - 1 - y)] = src[y * w + x];
                }
            }
            (out, h, w)
        }
        180 => {
            let mut out = src.to_vec();
            out.reverse();
            (out, w, h)
        }
        _ => {
            // 270: (x, y) → ((w-1-x)·h + y); новый размер h×w.
            let mut out = vec![0u8; w * h];
            for y in 0..h {
                for x in 0..w {
                    out[(w - 1 - x) * h + y] = src[y * w + x];
                }
            }
            (out, h, w)
        }
    }
}

#[cfg(target_os = "android")]
mod android {
    pub(super) fn call_video(enabled: bool) {
        use jni::{JavaVM, jni_str, jni_sig, objects::JObject};
        // FindClass с нативного потока не видит классы приложения (у attached
        // потока TCCL — системный загрузчик): звонок из tokio-цикла иначе молча
        // терялся. Класс берём напрямую из activity-объекта — без FindClass.
        let Some(app) = crate::ANDROID_APP.get().cloned() else {
            return;
        };
        let Ok(vm) = JavaVM::singleton() else {
            return;
        };
        // with_top_local_frame не attach-ит поток — токио-поток отвалится
        // ThreadDetached. Attach + класс из activity-объекта (без FindClass).
        let r = vm.attach_current_thread(|env: &mut jni::Env| -> jni::errors::Result<()> {
            let activity = unsafe {
                JObject::from_raw(env, app.activity_as_ptr() as jni::sys::jobject)
            };
            let class = env.get_object_class(&activity)?;
            if enabled {
                env.call_static_method(&class, jni_str!("startVideo"), jni_sig!("()V"), &[])?;
            } else {
                env.call_static_method(&class, jni_str!("stopVideo"), jni_sig!("()V"), &[])?;
            }
            Ok(())
        });
        if let Err(e) = r {
            tracing::warn!("video: JNI call_video({}) не сработал: {e}", enabled);
        }
    }

    /// QR-скан онбординга: startQrScan/stopQrScan на MeshActivity (тот же
    /// паттерн, что call_video — класс из activity-объекта, без FindClass).
    pub(super) fn call_qr(enabled: bool) {
        use jni::{JavaVM, jni_str, jni_sig, objects::JObject};
        let Some(app) = crate::ANDROID_APP.get().cloned() else {
            return;
        };
        let Ok(vm) = JavaVM::singleton() else {
            return;
        };
        let r = vm.attach_current_thread(|env: &mut jni::Env| -> jni::errors::Result<()> {
            let activity = unsafe {
                JObject::from_raw(env, app.activity_as_ptr() as jni::sys::jobject)
            };
            let class = env.get_object_class(&activity)?;
            if enabled {
                env.call_static_method(&class, jni_str!("startQrScan"), jni_sig!("()V"), &[])?;
            } else {
                env.call_static_method(&class, jni_str!("stopQrScan"), jni_sig!("()V"), &[])?;
            }
            Ok(())
        });
        if let Err(e) = r {
            tracing::warn!("qr: JNI call_qr({}) не сработал: {e}", enabled);
        }
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_meshcall_MeshActivity_nativeVideoFrame(
        mut env: jni::EnvUnowned<'_>,
        _class: jni::objects::JClass<'_>,
        data: jni::objects::JByteArray<'_>,
    ) {
        let _ = env
            .with_env(|env| -> jni::errors::Result<()> {
                let bytes = env.convert_byte_array(&data)?;
                super::push_android_frame(bytes);
                Ok(())
            })
            .resolve::<jni::errors::ThrowRuntimeExAndDefault>();
    }

    /// Статус/ошибка QR-скана из Java (нет пермишена, камера занята и т.п.).
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_meshcall_MeshActivity_nativeQrStatus(
        mut env: jni::EnvUnowned<'_>,
        _class: jni::objects::JClass<'_>,
        msg: jni::objects::JString<'_>,
    ) {
        let _ = env
            .with_env(|env| -> jni::errors::Result<()> {
                let s: String = msg.mutf8_chars(env)?.into();
                crate::events::emit(crate::events::MeshEvent::QrStatus { text: s });
                Ok(())
            })
            .resolve::<jni::errors::ThrowRuntimeExAndDefault>();
    }

    /// Кнопка «Отмена» в оверлее QR-скана.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_meshcall_MeshActivity_nativeQrCancel(
        mut env: jni::EnvUnowned<'_>,
        _class: jni::objects::JClass<'_>,
    ) {
        let _ = env
            .with_env(|_env| -> jni::errors::Result<()> {
                crate::events::emit(crate::events::MeshEvent::QrCancel);
                Ok(())
            })
            .resolve::<jni::errors::ThrowRuntimeExAndDefault>();
    }

    /// QR-скан: Java отдаёт сырой NV21-буфер превью (плюс размеры и поворот
    /// под экран). Декод — rqrr по Y-плану; при успехе QrScanned в UI-шину.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_meshcall_MeshActivity_nativeQrFrame(
        mut env: jni::EnvUnowned<'_>,
        _class: jni::objects::JClass<'_>,
        nv21: jni::objects::JByteArray<'_>,
        w: jni::sys::jint,
        h: jni::sys::jint,
        rotation: jni::sys::jint,
    ) {
        let _ = env
            .with_env(|env| -> jni::errors::Result<()> {
                let bytes = env.convert_byte_array(&nv21)?;
                super::try_decode_qr(&bytes, w as usize, h as usize, rotation);
                Ok(())
            })
            .resolve::<jni::errors::ThrowRuntimeExAndDefault>();
    }
}

#[cfg(not(target_os = "android"))]
mod desktop {
    use super::{CAMERA_FRAMES, VIDEO_FPS};
    use std::process::Stdio;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
    use tokio::process::{Child, ChildStdout, Command};

    /// Одна попытка захвата: ffmpeg-процесс + момент старта + счётчик кадров
    /// на момент старта (для проверки, что кадры вообще идут).
    pub(super) struct DesktopCam {
        child: Child,
        dev: String,
        #[allow(dead_code)]
        mjpeg: bool,
        frames_at_start: u64,
        started: Instant,
    }

    /// Все видеоустройства: /dev/video0, /dev/video1, …
    /// (сортировка по номеру; metadata-устройства отсеются на открытии).
    pub(super) fn devices() -> Vec<String> {
        let Ok(rd) = std::fs::read_dir("/dev") else {
            return Vec::new();
        };
        let mut devs: Vec<(u32, String)> = rd.filter_map(|e| {
            let name = e.ok()?.file_name().into_string().ok()?;
            let num: u32 = name.strip_prefix("video")?.parse().ok()?;
            Some((num, format!("/dev/{name}")))
        })
        .collect();
        devs.sort();
        devs.into_iter().map(|(_, p)| p).collect()
    }

    /// Запустить ffmpeg на устройстве `dev`. Вариант `mjpeg=true` просит
    /// нативный MJPEG камеры (стабильнее fps); false — согласованный формат
    /// (YUYV и т.п.). stderr читаем в фоне: при loglevel=error там только
    /// ошибки — логируем в tracing, чтобы видеть busy/нет формата.
    pub(super) fn spawn(dev: &str, mjpeg: bool) -> Option<DesktopCam> {
        let fps = VIDEO_FPS.to_string();
        let mut args: Vec<String> = vec![
            "-hide_banner".into(),
            "-loglevel".into(),
            "error".into(),
            "-nostdin".into(),
            "-thread_queue_size".into(),
            "64".into(),
            "-f".into(),
            "v4l2".into(),
        ];
        if mjpeg {
            args.push("-input_format".into());
            args.push("mjpeg".into());
        }
        args.extend([
            "-i".into(),
            dev.into(),
            "-an".into(),
            "-vf".into(),
            // 720p с сохранением пропорций (без растяжения 4:3-камер): fit в
            // 1280x720 +(letterbox). Чётные размеры обязательны для YUV/MJPEG.
            "scale=1280:720:force_original_aspect_ratio=decrease,pad=1280:720:(ow-iw)/2:(oh-ih)/2,scale=trunc(iw/2)*2:trunc(ih/2)*2".into(),
            "-r".into(),
            fps.clone(),
            "-f".into(),
            "mjpeg".into(),
            // q:v 1..31, меньше — лучше качество (было 6).
            "-q:v".into(),
            "4".into(),
            "pipe:1".into(),
        ]);
        let mut child = match Command::new("ffmpeg")
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!("video: ffmpeg не запустился ({dev}): {e}");
                return None;
            }
        };
        let stderr = child.stderr.take();
        if let Some(stderr) = stderr {
            let dev_owned = dev.to_string();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if !line.trim().is_empty() {
                        tracing::warn!("video: ffmpeg({dev_owned}): {line}");
                    }
                }
            });
        }
        if let Some(stdout) = child.stdout.take() {
            tokio::spawn(read_mjpeg(stdout));
        }
        tracing::info!("video: захват {dev} (mjpeg={mjpeg}, 1280x720@{VIDEO_FPS})");
        Some(DesktopCam {
            child,
            dev: dev.to_string(),
            mjpeg,
            frames_at_start: CAMERA_FRAMES.load(Ordering::Relaxed),
            started: Instant::now(),
        })
    }

    /// Жив ли захват: процесс цел и кадры идут (или ещё идёт прогрев 3 с).
    /// Мёртвый ffmpeg (busy, формат, вынули кабель) → перезапуск/перебор.
    pub(super) fn healthy(cam: &mut DesktopCam) -> bool {
        match cam.child.try_wait() {
            Ok(None) => {}
            Ok(Some(_)) | Err(_) => return false,
        }
        if cam.started.elapsed() > Duration::from_secs(3)
            && CAMERA_FRAMES.load(Ordering::Relaxed) == cam.frames_at_start
        {
            return false;
        }
        true
    }

    pub(super) async fn stop(mut cam: DesktopCam) {
        let _ = cam.child.kill().await;
        let _ = cam.child.wait().await;
        tracing::info!("video: захват остановлен ({})", cam.dev);
    }

    /// Поток JPEG-кадров из stdout ffmpeg: режем по SOI (FFD8) / EOI (FFD9).
    async fn read_mjpeg(mut stdout: ChildStdout) {
        let mut buf: Vec<u8> = Vec::with_capacity(64 * 1024);
        let mut tmp = [0u8; 8192];
        loop {
            match stdout.read(&mut tmp).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    buf.extend_from_slice(&tmp[..n]);
                    loop {
                        let Some(soi) = find_pair(&buf, 0, 0xD8) else {
                            if buf.len() > 2 {
                                let keep = buf.len() - 2;
                                buf.drain(..keep);
                            }
                            break;
                        };
                        if soi > 0 {
                            buf.drain(..soi);
                        }
                        let Some(eoi_rel) = find_pair(&buf, 2, 0xD9) else {
                            // Кадр ещё не целиком пришёл — копим дальше.
                            if buf.len() > 1_500_000 {
                                buf.clear();
                            }
                            break;
                        };
                        let end = eoi_rel + 2;
                        let frame: Vec<u8> = buf[..end].to_vec();
                        buf.drain(..end);
                        super::store_frame(frame);
                    }
                }
            }
        }
    }

    fn find_pair(buf: &[u8], from: usize, second: u8) -> Option<usize> {
        if buf.len() < 2 || from >= buf.len() - 1 {
            return None;
        }
        (from..buf.len() - 1).find(|&i| buf[i] == 0xFF && buf[i + 1] == second)
    }
}

/// Сетевой видео-цикл: пока идёт звонок и `video_on`, шлёт свежие кадры
/// собеседнику и эмитит `LocalVideo` для превью.
pub(crate) fn spawn_video_loop(mesh: Mesh) {
    tokio::spawn(async move {
        #[cfg(not(target_os = "android"))]
        let mut cam: Option<desktop::DesktopCam> = None;
        // Попытки захвата: (устройство, mjpeg-формат); перебираем по кругу.
        #[cfg(not(target_os = "android"))]
        let mut cycle: Vec<(String, bool)> = Vec::new();
        #[cfg(not(target_os = "android"))]
        let mut cycle_idx = 0usize;
        #[cfg(target_os = "android")]
        let mut cam_on = false;
        let mut last_seq: u32 = 0;
        let mut next_try = std::time::Instant::now();
        let mut tick = tokio::time::interval(Duration::from_millis(50));
        tick.tick().await;
        loop {
            tick.tick().await;
            let active = mesh.call.lock().unwrap().is_some();
            let want = active && mesh.video_on.load(Ordering::Relaxed);
            if want {
                #[cfg(not(target_os = "android"))]
                {
                    let healthy = cam
                        .as_mut()
                        .map_or(false, |c| desktop::healthy(c));
                    if !healthy && std::time::Instant::now() >= next_try {
                        if let Some(c) = cam.take() {
                            desktop::stop(c).await;
                        }
                        // Полный круг без успеха — пересканировать устройства
                        // (камеру могли воткнуть/вынуть между попытками).
                        if !cycle.is_empty() && cycle_idx == 0 {
                            cycle.clear();
                        }
                        if cycle.is_empty() {
                            let devs = desktop::devices();
                            if devs.is_empty() {
                                tracing::warn!("video: камера не найдена (/dev/video*)");
                                next_try = std::time::Instant::now() + Duration::from_secs(3);
                            } else {
                                for dev in &devs {
                                    cycle.push((dev.clone(), true));
                                    cycle.push((dev.clone(), false));
                                }
                                cycle_idx = 0;
                            }
                        }
                        if let Some((dev, mjpeg)) = cycle.get(cycle_idx).cloned() {
                            cycle_idx = (cycle_idx + 1) % cycle.len().max(1);
                            cam = desktop::spawn(&dev, mjpeg);
                            next_try = std::time::Instant::now() + Duration::from_secs(2);
                            last_seq = 0;
                            clear_frame();
                        }
                    }
                }
                #[cfg(target_os = "android")]
                if !cam_on {
                    android::call_video(true);
                    cam_on = true;
                    last_seq = 0;
                    clear_frame();
                }
                if let Some((seq, bytes)) = latest_frame() {
                    if seq != last_seq {
                        last_seq = seq;
                        emit(MeshEvent::LocalVideo {
                            seq,
                            bytes: bytes.clone(),
                        });
                        mesh.send_video_frame(&bytes);
                    }
                }
            } else {
                // Камера не нужна вне звонка/при выключенном видео.
                #[cfg(not(target_os = "android"))]
                {
                    if let Some(c) = cam.take() {
                        desktop::stop(c).await;
                        clear_frame();
                    }
                    cycle.clear();
                    cycle_idx = 0;
                }
                #[cfg(target_os = "android")]
                if cam_on {
                    android::call_video(false);
                    cam_on = false;
                    clear_frame();
                }
                let _ = last_seq;
            }
        }
    });
}

/// Хост-тест QR-пайплайна: NV21-фиксатура (камера «лёжа», QR повёрнут под
/// ориентацию сенсора) → rotate_luma(90) → rqrr. Проверяет, что путь
/// Android-декода (Y-план + поворот + rqrr 0.11) работает без устройства.
#[cfg(test)]
mod qr_tests {
    #[test]
    fn nv21_fixture_decodes() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/qr_sensor.nv21");
        let buf = std::fs::read(path).expect("фиксатура qr_sensor.nv21");
        // Сенсорный кадр 320x240 (landscape), NV21: Y-план + 0x80 VU-хвост.
        let (w, h) = (320usize, 240usize);
        assert_eq!(buf.len(), w * h * 3 / 2, "размер фиксатуры");
        // Как на телефоне: rear cam info.orientation=90, экран ROTATION_0 →
        // Java передаёт rotation=90, Rust поворачивает luma на 90 по часовой.
        let (plane, pw, ph) = super::rotate_luma(&buf[..w * h], w, h, 90);
        assert_eq!((pw, ph), (h, w));
        let content = super::decode_qr(&plane, pw, ph).expect("QR должен декодироваться");
        assert_eq!(content, "MESHCALL-TEST123");
    }
}
