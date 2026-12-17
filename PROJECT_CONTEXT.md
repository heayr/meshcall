# PROJECT_CONTEXT.md — архитектура Meshcall

P2P-звонилка/мессенджер без сервера: QUIC + DHT + LAN. Rust workspace, GUI на iced 0.14.

## Топология репозитория
```
Cargo.toml            workspace: crates/*, apps/voice; [patch.crates-io] iced_winit → vendor/iced_winit
crates/protocol/      identity (188), govban (486), illicit (258), links (66), profanity (243), lib (495)
crates/net/           lib (231), dht (556) — QUIC/P2P/DHT
crates/relay/         mc_relay — сервер-ретранслятор (bin `meshcall-relay`, WSS на 127.0.0.1:8787) + envelope-протокол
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
- `network.rs` — `Mesh`, QUIC-соединения, discovery/DHT, приём/отправка, голос, `relay_tx`, `resend_hellos`.
- `relay.rs` — клиентская relay-сессия: WSS-подключение, nonce-регистрация, Data-кадры, backoff 1s→30s, Ping 30s + периодический re-broadcast hello.
- `sounds.rs` — бип уведомлений, рингтон (`bell_tone`).
- `app.rs` — `App`, `Message`, `PeerState`, `ChatLine`, `ChatId`, `Screen`, чаты/пиры/настройки UI.
- `invite.rs` — приглашения `meshcall:peer/group`, разбор и ручное подключение.
- `update.rs` — единый `update(app, msg)` (~1000 строк).
- `moderation.rs` — бан пиров, фильтр имён, `trim_chat`.
- `android_insets.rs` — мост window insets Android (cfg android): `Insets {left,top,right,bottom,ime}` (физ. px), атомики + broadcast → `Message::InsetsChanged`; JNI-экспорты `nativeSetInsets(l,t,r,b,ime)` / `nativeSetDensity`; плотность через `AtomicU32` bits (AtomicF32 в std нет). Десктоп: нули.
- `subscription.rs` — подписки iced (события, Tick, ресайз, Ctrl+=/−/0).
- `recovery.rs` — шифрованный экспорт/импорт идентичности.
- `ui/theme.rs` — токены цветов/радиусов/типографики/размеров, `Breakpoint`, `px`.
- `ui/widgets.rs` — SVG-иконки/кэш handle, кнопки, тумблер, круглый `avatar`/`avatar_auto`, инпуты, круглые mic/send.
- `ui/sidebar.rs` — узкая icon-рейка (`rail`, 64 px), колонка чатов (`chat_list_panel`, 284 px: профиль, поиск, «В сети», чаты, инлайн-панель «Новый чат», микрофон), `drawer_sidebar`.
- `ui/chat.rs` — экран чата: compact-шапка (назад ← + аватар + имя + phone/QR/⋮; ⋮ лишь для DM/групп), бабблы (свои — `C_ACCENT_SOFT` + светлый `C_TEXT`, имя отправителя только у входящих), разделитель даты по центру, композер (одна круглая кнопка: пусто → микрофон, есть текст → отправка), QR-панель, меню/rename.
- `ui/settings.rs` — настройки в Telegram-стиле: группы с капс-заголовком (`group` + карточка): hero-профиль (аватар 64 + имя + ID + бейдж отдельной строкой), профиль (ник, публичные поля; на compact — столбиком), сеть (адрес, DHT), аудио, контент, вход основателем (secret-поле + «Стать основателем»), масштаб, восстановление. На compact (<900) кнопки `primary_button_wide`/`secondary_button_wide` на всю ширину, поля не сжимаются в строку, снизу запас под IME (`ime_inset`).
- `ui/shell.rs` — desktop (≥900: рейка + колонка чатов + контент) и compact/medium (<900: top-bar с крупным заголовком без бургера + нижние табы 58), bottom sheet «Новый чат» (`new_chat_open`), баннеры/тосты — оверлей `Stack` поверх контента (не push в колонку), `view`/`screen_title`. Drawer `drawer_sidebar` на compact больше не открывается (бургер убран — неудобно тянуться вверх).

## Точки входа
- Десктоп: `apps/voice/src/main.rs` → `meshcall::run()` (`lib.rs`).
- Android: `android_main` в `lib.rs` (cdylib libmeshcall.so); NativeActivity грузит её по `lib_name=meshcall`. RECORD_AUDIO запрашивается в android_main.
- GUI-пайплайн: `App` (`app.rs`, содержит `mesh: Mesh`) + `Screen`/`Message` → `update` (`update.rs`) → `view` (`ui/shell.rs`). Подписки (`subscription.rs`): broadcast событий Mesh + Tick 250ms + Ctrl+=/−/0 + ресайз окна.

## Ключевые факты GUI
- Редизайн в стиле лёгкого Telegram-подобного мессенджера: 3-колоночный desktop (icon-рейка 64 px + чаты 284 px + контент), Fira Sans (4 веса вшиты через `.font()`), SVG-иконки, бренд PNG 32×32.
- Палитра/токены — `ui/theme.rs` (`C_BG #0B0F14`, `C_PANEL #11161D`, `C_PRIMARY #56B6E0`, `C_ACCENT_SOFT #1B3A4D` (свои пузыри) + `C_TEXT`, `RAIL_WIDTH=64`, `CHAT_LIST_WIDTH=284`, `SIDEBAR_WIDTH=348`, `DRAWER_MAX=340`, `SETTINGS_MAX_WIDTH=760`); `px(v,s)` — ручной масштаб `ui_scale` (0.75..2.0).
- Breakpoints: Compact <600, Medium 600–899 (оба — compact-shell: крупный заголовок + нижняя навигация 4 таба с иконками; бургер убран), Expanded 900–1199, Wide ≥1200 (desktop 3 колонки). Новый чат: на desktop — инлайн-панель в списке, на compact — FAB «+» справа снизу открывает bottom sheet (`App.new_chat_open`, `Message::ToggleNewChat`), закрывается при CreateGroup/JoinGroup/ConnectDone.
- Окно 960×800, min 680×480, `.centered()`. `Handle` бренда закэширован (`OnceLock`) — без пере-декада/мерцания.
- Аватары центрируются виджетом `iced::widget::center(text(...))` внутри контейнера.
- iced-фичи: `tokio`, `qr_code`, `svg`. Ассеты вшиты `include_bytes!` из `assets/`.

## Персистентность (config dir, MESHCALL_CONFIG_DIR)
Голые текстовые файлы: `ui_scale.txt` (0.75..2.0), `chatnames.txt` («ключ имя»), `first/last/phone.txt` (профиль), `myaddr.txt`, `dht_on.txt`, `mic_mute.txt`, `links.txt`, `profanity.txt` («1» = лексика разрешена; **дефолт** (нет файла) = разрешена, фильтр нецензуры выключен — ложные срабатывания; «0» = фильтр включён), `relay.txt` (URL ретранслятора, пусто = выключен).
**История чатов — в `chats.json`** (`SavedLine`/`SavedChat`, JSON-сериализация `ChatLine`; в memory — `CHAT_HISTORY_MAX = 300`, на диск пишется всё). Загружается при старте, persists при изменении чатов (`storage.rs`).

## Ретранслятор (гибрид P2P + relay)
Любая сеть: QUIC/P2P — оптимизация, relay — гарантированный путь. Домен `ms.nologs.website` → VPS → Traefik :443 → `wss://ms.nologs.website/relay` → relay на 127.0.0.1:8787 (наружу новых портов нет, TLS терминирует Traefik).
- **Envelope-протокол** (`crates/relay/src/lib.rs`, bincode, на каждое WS-сообщение): клиент→сервер `RelayCtl::{Register{peer_id,pubkey,sig,nonce}, Data{to: Option<PeerId>, frame}, FounderAuth{secret,name}}`; сервер→клиент `RelayEvent::{Nonce, Registered, Data{from,frame}, Offline{to}, FounderResult{vouch: Option<FounderVouch>, reason}}`. Бродкаст = `Data{to: None}`. Сырые не-envelope кадры сервер молча дропает — **hello едет внутри `Data{to: None}`**.
- **Auth регистрации**: сервер шлёт `Nonce{32B}`, клиент отвечает `Register` c `sig = identity_key.sign(peer_id||nonce)` + pubkey; сервер проверяет nonce, `sha256(pubkey)==peer_id`, подпись; провал — дроп. Сервер аутентифицирует identity → на relay-стороне Hello **не нужен** TOFU/`register_conn`, только проверка `pid == from`.
- **Hello-флоу**: после `Registered` — свой hello-бродкаст; на чужой Hello: truncate name(64)/profile, founder-vouch → `FounderVouch`, `greeted.insert(pid)` → `PeerJoined` + unicast hello-ответ (фикс гонки регистрации), иначе `PeerRenamed`.
- **Self-heal потерянных hello** (гонка запуска: relay регистрируется ~10 мс после старта, GUI-подписки ещё нет, `emit()` в пустой receiver молча дропает): (а) `PeerRenamed` в `update.rs` вставляет пира, если его нет (hello идемпотентен); (б) relay-сессия re-broadcast'ит hello на каждом 30s Ping-тике.
- **`Offline{to}`**: сначала проверка `mesh.conns` (QUIC жив → игнорировать устаревшее), иначе `mark_offline`.
- **Store-and-forward (2026-12-17)**: для оффлайн-пира relay ставит на очередь только `Chat`/`Delete` (Ring/Voice/Video НЕ копируются — старый ринг через часы = шум). Лимиты: 64 сообщений / 256 КБ на пира, ~1000 пиров, TTL 7 дней; очередь **in-memory** (при рестарте relay теряется). Flush очереди сразу после `Registered`; отправитель всё равно получает `Offline{to}`; клиент дедупит через `seen_msgs`. Ограничение: пиры со старым relay (без очереди) сообщения не получают.
- **Деплой очереди на VPS (2026-12-17)**: бинарь GLIBC 2.34 → `/usr/local/bin/meshcall-relay`, `systemctl restart meshcall-relay`. Проверка: E2E-тесты `crates/relay/tests/store_forward.rs` — 3 локальных (спавнят бинарь на ephemeral-порту) + remote-смоук `MC_RELAY_REMOTE=wss://ms.nologs.website/relay cargo test -p mc_relay --test store_forward remote_smoke` (против боевого relay; требует `rustls::crypto::ring::default_provider().install_default()` — dev-dependency добавлена).
- **Маршрутизация отправки**: QUIC сначала; relay-нога по тегу (Personal → `Some(target)` только без QUIC-конна; Group → `None`-бродкаст; дедуп `seen_msgs` гасит дубль); голос — без дедупа, ровно одна нога.
- **Дефолт**: relay.txt отсутствует (первая загрузка) → `DEFAULT_RELAY_URL = wss://ms.nologs.website/relay` (VPS). Пустой relay.txt (`--no-relay`) → выключен. Важная тонкость: `read_saved_device` стирает пустую строку в `None`, поэтому «файл есть, но пустой» vs «файла нет» различаются только прямым `std::fs::read_to_string` + проверкой existence в `network.rs`.
- **Деплой на VPS (выполнен 2026-12-16)**: Traefik v3.2 на **host network** с **file provider** (`/etc/traefik/conf.d`, watch: true) — docker-лейблы НЕ работают, роутинг через файл. Бинарь `meshcall-relay` (release, GLIBC ≤ 2.34 совместим с Debian 12) → `/usr/local/bin/`, systemd-юнит `deploy/meshcall-relay.service` (слушает 127.0.0.1:8787, `enable --now`). Роутер `deploy/traefik-relay.yml` → scp в `/etc/traefik/conf.d/relay.yml` (file-provider merge'ит файлы; Host `ms.nologs.website` && PathPrefix `/relay`, priority 95, tls {} — серт ms.nologs.website из stores.default). WS Traefik проксирует автоматически. Проверено: 101 Switching Protocols + клиент регистрируется через `wss://ms.nologs.website/relay`.
- Локальный тест: `cargo run -p mc_relay -- 127.0.0.1:8787`, клиенты с `--relay ws://127.0.0.1:8787`.

## Основатель (VPS = единственная власть)
- Модель: **VPS = реестр + подпись**. Клиент больше не «создаёт ключ» — вход основателем по секрету (`FounderAuth{secret,name}`), сервер сверяет его с `MC_FOUNDER_SECRET` (ct_eq), подписывает `FounderVouch{creator_pub=FOUNDER_ROOT_PUB, target, ts}` корневым ключом из `MC_FOUNDER_ROOT_KEY` и возвращает `FounderResult{vouch}`.
- **Чокпоинт `FounderVouch::verify()`** (`crates/protocol/src/lib.rs`): требует `creator_pub == FOUNDER_ROOT_PUB` + валидная подпись. Self-appoint мертво: старые self-signed vouche (creator.key) отклоняются здесь автоматически.
- `FOUNDER_ROOT_PUB` запечён в клиент; приватный seed живёт только на VPS (`MC_FOUNDER_ROOT_KEY`) — **никогда не коммитится**. Секрет основателя (`MC_FOUNDER_SECRET`) — тоже.
- Сервер: fail-closed (нет env → всем отказ), `FOUNDER_MAX_ATTEMPTS = 5` → разъединение при брутфорсе.
- Клиент: Настройки → «Стать основателем» (secure-поле секрета) → на `FounderResult` валидирует vouche локально (`verify()`) и ставит галочку (`Mesh::is_me_founder()`, `app.my_founder`). Раздел «Выдать галочку» удалён. Пустой `relay.txt` → «ретранслятор выключен».
- Деплой (2026-12-17): env в `/etc/meshcall/relay.env` (root:root 600) + systemd drop-in `override.conf` (`EnvironmentFile`). E2E против боевого VPS: `remote_founder_auth_verifies_under_baked_root` — vouche подписан боевым root, `verify()` истинна.

## Сборка и тесты
- Cargo всегда через `env -u http_proxy -u https_proxy -u HTTP_PROXY -u HTTPS_PROXY -u ALL_PROXY -u all_proxy`.
- Десктоп: `cargo build --release -p meshcall` (бинарь `meshcall`); нативный запуск на `DISPLAY=:0 WAYLAND_DISPLAY=wayland-0 XDG_RUNTIME_DIR=/run/user/1000`.
- Тесты UI: Xvfb `:99`, копия `~/.local/bin/meshcall-test`, отдельный конфиг, `env -u WAYLAND_DISPLAY`. Скриншоты: `DISPLAY=:99 scrot`; окно 960×800 на :99 → origin (160,0); кириллица xdotool не печатает.
- Android: `android/build-apk.sh` (нужны ANDROID_HOME/NDK 27, build-tools 35; подпись debug-кейстом). minSdk 26 (AAudio). `Makefile`: `make apk`, `make install`, `make run`, `make logs`, `make wifi`.
- Windows: кросс-сборка `cargo build --release --target x86_64-pc-windows-gnu -p meshcall` → portable exe + zip в `dist/` (`meshcall.exe`, `meshcall-0.1.0-alpha.1-windows-x86_64.zip`). Настоящий `setup.exe` требует NSIS (`makensis` не установлен) — отложено решением пользователя.
- Android на реальном устройстве проверен (2026-12-16, Nothing Phone P2131D000753, Adreno 642L): APK рендерит UI через wgpu/Vulkan, QUIC :4433, AAudio микрофон/динамик, compact-оболочка (rail + burger + chat-SCREEN с composer/QR/⋮), discovery находит пиров. Старые gralloc/Adreno-ошибки не воспроизводятся. Логи — `adb logcat -s meshcall` (cfg-gated `logcat::Writer` в `lib.rs`, tracing → `__android_log_write`; десктопный путь не тронут).

## Текущее состояние (2026-12-17)
- 2026-12-17: **Модель основателя: VPS = единственная власть** — см. раздел «Основатель». Секретный вход вместо «создать ключ», root-подпись vouche, чокпоинт `verify()` убивает self-appoint, раздел «Выдать галочку» удалён. Relay задеплоен с env (`/etc/meshcall/relay.env` + drop-in), 9 локальных relay-тестов + remote-смоук против боевого VPS проходят (`cargo test --workspace` зелёный: 29+9+2+8). APK пересобран и установлен на телефон: UI входа (секрет-поле + «Стать основателем») подтверждён скриншотами. Десктоп-E2E на `:99` против боевого VPS: ввод секрета → клик → зелёный бейдж «ОСНОВАТЕЛЬ» в hero + «Ты основатель — у твоего имени галочка». Ограничение харнесса:adb `input text`/`input keyevent`-символы не попадают в поля NativeActivity (winit берёт символ из KeyCharacterMap эмулированного устройства → text=None); Named-клавиши (Back) работают; реальный ввод Gboard идёт через JNI IME-мост и работает.
- 2026-12-17: **Android lifecycle: чёрный экран при сворачивании→возврате — ИСПРАВЛЕН и проверен на телефоне**. Причина: при `Event::Suspended` surface/композер уничтожается системой, а при возврате не пересоздавался. Фикс в vendored `vendor/iced_winit/src/lib.rs`: `Event::Suspended`/`Event::Resumed` форвардятся в `run_instance`; на Suspended — окна убираются (Arc<Window> сохраняются), UI/композер дропаются; на Resumed — композер+окна пересоздаются через `window_manager.insert`, UI-кэш перестраивается, `request_redraw`. Проверено на Nothing Phone (P2131D000753): корень → Назад → сворачивание → возврат → UI восстановлен (чёрного экрана нет); HOME → возврат → «Настройки» восстановлены вместе с состоянием (таб, профиль, поле ника). В логе: `Event::Suspended — drop surface/compositor` / `Event::Resumed — recreate compositor/surface`.
- 2026-12-17: **Семантика «Назад» (Message::Back, update.rs) — проверена на устройстве**: во время звонка — no-op (`in_call()`); иначе закрывает верхний слой (QR → меню ⋮ → переименование → bottom-sheet «Новый чат»), затем назад к предыдущему экрану (чат → список чатов, настройки → экран до открытия); в корне (Чаты/Звонки/Контакты) возвращаться некуда → `moveTaskToBack(true)` (сворачивание). Drawer «Назад» исключён. Тесты на телефоне: чат «Система» → Назад → список чатов (фокус остаётся в приложении); Настройки → Назад → предыдущий экран.
- 2026-12-17: **Relay store-and-forward** — см. раздел «Ретранслятор»: очередь Chat/Delete для оффлайн-пиров, деплой на VPS выполнен, 3 локальных E2E-теста + remote-смоук против боевого relay проходят.
- 2026-12-17: **Установщики**: Linux `.deb` свежий (`dist/meshcall_0.1.0-alpha.1_amd64.deb`, dpkg-deb --build --root-owner-group, stripped); Android `.apk` свежий (lifecycle-фикс внутри, установлен на телефон); Windows `.exe` — portable (см. «Сборка и тесты»), пересобран с фиксом «Назад».
- 2026-12-17: **Видеозвонки: фикс мерцания + качество**. Мерцание: каждый кадр шёл через `Handle::from_bytes` → `Id::unique()` → raster-кэш iced miss'ил каждый кадр → пустой кадр между асинхронными JPEG-декодами (iced_wgpu raster cache). Фикс: JPEG→RGBA на приёме (`util::video_handle`, image 0.25 jpeg), `Handle::from_rgba` — синхронный decode+upload (< 2 MB `MAX_SYNC_SIZE` → sync-путь). Ограничение: RGBA кадра < 2 МБ (640×480 = 1.23 МБ ок; ≥1024×576 = 2.36 МБ → async → мерцание вернётся). При декод-ошибке — предыдущий кадр (стейт не трогаем). Качество: захват ffmpeg поднят 320×240→640×480, `-q:v` 10→6; лимиты кадра 400 КБ→800 КБ (`store_frame` в video.rs + `VideoRx` в network.rs + guard буфера read_mjpeg). Проверено визуально пользователем на :0 (мерцание ушло); качество — на проверке.
- 2026-12-17: **Видеокамера на Android: фикс JNI-вызова startVideo/stopVideo + ориентация** (7eb1d5f). Телефон→десктоп видео молча не шло: `call_video` (video.rs) падал на tokio-потоках — `FindClass` с нативного потока не видит классы приложения (TCCL — системный загрузчик), затем `with_top_local_frame` не attach-ит поток → `ThreadDetached`; обе ошибки съедались `let _ =`. Фикс: `JavaVM::singleton` + `attach_current_thread` + `get_object_class` из activity-объекта (`ANDROID_APP` → `pub(crate)` в lib.rs), ошибки теперь логируются (`tracing::warn`). Перевёртое видео телефона: зеркальная инверсия поворота `(360 - result) % 360` для front-камеры давала 90° — убрана, теперь `rot = (info.orientation + degrees) % 360` (= 270°). Проверено на реальном телефоне (logcat `video: камера 1 640x480 rot=270`, превью прямое) + десктоп: живой поток на собеседнике, без мерцания. APK `dist/android/meshcall-0.1.0-alpha.1-arm64-v8a.apk` содержит фиксы (проверено dexdump: startVideo/stopVideo/nativeVideoFrame).
- Прочее от 2026-12-17 (видео-тесты): тестовая топология на `:0` — два инстанса с `--port 4501/4502` и ОДНИМ `--discovery-port 4243` (первый биндит, второй работает через rebroadcast — ошибка «Address already in use» в его логе ожидаема); запуск только `env -u WAYLAND_DISPLAY DISPLAY=:0 XDG_RUNTIME_DIR=/run/user/1000` (иначе winit берёт Wayland и окна невидимы для xdotool); убивать тест-инстансы по PID (`pkill -f meshcall-test` убивает свой шелл).
- 2026-12-17: **Этап 1 редизайна** — таб «Чаты» в compact: новый `Screen::Chats` (первым в enum), стартовый экран — список `chats_screen` (sections.rs): заголовок «Чаты», поиск (transparent text_input в C_SURFACE_INPUT), строки 72*s (аватар 52, имя 15 semibold, preview 13 muted, время + unread-бейдж фикс-слот), Система первой строкой без бейджа, «Чатов пока нет». `BottomTabSelected(0)` → `Screen::Chats`; `view()` мапит `Screen::Chats if compact => chats_screen`; `compact_shell` не рисует top-bar для Chats/Chat. Код сгенерирован ChatGPT (чат «Починка IME»/Этап 1), применён как есть + проверен на устройстве (тап строки → чат, табы, бейдж/preview). Бейдж у Системы скрыт.
- 2026-12-17: **Этап 0 редизайна** — нижняя навигация 4 вкладки (Чаты/Звонки/Контакты/Настройки) в compact-shell, 48 dp, активная cyan `C_PRIMARY`, `Message::BottomTabSelected` (089c3a6).
- 2026-12-17: **Android edge-to-edge insets** (d9f2de3): window-оптический opt-out не сработал — мост реальных инсетов DecorView → JNI → `App.insets` → отступы шапки/нижней панели; `adjustResize` под IME окно не ресайзит — форвардим `Type.ime`, композер поднимается над клавиатурой (`ime_inset`). Проверено на Nothing Phone: контент с y≈160, композер НАД клавиатурой, IME-регрессия TESTIME. Детали — `docs/design/DECISIONS.md`.
- 2026-12-17: **Фильтр нецензурной лексики выключен по умолчанию** (7f577e0, ложные срабатывания); тумблер остался в Настройках → Контент («0» в `profanity.txt` = фильтр включён). Фильтр имён (`name_blocked`) не тронут.
- Редизайн по GPT_DESIGN_SPEC завершён и проверен на Xvfb; решения и отклонения iced-0.14 — в `docs/design/DECISIONS.md`.
- `lib.rs` разбит на модули (UI — `ui/`), поведение сохранено; `cargo check`, `cargo test` (8 тестов), release-сборка проходят.
- Неиспользуемая зависимость `futures` удалена.
- 2026-12-16: UI переделан под референс (3-колоночный layout, cyan-бабблы, карточные настройки); `OpenChat` возвращает `Screen::Chat`.
- 2026-12-16: устранён джиттер вёрстки: баннеры/тосты — оверлей `Stack` (desktop поверх базы, compact поверх main-area под top-bar, drawer поверх тостов); фикс-слоты в `chat_row` (бейдж 20 px, right_col 56 px, ts 16 px) и в шапке чата (слот звонка 40 px у Dm всегда). Проверено на Xvfb :99: тост не сдвигает контент, клики проходят под оверлеем, после протухания тоста вёрстка = база.
- 2026-12-16: Android APK работает на реальном устройстве: добавлен `logcat::Writer` (tracing → `__android_log_write`, tag `meshcall`, edition-2024 `unsafe extern`); APK (30M, minSdk 26) установлен и проверен скриншотами — рендер, тач, чаты, discovery. `android_logger` не нужен (это логгер crate `log`, а у нас `tracing`).
- 2026-12-16: **Персистентность чатов** — `chats.json` в config dir, загрузка при старте + persist при изменениях. Проверено: после рестарта история восстанавливается с непрочитанными.
- 2026-12-16: **Ретранслятор** (см. раздел выше): сервер `crates/relay/` + клиент `apps/voice/src/relay.rs`, флаг `--relay`/`--no-relay` (persist в `relay.txt`). E2E на Xvfb :99 с локальным сервером: два инстанса без QUIC-конна увидели друг друга через relay, Personal-чат доставлен (`hello relay test`), persistence подтверждён рестартом, голосовой звонок Ring→RingAck→активен→завершён прошёл целиком по relay.
- Осталось: видео-звонки (следующая фаза после голоса), рестарт нативного инстанса на новый бинарь с дефолтным relay (ждёт пользователя).
- 2026-12-16: **IME на Android заработал**: корень регрессии клавиатуры — `stateAlwaysHidden` в манифесте конфликтовал с `showSoftInput()`. Фикс: манифест `stateHidden|adjustResize`, флаги Java (`MeshActivity.java`), `showSoftInput(edit,0)` + `restartInput` + ретрай фокуса. Ввод проверен end-to-end (Gboard → JNI-мост `ime_bridge.rs` → `app.input` → composer). Обработчик `Message::ImeEvent` больше не заглушка: Commit/Delete/EditorAction реализованы в `update.rs` (JNI был единственным живым каналом IME).
- 2026-12-16: **Диагностика доставки сообщений телефону → пиру Y (desktop)** — зафиксированы 2 подтверждённых бага + 1 открытый вопрос:
  1. **Коллизия MSG_ID (дедуп)**: `MSG_ID` (`lib.rs:63`) стартует с 1 и сбрасывается на каждый рестарт процесса. `seen_msgs` пира Y (in-memory) для телефона содержит {1..5}; после рестарта телефона новые сообщения получают id 1–5 и отбрасываются как дубликаты в `handle_chat` (`network.rs:334-342`) — убивает оба пути (QUIC и relay). Починка: инициализировать MSG_ID от времени.
  2. **Тихий сбой отправки / нет fallback на relay**: `send_chat` игнорирует ошибки `send_datagram` (`let _ =`); `relay_chat_leg` (`network.rs:152-178`) пропускает Personal-леги, если `conns.contains_key(peer)` — мёртвый, но присутствующий conn теряет сообщения без relay-fallback.
  3. **Открытый вопрос**: у телефона нет QUIC-конна к Y (в `/proc/net/udp6` только listener `[::]:4433` + discovery 4242), но «найдено 1 пиров» каждые 5 с, а строк dial success/failure не видно (буфер logcat ротируется быстро от discovery-спамма — нужен свежий захват от старта процесса). Не выяснено, кого телефон видит («1 пир» — Y или инстанс «редизайн») и почему dialer не стучится.
  Идентичность пиров: Y = `ece3cd47…` (нативный `meshcall`, PID 656838, UDP 4433, конфиг `~/.config/meshcall`); «редизайн» = `fd0223ad…` (`meshcall-test`, :4543, `/tmp/opencode/mc_ui4`); телефон = `381e6966…`. Доказательства доставки: mtime `chats.json` у Y замер 21:29:43; QUIC слушает IPv6-wildcard — проверять `/proc/net/udp6`, не `/proc/net/udp`.
