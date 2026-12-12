.PHONY: run check

run:
	./scripts/run.sh

check:
	cargo fmt --check
	cargo clippy --workspace --all-targets -- -D warnings
	cargo test --workspace
