//! JNI-мост Android window insets: Java (DecorView listener) → шина → iced.
//!
//! `MeshActivity.installWindowInsetsBridge()` слушает реальные window insets
//! (systemBars | displayCutout, физ. px) и плотность экрана, форвардит их в
//! native-экспорты (ниже); subscription.rs доставляет в UI как
//! `Message::InsetsChanged` → `App.insets` → отступы шапки/нижней панели.
//!
//! Перевод px → логические px iced: вендорный winit 0.30 на Android берёт
//! scale_factor = density/160 (vendor/winit .../android/mod.rs), т.е. Java
//! `getDisplayMetrics().density` — ТОТ ЖЕ самый scale, что и у окна. Делим
//! инсеты на эту плотность (fallback 1.0 — плотность ещё не пришла).
//!
//! На desktop шина мёртвая (как IME_EVENTS) — безвредна.

use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use std::sync::OnceLock;
use tokio::sync::broadcast;

/// Window insets в физических px (системные зоны: статус-бар, вырез, навигация)
/// плюс высота клавиатуры (Type.ime): adjustResize под edge-to-edge окно НЕ
/// ресайзит — композер поднимаем отступом = высоте IME.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Insets {
    pub(crate) left: i32,
    pub(crate) top: i32,
    pub(crate) right: i32,
    pub(crate) bottom: i32,
    pub(crate) ime: i32,
}

static LEFT: AtomicI32 = AtomicI32::new(0);
static TOP: AtomicI32 = AtomicI32::new(0);
static RIGHT: AtomicI32 = AtomicI32::new(0);
static BOTTOM: AtomicI32 = AtomicI32::new(0);
static IME: AtomicI32 = AtomicI32::new(0);
/// Плотность экрана (getDisplayMetrics().density = dpi/160); 0 — ещё не передана.
/// AtomicU32 + bits: в этом rustc нет AtomicF32.
static DENSITY: AtomicU32 = AtomicU32::new(0);

static INSETS_EVENTS: OnceLock<broadcast::Sender<Insets>> = OnceLock::new();

/// Sender шины (get_or_init — первое событие до старта подписки не теряется).
pub(crate) fn insets_sender() -> broadcast::Sender<Insets> {
    INSETS_EVENTS.get_or_init(|| broadcast::channel(16).0).clone()
}

/// Receiver шины для iced-подписки.
pub(crate) fn insets_subscribe() -> broadcast::Receiver<Insets> {
    insets_sender().subscribe()
}

/// Текущие инсеты (физ. px) — для инициализации App при старте.
pub(crate) fn insets_current() -> Insets {
    Insets {
        left: LEFT.load(Ordering::SeqCst),
        top: TOP.load(Ordering::SeqCst),
        right: RIGHT.load(Ordering::SeqCst),
        bottom: BOTTOM.load(Ordering::SeqCst),
        ime: IME.load(Ordering::SeqCst),
    }
}

/// Плотность экрана; fallback 1.0, пока Java ещё не передала.
pub(crate) fn insets_density() -> f32 {
    let d = f32::from_bits(DENSITY.load(Ordering::SeqCst));
    if d.is_finite() && d > 0.0 {
        d
    } else {
        1.0
    }
}

#[allow(dead_code)] // на desktop вызывает только jni_exports (cfg android)
pub(crate) fn insets_set_density(density: f32) {
    if density.is_finite() && density > 0.0 {
        DENSITY.store(density.to_bits(), Ordering::SeqCst);
    }
}

/// Вызывается из JNI при изменении window insets. Шлёт событие только при
/// реальном изменении (перерисовка по факту, не по тику 250 мс).
#[allow(dead_code)] // на desktop вызывает только jni_exports (cfg android)
pub(crate) fn insets_set(left: i32, top: i32, right: i32, bottom: i32, ime: i32) {
    let (left, top, right, bottom, ime) = (
        left.max(0),
        top.max(0),
        right.max(0),
        bottom.max(0),
        ime.max(0),
    );
    // Все swap выполняются до сравнения: цепочка `||` короткозамыкает
    // и пропускает swap последующих полей (баг исходного варианта GPT).
    let prev = (
        LEFT.swap(left, Ordering::SeqCst),
        TOP.swap(top, Ordering::SeqCst),
        RIGHT.swap(right, Ordering::SeqCst),
        BOTTOM.swap(bottom, Ordering::SeqCst),
        IME.swap(ime, Ordering::SeqCst),
    );
    if prev == (left, top, right, bottom, ime) {
        return;
    }
    let _ = insets_sender().send(Insets {
        left,
        top,
        right,
        bottom,
        ime,
    });
}

/// Физические px → логические px iced (делим на плотность экрана;
/// scale окна = density/160 = та же Java density).
pub(crate) fn insets_to_logical(px: i32) -> f32 {
    (px.max(0) as f32) / insets_density()
}

/// JNI-экспорты для `org.meshcall.MeshActivity` (статические native-методы:
/// первый аргумент после env — jclass; по образцу ime_bridge.rs).
#[cfg(target_os = "android")]
mod jni_exports {
    use super::{insets_set, insets_set_density};

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_meshcall_MeshActivity_nativeSetInsets(
        mut env: jni::EnvUnowned<'_>,
        _class: jni::objects::JClass<'_>,
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        ime: i32,
    ) {
        let _ = env
            .with_env(|_env| -> jni::errors::Result<()> {
                insets_set(left, top, right, bottom, ime);
                Ok(())
            })
            .resolve::<jni::errors::ThrowRuntimeExAndDefault>();
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_meshcall_MeshActivity_nativeSetDensity(
        mut env: jni::EnvUnowned<'_>,
        _class: jni::objects::JClass<'_>,
        density: f32,
    ) {
        let _ = env
            .with_env(|_env| -> jni::errors::Result<()> {
                insets_set_density(density);
                Ok(())
            })
            .resolve::<jni::errors::ThrowRuntimeExAndDefault>();
    }
}