# meshcall-relay — сервер-ретранслятор.
# Сборка: docker build -f crates/relay/Dockerfile -t meshcall-relay .
# (контекст — корень репозитория: нужны crates/protocol и workspace-манифесты)
FROM rust:1-slim AS builder
WORKDIR /src
COPY . .
RUN cargo build --release -p mc_relay

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=builder /src/target/release/meshcall-relay /usr/local/bin/meshcall-relay
# Слушаем только внутри docker-сети: наружу Traefik проксирует :443 → /relay.
EXPOSE 8787
ENTRYPOINT ["meshcall-relay", "0.0.0.0:8787"]