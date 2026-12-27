# Meshcall

Мессенджер с видеозвонками на Flutter (Android, Windows, macOS, Linux) и
бэкендом PocketBase + LiveKit. Регистрация по логину (кириллица и латиница),
подтверждение аккаунта основателем, личные и групповые чаты, голосовые
сообщения, видеозвонки, автообновление приложения (Android и desktop).

## Возможности

- **Аккаунты**: вход по логину/паролю, регистрация (логин 4–32 символа:
  буквы рус/англ, цифры, `_`; необязательный телефон для поиска по номеру),
  ручное одобрение заявок основателем.
- **Чаты**: личные и групповые, текст и голосовые сообщения, офлайн-кэш
  (Drift/SQLite), авто-повтор недоставленных сообщений (каждые 10 с, пока
  есть сеть), realtime через PocketBase.
- **Управление чатами**: создать личный чат или группу (сразу с людьми либо
  пустую, добавив участников позже кнопкой «Пригласить»; создатель группы —
  её владелец), переименовать и покинуть групповой чат, удалить чат,
  удалить своё сообщение (долгое нажатие). Участников может приглашать
  владелец группы, основатель или `can_invite`.
- **Приватность и поиск**: общий список пользователей закрыт. Поиск — только
  по точному логину (`@username`) или полному номеру телефона через
  серверный роут `/api/meshcall/find-users`; в контактах — импорт из
  телефонной книги Android (разрешение `READ_CONTACTS`, номера сверяются
  на сервере пакетно, без раскрытия чужих данных).
- **Звонки**: LiveKit (аудио/видео), пуши FCM (Android). Вкладка «Звонки» —
  история вызовов (входящие/исходящие/пропущенные, длительность, время,
  переход в чат или перезвон); продолжительность пишется в `accepted_at`.
  При выключенной камере показывается заглушка (аватар), а не замерший кадр;
  микрофон публикуется с проверкой и повтором (Windows: устройство освобождается
  полностью перед новым звонком).
- **Настройки**: профиль (имя, телефон, аватар), тема (системная/светлая/
  тёмная), проверка обновлений. «Камера и звук» — выбор микрофона, камеры и
  динамика, а также «начинать звонок с выключенной камерой/микрофоном».
- **Обновления**: Android — постоянная ссылка `meshcall2.apk` по `update.json`;
  desktop — архивы GitHub Releases (`desktop-v<версия>`) + `.deb` для
  Ubuntu/Debian; после входа показывается попап о новой версии.

## Структура

```
lib/
  main.dart                 точка входа, тема, роутер
  src/
    auth_controller.dart    вход/регистрация/сессия, константы и валидация
    chats_provider.dart     список чатов, сообщения, ретраи, realtime
    models.dart             Chat/Message/Contact/UserOption и валидаторы
    calls_provider.dart     звонки LiveKit (устройства, освобождение комнаты)
    media_settings.dart     настройки камеры/звука (SharedPreferences)
    call_history_provider.dart  история звонков (calls + realtime)
    user_search.dart        приватный поиск и телефонная книга Android
    db/                     офлайн-кэш (Drift)
    screens/                экраны: чаты, чат, контакты, звонки, настройки,
                            панель основателя
    widgets/                аватар, выбор пользователей, сторис
  theme.dart                темы Material 3 + провайдер темы
tool/
  publish_android.sh        сборка APK и публикация update.json (Android)
  publish_desktop_ci.sh     публикация desktop-архивов из GitHub Release
  build_deb.sh              сборка .deb (Ubuntu/Debian)
test/                       unit/widget-тесты
.github/workflows/          CI: check (analyze+test) и сборка desktop + release
```

Миграции и правила PocketBase живут на сервере (см. [DEPLOY.md](DEPLOY.md)).

## Быстрый старт

Требуется Flutter (stable), JDK 21 и Android SDK для Android-сборки.

```bash
flutter pub get
flutter analyze
flutter test
flutter run                 # устройство/эмулятор по умолчанию
```

Версия приложения задаётся в `pubspec.yaml` (`version: X.Y.Z+N`). Для Android
`versionCode` после `--split-per-abi` = `N + 2000`; скрипт
`tool/publish_android.sh` сам читает фактический код из APK и пишет в
`update.json`.

## Тесты и CI

- `flutter analyze` — без предупреждений.
- `flutter test` — модели (`Chat`, `Contact`, `CallHistoryEntry`), валидаторы
  логина/названия/телефона, приватный поиск (`canSearchUsers`,
  `UserOption.fromJson`), тема, экраны входа/регистрации
  (`test/models_test.dart`, `test/features_test.dart`,
  `test/widget_test.dart`).
- Workflow `.github/workflows/build_desktop.yml` на push в `meshcall2`:
  джоба `check` (analyze + test), затем сборки linux/Windows/macOS, `.deb`,
  и release-джоба создаёт GitHub Release `desktop-v<версия>` с архивами и
  `.deb`. Релиз не публикуется, если `check` или любая платформа упала.

## Релиз

1. Поднять версию в `pubspec.yaml`.
2. `tool/publish_android.sh "заметки"` — APK на постоянную ссылку
   `meshcall2.apk`, поля Android в `update.json`.
3. Push в `meshcall2` — CI соберёт desktop и создаст Release.
4. `tool/publish_desktop_ci.sh <версия> "заметки"` — разложить desktop-архивы
   на VPS и обновить `platforms` в `update.json`.

Подробная серверная часть (PocketBase, правила, LiveKit, миграции, `.deb`,
восстановление) — в [DEPLOY.md](DEPLOY.md).
