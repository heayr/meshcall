# Meshcall2 — VPS-стек (задеплоен 22.12.2026)

VPS: `48.102.213.193` (ssh `ms`, порт 4792), домен `ms.nologs.website`.
Старые сервисы (REALITY-роуты Traefik, старый relay на :8787, marzban, bot) НЕ тронуты.

## Сервисы

| Сервис | Версия | Как запускается | Бинд |
|---|---|---|---|
| LiveKit | 1.14.1 | docker compose `/opt/meshcall` (host network), контейнер `meshcall-livekit` | TCP 7880 (сигнал), UDP 11443 (медиа) |
| PocketBase | 0.40.6 | systemd `meshcall-pocketbase`, бинарь `/opt/meshcall/pocketbase` | 127.0.0.1:8090 |
| LiveKit Token-сервис | Python stdlib | systemd `meshcall-lk-token`, скрипт `/opt/meshcall/lk_token/token_server.py` | 127.0.0.1:8788 |

## Наружные точки входа

- **PocketBase API**: `https://ms.nologs.website/pb` — Traefik :443, роутер `meshcall-pb-route` (PathPrefix `/pb`, StripPrefix → 127.0.0.1:8090).
- **LiveKit сигнал**: `wss://ms.nologs.website:11443` (путь `/rtc`) — entrypoint `livekit_ws` :11443 в `traefik.yml` → 127.0.0.1:7880. TCP 10443 занят Traefik (REALITY), поэтому выделен 11443.
- **LiveKit медиа**: UDP 11443 (node_ip 48.102.213.193, mux-режим `rtc.udp_port`).
- **LiveKit JWT-эндпоинт**: `https://ms.nologs.website/lk/token` — Traefik :443, роутер `meshcall-lk-route` (PathPrefix `/lk`, StripPrefix → 127.0.0.1:8788).

## Token-сервис LiveKit (`meshcall-lk-token`)

Python stdlib HTTP-сервис без зависимостей (JWT HS256 вручную). systemd `meshcall-lk-token`, скрипт `/opt/meshcall/lk_token/token_server.py`, бинд 127.0.0.1:8788.

- `POST /lk/token` body `{"chat": "<chatId>"}` + `Authorization: Bearer <pb-token>` → `{token, room, serverUrl}`.
- Валидирует PB-сессию через auth-refresh (читает `record.status` — только `active`), проверяет членство в чате, выдаёт JWT с `video.roomJoin: true`, room = `chat-<chatId>`. Не-член → 403, нет/битый токен → 401.

## Конфиги на VPS

- `/opt/meshcall/livekit.yml` — LiveKit (port 7880, udp_port 11443, node_ip).
- `/opt/meshcall/.env.keys` — LiveKit API key/secret (umask 077; **не коммитить**).
- `/etc/traefik/conf.d/meshcall.yml` — роутеры/middlewares/services meshcall (приоритет 95).
- `/etc/traefik/traefik.yml` — добавлен entrypoint `livekit_ws`; бэкап: `traefik.yml.bak_meshcall_*`.
- `/etc/systemd/system/meshcall-pocketbase.service`.

## Доступы

- PocketBase superuser: `admin@meshcall.local` (пароль — в `~/.config/meshcall-secrets/account_founder_password.txt` на ПК, не в репо).
- LiveKit JWT выдаёт token-сервис `meshcall-lk-token` (`https://ms.nologs.website/lk/token`), секрет — в `/opt/meshcall/.env.keys`.

## UFW

Разрешены: 11443/tcp, 11443/udp (comment `meshcall livekit ws/media`). Остальное как было.

## Смоук-тесты (22.12.2026)

- `GET /pb/api/health` → 200 ✓
- `GET /rtc/validate` с JWT (roomJoin:true) → 200 `success` ✓ (через Traefik :11443 и напрямую :7880)
- WS handshake `GET /rtc?tc=1` + `Authorization: Bearer` → **101 Switching Protocols** ✓

Замечание: токен для LiveKit обязан содержать `video.roomJoin: true`, иначе `EnsureJoinPermission` → 401 `permissions denied`.

## Аутентификация (коллекция users, проверено 22.12.2026)

- Поля: `name` (встроенный text), `status` (text: `"pending"`/`"active"`), системные `email`/`verified`/`avatar`. У text-полей в 0.40 **нет default** — клиент при регистрации явно шлёт `status: "pending"`.
- `createRule`: публичная, но запрещает передавать `status` (кроме `"pending"`) и `verified` (кроме `false`) — через `:isset`-модификатор.
- `updateRule`: `id = @request.auth.id && @request.body.status:isset = false && @request.body.verified:isset = false` — пользователь меняет только себя и не трогает status/verified.
- Одобрение (pending → active) — только superuser (dashboard `https://ms.nologs.website/pb/_/` или API); правила на superuser не действуют. Founder = первая запись со статусом `active`.
- OTP/OAuth выключены (options `{}`) — единственная точка создания записи — `POST /api/collections/users/records`.
- Тестовые пользователи: `test1`, `test2`, `test3` (пароль `TestPass123!`), все `active`; `nicktest` — запись для проверки одобрения.
- Суперюзер-логин: `POST /api/collections/_superusers/auth-with-password` (не `users`!).

## Вход по логину (username) и одобрение (23.12.2026)

- PB-схема `users`: поле `username` (text, required, min 4 / max 32, pattern `^[A-Za-zА-Яа-яЁё0-9_]{4,32}$` — 24.12 кириллица; раньше `^[a-z0-9_]{4,32}$`, 23.12 мин raised с 3 до 4), unique partial-индекс `idx_username__pb_users_auth_`, `passwordAuth.identityFields: ["username"]`, `email` опционален — миграции `/opt/meshcall/pb_migrations/1798024186_updated_users.js`, `1798100500_updated_users_both.js`. Регистрация без email/PII. Чистый кириллический диапазон `^[а-яё0-9_]{4,32}$` ломал латиницу (Go-валидатор PB) — поэтому паттерн перечисляет оба алфавита явно.
- Клиент: формы входа/регистрации по логину (`validateUsername` в `auth_controller.dart` — тот же pattern), `AuthState.username`, ключ prefs `auth_username`.
- Одобрение (pending → active) — только superuser: `PATCH /api/collections/users/records/<id>` с `{"status":"active"}` (dashboard `/_/` или API). В приложении — экран «Ожидайте одобрения» с поллингом refresh каждые 5 с; после одобрения доступ открывается сам, приложение не закрывать.
- Founder: запись `founder` (name «Егор», status `active`). Логин/пароль фаундера **не в репо** — см. `~/.config/meshcall-secrets/`.
- Drift v7: `cached_contacts.email` → `username` через `ALTER TABLE … RENAME COLUMN` + самовосстановление (PRAGMA-проверка + try/catch); старые кэши на устройствах чинятся на месте.
- Подзаголовок контакта и пикера: логин, иначе телефон (телефон — легаси-данные тестовых юзеров).
- Проверено: телефон — вход `founder`, tile «Логин» в настройках; десктоп (:99) — `nicktest` (pending) → экран ожидания → PATCH active → авто-переход в «Чаты»; контакты показывают `test2`; 12/12 тестов, analyze чистый.

## FCM-пуш о входящем звонке (23.12.2026)

- Firebase-проект `meshcall-518520` («Meshcall», Spark), Android-приложение `website.nologs.meshcall2`; `google-services.json` в `android/app/`, плагин google-services 4.4.4.
- Сервис-аккаунт `meshcall-fcm`: ключ `~/.config/meshcall-secrets/fcm-service-account.json` на ПК и `/opt/meshcall/lk_token/fcm-key.json` на VPS (chmod 600, **не коммитить**); IAM-роль `roles/firebasecloudmessaging.admin` выдана (проверено: было 403 permission denied → запрос авторизуется).
- Клиент: `firebase_core 5.3.0` + `firebase_messaging 17.2.0`; `lib/src/fcm_provider.dart` (разрешение → `getToken` → сохранение `fcm_token` в `users`); хук в `main.dart` при auth `active`; `POST_NOTIFICATIONS` в манифесте. Фоновый обработчик только логирует — уведомление из notification-блока показывает система. `getToken`/`onTokenRefresh` deprecated в 17.x, но для HTTP v1 нужен классический токен (новый `register()` — FID, иной механизм).
- Сервер: push-воркер в `token_server.py` — realtime-подписка на `calls` create → читает `fcm_token` callee (superuser API) → FCM HTTP v1 «Входящий звонок / От <имя>»; RS256-JWT через `openssl dgst` (без криптобиблиотек).
- Поле `fcm_token` (text, max 512) в `users` — через superuser API; updateRule его не защищает, пользователь обновляет свой токен сам.
- Проверено end-to-end на устройстве (A06, только Wi-Fi, без звука): test2 → test1, в шторке «Входящий звонок · От Тест 2»; лог VPS `push: sent to l4i0yc4d`. Фейковый токен даёт 400 INVALID_ARGUMENT (пайплайн авторизован).
## Галочки прочтения ✓/✓✓ (23.12.2026)

- В `messages` добавлено поле `read` (bool, default false) — через superuser API; `updateRule` = чат-участник (иначе собеседник не сможет отметить прочтение). Схема: pbc_2605467279.
- Клиент: `markRead(messageId)` в `chats_provider.dart` — fire-and-forget `pb.collection('messages').update(id, {'read': true})`; вызывается при открытии чата (для непрочитанных входящих) и на realtime create/update от другого пользователя, если чат открыт.
- UI: под временем сообщения `Icons.done` (✓ — прочитано одним / ещё не прочитано) или `Icons.done_all` (✓✓ — прочитано собеседником), onPrimary alpha 0.7, size 15.
- Локально Drift: миграция v3 с самовосстановлением — `PRAGMA user_version` + `addColumn` в try/catch (duplicate column игнорируется), логин не теряется, сломанные БД на устройствах чинятся на месте. Проверено на A06: user_version=3, колонка есть, 6 сообщений на месте.
- Проверка end-to-end: `/tmp/opencode/mark_read.py` (superuser API, фильтр по chat) выставил read=true у 5 сообщений → на телефоне ✓✓.

## Клавиатура и поле ввода (23.12.2026)

- Android 15 (SDK 35): edge-to-edge принудителен, `adjustResize` игнорируется — `Scaffold` не поднимает панель ввода под клавиатуру (поле уходило полностью под клавиатуру, bounds (36,2200)-(877,2376)). targetSdk=34 проблему не решил (окно всё равно не ресайзилось).
- Решение: в `chat_screen.dart` `resizeToAvoidBottomInset: false`, а `_inputBar` вручную добавляет `Padding(bottom: MediaQuery.viewInsets.bottom)` — панель поднимается точно на высоту клавиатуры (проверено: EditText (36,1210)-(877,1386) над клавиатурой; ввод → «keyboard-ok» отправлено, ✓).

## Видеозвонки: проверка end-to-end (23.12.2026)

- Цепочка проверена на A06 (Wi-Fi): исходящий звонок → запись в `calls` (status=ringing) → экран «Вызов…» → при `accepted` клиент запрашивает токен (`/lk/token`, Bearer PB) → `wss://ms.nologs.website:11443` → LiveKit-комната `chat-<chatId>` → participant active (UDP, ~1.1 c) → публикация микрофона и камеры VP8 1280×720 simulcast (3 слоя) → PiP-себявид с живым изображением, таймер идёт → «Завершить» → status=ended, participant closing (CLIENT_REQUEST_LEAVE), возврат в чат.
- Ответ test2 засимулирован через superuser API (status=accepted) — второго устройства с клиентом нет; удалённая сторона (подписка на чужой поток) пока не проверена живьём.
- Замечание: авто-поворот включён, экран звонка ориентацию не фиксирует — UI может повернуться; при желании зафиксировать landscape в call_screen.

## Контакты (23.12.2026)

- PB-коллекция `contacts` (`pbc_1930317162`): relation `owner`/`contact` на `users` (cascade delete), unique-индекс на пару, правила только для владельца (`owner = @request.auth.id`). Создана через superuser API (`/tmp/opencode/create_contacts.py`); PB 0.40.6 — flat-свойства поля (`collectionId`/`cascadeDelete`/`minSelect`/`maxSelect`), вложенный `options` даёт 400.
- Клиент: `contacts_provider.dart` (зеркало chats_provider — Drift-кэш + realtime-подписка, add/remove), `screens/contacts_tab.dart` (список с поиском, FAB «Добавить» → `screens/user_picker.dart`, тап по контакту → открыть/создать чат, удаление с подтверждением), `openChatWith(UserOption)` в `chats_provider.dart` (общий для тапа по контакту и FAB «Новый чат» во вкладке Чаты).
- Drift: таб `CachedContacts` + миграция v4 с самовосстановлением (PRAGMA-проверка + addColumn в try/catch) — логин и данные сохраняются, сломанные БД чинятся на месте.
- PocketBase скрывает `email` других пользователей (emailVisibility выключен) — подзаголовок контакта/пикера показывается, только если email пришёл; иначе пустая строка не рисуется.
- Realtime-хендлер устойчив: сохранение в кэш по `indexWhere` (не `firstWhere` — не падает на гонке update/delete).
- Проверено на A06 (Wi-Fi): вкладка «Контакты» открывается, пикер показывает Тест 2/Тест 3 (себя исключает), контакт добавляется и виден в списке, тап по контакту открывает чат, FAB «Новый чат» → Тест 3 создаёт чат и сообщение отправляется (✓).
- Про «краш» (диалог «Процесс website.nologs.meshcall2 перестал работать»): процесс не падал — диалог был от убийства старого процесса при `adb install -r`. В `logcat -b crash`/dropbox записей нет, приложение живо и работает.
- Прочее: `dart format` прогнан по всему репо (большая часть диффа — форматирование); тесты 11/11, `flutter analyze` без замечаний.

## Десктоп: Linux и Windows (23.12.2026)

- **Linux**: `flutter build linux --debug|release` → `build/linux/x64/debug/bundle/meshcall2` (self-contained bundle: запускать бинарник из папки bundle). Проверено на Xvfb `:99` (1280×800): вход, восстановление сессии, 2-панельные чаты, звонок PC→телефон end-to-end (аудио+видео VP8 1280×720, UDP).
- UI-адаптив: ширина ≥700 (кWideBreakpoint, `lib/src/responsive.dart`) — NavigationRail + 2-панельные чаты (`/chats/:id` внутри вкладки, `openChatRoute()`); уже — нижняя NavigationBar + полноэкранный push `/chat/:id` (телефонный путь не изменился).
- Звонки на десктопе: `permission_handler` не имеет Linux-реализации — гейт разрешений пропускается (try/catch), публикация медиа best-effort (`_publishSafe`, таймаут 5 с). На Windows гейт работает как на Android.
- Лаги видео на тестовом Xvfb — программный рендер, не баг звонка; на реальном мониторе (`:0`, GPU) плавно.
- **Windows**: exe нельзя скрестить из Linux — сборка только на машине с Windows:
  1. Windows 10/11 x64.
  2. [Visual Studio 2022](https://visualstudio.microsoft.com/downloads/) → workload **«Desktop development with C++»** (в т.ч. Windows SDK).
  3. [Flutter SDK](https://docs.flutter.dev/get-started/install/windows) → распаковать, добавить `flutter\bin` в PATH.
  4. В папке проекта: `flutter doctor` (должен показать ✓ Visual Studio, ✓ Chrome для web не нужен), затем `build_windows.bat` (или вручную `flutter pub get && flutter build windows --release`).
  5. Результат: `build\windows\x64\runner\Release\` — копируется целиком, запуск `meshcall2.exe`.
  - Первая сборка медленная (Gradle/CMake), последующие быстрые. Release-сборка без дебаг-слоёв.

## Голосовые сообщения (23.12.2026)

- PB: в `messages` поля `voice` (file, maxSelect 1, maxSize 10MB) и `voice_sec` (number). View/list-правила наследуют правила чата (`chat.members.id ?= @request.auth.id`) — файл доступен только участникам чата.
- Пакеты: `record ^7.2.0` (запись, aacLc 128kbps mono), `audioplayers ^6.8.1` (воспроизведение по URL), `http` (загрузка multipart).
- Запись: long-press микрофона в чате (≥1 с → отправка, короче → discard). На Android — гейт `RECORD_AUDIO` (в манифесте); на десктопе `record_linux` = parecord+ffmpeg (PulseAudio), `hasPermission` всегда true — гейт пропускается.
- Воспроизведение: `audioplayers`/gstreamer не умеют Authorization-заголовок → URL `…/pb/api/files/messages/<recordId>/<fileName>?token=<pb-token>` (`voiceFileUrl` в `lib/src/pb.dart`). Проверено: файл отдаётся 200 только участникам чата.
- Linux-зависимости для записи/воспроизведения: `pulseaudio-utils`, `ffmpeg`, GStreamer-плагины (базовые + good; для AAC-декодирования нужен `gstreamer1.0-plugins-good`/faad — на тест-машине AAC-декода нет, поэтому на `:99` только UI-проверка).
- record_linux регистрируется dart- registrant'ом (`RecordLinux.registerWith()` — генерируется автоматически, C++-плагин пустая заглушка). Проверено: регистрант пересобран после `pub add`.
- Drift v6: колонки `voiceFile`/`voiceSec` + самовосстановление (PRAGMA + addColumn).
- Проверено на телефоне (A06, test2): запись → отправка → файл на VPS (`voice_sec=1`) → тап play → AudioTrack играет (~1.2 с), UI play/pause.

## In-app обновления без Google Play (23.12.2026)

- Механика: клиент GET `$kPocketBaseUrl/update.json` (манифест `{versionCode, versionName, url, notes}`) → сравнивает versionCode с установленным (PackageInfo) → диалог «Новая версия» → скачивание APK в кэш (`cache/updates/meshcall2-<code>.apk`, прогресс) → передача системному установщику через MethodChannel `meshcall/update` (`installApk`, FileProvider URI `website.nologs.meshcall2.fileprovider`).
- Сервер: `update.json` + APK лежат в `/opt/meshcall/pb_public/` (статика через Traefik `/pb`). Проверка: `curl -s https://ms.nologs.website/pb/update.json`.
- **Нумерация версий — важная ловушка**: `flutter build apk --split-per-abi` добавляет к versionCode из pubspec смещение по ABI (arm64-v8a → +2000). Телефон репортит PackageInfo-версию (напр. pubspec `1.0.3+4` → установлено `2004`). В `update.json` должен быть versionCode, который репортит телефон (2004), иначе «У вас последняя версия» даже при новой сборке. Проверка фактической версии: `aapt2 dump badging <apk> | grep versionCode`.
- Выкладка новой версии:
  1. Bump `pubspec.yaml` (напр. `1.0.4+5`).
  2. `JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64 env -u http_proxy -u https_proxy -u HTTP_PROXY -u HTTPS_PROXY -u ALL_PROXY -u all_proxy flutter build apk --release --split-per-abi` (JDK 17 падает на lint; JDK 21 через apt).
  3. `scp build/app/outputs/flutter-apk/app-arm64-v8a-release.apk` + новый `update.json` на VPS в `/opt/meshcall/pb_public/`, APK переименовать `meshcall2-<version>.apk`, URL в манифесте — `https://ms.nologs.website/pb/meshcall2-<version>.apk`.
- Установка на устройстве: системный установщик требует разрешения «Установить неизвестные приложения» (`REQUEST_INSTALL_PACKAGES` в манифесте). На тест-устройствах выдаётся через `adb shell appops set website.nologs.meshcall2 REQUEST_INSTALL_PACKAGES allow` (на реальных телефонах — системный запрос при первом запуске установщика). Play Protect может показать экран «Рекомендуется проверка приложения» — нормальное поведение для APK вне Play.
- Подпись: до 1.0.3 release собирался debug-ключом; с 1.0.4 — настоящим release-ключом (см. раздел «Release-подпись»). Смена подписи означает, что APK 1.0.4+ **не ставится поверх debug-сборки** — на тестовом телефоне нужно один раз удалить приложение и поставить заново (данные приложения стираются, вход выполняется заново).
- Проверено end-to-end на телефоне (A06, founder): 1.0.2 (2003) → диалог «Новая версия 1.0.3» → скачивание 38MB с прогрессом → системный установщик → установка → 1.0.3 (2004) → сессия founder цела → «Проверить обновления» → «У вас последняя версия (1.0.3)».

## Release-подпись и схема обновлений (23.12.2026)

- **Keystore** (вне репозитория, НЕ коммитить): `~/.config/meshcall-secrets/meshcall2-release.jks`, alias `meshcall2`, RSA 2048, срок 10000 дней. Пароли — `~/.config/meshcall-secrets/meshcall2-release.txt` (chmod 600). **Сделать резервную копию keystore и паролей**: без него новые APK не установятся поверх релизных (Android проверяет подпись), а восстановить ключ нельзя.
- SHA-256 сертификата: `DB:6D:34:31:70:7A:7C:84:21:B8:89:9B:18:30:F7:C0:2D:02:C1:02:00:49:5A:AA:D6:02:B3:A2:AB:23:63:05`.
- **`android/key.properties`** (в `.gitignore`, у каждого сборщика свой):
  ```
  storeFile=/home/potato/.config/meshcall-secrets/meshcall2-release.jks
  storePassword=...
  keyAlias=meshcall2
  keyPassword=...
  ```
  `android/app/build.gradle.kts` читает его в `signingConfigs.release`; без файла release падает обратно на debug-ключ с предупреждением (только для локальной отладки — такой APK не встанет поверх релизного).
- Проверка подписи собранного APK:
  `~/Android/Sdk/build-tools/36.0.0/apksigner verify --print-certs build/app/outputs/flutter-apk/app-arm64-v8a-release.apk`
  (должен показать SHA-256 выше).
- **Выкладка одной командой**: `tool/publish_android.sh "что нового"` — собирает `--release --split-per-abi`, берёт фактический `versionCode` из APK через `aapt2` (1.0.4+5 → 2005 для arm64-v8a), заливает `meshcall2-<versionCode>.apk` и `update.json` в `/opt/meshcall/pb_public/` на VPS. Вручную versionCode не вводить — ловушка +2000.
- Старые APK в `/opt/meshcall/pb_public/` можно хранить для отката (клиент скачивает только версию из `update.json`).

## Production-readiness (23.12.2026)
- Правила PocketBase (через superuser PATCH, проверено поведенчески):
  - `chats.deleteRule` — только члены чата (`members.id ?= @request.auth.id`), раньше любой аутентифицированный мог удалить любой чат.
  - `users.listRule/viewRule` — только `status="active"` и запросивший тоже active; своя запись видна всегда (поллинг pending-статуса). Неаутентифицированные и pending видят 0 пользователей/чатов.
  - `messages.updateRule` — члены чата могут менять только `read`: подмена `author/chat/text/voice/voice_sec` блокируется (`@request.body.X:isset = false`). Чужое сообщение → 404, `read=true` → 200.
  - `calls.createRule` — `callee` обязателен и не равен звонящему.
- Бэкапы: `backups.cron = "0 * * * *"` (каждый час), `cronMaxKeep = 7`; файлы в `/opt/meshcall/pb_data/backups/`. Ручной триггер: `POST /api/backups` (superuser) → 204.
- Rate limits: `rateLimits.enabled = true` (auth 2/3s, create 20/5s, batch 3/1s, API 300/10s).
- PB meta: appName `Meshcall`, appURL `https://ms.nologs.website` (было Acme/localhost).
- `/opt/meshcall/livekit.yml` — права 600 (было 644; содержит API-секрет).
- Автозакрытие зависших звонков: `meshcall-call-expire.timer` (каждую минуту) → `/opt/meshcall/scripts/expire_calls.py`: вызовы `ringing` старше 60s переводятся в `ended` (учётки суперюзера в `/opt/meshcall/pb_admin.env`, права 600, в репозиторий не коммитятся). Проверено: тестовый ringing-звонок закрыт скриптом, статус `ended`; первый автозапуск таймера в журнале.
- Клиент-страховка (`calls_provider.dart`): локальный таймер 60s на ringing (закрывает вызов, если событие `ended` не пришло), `.timeout()` на запрос токена (10s) и `room.connect` (20s), `_loadPending` пропускает ringing старше 60s.

## TURN для LiveKit (23.12.2026)
- DNS: `turn.nologs.website` → `48.102.213.193` (Cloudflare, **DNS only** — оранжевое облако нельзя, оно терминирует TLS и не пропустит TURN).
- Сертификат: `certbot certonly --webroot -w /var/www/html/site -d turn.nologs.website --cert-name turn.nologs.website` (автопродление webroot; deploy-hook `restart-meshcall-livekit.sh` перезапускает LiveKit после продления). Для ACME открыт `80/tcp`; в `/etc/traefik/traefik.yml` убран глобальный `entryPoint`-редирект `web → websecure` (он срабатывал раньше файловых роутеров и не давал отдать челлендж) — редирект остаётся через `redirect-http` в `routing.yml`.
- Traefik (`/etc/traefik/conf.d/meshcall.yml`): HTTP-роут `turn-acme-route` (`Host(turn.nologs.website) && PathPrefix(/.well-known/acme-challenge/)` → nginx `127.0.0.1:8088`) и TCP-роут `turn-tls-route` на `websecure` (`HostSNI(turn.nologs.website)` → `127.0.0.1:5349`, `tls.passthrough: true`, `proxyProtocol.version: 2`). LiveKit рекламирует `turns:<domain>:443` (порт 443 зашит в коде LiveKit), поэтому TURN/TLS идёт на 443 через Traefik.
- LiveKit (`/opt/meshcall/livekit.yml`): `turn.enabled: true`, `domain: turn.nologs.website`, `tls_port: 5349`, `udp_port: 3478`, `cert_file/key_file` — сертификат `turn.nologs.website`, `proxy_protocol: true`, `relay_range 51000–52000`; в compose смонтирован `/etc/letsencrypt:/etc/letsencrypt:ro`.
- UFW: `3478/udp` (TURN UDP), `51000:52000/udp` (TURN relay), `80/tcp` (redirect + ACME); прямой `5349/tcp` закрыт (Traefik ходит на loopback).
- Проверено: LiveKit отдаёт ICE `turn:48.102.213.193:3478?transport=udp` и `turns:turn.nologs.website:443?transport=tcp`; TLS-сертификат на 443/SNI turn валиден; реальные TURN-аллокации успешны и по TLS (443, `mapped` = реальный IP клиента, PROXY protocol работает), и по UDP (3478).

## Аватары и сторис (23.12.2026)

- **Аватары**: поле `users.avatar` (file, maxSize 2MB, jpeg/png/webp, maxSelect 1) — патч через superuser PATCH. Файлы отдаются **публично** (HTTP 200 без токена) → `userFileUrl` в `lib/src/pb.dart` без `?token=`. Загрузка в профиле (Настройки), фолбэк — инициалы; в prefs кэш `auth_avatar`/`auth_id` для офлайна.
- **Сторис**: PB-коллекция `stories` (id `pbc_232317621`): `author` (relation→users, cascadeDelete, required), `file` (maxSize 8MB, jpeg/png/webp), autodate `created`. Правила: view/list — аутентифицированные, create/update/delete — только автор. `storyFileUrl` с `?token=` (как голосовые).
- **Истечение 24 ч**: systemd timer `meshcall-story-expire.timer` (каждую минуту) → `/opt/meshcall/scripts/story_expire.py`; TTL env `MESHCALL_STORY_TTL` (default 86400). Проверено: TTL=0 удалил тестовые записи.
- Клиент: `stories_provider.dart` (загрузка/группировка/seen-ids, `publish`), `widgets/story_bar.dart` (кружки с кольцом прочитано + кнопка «Сторис»), `widgets/stories_viewer.dart` (полноэкранный просмотр, автопереход 5 с, свайп вниз — выход). Seen-ids в prefs `flutter.stories_seen` (не Drift), чистятся при logout; `SeenTick` (Notifier) — перерисовка кольца.
- Загрузка: `image_picker` → `http.MultipartFile.fromBytes` (в этой версии http нет `fromFile`); на десктопе пикер недоступен → snackbar «Выбор изображений недоступен на этом устройстве».
- Проверено на телефоне: аватар-фото в Настройках и в кружке сторис; публикация из галереи («Сторис опубликована», запись на сервере), просмотрщик показывает image.

## Требования регистрации (23.12.2026)

- Логин: `^[A-Za-zА-Яа-яЁё0-9_]{4,32}$` — 24.12 разрешена кириллица (и латиница, и смешанные); серверный min поднят с 3 до 4 (superuser PATCH fields). Пароль: серверный min **6** (было 8 — системное поле `password`).
- Клиент: `validateUsername` (4–32) в `auth_controller.dart`; валидаторы пароля «Минимум 6 символов» на экранах входа и регистрации.
- **Фикс бага**: регистрация не отправляла `passwordConfirm` — PB требует его при создании записи с паролем → 400 `validation_required`, регистрация не работала вообще. Добавлено в `register()` (`auth_controller.dart`).
- Superuser-API через curl: **обязательно** `-H "Content-Type: application/json"` (иначе 400 `validation_required` пустой); `?token=` для superuser игнорируется — только заголовок `Authorization`.
- Новый пользователь: статус пустой/pending → экран «Ожидайте одобрения» с поллингом; одобрение только superuser PATCH `{"status":"active"}`.
- Проверено API: `zxcv`/`aa1234` (4+6) → 201, запись создана и удалена; 3-символьный логин → 400 `validation_min_text_constraint` (min 4).
- **Категоризация ошибок (1.0.7)**: `_messageFor` в `auth_controller.dart` парсит field-ошибки PB (`data: {поле: сообщение|list|map}`, рекурсивно `_flattenError`) в конкретные подсказки: «Этот логин уже занят» / «Логин: минимум 4 символа» / «Пароль: минимум 6 символов» / «Пароли не совпадают» / «Введите имя» / «Неверный логин или пароль» / «Нет связи с сервером».
- **Обновление с экрана входа (1.0.7)**: общий поток в `lib/src/update_flow.dart` (`checkAndUpdate` — диалог+скачивание+установка; `maybeAutoUpdate` — тихая автопроверка, диалог не чаще раза за запуск). Экран входа (`login_screen.dart`): автопроверка при открытии (только Android) + явная ссылка «Проверить обновления» внизу (1.0.7+9 — вместо непонятной тапабельной метки «Версия X»). Вкладка «Настройки» использует тот же поток (`settings_tab.dart` → `checkAndUpdate`).


## Приватность пользователей, группы и история звонков (24.12.2026)

- **Закрытый список пользователей**: `users.listRule = @request.auth.id = "rm0nhq77s1c6qtr"` (только основатель); `viewRule` по-прежнему разрешает active/self/основателя. Миграция `1798130200_users_private_list.js`.
- **Поиск без раскрытия базы**: хук `/opt/meshcall/pb_hooks/main.pb.js`, роут `POST /api/meshcall/find-users` (требует авторизацию). Возвращает только публичные поля `id, name, username, avatar`; совпадение точное — регистронезависимый `username` (с `@` или без) либо нормализованный телефон; поддерживается пакетный `phones` до 5000 номеров для телефонной книги; исключает себя, лимит 200. Без токена — 401. Тест: обычный пользователь `users` list → 0 записей, поиск по `@test1`/`+7 999 000-11-22` → корректный публичный результат.
- **Владелец чата**: поле `chats.owner` (relation → users), миграция `1798130100_chats_owner.js`; createRule требует `owner` отсутствующим/собственным и себя в `members`; updateRule разрешает менять `members` владельцу, основателю или участнику с `can_invite`, обычный участник может только выйти сам. Клиент: создание группы (`ChatsNotifier.createGroup`), приглашение владельцем, `Chat.isGroup` учитывает `owner`/`name`/размер.
- **История звонков**: поле `calls.accepted_at` (date), миграция `1798130300_calls_accepted_at.js`; клиент пишет время ответа при `accepted`, экран «Звонки» читает `calls` с `expand=caller,callee` и realtime-подпиской. Старые вызовы без `accepted_at` показываются без длительности.
- **Регистрация**: `1798130400_users_create_nocaninvite.js` — createRule запрещает выставлять `can_invite=true` (только superuser/основатель), необязательный `phone` разрешён; `pending`/`verified=false` по-прежнему принудительны.
- **Телефонная книга Android**: `MainActivity.kt` канал `meshcall/contacts` (`getContacts`) читает контакты только после выдачи `READ_CONTACTS` (permission_handler), `user_search.dart` отправляет номера в `find-users`. Импорт из телефонной книги доступен на вкладке «Контакты» → «Добавить», можно добавить несколько найденных контактов сразу.
