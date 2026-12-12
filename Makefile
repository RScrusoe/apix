.PHONY: run check

run:
	./scripts/run.sh

check:
	cargo fmt --check -p apix -p apix-core -p apix-curl -p apix-http -p apix-format -p apix-store -p apix-postman
	cargo clippy --workspace --all-targets -- -D warnings
	cargo test --workspace
