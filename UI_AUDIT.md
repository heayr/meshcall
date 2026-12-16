# UI_AUDIT.md — аудит GUI Meshcall (iced 0.14)

Дата: 2026-12-15. Только исследование: код не менялся, зависимости не ставились.
Проверка адаптивности — эмпирическая: Xvfb `:99`, бинарник-копия `/tmp/opencode/meshcall-test`, конфиг `/tmp/opencode/mc-audit`. Скриншоты: `/tmp/opencode/audit-shots/`.

---

## 1. Архитектура GUI

**Весь GUI живёт в одном файле** `apps/voice/src/lib.rs` (4473 строк; сетевая часть `Mesh`, crypto, DHT — там же). Отдельных модулей `ui/`, компонентов, стилей нет.

Точка входа: `apps/voice/src/main.rs` → `meshcall::run()` (`lib.rs:4285+`); на Android — `android_main` (cdylib, `apps/voice/Cargo.toml`). Корневой `src/main.rs` — hello-world-заглушка.

Ключевые сущности:

| Что | Где (lib.rs) |
|---|---|
| `struct App` — всё состояние UI + `mesh: Mesh` | `1424` |
| `enum Screen` (Chats / Peers / Settings) | `1378` |
| `enum Message` — ~60 вариантов, один на все события | `1532` |
| `fn new(mesh)` — инициализация | `1725` |
| `fn update` — единый ~1000-строчный match | `1889` |
| `fn subscription` | `3009–3036` |
| `fn view` — корневой рендер | `4124` |
| Палитра `C_*` (14 констант `Color`) | `3041–3054` |
| `fn px(v, s) -> Pixels(v * s)` — ручной масштаб | `3056–3058` |

Подписки (`3009`): broadcast из `EVENTS: OnceLock<broadcast::Sender<MeshEvent>>` + `time::every(250ms)` → `Message::Tick` + глобальный `keyboard::listen` (Ctrl+=/−/0 → масштаб UI). `EVENTS.get().unwrap()` в subscription — потенциальная паника при раннем старте.

`view` (`4124`): колонка → `row![sidebar(app, s), main]`; sidebar `3947`, экраны `chat_screen` `3275`, `settings_screen` `3636`, пир-строки `peer_row` `3555`.

Зависимости: `Cargo.toml` workspace — `iced 0.14` (features=`["tokio"]`), патч `iced_winit` на `vendor/iced_winit` (3 cfg-правки: `lib.rs`, `conversion.rs`, `window/state.rs` — Android). `qr_code` фича — только для панели QR-приглашения.

---

## 2. Карта экранов и компонентов

```
view (4124)
└─ container (C_BG)
   └─ column
      ├─ banner (предупреждения: illicit/govban)   ─┐ встраиваются
      ├─ toasts (тосты)                             ─┘ в общую колонку
      └─ row![ sidebar | main ]                     (4226–4232)
         ├─ sidebar (3947), width px(250.0, s) (4114)
         │  ├─ nav_button ×3 (Chats/Peers/Settings) 3062
         │  ├─ карточка профиля (ник, адрес, copy_link_button 3141)
         │  ├─ список чатов: chat_row (3530) — кнопка с текстом
         │  │   «●/○ {title}{ · N unread}» (3531)
         │  ├─ peer-блок (пирове не в сайдбаре — в Peers-экране)
         │  └─ статус-подпись внизу («системный лог — только чтение»)
         └─ main
            ├─ chat_screen (3275)
            │  ├─ header чата: inline-меню ⋯ (3308–3416: rename/delete)
            │  ├─ scrollable(anchor_bottom) (3425–3428) c chat_line (3192)
            │  │  └─ bubble: max_width px(460.0, s) (3223)
            │  ├─ QR-панель inline (3432–3482, qr_code cell_size px(2.0|4.0, s), 3452)
            │  └─ ввод: text_input + кнопка отправки + mic_mute
            ├─ Peers-экран: peer_row (3555) — connect/drop
            └─ settings_screen (3636)
               ├─ profile: 3 поля в row + «Сохранить профиль»/«Создать ключ ✅»
               ├─ invites, dht (pick_list, slider, «Включить DHT»)
               ├─ audio: progress_bar микрофона + mute
               ├─ scale (0.75..2.0, ui_scale.txt)
               └─ recovery (recovery.rs)
```

Стилевые хелперы: `nav_button` `3062`, `primary_button` `3090`, `ghost_button` `3120`, `copy_link_button` `3141`, `subtle_rule` `3163`, `section` `3174`.

---

## 3. Файлы, которые затрагивает редизайн

- **`apps/voice/src/lib.rs`** — 95% GUI: состояние, рендер, палитра, все хелперы. Главный объект.
- **`apps/voice/src/recovery.rs`** — recovery-панель настроек.
- **`apps/voice/Cargo.toml`** — фичи iced (`qr_code`), cdylib под Android.
- **`vendor/iced_winit/`** — если трогать окно/ввод (сейчас не нужно для визуального редизайна).
- **`packaging/meshcall.desktop`**, `.github/workflows/release.yml` — если добавляются иконки/asset-ы и новые таргеты.
- Не затрагиваются: `crates/protocol`, `crates/net`, `crates/audio`, P2P/QUIC/DHT, обработка сообщений (`update` сетевые ветки можно не трогать, если Message не переименовывать).

---

## 4. Ограничения

### Iced 0.14 (по Cargo.toml и исходникам registry)
- Фичи доступны: `image`, `svg`, `qr_code`, `lazy`, `advanced`, `markdown`, `canvas` — включаются в features; сейчас включён только `tokio` + `qr_code` (apps/voice).
- Touch-события есть (`iced_core::touch::Event`, обрабатываются button/toggler/slider/pick_list/text_input/scrollable), но **приложение не подписано ни на одно touch-событие** — grep по lib.rs даёт 0.
- IME: `text_input` поддерживает `InputMethod::Enabled` — но приложение его не запрашивает.
- `linux-theme-detection` во фичах default — светлая тема ОС не используется (палитра фиксированная).

### Android (главное ограничение)
- `winit-0.30.13/platform_impl/android/mod.rs` эмитит `KeyboardInput` только из hardware keycodes (`logical_key.to_text()`, ~451); `set_ime_allowed`/`set_ime_cursor_area` — no-op → **ввод с soft-клавиатуры под вопросом**.
- `android-activity 0.6.1` не даёт InputConnection.
- Android-проект есть: `android/AndroidManifest.xml` (NativeActivity, без gradle/Java) + `android/build-apk.sh` (cargo-ndk → aapt2 → apksigner, minSdk 26, подпись debug-кейстом); готовые APK в `dist/android/`. CI (`release.yml`) Android-таргет не собирает.
- `vendor/iced_winit` патчится под Android — окно/ввод на Android — зона риска любого редизайна, связанного с вводом.

### Что отсутствует в GUI-слое
- Нет asset-файлов: ни `.png/.svg/.ttf/.ico` в репозитории; шрифтов нет — только системный дефолтный (нет `Font::with_name`).
- Иконки — эмодзи в тексте: 💬 ⚙ 📞 ⋯ 🗑 ✅ ● ○ 🔊.
- Нет светлой темы; `Theme::custom` с одной тёмной палитрой (`3041`).
- Нет `window::Event::Resized`, нет `scale_factor`, нет breakpoint-логики — масштаб только ручной: Ctrl+=/−/0 → `ui_scale.txt` (clamp 0.75..2.0, `1497–1499`).

---

## 5. Риски (для редизайна)

1. **`Element<'static, Message>` у хелперов** (`nav_button`, `chat_line`, `chat_row`, `peer_row`, …) вынуждает клонировать строки и аллокации на каждый кадр — при усложнении верстки это станет заметно; хелперы нельзя переиспользовать с разными типами сообщений.
2. **`App` содержит `Mesh`** (сетевые `Arc/Atomic`) — view напрямую связан с сетевым слоем; любое перестройение состояния чатов задевает сеть. Редизайн лучше делать «поверх» (только рендер + Message), не трогая поля `App.mesh`.
3. **Единый `update` (~1000 строк)** — добавление UI-сообщений будет увеличивать его; риск коллизий при вводе новых Message.
4. **`Message::DeleteChat` (`2222–2234`)**: `app.active_chat = app.chats.len() - 1` после `remove` — если чатов не осталось, underflow паника (System на индексе 0 спасает только пока System существует).
5. **`EVENTS.get().unwrap()` в subscription (`3012`)** — паника при гонке инициализации.
6. **Баннер/тосты в общей колонке (`4226–4232`)** — не overlay: появление тоста дёргает раскладку всего окна (сдвигает sidebar+main вниз).
7. **QR `cell_size` px(2.0/4.0, s)** (`3452`) — при ui_scale 0.75 QR ≈ 1.5px/ячейка → нечитаем; на мобильном без системного scale_factor — хуже.
8. **История чатов только в памяти**: `CHAT_HISTORY_MAX = 300` (`44`), на диск пишется только `chatnames.txt`/профиль. Редизайн с пагинацией упрётся в отсутствие персистентности истории.
9. **Персистентность UI размазана** по файлам: `ui_scale.txt` (`1498`), `chatnames.txt` (`1505`), `first/last/phone.txt` (`228–233`), `myaddr.txt`, `dht_on.txt` (`925`), `mic_mute.txt` (`800`), `links.txt`, `profanity.txt` — формат «голые строки», миграция при редизайне будет ручной.

---

## 6. Дизайн-система

Де-факто, только в lib.rs:

- **Цвета**: 14 констант (`3041–3054`): фон `C_BG` rgb(0.10,0.11,0.13), панели `C_PANEL`/`C_CARD`/`C_PROFILE`, свои/чужие пузыри `C_MINE`(синий)/`C_THEIRS`, текст `C_TEXT`/`C_MUTED`/`C_HEAD`, акценты `C_PRIMARY`/`C_SUCCESS`/`C_WARNING`/`C_DANGER`, `C_BORDER`. Тёмная тема единственная.
- **Размеры**: хелпер `px(v, s)` (`3056`) — 109 вхождений; сайдбар 250, bubble max 460, паддинги 8–14, border 1. Всё умножается на `ui_scale`.
- **Типографика**: только `text().size(px(...))`; 6 размеров: 11.0×6, 12.0×14, 13.0×20, 14.0×2, 15.0, 16.0×2. Шрифт системный.
- **Компоненты**: кнопки 3 видов (primary/ghost/nav) + copy_link; карточки через `section(title, body)` (`3174`); разделители `subtle_rule`.
- **Иконографика**: эмодзи (см. §2). Нет SVG/атласа.
- Токенов (spacing scale, радиусов, elevation) нет — числа инлайн.

---

## 7. Адаптивный UI

Фактов нет: нет breakpoints, нет `Resized`-обработчика, нет overlay-слоя, сайдбар всегда 250px. Эмпирика (Xvfb, скриншоты в `/tmp/opencode/audit-shots/`):

| Скриншот | Что видно |
|---|---|
| `960x640.png` (дефолт) | «Ссылка пригла…» обрезается в сайдбаре; карточка профиля в 2 строки; большие пустые зоны; лог внизу |
| `min.png` (680×480, min_size) | **Переполнение**: строка «Микрофон» + progress_bar исчезли; список чатов схлопнулся (осталась подпись «Чаты»); список пиров пропал |
| `400x300.png` | Сайдбар держит 250px (≈62% ширины) — поиск/чаты/кнопки/микрофон вытеснены полностью |
| `settings.png` | Нет паддинга у настроек (контент прилипает к краю, cf. `padding(14.0*s)` в chat_screen); нет шапки; `pick_list` «Микрофон» обрезан снизу; разная плотность контролов |
| `settings-min.png` | 3 поля профиля в row сжимаются до нечитаемости; кнопки «Сохранить профиль»/«Создать ключ ✅» обрезаются; DHT-секция за низом |
| `settings-wide.png` (1200×700) | Секции растянуты на всю ширину; кнопки уходят за правый край — **нет max-width контента** |

Конкретные строки: окно `Size::new(960.0, 640.0)`, `min_size 680×480`, `.centered()` (`4274–4278`); сайдбар `.width(px(250.0, s))` (`4114`); настройки без паддинга — `scrollable(body).width(Fill).height(Fill).into()` (`3941–3942`); max_width есть **только у пузырей** (`3223`), не у контента настроек.

Вывод: при 680×480 контент уже ломается; при узком окне layout не деградирует (сайдбар не сворачивается, нет drawer/overlay); на широком окне контент не ограничен.

---

## 8. Вопросы для проверки на реальном устройстве

1. **Android soft-keyboard**: вводится ли текст в `text_input` чата вообще? (winit-0.30 эмитит KeyboardInput только с hardware keys; IME в приложении не включён — `InputMethod` не запрошен). Проверять на реальном APK: `android/build-apk.sh`, готовые APK в `dist/android/`.
2. **Touch**: тапы по кнопкам работают (iced обрабатывает touch в widget), но: drag списка чатов, scrollable чата пальцем, long-press — проверить жесты и зоны тапа (нет hover-состояний для touch).
3. **HiDPI / системный scale_factor**: iced игнорирует его (масштаб только `ui_scale.txt` вручную). На телефоне с dsf=3 текст может быть микро — проверить.
4. **QR-приглашение**: читаемость с другого телефона при ui_scale 0.75–1.0 и на мобильном экране (cell_size 2px×0.75).
5. **Микрофон на Android**: `progress_bar` и permissions (RECORD_AUDIO) — запрос разрешений в коде не видно; проверить runtime.
6. **Светлая/тёмная тема ОС**: `linux-theme-detection` есть, но палитра фиксированная — на устройствах с тёмной темой не влияет; проверить, что не ломается.
7. **Клатч-ckeys/hardware back**: поведение Android «назад» (winit back event) не обрабатывается — приложение может закрываться без сохранения; проверить удержание состояния (`ui_scale.txt` и пр. сохраняются сразу).
8. **Окно 960×640 min 680×480**: переполнение подтверждено на Xvfb (`min.png`) — на реальном устройстве с smaller viewport (планшет split-screen) проверить ту же поломку.
9. **Клавиатура Ctrl+=/−/0**: на Android/hardware-клавиатуре — конфликт с системными шорткатами; проверить.
10. **Производительность**: `time::every(250ms)` → Tick → полный ререндер + клонирование строк в хелперах — на слабом Android проверить CPU при длинном логе (300 строк × chat_line с clone).