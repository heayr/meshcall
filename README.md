# meshcall (alpha)

P2P-мессенджер с голосовыми звонками: Rust + iced, QUIC-транспорт, Opus-голос.
Без серверов: пиры находят друг друга в локальной сети (broadcast) или через DHT.

> **Это альфа.** Протокол и формат конфига могут меняться, совместимость между
> версиями не гарантируется. Не используйте для чувствительных данных.

## Что умеет

- Личные чаты и групповые чаты по коду, ссылки-приглашения.
- Голосовые звонки: Ring / RingAck / RingEnd, авто-включение микрофона,
  таймаут 30 с (входящий и исходящий), рингтон.
- Профиль (имя, фамилия, телефон) виден пирам.
- Поиск пиров и чатов, переименование и удаление чатов.
- Уведомления: тост + мягкий пинг (только для неоткрытого чата).
- Recovery-код: экспорт/импорт идентичности (Argon2id + ChaCha20-Poly1305).
- Голос идёт **только во время звонка**; без звонка микрофон ничего не вещает.

## Скачать

Готовые сборки — в [Releases](https://github.com/heayr/meshcall/releases):

- Linux: `meshcall_<версия>_amd64.deb` или `meshcall-<версия>-linux-x86_64.tar.gz`
- Windows: `meshcall-<версия>-windows-x86_64.zip` (внутри `meshcall.exe`)
- macOS: `meshcall-<версия>-macos-aarch64.tar.gz` (Apple Silicon),
  `meshcall-<версия>-macos-x86_64.tar.gz` (Intel)

macOS-сборки не подписаны нотаризацией: при первом запуске
`xattr -dr com.apple.quarantine /path/to/meshcall`.

## Запуск

Оба компьютера должны быть в одной сети (или используйте DHT-бутстрап).

```bash
meshcall --name аля
```

Windows: распакуйте zip и запустите `meshcall.exe`.

Позвонить: откройте личный чат (или «Участники» → пир) → 📞 в шапке чата.

### CLI-флаги

| Флаг | Что делает |
|------|-----------|
| `--name <имя>` | отображаемое имя |
| `--port <порт>` | QUIC-порт (по умолчанию 4433) |
| `--discovery-port <порт>` | UDP-порт discovery (по умолчанию 4343) |
| `--no-lan` | не слушать LAN-broadcast |
| `--dht` | включить DHT |
| `--bootstrap <host:port>` | bootstrap-узел DHT |
| `--cli` | headless-режим (stdin/stdout) |

## Конфиг

| ОС | Путь |
|----|------|
| Linux | `$XDG_CONFIG_HOME/meshcall` или `~/.config/meshcall` |
| Windows | `%APPDATA%\meshcall` |
| macOS* | `~/.config/meshcall` |

\* для альфы; в следующих версиях — `~/Library/Application Support`.

В каталоге: `peer.id`, `id.key` (0600), `ca.crt/key`, `node.crt/key`,
`creator.key`, `vouch.key`, `mic_mute.txt`, `nick.txt`, `chatnames.txt`,
`first.txt`/`last.txt`/`phone.txt`.

`MESHCALL_CONFIG_DIR` переопределяет каталог (удобно для тестов).

## Безопасность (честно)

Что есть:

- QUIC + TLS 1.3: трафик между пирами шифруется, сертификаты пиров — trust-on-first-use.
- `peer.id = sha256(ed25519 pubkey)`, приватный ключ на диске с правами 0600.
- Сообщения/звонки принимаются только от личности, привязанной к TLS-сертификату
  соединения (`from == peer_id`); смена личности на соединении рвёт соединение.
- Кадры ограничены 64 КиБ, парсеры не паникуют на мусоре (fuzz-тесты в `mc_protocol`).
- Recovery-код: Argon2id + ChaCha20-Poly1305; импорт пишет только allowlist файлов.

Известные ограничения альфы:

- Нет подписанного `Hello`: на первом контакте возможен «сквоттинг» чужого `peer.id`
  (TOFU привязывает id к сертификату, но не доказывает владение ключом).
- LAN-discovery не аутентифицирован: любой в сети видит анонсы и может ответить.
- Vouch/✅ основателя не имеет корня доверия — галочка информативная, не гарантия.
- Нет защиты от replay на уровне датаграмм (QUIC защищает транспорт, но не логику).
- Не аудировано внешними исследователями. Не для журналистики/активизма.

## Сборка

```bash
# зависимости Linux
sudo apt install libasound2-dev libpulse-dev libpipewire-0.3-dev \
                 libxkbcommon-dev libwayland-dev pkg-config

cargo build --release            # бинарь: target/release/meshcall
cargo test --workspace
```

Кросс-сборка под Windows (GNU):
```bash
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu
```

## Лицензия

Проприетарный проект. Все права защищены (All Rights Reserved).
