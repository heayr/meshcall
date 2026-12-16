# PROJECT_CONTEXT.md — архитектура Meshcall

P2P-звонилка/мессенджер без сервера: QUIC + DHT + LAN. Rust workspace, GUI на iced 0.14.

## Топология репозитория
```
Cargo.toml            workspace: crates/*, apps/voice; [patch.crates-io] iced_winit → vendor/iced_winit
crates/protocol/      identity (188), govban (486), illicit (258), links (66), profanity (243), lib (495)
crates/net/           lib (231), dht (556) — QUIC/P2P/DHT
crates/audio/         lib.rs (242) — микрофон/воспроизведение (cpal, AAudio на Android)
apps/voice/           GUI + оркестрация: lib.rs (4473), main.rs (10), recovery.rs (156)
src/main.rs           hello-world-заглушка (реальный вход apps/voice)
vendor/iced_winit/    вендорный iced_winit с 3 cfg-правками под Android (lib.rs, conversion.rs, window/state.rs)
android/              AndroidManifest.xml (NativeActivity, без gradle) + build-apk.sh
packaging/            meshcall.desktop
.github/workflows/    release.yml — linux/windows/macos (Android НЕ в CI)
dist/                 артефакты: deb, tar.gz, zip, APK (arm64-v8a, x86_64)
UI_AUDIT.md           аудит GUI перед редизайном (2026-12-15)
docs/design/          дизайн-система и журнал решений
```

## Точки входа
- Десктоп: `apps/voice/src/main.rs` → `meshcall::run()` (lib.rs ~4285).
- Android: `android_main` в lib.rs (cdylib libmeshcall.so); NativeActivity грузит её по `lib_name=meshcall`. RECORD_AUDIO запрашивается в android_main.
- GUI-пайплайн: `App` (lib.rs:1424, содержит `mesh: Mesh`) + `enum Screen` (1378) + `enum Message` (~60, 1532) → `update` (1889, единый match ~1000 строк) → `view` (4124). Подписки (3009): broadcast событий Mesh + Tick 250ms + Ctrl+=/−/0 (масштаб UI).

## Ключевые факты GUI (детали — UI_AUDIT.md)
- Весь UI в одном lib.rs; палитра `C_*` (3041–3054, только тёмная); `px(v,s)` ручной масштаб (3056); сайдбар 250px фикс (4114); окно 960×640, min 680×480, `.centered()` (4274–4278).
- Нет asset-файлов (ни картинок, ни шрифтов); иконки — эмодзи; нет breakpoints/Resized/touch/IME.
- iced фичи: `tokio` (+`qr_code` в apps/voice). Доступны `image`, `svg`, `lazy` — не включены.

## Персистентность (config dir, MESHCALL_CONFIG_DIR)
Голые текстовые файлы: `ui_scale.txt` (0.75..2.0), `chatnames.txt` («ключ имя»), `first/last/phone.txt` (профиль), `myaddr.txt`, `dht_on.txt`, `mic_mute.txt`, `links.txt`, `profanity.txt`. **История чатов — только в памяти** (`CHAT_HISTORY_MAX = 300`, lib.rs:44).

## Сборка и тесты
- Cargo всегда через `env -u http_proxy -u https_proxy -u HTTP_PROXY -u HTTPS_PROXY -u ALL_PROXY -u all_proxy`.
- Десктоп: `cargo build --release -p meshcall` (бинарь `meshcall`); нативный запуск на `DISPLAY=:0 WAYLAND_DISPLAY=wayland-0 XDG_RUNTIME_DIR=/run/user/1000`.
- Тесты UI: Xvfb `:99`, копия `~/.local/bin/meshcall-test`, отдельный конфиг, `env -u WAYLAND_DISPLAY`. Скриншоты: `DISPLAY=:99 scrot`; окно 960×640 на :99 → origin (160,80); кириллица xdotool не печатает.
- Android: `android/build-apk.sh` (нужны ANDROID_HOME/NDK 27, build-tools 35; подпись debug-кейстом). minSdk 26 (AAudio).
- Known Android-риск: winit-0.30 эмитит KeyboardInput только с hardware keys, IME no-op → soft-клавиатура под вопросом (проверять на устройстве).

## Текущее состояние (2026-12-15)
- Аудит GUI завершён → `UI_AUDIT.md` (8 разделов; эмпирика на Xvfb, скриншоты в `/tmp/opencode/audit-shots/`).
- Код GUI не менялся. Следующий этап: редизайн по аудит-документам; решения фиксировать в `docs/design/DECISIONS.md`.
- Git-состояние: master, последний коммит `c0f6a5e`.