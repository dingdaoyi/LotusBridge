.PHONY: web build release run dev test check fmt clean docker

# 前端 → web/dist（Leptos → WASM）。需要一次：cargo install trunk && rustup target add wasm32-unknown-unknown
web:
	cd crates/web && trunk build --release

build:
	cargo build

release: web
	cargo build --release

run:
	cargo run

# 后端只跑 API；前端另开终端 `cd crates/web && trunk serve` → http://localhost:8080（/api 代理到 8000）
dev:
	cargo run -p lotus-bridge --no-default-features

test:
	cargo test --workspace

check:
	cargo fmt --all -- --check
	cargo clippy --workspace --all-targets -- -D warnings
	cargo clippy -p lotus-web --target wasm32-unknown-unknown -- -D warnings
	cargo test --workspace

fmt:
	cargo fmt --all

docker:
	docker buildx build --platform linux/amd64,linux/arm64 -t dingdaoyi/lotus-bridge:latest --push .

clean:
	cargo clean
	rm -rf web/dist
