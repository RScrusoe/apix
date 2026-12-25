.PHONY: run open reopen package check

run:
	./scripts/run.sh reopen

# Launch the last successfully built apix.app without rebuilding.
open:
	./scripts/run.sh open

# Close the running app, rebuild the current source, and launch the new bundle.
reopen:
	./scripts/run.sh reopen

# Build and zip a release bundle without touching the running app.
package:
	./scripts/run.sh package

check:
	cargo fmt --check -p apix -p apix-core -p apix-curl -p apix-http -p apix-format -p apix-store -p apix-postman
	cargo clippy --workspace --all-targets -- -D warnings
	cargo test --workspace
