# Meshcall2 — VPS-стек (задеплоен 22.12.2026)

VPS: `48.102.213.193` (ssh `ms`, порт 4792), домен `ms.nologs.website`.
Старые сервисы (REALITY-роуты Traefik, старый relay на :8787, marzban, bot) НЕ тронуты.

## Сервисы

| Сервис | Версия | Как запускается | Бинд |
|---|---|---|---|
| LiveKit | 1.14.1 | docker compose `/opt/meshcall` (host network), контейнер `meshcall-livekit` | TCP 7880 (сигнал), UDP 11443 (медиа) |
| PocketBase | 0.40.6 | systemd `meshcall-pocketbase`, бинарь `/opt/meshcall/pocketbase` | 127.0.0.1:8090 |

## Наружные точки входа

- **PocketBase API**: `https://ms.nologs.website/pb` — Traefik :443, роутер `meshcall-pb-route` (PathPrefix `/pb`, StripPrefix → 127.0.0.1:8090).
- **LiveKit сигнал**: `wss://ms.nologs.website:11443` (путь `/rtc`) — entrypoint `livekit_ws` :11443 в `traefik.yml` → 127.0.0.1:7880. TCP 10443 занят Traefik (REALITY), поэтому выделен 11443.
- **LiveKit медиа**: UDP 11443 (node_ip 48.102.213.193, mux-режим `rtc.udp_port`).

## Конфиги на VPS

- `/opt/meshcall/livekit.yml` — LiveKit (port 7880, udp_port 11443, node_ip).
- `/opt/meshcall/.env.keys` — LiveKit API key/secret (umask 077; **не коммитить**).
- `/etc/traefik/conf.d/meshcall.yml` — роутеры/middlewares/services meshcall (приоритет 95).
- `/etc/traefik/traefik.yml` — добавлен entrypoint `livekit_ws`; бэкап: `traefik.yml.bak_meshcall_*`.
- `/etc/systemd/system/meshcall-pocketbase.service`.

## Доступы

- PocketBase superuser: `admin@meshcall.local` (пароль — в `~/.config/meshcall-secrets/account_founder_password.txt` на ПК, не в репо).
- LiveKit JWT выдаёт бэкенд (PocketBase hook) — на шаге звонков.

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
- Тестовые пользователи: `test1@meshcall.local`, `test3@meshcall.local`, пароль `TestPass123!`, оба `pending`.