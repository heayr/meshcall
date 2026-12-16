# PROJECT_CONTEXT.md — архитектура Meshcall

P2P-звонилка/мессенджер без сервера: QUIC + DHT + LAN. Rust workspace, GUI на iced 0.14.

## Топология репозитория
```
Cargo.toml            workspace: crates/*, apps/voice; [patch.crates-io] iced_winit → vendor/iced_winit
crates/protocol/      identity (188), govban (486), illicit (258), links (66), profanity (243), lib (495)
crates/net/           lib (231), dht (556) — QUIC/P2P/DHT
crates/audio/         lib.rs (242) — микрофон/воспроизведение (cpal, AAudio на Android)
apps/voice/           GUI + оркестрация, модульная структура (см. ниже)
src/main.rs           hello-world-заглушка (реальный вход apps/voice)
assets/               fonts/FiraSans-{Regular,Medium,SemiBold,Bold}.ttf, icon.png, icons/*.svg
vendor/iced_winit/    вендорный iced_winit с 3 cfg-правками под Android (lib.rs, conversion.rs, window/state.rs)
android/              AndroidManifest.xml (NativeActivity, без gradle) + build-apk.sh
packaging/            meshcall.desktop
.github/workflows/    release.yml — linux/windows/macos (Android НЕ в CI)
dist/                 артефакты: deb, tar.gz, zip, APK (arm64-v8a, x86_64)
UI_AUDIT.md           аудит GUI перед редизайном (2026-12-15)
docs/design/          GPT_DESIGN_SPEC.md (источник истины), DECISIONS.md, DESIGN_*.md
```

## Модули `apps/voice/src/`
Корень `lib.rs` (~300 строк): doc-комментарий, `mod`-декларации, glob-реэкспорты `pub(crate) use`, константы (`DEFAULT_PORT`, `CHAT_HISTORY_MAX`, `LOBBY_GROUP`, `MSG_ID`), `run_gui`/`run`/`tests`/Android-glue.
- `util.rs` — `short_id`, `hex_encode`.
- `events.rs` — `MeshEvent`, `EVENTS`, `emit` (broadcast-шина mesh → UI/CLI).
- `audio_ctl.rs` — `AudioCtl`: захват/воспроизведение, смена устройств.
- `storage.rs` — config dir, идентичность, сохранённые настройки/устройства.
- `cli.rs` — `Args`, headless `--cli`.
- `network.rs` — `Mesh`, QUIC-соединения, discovery/DHT, приём/отправка, голос.
- `sounds.rs` — бип уведомлений, рингтон (`bell_tone`).
- `app.rs` — `App`, `Message`, `PeerState`, `ChatLine`, `ChatId`, `Screen`, чаты/пиры/настройки UI.
- `invite.rs` — приглашения `meshcall:peer/group`, разбор и ручное подключение.
- `update.rs` — единый `update(app, msg)` (~1000 строк).
- `moderation.rs` — бан пиров, фильтр имён, `trim_chat`.
- `subscription.rs` — подписки iced (события, Tick, ресайз, Ctrl+=/−/0).
- `recovery.rs` — шифрованный экспорт/импорт идентичности.
- `ui/theme.rs` — токены цветов/радиусов/типографики/размеров, `Breakpoint`, `px`.
- `ui/widgets.rs` — SVG-иконки/кэш handle, кнопки, тумблер, круглый `avatar`/`avatar_auto`, инпуты, круглые mic/send.
- `ui/sidebar.rs` — узкая icon-рейка (`rail`, 64 px), колонка чатов (`chat_list_panel`, 284 px: профиль, поиск, «В сети», чаты, инлайн-панель «Новый чат», микрофон), `drawer_sidebar`.
- `ui/chat.rs` — экран чата: шапка с иконками phone/QR/⋮, бабблы (свои cyan `C_MINE` с тёмным `C_MINE_TEXT`), пустое состояние, композер, QR-панель, меню/rename.
- `ui/settings.rs` — настройки: центрированная колонка карточек (max 760): hero-профиль, сеть (адрес+DHT), аудио, контент, поручительства, масштаб, восстановление.
- `ui/shell.rs` — desktop (≥900: рейка + колонка чатов + контент) и compact/medium (<900: top-bar + drawer `drawer_sidebar`), баннеры/тосты — оверлей `Stack` поверх контента (не push в колонку), `view`/`screen_title`.

## Точки входа
- Десктоп: `apps/voice/src/main.rs` → `meshcall::run()` (`lib.rs`).
- Android: `android_main` в `lib.rs` (cdylib libmeshcall.so); NativeActivity грузит её по `lib_name=meshcall`. RECORD_AUDIO запрашивается в android_main.
- GUI-пайплайн: `App` (`app.rs`, содержит `mesh: Mesh`) + `Screen`/`Message` → `update` (`update.rs`) → `view` (`ui/shell.rs`). Подписки (`subscription.rs`): broadcast событий Mesh + Tick 250ms + Ctrl+=/−/0 + ресайз окна.

## Ключевые факты GUI
- Редизайн в стиле лёгкого Telegram-подобного мессенджера: 3-колоночный desktop (icon-рейка 64 px + чаты 284 px + контент), Fira Sans (4 веса вшиты через `.font()`), SVG-иконки, бренд PNG 32×32.
- Палитра/токены — `ui/theme.rs` (`C_BG #0B0F14`, `C_PANEL #11161D`, `C_PRIMARY #56B6E0`, `C_MINE = C_PRIMARY` + `C_MINE_TEXT #081118`, `RAIL_WIDTH=64`, `CHAT_LIST_WIDTH=284`, `SIDEBAR_WIDTH=348`, `DRAWER_MAX=340`, `SETTINGS_MAX_WIDTH=760`); `px(v,s)` — ручной масштаб `ui_scale` (0.75..2.0).
- Breakpoints: Compact <600, Medium 600–899 (оба — top-bar + drawer `drawer_sidebar`), Expanded 900–1199, Wide ≥1200 (desktop 3 колонки). Новый чат — инлайн-панель в списке чатов (`App.new_chat_open`, `Message::ToggleNewChat`), закрывается при CreateGroup/JoinGroup/ConnectDone.
- Окно 960×800, min 680×480, `.centered()`. `Handle` бренда закэширован (`OnceLock`) — без пере-декада/мерцания.
- Аватары центрируются виджетом `iced::widget::center(text(...))` внутри контейнера.
- iced-фичи: `tokio`, `qr_code`, `svg`. Ассеты вшиты `include_bytes!` из `assets/`.

## Персистентность (config dir, MESHCALL_CONFIG_DIR)
Голые текстовые файлы: `ui_scale.txt` (0.75..2.0), `chatnames.txt` («ключ имя»), `first/last/phone.txt` (профиль), `myaddr.txt`, `dht_on.txt`, `mic_mute.txt`, `links.txt`, `profanity.txt`. **История чатов — только в памяти** (`CHAT_HISTORY_MAX = 300`).

## Сборка и тесты
- Cargo всегда через `env -u http_proxy -u https_proxy -u HTTP_PROXY -u HTTPS_PROXY -u ALL_PROXY -u all_proxy`.
- Десктоп: `cargo build --release -p meshcall` (бинарь `meshcall`); нативный запуск на `DISPLAY=:0 WAYLAND_DISPLAY=wayland-0 XDG_RUNTIME_DIR=/run/user/1000`.
- Тесты UI: Xvfb `:99`, копия `~/.local/bin/meshcall-test`, отдельный конфиг, `env -u WAYLAND_DISPLAY`. Скриншоты: `DISPLAY=:99 scrot`; окно 960×800 на :99 → origin (160,0); кириллица xdotool не печатает.
- Android: `android/build-apk.sh` (нужны ANDROID_HOME/NDK 27, build-tools 35; подпись debug-кейстом). minSdk 26 (AAudio). `Makefile`: `make apk`, `make install`, `make run`, `make logs`, `make wifi`.
- Android на реальном устройстве проверен (2026-12-16, Nothing Phone P2131D000753, Adreno 642L): APK рендерит UI через wgpu/Vulkan, QUIC :4433, AAudio микрофон/динамик, compact-оболочка (rail + burger + chat-SCREEN с composer/QR/⋮), discovery находит пиров. Старые gralloc/Adreno-ошибки не воспроизводятся. Логи — `adb logcat -s meshcall` (cfg-gated `logcat::Writer` в `lib.rs`, tracing → `__android_log_write`; десктопный путь не тронут).

## Текущее состояние (2026-12-16)
- Редизайн по GPT_DESIGN_SPEC завершён и проверен на Xvfb; решения и отклонения iced-0.14 — в `docs/design/DECISIONS.md`.
- `lib.rs` разбит на модули (UI — `ui/`), поведение сохранено; `cargo check`, `cargo test` (8 тестов), release-сборка проходят.
- Неиспользуемая зависимость `futures` удалена.
- 2026-12-16: UI переделан под референс (3-колоночный layout, cyan-бабблы, карточные настройки); `OpenChat` возвращает `Screen::Chat`.
- 2026-12-16: устранён джиттер вёрстки: баннеры/тосты — оверлей `Stack` (desktop поверх базы, compact поверх main-area под top-bar, drawer поверх тостов); фикс-слоты в `chat_row` (бейдж 20 px, right_col 56 px, ts 16 px) и в шапке чата (слот звонка 40 px у Dm всегда). Проверено на Xvfb :99: тост не сдвигает контент, клики проходят под оверлеем, после протухания тоста вёрстка = база.
- 2026-12-16: Android APK работает на реальном устройстве: добавлен `logcat::Writer` (tracing → `__android_log_write`, tag `meshcall`, edition-2024 `unsafe extern`); APK (30M, minSdk 26) установлен и проверен скриншотами — рендер, тач, чаты, discovery. `android_logger` не нужен (это логгер crate `log`, а у нас `tracing`).
