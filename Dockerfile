# syntax=docker/dockerfile:1
# 单二进制：Leptos(WASM) 前端 → Rust 后端内嵌 → 运行时镜像。整条链路只有 cargo，没有 Node。
# python3 给 exec 插件用。
FROM rust:1-bookworm AS web
RUN cargo install trunk
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cd crates/web && trunk build --release

FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
COPY --from=web /src/web/dist ./web/dist
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release -p lotus-bridge && cp target/release/lotus-bridge /lotus-bridge

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates python3 && rm -rf /var/lib/apt/lists/*
COPY --from=build /lotus-bridge /usr/local/bin/lotus-bridge
COPY plugins /opt/lotus/plugins
COPY lotus.toml /etc/lotus/lotus.toml
VOLUME /data
WORKDIR /data
EXPOSE 8000
ENV LOTUS_CONFIG=/etc/lotus/lotus.toml \
    LOTUS_DB=/data/lotus.db \
    LOTUS_LOG_LEVEL=info
ENTRYPOINT ["lotus-bridge"]
