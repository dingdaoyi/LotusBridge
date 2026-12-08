.PHONY: web build release run dev test check fmt clean docker

web:
	cd web && npm install && npm run build

build:
	cargo build

release: web
	cargo build --release

run:
	cargo run

# 后端只跑 API；前端用 `cd web && npm run dev`（vite 代理 /api → :8000）
dev:
	cargo run --no-default-features

test:
	cargo test --workspace

check:
	cargo fmt --all -- --check
	cargo clippy --workspace --all-targets -- -D warnings
	cargo test --workspace

fmt:
	cargo fmt --all

docker:
	docker buildx build --platform linux/amd64,linux/arm64 -t dingdaoyi/lotus-bridge:latest --push .

clean:
	cargo clean
	rm -rf web/dist web/node_modules
