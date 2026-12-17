//! Десктопная точка входа. Вся логика приложения — в `lib.rs`
//! (он же cdylib для Android, где точкой входа служит `android_main`).
//!
//! На Android бинарник не используется (NativeActivity грузит cdylib),
//! но `android_main` в него приезжает из rlib-части `meshcall` —
//! дублировать символ здесь нельзя.

// Без консольного окна на Windows (release).
#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

fn main() -> anyhow::Result<()> {
    meshcall::run()
}
