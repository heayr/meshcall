#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! meshcall voice — P2P голос: LAN discovery или DHT -> QUIC -> Opus mesh.
//!
//! По умолчанию запускается GUI (iced): список пиров, чат, микрофон-тумблер.
//! `--cli` — headless режим (stdin/stdout), та же сеть под капотом.
//!
//! Запуск: два терминала в одной LAN:
//!   meshcall --name аля
//!   meshcall --name боря
//! Говори в микрофон — слышно на другом конце. В GUI — чат и тумблеры.
//!
//! Через интернет (фаза 2, DHT, ноль центральных серверов):
//!   A: meshcall --dht --bootstrap 1.2.3.4:4434
//!   B: meshcall --dht --bootstrap 1.2.3.4:4434 --connect <peer-id-A>
//! bootstrap.txt в config dir запоминает узлы между запусками.
//! --no-lan — только DHT (для тестов); --dht-port — свой порт (дефолт 4434).

use anyhow::{Context, Result};
use std::time::Duration;
use mc_protocol::PeerId;
use std::sync::atomic::AtomicU64;
use iced::{Size, Theme};
use ui::theme::{C_BG, C_DANGER, C_PRIMARY, C_SUCCESS, C_TEXT, C_WARNING, F_REGULAR};

mod app;
mod audio_ctl;
mod cli;
mod events;
mod invite;
mod moderation;
mod network;
mod recovery;
mod sounds;
mod storage;
mod subscription;
mod ui;
mod update;
mod util;

pub(crate) use app::*;
pub(crate) use audio_ctl::*;
pub(crate) use cli::*;
pub(crate) use events::*;
pub(crate) use invite::*;
pub(crate) use moderation::*;
pub(crate) use network::*;
pub(crate) use sounds::*;
pub(crate) use storage::*;
pub(crate) use subscription::*;
pub(crate) use ui::shell::view;
pub(crate) use update::*;
pub(crate) use util::*;

const DEFAULT_PORT: u16 = 4433;
const CHAT_HISTORY_MAX: usize = 300;
/// Старая массовая группа «Общий»: такие сообщения тихо дропаем — чата больше нет.
const LOBBY_GROUP: &str = "lobby";
/// Уникальный id каждого сообщения — дедуп при рассылке.
static MSG_ID: AtomicU64 = AtomicU64::new(1);

fn run_gui(mesh: Mesh) -> iced::Result {
    iced::application(
        move || {
            let app = App::new(mesh.clone());
            (app, iced::Task::none())
        },
        update,
        view,
    )
    .title("meshcall")
    // §1: Fira Sans, реальные веса 400/500/600/700 — вшиты из assets/fonts/.
    .font(include_bytes!("../../../assets/fonts/FiraSans-Regular.ttf").as_slice())
    .font(include_bytes!("../../../assets/fonts/FiraSans-Medium.ttf").as_slice())
    .font(include_bytes!("../../../assets/fonts/FiraSans-SemiBold.ttf").as_slice())
    .font(include_bytes!("../../../assets/fonts/FiraSans-Bold.ttf").as_slice())
    .default_font(F_REGULAR)
    .subscription(subscription)
    .theme(|_: &App| {
        Theme::custom(
            "meshcall",
            iced::theme::Palette {
                background: C_BG,
                text: C_TEXT,
                primary: C_PRIMARY,
                success: C_SUCCESS,
                warning: C_WARNING,
                danger: C_DANGER,
            },
        )
    })
    .window(iced::window::Settings {
        // 800 px вместо 640: при 640 фикс-контент сайдбара (~611 px) не оставляет
        // места спискам чатов/пиров (iced: у scrollable нет min-height) — они схлопывались в нуль.
        size: Size::new(960.0, 800.0),
        min_size: Some(Size::new(680.0, 480.0)),
        ..Default::default()
    })
    .centered()
    .run()
}

// ─────────────── main ───────────────

/// Точка входа приложения. На десктопе вызывается из `main.rs`,
/// на Android — из `android_main` (NativeActivity glue).
pub fn run() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let args = parse_args();

    // MultiThread runtime: GUI (winit) живёт на main thread, сетевые таски — в runtime.
    // rt.enter() даёт ambient tokio-контекст на main thread — iced может спавнить таски.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .context("tokio runtime")?;
    let _guard = rt.enter();

    let cli_mode = args.cli;
    let mesh = rt.block_on(setup(args))?;

    if cli_mode {
        rt.block_on(run_cli())?;
    } else {
        run_gui(mesh)?; // iced::Error: std::error -> anyhow
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bell_tone_is_soft_and_fades() {
        let tone = bell_tone(987.77, Duration::from_millis(140), 0.15);
        assert_eq!(tone.len(), (mc_audio::SAMPLE_RATE as f32 * 0.14) as usize);
        // не громче заявленного (синус + 0.18 октавы), не «пищалка» на весь диапазон
        let peak = tone.iter().fold(0f32, |m, s| m.max(s.abs()));
        assert!(peak <= 0.2, "пик {peak} слишком громкий");
        assert!(peak > 0.05, "пик {peak} слишком тихий");
        // края почти нулевые — без щелчков
        assert!(tone[0].abs() < 0.001);
        assert!(tone[tone.len() - 1].abs() < 0.02);
    }

    #[test]
    fn invite_group_roundtrip() {
        let id = PeerId::random();
        let cert = vec![0xabu8; 32];
        let payload =
            invite_payload(&ChatId::Group("abcd".to_string()), id, Some("1.2.3.4:443"), &hex_encode(&cert))
                .unwrap();
        let inv = parse_invite(&payload).unwrap();
        match inv.kind {
            InviteKind::Group(code) => assert_eq!(code, "abcd"),
            _ => panic!("ожидалась группа"),
        }
        assert_eq!(inv.addr.unwrap().to_string(), "1.2.3.4:443");
        assert_eq!(inv.cert_der.unwrap(), cert);
    }

    #[test]
    fn invite_peer_without_addr() {
        let id = PeerId::random();
        let payload =
            invite_payload(&ChatId::Dm(PeerId::random()), id, None, &hex_encode(&[1, 2, 3]))
                .unwrap();
        let inv = parse_invite(&payload).unwrap();
        match inv.kind {
            InviteKind::Peer(pid) => assert_eq!(pid, id),
            _ => panic!("ожидался пир"),
        }
        assert!(inv.addr.is_none());
        assert_eq!(inv.cert_der.unwrap(), vec![1, 2, 3]);
    }

    #[test]
    fn system_has_no_invite() {
        assert!(invite_payload(&ChatId::System, PeerId::random(), None, "ab").is_none());
    }

    #[test]
    fn invite_bad_links_rejected() {
        assert!(parse_invite("https://example.com").is_err());
        assert!(parse_invite("meshcall:peer:zzzz").is_err());
        assert!(parse_invite("meshcall:group:").is_err());
        assert!(parse_invite("meshcall:peer:aa@not:port").is_err());
    }
}
// ─────────────── Android ───────────────

/// Кладём [`AndroidApp`] в глобальный стор вендорного iced_winit —
/// его event loop обязан привязать его через `with_android_app`
/// (на Android AndroidApp не глобальное состояние).
#[cfg(target_os = "android")]
fn set_android_app(app: winit::platform::android::activity::AndroidApp) {
    iced_winit::set_android_app(app);
}

/// Точка входа Android: вызывается glue-кодом android-activity из
/// `ANativeActivity_onCreate` (NativeActivity) вместо `main`.
/// `#[no_mangle]` обязателен: cdylib экспортирует только такие символы,
/// а glue ссылается на unmangled `android_main`.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    // На Android нет HOME/XDG_CONFIG_HOME/APPDATA — конфиг кладём в
    // внутреннюю директорию приложения (/data/user/0/<pkg>/files).
    // config_dir() join'ит "meshcall" сверху, поэтому ставим корень.
    if let Some(dir) = app.internal_data_path() {
        // Вызывается до спавна остальных потоков — гонки нет.
        unsafe { std::env::set_var("MESHCALL_CONFIG_DIR", dir) };
    }
    ensure_mic_permission(&app);
    set_android_app(app);
    if let Err(err) = run() {
        tracing::error!("meshcall: {err:?}");
    }
}

/// RECORD_AUDIO — dangerous permission: без диалога система его не даст.
/// android-activity 0.6 не умеет запрашивать пермишены штатно
/// (`onRequestPermissionsResult` не доходит до Rust), поэтому: показываем
/// диалог через JNI с UI-потока и ждём, пока `checkSelfPermission` не
/// станет GRANTED (с таймаутом — не блокируемся навечно).
#[cfg(target_os = "android")]
fn ensure_mic_permission(app: &winit::platform::android::activity::AndroidApp) {
    use std::time::{Duration, Instant};

    use jni::{JavaVM, JValue, jni_sig, jni_str, objects::JObject};

    const PERMISSION: &str = "android.permission.RECORD_AUDIO";
    const GRANTED: i32 = 0; // PackageManager.PERMISSION_GRANTED

    let has_permission = |vm: &JavaVM| -> bool {
        vm.attach_current_thread(|env: &mut jni::Env| -> jni::errors::Result<bool> {
            let activity = unsafe {
                JObject::from_raw(env, app.activity_as_ptr() as jni::sys::jobject)
            };
            let perm = env.new_string(PERMISSION)?;
            let granted = env
                .call_method(
                    &activity,
                    jni_str!("checkSelfPermission"),
                    jni_sig!("(Ljava/lang/String;)I"),
                    &[JValue::Object(&perm)],
                )?
                .i()?;
            Ok(granted == GRANTED)
        })
        .unwrap_or(false)
    };

    let Ok(vm) = JavaVM::singleton() else {
        tracing::error!("Android: JVM недоступна — пермишен не проверить");
        return;
    };

    if has_permission(&vm) {
        return;
    }

    // Диалог обязан вызываться с Java main thread.
    let app_for_request = app.clone();
    app.run_on_java_main_thread(Box::new(move || {
        let Ok(vm) = JavaVM::singleton() else {
            return;
        };
        let _ = vm.with_top_local_frame(|env: &mut jni::Env| -> jni::errors::Result<()> {
            let activity = unsafe {
                JObject::from_raw(env, app_for_request.activity_as_ptr() as jni::sys::jobject)
            };
            let perm = env.new_string(PERMISSION)?;
            let perms = env.new_object_array(1, jni_str!("java/lang/String"), &perm)?;
            env.call_method(
                &activity,
                jni_str!("requestPermissions"),
                jni_sig!("([Ljava/lang/String;I)V"),
                &[JValue::Object(&perms), JValue::Int(1)],
            )?;
            Ok(())
        });
    }));

    // Ждём решения пользователя по состоянию пермишена.
    // 120 c: на холодном устройстве permissioncontroller может
    // показывать диалог долго (заметили ровно ~60 c на эмуляторе).
    let deadline = Instant::now() + Duration::from_secs(120);
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(250));
        if has_permission(&vm) {
            tracing::info!("Android: RECORD_AUDIO выдан");
            return;
        }
    }
    tracing::warn!("Android: RECORD_AUDIO не выдан — микрофон будет недоступен");
}
