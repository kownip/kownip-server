.PHONY: build mocks check check-quick vod-corpus vod-check image-check

# vod's test media is not in git. Its tests skip or fail without this variable.
VOD_CORPUS := $(CURDIR)/crates/vod/tests/corpus/files

# The black-box vod suite.
VOD_TEST ?= $(CURDIR)/regression/vod

# Makes a cargo build lint our code too, in the same pass.
LINT := RUSTC_WORKSPACE_WRAPPER="$(CURDIR)/scripts/lint-rustc.sh" CLIPPY_ARGS=-D__CLIPPY_HACKERY__warnings__CLIPPY_HACKERY__

build:
	cargo build --locked --release

# The offline-development stand-ins (./dev offline): the kownip-mocks binary.
mocks:
	cargo build --locked -p kownip-mocks --bin kownip-mocks

# Copies vod's pinned test media from ~/.cache/kownip-vod.
vod-corpus:
	$(MAKE) -C crates/vod/tests corpus-restore editlist-restore

check: vod-corpus
	cargo fmt -- --check
	# Lints and builds everything once (scripts/lint-rustc.sh). `bug-reports` is
	# in the dev images only (not --all-features: that also turns on fuse).
	$(LINT) cargo test --locked --features bug-reports --all-targets --no-run
	VOD_TEST_CORPUS="$(VOD_CORPUS)" $(LINT) cargo test --locked --features bug-reports --tests
	# A release has no bug reports: it must compile without them, and answer 404.
	$(LINT) cargo test --locked --lib bug_reports_tests
	bash scripts/check-vod-boundary.sh
	bash scripts/check-mock-boundary.sh
	bash scripts/check-usenet-boundary.sh
	bash scripts/check-cross-crate-recursion.sh

# The check while you work: only the packages with changes, and the ones that depend on them. `check` is still the gate.
# BASE=<commit> compares with another commit than main.
check-quick:
	@python3 scripts/check-quick.py

# Builds the container image and fails unless its /usr/local/bin holds only
# moss and the entrypoint: no kownip-mocks or other dev binary. Needs a running
# Docker; not part of `check` (a full image build takes long).
IMAGE_CHECK_TAG ?= kownip:image-check
image-check:
	docker build -t $(IMAGE_CHECK_TAG) .
	@found="$$(docker run --rm --entrypoint /bin/ls $(IMAGE_CHECK_TAG) -1 /usr/local/bin | sort | tr '\n' ' ')"; \
	if [ "$$found" != "kownip-entrypoint moss " ]; then \
		echo "image-check: /usr/local/bin holds: $$found(only kownip-entrypoint and moss may be there)" >&2; \
		exit 1; \
	fi; \
	echo "image-check: /usr/local/bin holds only kownip-entrypoint and moss"

# The heavy vod gate: run it for a change under crates/vod, besides `check`.
# With VOD_TEST_POSTGRES_DSN set, vod's database tests also run on Postgres.
vod-check: vod-corpus
	@test -d "$(VOD_TEST)" || { echo "vod-check: no vod suite at $(VOD_TEST); pass VOD_TEST=<path>"; exit 2; }
	$(MAKE) -C crates/vod test-server
	$(MAKE) -C crates/vod/tests check-oracle check-verifier
	BIN="$$(scripts/cargo-target-dir.sh)/release/vod-test-server" && \
		VOD_TEST_SERVER="$$BIN" bash crates/vod/tests/with_server.sh $(MAKE) -C crates/vod/tests check-server
	BIN="$$(scripts/cargo-target-dir.sh)/release/vod-test-server" && cd "$(VOD_TEST)" && \
		uv sync --locked --extra browser && \
		uv run --locked --extra browser pytest regression \
			--vod-src "$(CURDIR)/crates/vod" --vod-bin "$$BIN" --corpus "$(VOD_CORPUS)"
	VOD_TEST_CORPUS="$(VOD_CORPUS)" cargo test -p vod --locked --test consumer
