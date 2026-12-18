set shell := ["bash", "-euo", "pipefail", "-c"]

build:
    cargo build --workspace

check:
    cargo clippy --workspace --all-targets -- -D warnings

test:
    cargo test --workspace

test-core:
    cargo test -p vh-core -p vh-ledger -p vh-vault -p vh-media -p vh-herdr -p vh-mcp -p vh-cli -p vh-codefilm

doctor:
    cargo run -p vh-cli --bin clipnic -- doctor

run-app:
    cargo run -p vh-app --bin clipnic-app

fmt:
    cargo fmt --all

fmt-check:
    cargo fmt --all -- --check
