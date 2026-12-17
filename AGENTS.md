# AGENTS.md — память проекта Meshcall

## Что читать в начале сессии
1. `PROJECT_CONTEXT.md` — архитектура, модули, точки входа, персистентность, сборка/тесты, текущее состояние.
2. `UI_AUDIT.md` — полный аудит GUI перед редизайном (8 разделов, ссылки на файл:строку, эмпирические скриншоты).
3. `docs/design/DESIGN_SYSTEM.md` — палитра, типографика, размеры, компоненты.
4. `docs/design/DESIGN_FOUNDATION.md` — план фундамента дизайн-системы (консультант ChatGPT): токены, breakpoints 600/900/1200, drawer, AppShell, этапы миграции 0–8, тест-план. **Статус: на согласовании — код по нему не менять до явного одобрения пользователя.**
5. `docs/design/DECISIONS.md` — журнал принятых решений по редизайну.

**Правило обновления:** после каждого существенного этапа (шаг редизайна, рефакторинг, новый экран) обнови соответствующий файл выше, чтобы следующая сессия продолжала с актуального состояния, а не пересобирала знание с нуля.

## Постоянные правила
- UI — модульная: `apps/voice/src/ui/` (`theme.rs`, `widgets.rs`, `chat.rs`, `sidebar.rs`, `settings.rs`, `shell.rs`); логика — отдельные модули в `apps/voice/src/` (`app.rs`, `update.rs`, `network.rs`, `storage.rs`, `invite.rs`, `cli.rs`, `sounds.rs`, `audio_ctl.rs`, `events.rs`, `moderation.rs`, `subscription.rs`, `util.rs`); корневой `lib.rs` (~300 строк) — только `mod`/реэкспорты/константы/`run_gui`+tests. Структура описана в `PROJECT_CONTEXT.md`. Редизайн: менять вёрстку в `ui/`, `Message` в `app.rs`, обработку в `update.rs`; **не трогать** `App.mesh`, сетевые ветки `update`, `crates/net`, `crates/protocol`, `crates/audio`.
- Источник истины по UI — `docs/design/GPT_DESIGN_SPEC.md`. При расхождениях с iced 0.14 фиксировать отклонение в `docs/design/DECISIONS.md`, не молча отступать.
- `⋮` в хедере чата — только для DM/групп (`chat_id.key().is_some()`), `Message::ToggleMenu`; меню — лишь «Переименовать/Удалить». У системного лога «⋮» скрыт (меню пусто). Тумблеры контента («нецензурная лексика»/«ссылки») — только Настройки → Контент (`Message::ToggleProfanity`/`ToggleLinks`). Compact/medium (<900 px) — без бургера и drawer: нижние табы, «Новый чат» — FAB справа снизу → bottom sheet (`Message::ToggleNewChat`), в чате назад ← (`BottomTabSelected(0)`). Desktop ≥900 — `rail` (64) + `chat_list_panel` (284) + контент; «+»/«Новый чат» — инлайн-панель (`App.new_chat_open`).
- Сеть/P2P/QUIC/DHT/обработка сообщений не трогать без отдельного задания.
- iced 0.14; style-замыкания с явным `move |_theme: &Theme, status: button::Status|`; не использовать `is_multiple_of` (старый rustc).
- Сборка: мёртвый прокси — каждый cargo через `env -u http_proxy -u https_proxy -u HTTP_PROXY -u HTTPS_PROXY -u ALL_PROXY -u all_proxy cargo ...`; push может падать GnuTLS — повторять.
- Релиз: `cp target/release/meshcall ~/.local/bin/meshcall`.
- Тесты UI: **видно пользователю — на `DISPLAY=:0`** (требование от 17.12.2026; Xvfb `:99` только по явной просьбе пользователя). Бинарник-копия `~/.local/bin/meshcall-test` + свой `MESHCALL_CONFIG_DIR=/tmp/opencode/mc*`. **Не** `pkill -x meshcall` (сносит нативный инстанс на `:0`). Перед **кликом** — `xdotool windowraise <id>`, перед **typing** — `xdotool windowfocus <id>`.
- Установщики: папка `installers/` в корне репо (бинарники в .gitignore, не коммитим); релизы на GitHub (`gh release create` + тег) с .exe/.deb/.apk. Ключ основателя — ВНЕ репо: `/home/potato/.config/meshcall-secrets/` (дир 0700, файлы 0600), никогда не коммитить и не пушить.
- Ретранслятор: сервер развёрнут на VPS (systemd `meshcall-relay.service` + Traefik file-router `/etc/traefik/conf.d/relay.yml`; Traefik там host network + file provider — docker-лейблы не работают). Дефолт: первая загрузка → `wss://ms.nologs.website/relay`; `--no-relay` (пустой `relay.txt`) → выкл. Клиент: `--relay ws://…` (persist `relay.txt`). Архитектура relay — раздел «Ретранслятор» в `PROJECT_CONTEXT.md`; история чатов — `chats.json` в config dir. Деплой-файлы: `deploy/meshcall-relay.service`, `deploy/traefik-relay.yml`.
- Android: `android/build-apk.sh` (NativeActivity, без gradle, minSdk 26, cargo-ndk → aapt2 → apksigner).
- Android на реальном устройстве: `Makefile` — `make apk` (arm64-v8a, ABI=…), `make install`, `make run` (apk → install → запуск → logcat), `make logs`, `make wifi` / `make connect IP=…`; несколько устройств — `DEVICE=<serial>`. ADB: `~/Android/Sdk/platform-tools/adb` (не в PATH). Логи приложения идут в logcat тегом `meshcall` (собственный `logcat::Writer` для tracing в `apps/voice/src/lib.rs`, без внешних зависимостей): `adb logcat -s meshcall`. На устройстве дефолтный фильтр `info` (без RUST_LOG); можно задать `RUST_LOG` через `adb shell setprop`/run-as. UI проверен на реальном устройстве (Nothing Phone, Adreno 642L): рендер через Vulkan/wgpu, AAudio, compact-оболочка (rail+burger) — работает.
- Git: master, remote https://github.com/heayr/meshcall.git, identity `meshcall <meshcall@localhost>`.
- Общение: по-русски, кратко, код вместо планов.