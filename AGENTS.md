# AGENTS.md — память проекта Meshcall

## Что читать в начале сессии
1. `PROJECT_CONTEXT.md` — архитектура, модули, точки входа, персистентность, сборка/тесты, текущее состояние.
2. `UI_AUDIT.md` — полный аудит GUI перед редизайном (8 разделов, ссылки на файл:строку, эмпирические скриншоты).
3. `docs/design/DESIGN_SYSTEM.md` — палитра, типографика, размеры, компоненты.
4. `docs/design/DESIGN_FOUNDATION.md` — план фундамента дизайн-системы (консультант ChatGPT): токены, breakpoints 600/900/1200, drawer, AppShell, этапы миграции 0–8, тест-план. **Статус: на согласовании — код по нему не менять до явного одобрения пользователя.**
5. `docs/design/DECISIONS.md` — журнал принятых решений по редизайну.

**Правило обновления:** после каждого существенного этапа (шаг редизайна, рефакторинг, новый экран) обнови соответствующий файл выше, чтобы следующая сессия продолжала с актуального состояния, а не пересобирала знание с нуля.

## Постоянные правила
- UI целиком в `apps/voice/src/lib.rs` (~4470 строк). Редизайн: менять вёрстку/Message/хелперы; **не трогать** `App.mesh`, сетевые ветки `update`, `crates/net`, `crates/protocol`, `crates/audio`.
- Сеть/P2P/QUIC/DHT/обработка сообщений не трогать без отдельного задания.
- iced 0.14; style-замыкания с явным `move |_theme: &Theme, status: button::Status|`; не использовать `is_multiple_of` (старый rustc).
- Сборка: мёртвый прокси — каждый cargo через `env -u http_proxy -u https_proxy -u HTTP_PROXY -u HTTPS_PROXY -u ALL_PROXY -u all_proxy cargo ...`; push может падать GnuTLS — повторять.
- Релиз: `cp target/release/meshcall ~/.local/bin/meshcall`.
- Тесты UI: только Xvfb `:99` + бинарник-копия `~/.local/bin/meshcall-test` + `MESHCALL_CONFIG_DIR=/tmp/opencode/mc*` + `env -u WAYLAND_DISPLAY DISPLAY=:99`. **Не** `pkill -x meshcall` (сносит нативный инстанс на `:0`).
- Android: `android/build-apk.sh` (NativeActivity, без gradle, minSdk 26, cargo-ndk → aapt2 → apksigner).
- Android на реальном устройстве: `Makefile` — `make apk` (arm64-v8a, ABI=…), `make install`, `make run` (apk → install → запуск → logcat), `make logs`, `make wifi` / `make connect IP=…`; несколько устройств — `DEVICE=<serial>`. ADB: `~/Android/Sdk/platform-tools/adb` (не в PATH). Логи приложения в logcat не попадают, пока не добавлен `android_logger` (сейчас только tracing_subscriber).
- Git: master, remote https://github.com/heayr/meshcall.git, identity `meshcall <meshcall@localhost>`.
- Общение: по-русски, кратко, код вместо планов.