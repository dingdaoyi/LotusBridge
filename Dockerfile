# syntax=docker/dockerfile:1
# 单二进制：前端 → Rust → 运行时镜像。python3 给 exec 插件用。
FROM node:22-alpine AS web
WORKDIR /web
COPY web/package.json web/package-lock.json* ./
RUN npm install
COPY web/ ./
RUN npm run build

FROM rust:1-bookworm AS build
WORKDIR /src
# 依赖层缓存：先拷 manifest 做一次假构建
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY --from=web /web/dist ./web/dist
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
