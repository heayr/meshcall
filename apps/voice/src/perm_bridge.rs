//! JNI-мост Android-пермишенов: Java (MeshActivity.onRequestPermissionsResult)
//! → шина → iced.
//!
//! Диалог RECORD_AUDIO (requestCode 1) показывается из Rust
//! (lib.rs::ensure_mic_permission) НЕблокирующе: приложение стартует сразу,
//! без микрофона. Когда пользователь ответит, Java вызывает статический
//! native-метод (экспорт ниже); результат кладётся в PERM_EVENTS, а
//! subscription.rs доставляет его в UI как `Message::MicPermissionResult` —
//! при «выдано» AudioCtl::restart_capture() поднимает захват (на старте без
//! пермишена микрофон открыть было нельзя).
//!
//! Камера (requestCode 2) живёт целиком в Java-слое — в Rust не приходит.
//!
//! На desktop шина мёртвая (как IME_EVENTS) — безвредна.

use std::sync::OnceLock;
use tokio::sync::broadcast;

pub(crate) static PERM_EVENTS: OnceLock<broadcast::Sender<bool>> = OnceLock::new();

/// requestCode диалога RECORD_AUDIO (MeshActivity.requestPermissions).
#[allow(dead_code)] // на desktop используется только cfg(android)-кодом
pub(crate) const MIC_REQUEST_CODE: i32 = 1;

/// Sender шины (get_or_init — первое событие до старта подписки не теряется
/// процессом создания канала). true = разрешение выдано.
pub(crate) fn perm_sender() -> broadcast::Sender<bool> {
    PERM_EVENTS.get_or_init(|| broadcast::channel(16).0).clone()
}

/// JNI-экспорты для `org.meshcall.MeshActivity` (статический native-метод:
/// первый аргумент после env — jclass).
#[cfg(target_os = "android")]
mod jni_exports {
    use super::{perm_sender, MIC_REQUEST_CODE};

    /// Java: onRequestPermissionsResult(requestCode=1, granted) → шина → UI.
    /// jni-sys 0.4.1: jboolean = bool ( JNI_TRUE=1 совпадает по ABI).
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_meshcall_MeshActivity_nativePermissionResult(
        mut env: jni::EnvUnowned<'_>,
        _class: jni::objects::JClass<'_>,
        request_code: i32,
        granted: jni::sys::jboolean,
    ) {
        let _ = env
            .with_env(|_env| -> jni::errors::Result<()> {
                if request_code != MIC_REQUEST_CODE {
                    return Ok(()); // камера — юрисдикция Java, сюда не должна приходить
                }
                tracing::info!("perm: RECORD_AUDIO granted={granted}");
                let _ = perm_sender().send(granted);
                Ok(())
            })
            .resolve::<jni::errors::ThrowRuntimeExAndDefault>();
    }
}