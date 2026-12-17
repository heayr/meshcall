# DECISIONS.md — журнал решений по редизайну

Формат записи: дата · решение · обоснование · затронутые файлы.
После каждого принятого решения по UI — дописывать сюда (правило из AGENTS.md).

## 2026-12-15
- Проведён аудит GUI → `UI_AUDIT.md`. Код не менялся. Редизайн не начинался.
- Ограничение принято: не трогать `App.mesh`, сетевые ветки `update`, crates/net|protocol|audio.
- Подготовлен `docs/design/DESIGN_FOUNDATION.md` (консультант — ChatGPT, чат «Редизайн приложения»). Статус: предложение на согласование, код не менять до согласования.
- Ключевые предложения фундамента (на согласование):
  - Breakpoints (логические px): Compact <600, Medium 600–899, Expanded 900–1199, Wide ≥1200.
  - Compact: sidebar заменяется drawer (min(304px, 86% ширины)); bottom-nav не вводить.
  - Desktop sidebar 248–264 px вместо фиксированных 250 px на всех размерах.
  - Settings max-width 880 px; touch-цель ≥48×48 px.
  - ui_scale separates от системного DPI и responsive layout; responsive через `window::Event::Resized` (есть в iced 0.14, vendored iced_winit эмитит — vendor патчить не нужно).
  - Палитра Premium Dark / Calm Utility (bg #111318, surface #191D25, accent #6D91F5, success #4CCB9A и т.д.) — стартовая, требует визуального согласования.
  - Модули: `app/{mod,state,responsive}.rs`, `ui/{theme,layout,components/,screens/,icons.rs}`.
  - Миграция: этапы 0–8 (baseline → токены → компонент → screen → responsive state → AppShell → Chats → Peers/Settings → cleanup), каждый этап собираемый и без смены поведения.
  - IME/soft keyboard на Nothing Phone 1 — отдельный обязательный gate (не подтверждён).

## 2026-12-15 (этапы 2–3: responsive shell + палитра + фиксы Android)
- Согласована палитра Premium Dark / Calm Utility → токены в `apps/voice/src/ui/theme.rs` (C_BG #111318, C_PANEL #191D25, C_CARD #202632, C_SELECTED #263653, C_BORDER #303846, C_TEXT #F1F3F7, C_MUTED #A0A8B6, C_PRIMARY #6D91F5, C_SUCCESS #4CCB9A, C_WARNING #E8B45D, C_DANGER #E47777); C_HEAD удалён.
- Адаптивная оболочка: Compact (<600) и Medium (600–899) — top-bar ☰ + drawer min(304px, 86% ширины) поверх контента со scrim; Expanded/Wide (≥900) — sidebar 256px. Medium больше НЕ держит 250px sidebar (§7). Drawer закрывается при ресайзе в Expanded/Wide.
- **Фикс текста на Android**: причина — `fontdb 0.23::load_system_fonts()` исключает Android из системного сканирования, cosmic-text грузит только системные + бинарные шрифты → на телефоне 0 глифов. Решение: feature `fira-sans` у workspace-депа `iced` (Fira Sans встраивается в FontSystem на всех платформах). Обоснование изменения зависимости — без него текст на Android не рендерится вообще.
- Проверено на Xvfb :99 (новый релиз): 800×600 → top-bar+drawer без sidebar; drawer открывается/закрывается scrim-тапом; 960×640 → sidebar 256px; палитра соответствует §2.
- APK собран (`make apk`, 22M) и установлен на Nothing Phone 1 (org.meshcall). Проверка текста на устройстве — gate: экран заблокирован, нужен человек для разблокировки.
## 2026-12-16 (редизайн по GPT_DESIGN_SPEC + рефакторинг + отклонения iced 0.14)
- Редизайн завершён: токены `ui/theme.rs` (Premium Dark, `C_*`/`F_*`/`RADIUS_*`/размеры), Fira Sans 400/500/600/700 вшиты в бинарь (`assets/fonts/`, `.font()` + `.default_font(F_REGULAR)`), SVG-иконки `assets/icons/*.svg` (fills запечены в файлах), бренд `assets/icon.png` 32×32. Сайдбар 256 px, настройки max-width 880, breakpoints 600/900/1200, compact drawer min(304, 86%). Окно 960×800 (при 640 фикс-контент сайдбара ~611 px схлопывал scrollable-списки в нуль), min 680×480.
- Фикс мерцания: `Handle` бренда кэшируется `OnceLock`, SVG-хендлы — статическим кэшем; свежий handle каждый кадр вызывал ре-декад PNG.
- Фикс центрирования аватаров: `.center()` у `Text` не влияет (ширина = контенту); используется `iced::widget::center(text(...))` внутри контейнера заданного размера.
- `⋮` в хедере чата — `Message::ToggleMenu` (переименовать/удалить + тумблеры «Нецензурная лексика»/«Ссылки»). Попытка перевести ⋮ на `ToggleDrawer` сломала desktop: drawer рендерится только в `compact_shell` (<600 px), меню стало недостижимо. Compact-бургер по-прежнему шлёт `ToggleDrawer`.
- Правая граница сайдбара — `#252E3A` (`C_BORDER_SUBTLE`, §8), не `#303B4A`.
- Отклонения/ограничения iced 0.14 (зафиксировано явно):
  - У `container` нет `min_width` — бейджу непрочитанных радиус 10 (вместо pill/999 §10), ширина по контенту (кап 99+); touch-цель тумблера 44×24 вместо 48; сайдбар gap 16 вместо 20.
  - SVG-иконки: заливки запечены в SVG, перекраска по hover/focus невозможна без генерации отдельных файлов; hover-состояния кнопок/строк сделаны подложками/стилями контейнеров.
  - `Text::center()` не центрирует — см. фикс аватаров.
  - У `scrollable` нет min-height при Fill — окно поднято до 800.
- Рефакторинг `apps/voice/src/lib.rs` (5445 строк) → корень ~300 строк + модули `app`, `update`, `network`, `storage`, `invite`, `cli`, `sounds`, `audio_ctl`, `events`, `moderation`, `subscription`, `util`, `recovery` и UI-модули `ui/{theme,widgets,chat,sidebar,settings,shell}`. Поведение сохранено (извлечение по строкам оригинала), публичность внутри crate — `pub(crate)`, корень реэкспортирует через `pub(crate) use`. Неиспользуемая зависимость `futures` удалена, мёртвые черновики (`app_state.rs`, `lib.rs*.bak`, пустые `ui/components`, `ui/screens`) удалены.
- Проверка: `cargo check` без предупреждений в `meshcall`, `cargo test` 8/8, release-сборка, визуальная проверка на Xvfb :99 (сайдбар/чат/настройки/меню ⋮/compact drawer) и деплой в `~/.local/bin/meshcall*`.

## 2026-12-16 (редизайн под лёгкий Telegram-подобный референс)
- Пользователь попросил переделать чаты и настройки: «около телеграм, но не перегружено». Вместо старого одноколоночного сайдбара — 3-колоночный desktop: icon-рейка 64 px (бренд, Чат/Настройки, «+», аватар), колонка чатов 284 px (профиль, поиск, горизонтальный ряд «В сети», строки чатов с круглыми авто-цветными аватарами, инлайн-панель «Новый чат», микрофон с уровнем), основной чат/настройки. Compact/Medium (<900) — top-bar + drawer (`drawer_sidebar`).
- Палитра приближена к референсу: BG #0B0F14, PANEL #11161D, SURFACE #19212B, accent #56B6E0; свои пузыри — cyan `C_MINE` с тёмным текстом `C_MINE_TEXT #081118`; C_SELECTED #1D2B3A; радиусы MD 12 / XL 16. Добавлены иконки phone/qr/mic/mic_muted/close_muted; активные nav-иконки — тёмная обводка на cyan-круге.
- Настройки переписаны в центрированную колонку карточек max-width 760 (hero-профиль, профиль, сеть/адрес/DHT, аудио, контент, поручительства, масштаб, восстановление); функциональность и все `Message` сохранены, добавлен раздел контента с тумблерами.
- `App.new_chat_open` + `Message::ToggleNewChat`: панель «Создать чат / Войти по коду / Подключить по ссылке» в колонке чатов; закрывается при CreateGroup/JoinGroup/ConnectDone. `OpenChat` ставит `Screen::Chat` (клик по чату из настроек возвращает в чат).
- QR-панель: длинная ссылка-превью переносится через `Text::wrapping(WordOrGlyph)` и ограничена 320 px — не вылезает за белую карточку.
- Проверка: `cargo check` без предупреждений в `meshcall`, `cargo test` 8/8, release; Xvfb :99 — чат/настройки/панель нового чата/QR/группа+сообщение/compact-drawer; задеплоено на :0 и :99.

## 2026-12-16 (фикс джиттера вёрстки: оверлеи + фикс-слоты)
- Источники джиттера (3), все устранены без усложнения UI:
  1. Баннеры звонка/тосты pushились в колонку → весь контент вниз при появлении/исчезновении. Теперь — оверлей `Stack`: desktop — `Stack::from_vec(vec![base])` + слой `container(t).width(Fill).height(Fill).align_x(Center).align_y(Start)`; compact — тосты оверлеем над main-area (под top-bar), drawer — поверх тостов вторым `Stack`. Плашка интринсической ширины (убраны `.width(Fill)` у banner rows/text и у top-контейнера) — сверху по центру.
  2. `sidebar.rs::chat_row`: авто-ширина `right_col` при появлении бейджа/времени переносила preview и скакала высоту строки. Теперь фикс-слоты: бейдж unread=0 — пустой контейнер 20×20; `right_col` — `.width(px(56.0))`, слот времени фикс-высоты 16 px; ширина бейджа `.clamp(20.0, 56.0)`.
  3. `chat.rs`: у Dm при активном звонке `call_btn` схлопывался 40→4 px и сдвигал QR/⋮. Теперь у Dm слот звонка всегда 40×40 (пустой контейнер при звонке).
- Оставлено data-driven (не джиттер, не чинить): секция «В сети» (пир приходит/уходит), панели new_chat/menu/rename/QR, пустое состояние → лента при первом сообщении.
- Факты iced 0.14 (зафиксировано): `Alignment` = `Start/Center/End` (нет `Top`; `From<Vertical> for Alignment`: Top→Start); `Container::align_x/align_y` принимают `impl Into<Horizontal/Vertical>`; `Stack::push` с inline `.into()` даёт E0283 (нужна явная типизация `let overlay: Element<'_, Message> = ...`); `Stack::update` (stack.rs:230–270) идёт сверху вниз и останавливается только при `is_event_captured()` → неинтерактивный оверлей (container+text) клики не блокирует (эмпирически проверено: ввод в поле под видимым тостом работает).
- Проверка Xvfb :99 (тост через пустой код «Войти»): рейка/список/шапка не сдвинуты, тост сверху по центру; клик+typing под оверлеем проходят; после протухания (~5 с, Tick) вёрстка = базовый скриншот. `cargo test` 8+29+2 зелёные; релиз задеплоен в `~/.local/bin/meshcall` (нативный :0 перезапущен).

## 2026-12-16 (ретранслятор: гибридный P2P+relay, домен-only)
- Решение: чаты/звонки из ЛЮБОЙ сети через VPS-ретранслятор; QUIC/P2P остаётся оптимизацией, relay — гарантированным путём. Статические IP отвергнуты: только домен `ms.nologs.website` → DNS → VPS; Traefik на :443 проксирует `/relay` → relay на 127.0.0.1:8787 (новые наружные порты не открываются, TLS терминирует Traefik существующим сертификатом).
- Envelope-протокол (bincode, по одному на WS-сообщение) вместо «сырых» кадров: `RelayCtl::{Register, Data}` / `RelayEvent::{Nonce, Registered, Data, Offline}`. Сырые кадры сервер молча дропает — hello ездит внутри `Data{to: None}` (решение осознанное: relay не знает про hello-формат, просто ретранслирует байты).
- Auth регистрации — ed25519 nonce-challenge (`sign(peer_id||nonce)` + pubkey, сервер проверяет `sha256(pubkey)==peer_id`): relay аутентифицирует identity → relay-нога Hello НЕ требует TOFU/`register_conn` (в отличие от QUIC-пути), только `pid == from`.
- Self-heal потерянных hello: root cause «пиры не видят друг друга при старте» — гонка запуска (relay регистрируется ~10 мс после старта, iced-подписки ещё нет, `emit()` в пустой receiver молча дропает событие) + poisoning `greeted` (повторный hello → no-op `PeerRenamed`). Два независимых лечебных слоя: идемпотентный `PeerRenamed` (вставка пира, если нет) в `update.rs` + периодический re-broadcast hello на каждом 30s Ping в `relay.rs`. Проверено эмпирически на Xvfb: оба инстанса видят друг друга после рестарта без ручных вмешательств.
- `mesh.relay_tx` присваивается ДО `mesh.clone()` в `setup()` (Sender cloneable — иначе у relay-сессии `relay_tx=None`).
- Маршрутизация: QUIC-нога первая; relay по тегу (Personal → unicast `Some(target)` без QUIC-конна; Group → бродкаст); дедуп `seen_msgs` гасит дубли; голос — ровно одна нога (дедупа нет).
- E2E-верификация (Xvfb :99, локальный relay): peer-discovery через relay, Personal-чат rA→rB, persistence после рестарта (`chats.json`), голосовой звонок Ring→RingAck→активен→завершён — всё по relay-ноге без QUIC-конна между инстансами.

## 2026-12-16 (деплой relay на VPS: systemd + Traefik file-provider, дефолтный relay)
- Деплой: Traefik на VPS работает на host network с file provider (`/etc/traefik/conf.d`, watch: true) — docker-лейблы из исходного плана не читались, compose с `traefik.*` labels выброшен. Вместо него: release-бинарь `meshcall-relay` → `/usr/local/bin/` + systemd-юнит (`deploy/meshcall-relay.service`, слушает 127.0.0.1:8787, Restart=always, enable --now) + файл-роутер `deploy/traefik-relay.yml` → `/etc/traefik/conf.d/relay.yml` (Host `ms.nologs.website` && PathPrefix `/relay`, priority 95, tls {} — серт домена из stores.default). File-provider merge'ит несколько .yml, reload на лету — `routing.yml` не трогаем. Наружу портов не добавлено; WS Traefik проксирует сам. Проверено эмпирически: WS-handshake 101 через `wss://ms.nologs.website/relay`, клиент регистрируется (nonce-auth), сайт-камouflage продолжает работать (200).
- GLIBC-совместимость: локальный release-бинарь требует GLIBC ≤ 2.34, VPS Debian 12 имеет 2.36 — проверено objdump до scp.
- Дефолтный relay: первая загрузка (relay.txt отсутствует) → `DEFAULT_RELAY_URL = wss://ms.nologs.website/relay`. Смысл: цель «чаты/звонки из любой сети» = relay должен работать из коробки, не требует флаг. Выключение: `--no-relay` → пустой relay.txt.
- Тонкость: `read_saved_device` фильтрует пустую строку в `None` — «нет файла» и «файл пустой» неразличимы. Дефолт-логика в `network.rs` читает relay.txt напрямую (`std::fs::read_to_string` + existence), чтобы `--no-relay` не перезаписывался дефолтом (баг пойман тестом: первый вариант с `read_saved_device` включал relay несмотря на `--no-relay`).

## 2026-12-16 (меню «⋮»: тумблеры контента убраны)
- По запросу пользователя: из «⋮» в хедере чата убраны тумблеры «Нецензурная лексика» и «Ссылки» — остаются только глубоко в Настройках → Контент.
- В меню «⋮» остались лишь «Переименовать чат»/«Удалить чат». Заодно убраны висячая подпись «Фильтр запрещённого контента включён всегда» и разделитель перед тумблерами (эквивалентный текст уже есть в Настройках → Контент).
- Системный лог (System-чат): кнопка «⋮» скрыта entirely — в меню были только тумблеры, теперь оно пусто (`chat_id.key().is_none()`); кнопка в хедере и блок меню под условием `chat_id.key().is_some()`.
- Логика `Message::ToggleProfanity`/`ToggleLinks` и персистентность (`profanity.txt`/`links.txt`) не тронуты — settings.rs использует их как раньше; `moderation.rs` не менялся.
- Файлы: `apps/voice/src/ui/chat.rs`, `AGENTS.md`, `PROJECT_CONTEXT.md`. Проверка: `cargo check -p meshcall` без предупреждений в meshcall.

## 2026-12-17 (Android edge-to-edge: реальные insets + IME; фильтр мата — молчаливый и выключен по умолчанию)
- **Этап 0 редизайна** (089c3a6): нижняя навигация 4 вкладки (Чаты/Звонки/Контакты/Настройки) в compact-shell, таргеты 48 dp, активная cyan `C_PRIMARY`, новое `Message::BottomTabSelected`. Проверено на устройстве (Nothing Phone, Android 15).
- **Оптический opt-out не сработал**: `windowOptOutEdgeToEdgeEnforcement` + светлая тема manifest не дали отступов под статус-бар (Android 15 игнорирует opt-out для edge-to-edge-форсированных приложений). Попытка откачена — manifest снова нетронутый. Решение — реальные window insets.
- **Мост инсетов**: `MeshActivity.installWindowInsetsBridge()` — `DecorView.setOnApplyWindowInsetsListener` (flags `systemBars|displayCutout` + `Type.ime`) → JNI `nativeSetInsets(l,t,r,b,ime)` + `nativeSetDensity(density)` → атомики в `android_insets.rs` → broadcast → `Message::InsetsChanged` → `App.insets` → отступы шапки (`top_inset`) и композера (`bottom_inset`/`ime_inset`) в `ui/shell.rs`/`ui/chat.rs`. Инсеты НЕ консюмируются.
- **Vendored winit**: `scale_factor = density/160` вычисляется из `nativeSetDensity`; `insets_to_logical(px) = px / density`. `iced::window::scale_factor()` недоступен (нет доступа к Window-хендлу из Rust-бота); density — отдельный нативный вызов, потому что `AtomicF32` в std нет (старый rustc) — храним bits в `AtomicU32`.
- **Гонка атомиков**: `||`-цепочка со `swap()` короткозамыкается (правая часть не выполняется) — все атомики сначала свапаются в кортеж, потом проверяются. (Зафиксировано, чтобы не повторить.)
- **`adjustResize` под IMЕ не ресайзит** окно в edge-to-edge (проверено скриншотом на устройстве): вместо ресайза форвардим `Type.ime`-инсет, композер получает bottom padding = `ime_inset(app)` — композер визуально НАД клавиатурой (`/tmp/opencode/ime3_above.png`).
- **IME-регрессия**: `am start -a org.meshcall.TESTIME --es text "..." --ez enter true` — текст доходит до Rust через JNI, Enter триггерит путь отправки, нет `UnsatisfiedLinkError`. PASS.
- **Фильтр мата выключен по умолчанию** (7f577e0): `allow_profanity = read_saved_device("profanity.txt").map(|s| s == "1").unwrap_or(true)`; «0» = фильтр включён. Фильтр имён (`name_blocked`) и фильтры illicit/links не тронуты. Причина: частые ложные срабатывания.
- **Блокировка фильтром — молчаливая** (fcb65fb): при включённом фильтре (а) собственное сообщение с матом не уходит и НЕ генерирует системную строку — текст остаётся в композере (видимый признак «не ушло»); (б) входящее сообщение с матом молча дропается (`return`), без системной строки. Отфильтрованное слово больше нигде не раскрывается. Системные сообщения у фильтров illicit/links оставлены как были (жалоба пользователя касалась только мата).
- Проверка: `cargo check -p meshcall` чисто; устройство P2131D000753 — контент с y≈160 (инсет 136 px / density ≈2.99), вкладки работают, IME выше клавиатуры.

## 2026-12-17 (Этап 1: таб «Чаты» в compact — список чатов)
- **Новый `Screen::Chats`** (app.rs): вариант добавлен ПЕРВЫМ в enum; стартовое значение `screen: Screen::Chats`. Тап таба 0 (`BottomTabSelected(0)`) теперь ведёт в список, а не в активный чат.
- **`chats_screen`** (sections.rs, ~250 строк, код сгенерирован ChatGPT, применён по образцу «было/стало»): заголовок «Чаты» 23 px с `top_inset`, поиск (`Message::SearchChanged`, transparent text_input в C_SURFACE_INPUT-контейнере, rounded 12*s), scrollable-список строк 72*s: `avatar_auto` 52, имя 15 semibold, preview 13 muted, время 11.5 + unread-бейдж (C_PRIMARY, `BTN_PRIMARY_TEXT`, фикс-слот 20*s, cap «99+»). Система первой строкой без бейджа (preview «События и подключения»), hover/active — C_SURFACE_HOVER/C_SELECTED rounded 12*s, тап → `Message::OpenChat(i)`. Пустой стейт «Чатов пока нет» (кроме Системы).
- **shell.rs**: `view()` хоистит `compact` (был inline в `compact_shell`), мапит `Screen::Chats if compact => chats_screen`, десктоп — `chat_screen`. `compact_shell` не рисует top-bar для `Screen::Chats | Screen::Chat` (у обоих свои шапки). `screen_title` добавляет «Чаты».
- **Локальный `truncate_chat_text`** в sections.rs — sidebar'овский `truncate_chars` остаётся private (не ломаем его видимость).
- iced-0.14 грабли подтверждены компиляцией: `Row`/`Column` без `.style()`, `text_input`-style через closure с `_status`, `space::horizontal()` в пустом слоте бейджа, `_ if active =>` arm в `Button::Status`.
- Проверка на устройстве (P2131D000753, APK b7a63ca): список рендерится (Система подсвечена, @Y с preview «лул кек чебурек» + время 13:14), табы переключают экраны, тап строки Системы → системный чат (read-only), тап @Y → чат с композером. Тап по строке сработал после уточнения координат (строки выше прежней оценки).

## 2026-12-17 (Telegram-редизайн: сделано вручную, без ChatGPT-промптов)
- Палитра/иконки/композер/Звонки/навигация правятся напрямую в коде (`apps/voice/src/ui/*.rs`, `assets/icons/`).
- **Чат**: свои пузыри — `C_ACCENT_SOFT` (#1B3A4D) + светлый `C_TEXT` (исправлен нечитаемый `C_MINE_TEXT` на тёмном фоне), имя отправителя только у входящих; разделитель даты по центру; шапка 44×44 круглые кнопки.
- **Композер**: одна круглая кнопка справа — пустое поле = микрофон (нейтральная подложка `C_SURFACE_RAISED`, muted только красной иконкой), есть текст = accent-круг отправки.
- **Нижние табы**: иконки 22 px + подписи 11 px, активный `C_PRIMARY`, высота 58 + `bottom_inset`; иконки `tab_chat/calls/contacts/settings(_active).svg`.
- **Звонки**: пустой стейт (иконка в круге 96 + «Звонков пока нет» / «История звонков появится здесь»), полноэкранный экран звонка (аватар 112, имя 22/600, статус, круглые кнопки 64 через `solid_round_button`: Ответить/Отклонить/Отмена/Микрофон/Завершить, иконки `call_accept/end`, `mic_white/mic_muted_white`). Баннер звонка на экране Звонки скрыт.
- **Навигация без верхнего бургера** (жалоба: тянуться вверх неудобно): `burger_button` удалён из всех compact-шапок. «Новый чат» — FAB 56×56 (accent-круг, `plus_dark.svg`) справа снизу на экране Чаты → bottom sheet `new_chat_panel` с затемнением (тап по фону/крестику закрывает). В шапке чата — привычная стрелка «назад» (`back.svg`, `Message::BottomTabSelected(0)`), дублируется табом «Чаты». Настройки/профиль — таб «Настройки». Drawer на compact недоступен (код `drawer_sidebar` оставлен, но не вызывается).
- Проверено на устройстве (P2131D000753): список чатов (без бургера, FAB), bottom sheet «Новый чат», чат (@Y) с назад-стрелкой и композером, Звонки, Настройки.

## 2026-12-17 (видеозвонки: фикс мерцания + качество видео)
- **Мерцание видео при звонках** — root cause в iced 0.14: каждый кадр `Handle::from_bytes` → `Id::unique()` → raster-кэш (`iced_wgpu/src/raster.rs`) ключуется `handle.id()`, попадание невозможно → `upload_raster` возвращает `None`, пока асинхронный worker декодирует JPEG → на каждый кадр пустой frame. Отвергнуто: переиспользование стабильного `Id` — кэш не перечитывает байты, видео заморожилось бы.
- **Фикс**: JPEG→RGBA декод на приёме (`util::video_handle`, новая зависимость `image = 0.25` features=["jpeg"] в `apps/voice/Cargo.toml`), `Handle::from_rgba` (`update.rs`, обе ветки VideoFrame/LocalVideo ~1257) — синхронный decode + синхронный upload при размере < 2 МБ (`MAX_SYNC_SIZE`, `iced_wgpu/src/image/cache.rs`). При ошибке декода — стейт не обновляем (остаётся прошлый кадр, а не пустой).
- **Жёсткое ограничение**: декодированный RGBA < 2 МБ, иначе async-путь и мерцание возвращается. 640×480×4 = 1.23 МБ (безопасно), 800×600 = 1.92 МБ (впритык), ≥1024×576 = 2.36 МБ (нельзя).
- **Качество** (по жалобе пользователя после фикса): `video.rs` ffmpeg `scale=320:240`→`scale=640:480`, `-q:v` 10→6 (mjpeg qscale 1–31, меньше = лучше); лимиты мусо-защиты 400 КБ→800 КБ: `store_frame` (video.rs), guard в `VideoRx::push` (network.rs:102 — минимальное изменение network.rs в рамках задания по качеству видео), guard буфера `read_mjpeg` 500 КБ→1.5 МБ. Bandwidth: ~60–120 КБ/кадр × 15 fps ≈ 1–1.8 МБ/с по datagram-чанкам по 1000 байт — для internet-звонков через relay может быть много (открытый вопрос, не трогали транспорт).
- Проверка: мерцание подтверждено юзером визуально на :0 («починилось»); тест-инстансы mc-a/mc-b (`--port 4501/4502 --discovery-port 4243`, X11-бэкенд через `env -u WAYLAND_DISPLAY DISPLAY=:0`); нативный инстанс PID 277550 не трогали (старый бинарь).

## 2026-12-17 (Настройки на compact: Telegram-группы, без кривых строк)
- Жалоба: на APK экран настроек был «весь кривой» — hero-бейдж и зелёный текст основателя сжимались в узкие колонки, три поля в одну строку, ряд масштаба не влезал.
- Переделано (`ui/settings.rs`): группы «капс-заголовок (`C_PRIMARY` 12/600) + подсказка + карточка»; hero: аватар 64 + имя 21/600 + `#id · hex` + бейдж «ОСНОВАТЕЛЬ» отдельной строкой под ником; профиль: ник + «Сохранить» в строке, ghost «Копировать ник», публичные поля на compact — столбиком, «Сохранить профиль» и «Копировать мой ID» — полноширинные; основатель-статус — отдельной строкой; сеть: DHT — поле + полноширинная кнопка «Включить DHT»; аудио: pick_list `Default Device` (тёмная тема iced ок); контент: тумблеры с разделителями; поручительства: аватар + имя/бейдж в колонке + кнопка; масштаб: отдельные строки слайдер и «105% / Сброс»; восстановление: пароль, кнопки Экспорт/Импорт, код, подсказка.
- Новые виджеты: `primary_button_wide`, `secondary_button_wide` (`ui/widgets.rs`); `truncate_chars` в `sidebar.rs` стал `pub(crate)`; в настройках снизу запас `ime_inset(app)` под клавиатуру.
- Проверено на устройстве (P2131D000753, скриншоты s1–s10): все секции читаемы, ничего не наезжает, поля/кнопки в зоне пальца.
- Про боковую панель: на телефоне drawer больше не нужен (его функции закрывают нижние табы, FAB «Новый чат» и таб «Настройки»); на десктопе ≥900 остаётся 3-колоночная раскладка (рейка 64 + список чатов 284 + контент) — как Telegram Desktop. Мёртвый `drawer_sidebar` можно удалить отдельным шагом.
