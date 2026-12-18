//! JNI-мост Android IME: Java (MeshInputConnection) ⇄ шина iced.
//!
//! Java держит зеркало текста/выделения/composing активного поля и после
//! каждого изменения шлёт полное состояние `ImeEvent::State { text, sel }`.
//! Rust применяет его к строке поля и кладёт выбор в UTF-16 в `PENDING`,
//! который FocusTracker переносит в Cursor iced TextInput. Обратная
//! синхронизация (тапы/стрелки/программные правки в iced) идёт через
//! `sync_field_to_java` → Java `MeshActivity.syncImeState`.

use std::sync::{Mutex, OnceLock};
use tokio::sync::broadcast;

/// Событие Android IME из Java-слоя.
#[derive(Clone)]
#[allow(dead_code)] // часть вариантов используется только на Android
pub(crate) enum ImeEvent {
    /// Полное состояние редактируемого буфера Android-IME (UTF-16 offsets).
    State {
        text: String,
        sel_start: i32,
        sel_end: i32,
    },
    /// Внесённый текст (`commitText`) — legacy, Java теперь шлёт State.
    Commit(String),
    /// Удаление вокруг курсора: before/after — UTF-16 code units.
    Delete { before: i32, after: i32 },
    /// Действие редактора (`performEditorAction` / Enter).
    EditorAction(i32),
}

pub(crate) static IME_EVENTS: OnceLock<broadcast::Sender<ImeEvent>> = OnceLock::new();

/// Sender шины IME.
pub(crate) fn ime_sender() -> broadcast::Sender<ImeEvent> {
    IME_EVENTS.get_or_init(|| broadcast::channel(64).0).clone()
}

/// Последнее состояние, известное Java-зеркалу (чтобы не эхо-слать обратно
/// и не сбрасывать composing на каждом кадре).
#[derive(Clone, PartialEq, Eq)]
struct MirrorState {
    kind: crate::FocusedFieldKind,
    text: String,
    sel_start: usize,
    sel_end: usize,
}

static MIRROR: OnceLock<Mutex<Option<MirrorState>>> = OnceLock::new();
/// Выбор (UTF-16 start/end), который Java сообщил Rust и который надо
/// применить к Cursor iced TextInput при следующем update FocusTracker'а.
static PENDING: OnceLock<Mutex<Option<(crate::FocusedFieldKind, usize, usize)>>> =
    OnceLock::new();

/// Нормализация поля: отсутствие фокуса и композер пишут в один `app.input`.
fn canon(kind: crate::FocusedFieldKind) -> crate::FocusedFieldKind {
    match kind {
        crate::FocusedFieldKind::None | crate::FocusedFieldKind::Composer => {
            crate::FocusedFieldKind::Composer
        }
        other => other,
    }
}

fn mirror_lock() -> &'static Mutex<Option<MirrorState>> {
    MIRROR.get_or_init(|| Mutex::new(None))
}

/// Java только что прислала состояние поля: запомнить (без обратного JNI) и
/// поставить выбор для iced TextInput.
pub(crate) fn note_java_state(
    kind: crate::FocusedFieldKind,
    text: &str,
    sel_start: usize,
    sel_end: usize,
) {
    let kind = canon(kind);
    if let Ok(mut m) = mirror_lock().lock() {
        *m = Some(MirrorState {
            kind,
            text: text.to_string(),
            sel_start,
            sel_end,
        });
    }
    if let Ok(mut p) = PENDING.get_or_init(|| Mutex::new(None)).lock() {
        *p = Some((kind, sel_start, sel_end));
    }
}

/// Забрать отложенный выбор Java для данного поля (если есть).
pub(crate) fn take_pending_selection(
    kind: crate::FocusedFieldKind,
) -> Option<(usize, usize)> {
    let kind = canon(kind);
    let guard = PENDING.get_or_init(|| Mutex::new(None));
    let mut p = guard.lock().ok()?;
    match *p {
        Some((k, s, e)) if canon(k) == kind => {
            *p = None;
            Some((s, e))
        }
        _ => None,
    }
}

/// Синхронизировать текущее значение/выбор iced-поля в Java-зеркало.
/// No-op на desktop и если состояние не изменилось.
pub(crate) fn sync_field_to_java(
    kind: crate::FocusedFieldKind,
    text: &str,
    sel_start: usize,
    sel_end: usize,
) {
    let kind = canon(kind);
    {
        let Ok(mut m) = mirror_lock().lock() else {
            return;
        };
        let same = m.as_ref().is_some_and(|v| {
            v.kind == kind
                && v.text == text
                && v.sel_start == sel_start
                && v.sel_end == sel_end
        });
        if same {
            return;
        }
        *m = Some(MirrorState {
            kind,
            text: text.to_string(),
            sel_start,
            sel_end,
        });
    }
    #[cfg(target_os = "android")]
    android::sync_to_java(text, sel_start, sel_end);
    #[cfg(not(target_os = "android"))]
    let _ = (text, sel_start, sel_end);
}

#[cfg(target_os = "android")]
mod android {
    /// JNI-экспорты для `org.meshcall.MeshActivity`.
    use super::{ime_sender, ImeEvent};

    pub(super) fn sync_to_java(text: &str, sel_start: usize, sel_end: usize) {
        use jni::{JavaVM, JValue, jni_sig, jni_str, objects::JObject};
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
            let jtext = env.new_string(text)?;
            env.call_static_method(
                &class,
                jni_str!("syncImeState"),
                jni_sig!("(Ljava/lang/String;II)V"),
                &[
                    JValue::Object(&jtext),
                    JValue::Int(sel_start as i32),
                    JValue::Int(sel_end as i32),
                ],
            )?;
            Ok(())
        });
        if let Err(e) = r {
            tracing::warn!("ime: sync_to_java не сработал: {e}");
        }
    }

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
    pub extern "system" fn Java_org_meshcall_MeshActivity_nativeImeState(
        mut env: jni::EnvUnowned<'_>,
        _class: jni::objects::JClass<'_>,
        text: jni::objects::JString<'_>,
        sel_start: jni::sys::jint,
        sel_end: jni::sys::jint,
    ) {
        let _ = env
            .with_env(|env| -> jni::errors::Result<()> {
                let s: String = text.mutf8_chars(env)?.into();
                let _ = ime_sender().send(ImeEvent::State {
                    text: s,
                    sel_start,
                    sel_end,
                });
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
        before: jni::sys::jint,
        after: jni::sys::jint,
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
        action: jni::sys::jint,
    ) {
        let _ = env
            .with_env(|_env| -> jni::errors::Result<()> {
                let _ = ime_sender().send(ImeEvent::EditorAction(action));
                Ok(())
            })
            .resolve::<jni::errors::ThrowRuntimeExAndDefault>();
    }
}
