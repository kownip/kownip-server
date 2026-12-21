.PHONY: test-server rust-check

HERE := $(abspath $(dir $(lastword $(MAKEFILE_LIST))))
RUST_TEST_CORPUS := $(HERE)/tests/corpus/files

# Builds release/vod-test-server in cargo's target folder (<workspace>/scripts/cargo-target-dir.sh prints it).
test-server:
	cargo build -p vod --locked --release --features test-server --bin vod-test-server

# The Rust gate. The pinned corpus is an explicit prerequisite; nothing in this
# target generates fixture bytes.
rust-check:
	@make -C tests corpus-verify
	cargo fmt -p vod -- --check
	cargo clippy -p vod --locked --all-targets -- -D warnings
	VOD_TEST_CORPUS="$(RUST_TEST_CORPUS)" cargo test -p vod --locked
