.PHONY: run open reopen check

run:
	./scripts/run.sh reopen

# Launch the last successfully built apix.app without rebuilding.
open:
	./scripts/run.sh open

# Close the running app, rebuild the current source, and launch the new bundle.
reopen:
	./scripts/run.sh reopen

check:
	cargo fmt --check -p apix -p apix-core -p apix-curl -p apix-http -p apix-format -p apix-store -p apix-postman
	cargo clippy --workspace --all-targets -- -D warnings
	cargo test --workspace
