//! JNI-мост Android IME: Java (MeshInputConnection) → шина → iced.
//!
//! `MeshActivity.MeshInputConnection` форвардит commitText / deleteSurroundingText /
//! editor action в статические native-методы (экспорты ниже); они кладут события
//! в IME_EVENTS, а subscription.rs доставляет их в UI как `Message::ImeEvent`.
//!
//! Длины Delete — UTF-16 code units (семантика Android IME), не Rust char.

use std::sync::OnceLock;
use tokio::sync::broadcast;

/// Событие Android IME из Java-слоя.
#[derive(Clone)]
#[allow(dead_code)] // на desktop конструерирует только jni_exports (cfg android)
pub(crate) enum ImeEvent {
    /// Внесённый текст (`commitText`).
    Commit(String),
    /// Удаление вокруг курсора: before/after — UTF-16 code units.
    Delete { before: i32, after: i32 },
    /// Действие редактора (`performEditorAction` / Enter).
    EditorAction(i32),
}

pub(crate) static IME_EVENTS: OnceLock<broadcast::Sender<ImeEvent>> = OnceLock::new();

/// Sender шины IME (get_or_init — первое событие до старта подписки не теряется
/// процессом создания канала; receivers появляются при подписке iced).
pub(crate) fn ime_sender() -> broadcast::Sender<ImeEvent> {
    IME_EVENTS.get_or_init(|| broadcast::channel(64).0).clone()
}

/// JNI-экспорты для `org.meshcall.MeshActivity` (статические native-методы:
/// первый аргумент после env — jclass).
#[cfg(target_os = "android")]
mod jni_exports {
    use super::{ime_sender, ImeEvent};

    /// Готовность JVM и наличие символов: тело пустое (только trace-строка).
    /// Java оборачивает вызов в try-catch UnsatisfiedLinkError (не фатально).
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_meshcall_MeshActivity_nativeInit(
        mut env: jni::EnvUnowned<'_>,
        _class: jni::objects::JClass<'_>,
    ) {
        let _ = env
            .with_env(|_env| -> jni::errors::Result<()> {
                tracing::debug!("ime: nativeInit ok");
                Ok(())
            })
            .resolve::<jni::errors::ThrowRuntimeExAndDefault>();
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_meshcall_MeshActivity_nativeCommitText(
        mut env: jni::EnvUnowned<'_>,
        _class: jni::objects::JClass<'_>,
        text: jni::objects::JString<'_>,
    ) {
        let _ = env
            .with_env(|env| -> jni::errors::Result<()> {
                let s: String = text.mutf8_chars(env)?.into();
                let _ = ime_sender().send(ImeEvent::Commit(s));
                Ok(())
            })
            .resolve::<jni::errors::ThrowRuntimeExAndDefault>();
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_meshcall_MeshActivity_nativeDeleteSurrounding(
        mut env: jni::EnvUnowned<'_>,
        _class: jni::objects::JClass<'_>,
        before: i32,
        after: i32,
    ) {
        let _ = env
            .with_env(|_env| -> jni::errors::Result<()> {
                let _ = ime_sender().send(ImeEvent::Delete { before, after });
                Ok(())
            })
            .resolve::<jni::errors::ThrowRuntimeExAndDefault>();
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_meshcall_MeshActivity_nativeEditorAction(
        mut env: jni::EnvUnowned<'_>,
        _class: jni::objects::JClass<'_>,
        action: i32,
    ) {
        let _ = env
            .with_env(|_env| -> jni::errors::Result<()> {
                let _ = ime_sender().send(ImeEvent::EditorAction(action));
                Ok(())
            })
            .resolve::<jni::errors::ThrowRuntimeExAndDefault>();
    }
}