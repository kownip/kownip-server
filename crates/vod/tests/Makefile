# Test harness for vod.
#
#   make corpus-verify check every pin in tests/corpus/files.sha256
#   make corpus-restore copy the pinned files from the corpus cache, verified
#   make corpus-cache  copy this checkout's verified corpus into that cache
#   make corpus        REGENERATE the corpus (local ffmpeg: 5 pins will differ)
#   make oracle        generate ffmpeg reference outputs from the corpus
#   make check-oracle  verify ffmpeg's output   <- proves the VERIFIER works
#   make reference     build the faithful nginx-vod-module image (no MKV input)
#   make reference-mkv build the same image with MKV input ENABLED (oracle for .mkv)
#   make check-reference      run the verifier against the running faithful reference
#   make check-reference-mkv  run it against the MKV-enabled reference
#   make check-url URL=http://host/path/index.m3u8   verify any server (incl. ours)
#   make dump FILE=... print the box/tree structure of an MP4
#   make capture-goldens      re-record manifest goldens (refuses if the reference is stale)
#   make check-grammar        assert the URL filename grammar on the reference
#   make check-goldens        compare the reference against its recorded goldens
#   make record-http / check-http / check-http-mkv   HTTP-semantics suite (H3)
#   make check-differential-a two reference builds must be byte-identical on .mp4 (H4)
#   make selftest             prove the verifier detects injected faults
#   make check-verifier       unit-test the verifier's init-segment gate
#   make ci                   the whole reference-facing gate in one command
#   make ci-server BASE=http://...  ... plus the vod sweep against a running test server
#                             (`make -C crates/vod test-server` builds it)
#   make check-server BASE=http://...   only that sweep (no reference needed)
#   make rust-test            run the cargo tests with the pinned corpus
#   make check-subtitles      assert the served WebVTT manifests and payloads (H2)
#   make check-delivery BASE=http://... ROOT=<dir>   every frame of the files under ROOT arrives once
#   make check-webm           verify WebM timing against the ffmpeg oracle (H1)
#   make check-player         decode oracle/reference/vod streams with ffmpeg (H5)
#   make check-real           the real-world 1-min fixture (1080p, 2x FLAC, MKV)
#   make scoreboard           how good is the port right now, on the L0-L5 ladder (H6)
#   make check-transcode      transcode tests (the real-ffmpeg TG gates are a TODO.md item)
#   make check-transcode-hw HW=<backend>   B8 gate: the real-backend probe with a hardware backend forced (fails if absent)
#   make record-parity / check-parity   every request shape vs the reference (128 probes)
#   make clean

SHELL      := /bin/bash
HERE       := $(shell cd $(dir $(lastword $(MAKEFILE_LIST))) && pwd)
CORPUS     := $(HERE)/corpus/files
VOD_CORPUS_CACHE ?= $(HOME)/.cache/kownip-vod/corpus
CORPUS_SCRIPT := $(HERE)/corpus/corpus_cache.sh
ORACLE     := $(HERE)/oracle/ffmpeg
PORT       ?= 18080
HWTIMEOUT  ?= 20m
REF_PORT   ?= 8001
REF_MKV_PORT ?= 8002
PYTHON     ?= python3

MEDIA := avc_aac avc_aac_faststart avc_aac_allkey avc_aac_negcts avc_aac_vfr \
         avc_aac_2audio hevc_aac avc_ac3 vp9_opus avc_flac tiny_3s

.PHONY: help corpus corpus-verify corpus-restore corpus-cache \
        oracle serve serve-if-needed stop-serve dump clean \
        check-oracle check-url check-grammar check-goldens check-goldens-editlist editlist-verify editlist-restore check-webm \
        check-delivery check-subtitles check-subtitles-server check-player check-player-url check-real check-verifier \
        capture-goldens selftest \
        check-differential-a check-differential-ref-vs-ffmpeg \
        record-http check-http check-http-mkv \
        reference reference-mkv check-reference check-reference-mkv \
        ci ci-guard ci-server check-server rust-test check-transcode check-transcode-hw \
        scoreboard scoreboard-json scoreboard-baseline

help:
	@sed -n '3,33p' $(lastword $(MAKEFILE_LIST)) | sed 's/^# //'

# The pinned bytes in tests/corpus/files.sha256 ARE the corpus: ffmpeg does not
# reproduce them (see docs/backlog.md, "The corpus is not reproducible"). These
# three targets move and check those bytes; tests/corpus/corpus_cache.sh does
# the work and verifies every hash before a file is copied in either direction.
corpus-verify:
	@VOD_CORPUS_CACHE="$(VOD_CORPUS_CACHE)" bash $(CORPUS_SCRIPT) verify

corpus-restore:
	@VOD_CORPUS_CACHE="$(VOD_CORPUS_CACHE)" bash $(CORPUS_SCRIPT) restore

corpus-cache:
	@VOD_CORPUS_CACHE="$(VOD_CORPUS_CACHE)" bash $(CORPUS_SCRIPT) cache

# Explicit regeneration only. make_corpus.sh overwrites the files it writes, so
# this warning must stay in front of it - the output is NOT the pinned corpus.
corpus:
	@echo "WARNING: make corpus REGENERATES tests/corpus/files with the local ffmpeg."
	@echo "         These five pins will NOT match afterwards:"
	@echo "           avc_aac.mkv avc_aac_nocues.mkv avc_flac.mkv vp9_opus.mkv vp9_opus.mp4"
	@echo "         bunny_qt.mov is not generated at all; it is user-supplied."
	@echo "         To return to the pinned corpus: make -C tests corpus-restore"
	@bash $(HERE)/corpus/make_corpus.sh $(CORPUS)

oracle:
	@bash $(HERE)/corpus/make_oracle.sh $(CORPUS) $(ORACLE)

# Static file server for the oracle outputs. Only used by check-oracle.
serve:
	@cd $(ORACLE) && $(PYTHON) -m http.server $(PORT) --bind 127.0.0.1 >/dev/null 2>&1 & \
	 echo $$! > /tmp/vod-oracle-server.pid
	@sleep 1
	@echo "serving $(ORACLE) on http://127.0.0.1:$(PORT)"

stop-serve:
	@[ -f /tmp/vod-oracle-server.pid ] && kill `cat /tmp/vod-oracle-server.pid` 2>/dev/null; \
	 rm -f /tmp/vod-oracle-server.pid

# The important one: our verifier, our ffmpeg oracle. Any failure here means the
# verifier (or ffmpeg) is broken, not the server under test.
check-oracle: oracle
	@# the oracle is only meaningful if it was generated from the current corpus
	@stale=$$(find $(CORPUS) -newer $(ORACLE) -name '*.mp4' -o -newer $(ORACLE) -name '*.mkv' 2>/dev/null | head -3); \
	 if [ -n "$$stale" ]; then echo "note: oracle regenerated from the current corpus"; fi
	@# NOTE: pass the DIRECTORY, not the URL. run_checks' http mode crawls the
	@# server root for href="...m3u8|.mpd" links, and python's http.server lists
	@# only the top-level fixture directories there, so URL mode found nothing and
	@# this target failed silently for as long as it has existed. The local walk
	@# finds the same files and needs no server.
	@bash $(HERE)/run_checks.sh $(ORACLE)

# Capture the manifest/init goldens. Refuses to run if the reference's metadata
# cache may be older than the corpus (it caches by path with no mtime check).
capture-goldens:
	@python3 $(HERE)/tools/check_freshness.py --quiet || \
	 (echo "refusing to capture: restart the reference container first"; exit 2)
	@bash $(HERE)/capture_goldens.sh

# Byte-differential runner (harness gap H4). The positive control compares the
# two reference containers on .mp4 inputs (they differ only by ENABLE_MKV), so
# every artifact must be identical - a self-test that needs no vod server.
check-differential-a:
	@bash $(HERE)/differential/run.sh positive

# Reference vs the ffmpeg oracle: expected to REPORT differences (different
# implementations). Run it to characterise how the two differ, and later against
# the vod server with --a reference --b go.
check-differential-ref-vs-ffmpeg:
	@python3 $(HERE)/differential/compare_servers.py \
		--a http://127.0.0.1:$(REF_PORT) --b http://127.0.0.1:$(PORT) \
		--url-template-b '{base}/{file}/{proto_path}/{manifest}' \
		--proto-path-b 'hls=ts hlsfmp4=fmp4 dash=dash' \
		--fixtures 'avc_aac.mp4,hevc_aac.mp4' --protocols 'hls,hlsfmp4,dash' || true

# H3: HTTP semantics. Goldens recorded from the reference; the same suite gates
# any server via --base (the vod server once T8 lands). Includes Range-as-slice
# checks, HEAD, conditional requests, 404/400/405/416 and traversal refusal.
record-http:
	@python3 $(HERE)/http_semantics/record.py --base http://127.0.0.1:$(REF_PORT)

check-http:
	@python3 $(HERE)/http_semantics/verify_http.py --base http://127.0.0.1:$(REF_PORT)

check-http-mkv:
	@python3 $(HERE)/http_semantics/verify_http.py --base http://127.0.0.1:$(REF_MKV_PORT)

check-grammar:
	@python3 $(HERE)/verifier/verify_grammar.py "http://127.0.0.1:$(REF_PORT)/local/hls/content/avc_aac.mp4/index.m3u8"

check-goldens:
	@python3 $(HERE)/tools/check_freshness.py --quiet || \
	 (echo "restart the reference container first"; exit 2)
	@python3 $(HERE)/verifier/verify_goldens.py http://127.0.0.1:$(REF_PORT) $(HERE)/goldens/reference

# Edit-list goldens: captured from a second reference build that honours MP4
# edit lists (vod_ignore_edit_list off):
#   docker build -f tests/reference/Dockerfile --build-arg IGNORE_EDIT_LIST=0 -t vod-reference-editlist .
#   docker run -d --name vod-ref-editlist -p 8003:8001 \
#     -v $PWD/tests/corpus/editlist/nonzero_start.mp4:/web/content/nonzero_start.mp4:ro \
#     -v $PWD/tests/corpus/editlist/editlist.mp4:/web/content/editlist.mp4:ro vod-reference-editlist
#   REF_BASE=http://127.0.0.1:8003 CORPUS=<dir with corpus mp4s + tests/corpus/editlist/*.mp4> \
#     EXTS=mp4 NO_DURATION_CHECK=1 GOLDENS=$PWD/tests/goldens/editlist bash tests/capture_goldens.sh
# The fixtures come from regression/harness/timeline.py (make_timeline_fixtures in
# the vod-test repo); ffmpeg does not reproduce them, so files.sha256 pins them.
EDITLIST_DIR := $(HERE)/corpus/editlist
editlist-verify:
	@cd $(EDITLIST_DIR) && shasum -a 256 -c files.sha256

editlist-restore:
	@cd $(EDITLIST_DIR) && for f in $$(awk '{print $$2}' files.sha256); do \
		[ -f $$f ] || cp "$(HOME)/.cache/kownip-vod/editlist/$$f" $$f; done
	@$(MAKE) --no-print-directory editlist-verify

# vod (edit lists honoured, the default) against the edit-list goldens. Pass
# BASE=http://127.0.0.1:<port> of a vod-test-server started with -root over the corpus MP4s
# plus tests/corpus/editlist. Timestamps may differ from the reference by one
# constant per track (--timing-tolerant); samples must be identical. Known
# failures: hevc_aac.mp4 (also fails the old goldens).
check-goldens-editlist:
	@test -n "$(BASE)" || { echo "check-goldens-editlist: pass BASE=http://127.0.0.1:<port> (a running vod-test-server)"; exit 2; }
	@python3 $(HERE)/verifier/verify_goldens.py --timing-tolerant $(BASE) $(HERE)/goldens/editlist/reference

selftest:
	@bash $(HERE)/selftest/run.sh

# Unit tests for the verifier itself: an advertised init that is missing, errors
# or is not a usable ISO-BMFF init must fail the verdict (backlog D), and the
# cross-fragment PTS check must see a lost frame but accept an open GOP.
check-verifier:
	@$(PYTHON) $(HERE)/verifier/test_init_gate.py
	@$(PYTHON) $(HERE)/verifier/test_pts_continuity.py

# BASE is a vod-test-server with -root ROOT. With -mkv-cues-min-size 1 it also
# serves small MKV files through their Cues, as it serves large ones.
check-delivery:
	@test -n "$(BASE)" -a -n "$(ROOT)" || (echo "usage: make check-delivery BASE=http://host ROOT=dir"; exit 2)
	@$(PYTHON) $(HERE)/tools/check_delivery.py --base "$(BASE)" --root "$(ROOT)"

check-url:
	@test -n "$(URL)" || (echo "usage: make check-url URL=http://host/index.m3u8"; exit 2)
	@bash $(HERE)/run_checks.sh $(URL_BASE) $(URL)

# ---------------------------------------------------------------------------
# The two reference variants.
#
#   reference      faithful to upstream: Matroska input DISABLED
#   reference-mkv  same code with media_formats[] uncommented, so .mkv sources
#                  are read. This is the oracle for our own MKV reader.
#
# Build the corpus first (the image bakes it in at build time) and keep it
# pinned: both targets depend on corpus-verify, never on corpus, so building an
# image cannot regenerate (and silently change) the media under the goldens.
# ---------------------------------------------------------------------------
reference: corpus-verify
	docker build -f $(HERE)/reference/Dockerfile -t vod-reference $(HERE)/..
	@echo "run:  docker run -d --name vod-ref -p $(REF_PORT):8001 vod-reference"

reference-mkv: corpus-verify
	docker build -f $(HERE)/reference/Dockerfile --build-arg ENABLE_MKV=1 \
		-t vod-reference-mkv $(HERE)/..
	@echo "run:  docker run -d --name vod-ref-mkv -p $(REF_MKV_PORT):8001 vod-reference-mkv"

check-reference:
	BASE=http://127.0.0.1:$(REF_PORT) bash $(HERE)/run_reference.sh

check-reference-mkv:
	REFERENCE_MKV=1 KNOWN_REFERENCE_DEFECTS=1 BASE=http://127.0.0.1:$(REF_MKV_PORT) \
		bash $(HERE)/run_reference.sh

# ---------------------------------------------------------------------------
# CI
#
# `make ci` is the reference-facing gate: every check that can be run without
# the vod server, in dependency order. It requires the two oracle containers
# (they ARE the specification), and the guard below refuses to run - with an
# actionable message - rather than reporting failures that only mean "no
# container". Deliberately NOT part of ci: the golden comparison against the vod
# server stays a visible, explained result, never a green lie.
#
# `make ci-server BASE=http://127.0.0.1:<port>` adds the gates of vod itself,
# against a running vod-test-server (`make -C crates/vod test-server` builds it
# into release/ of cargo's target folder; start it with -ignore-edit-list): the
# fixture sweep with the known-reference-defect list enabled, plus two grammar
# checks. That is the acceptance gate for the port itself.
# ---------------------------------------------------------------------------
ci: corpus-verify ci-guard check-oracle check-goldens check-grammar check-http     check-reference check-reference-mkv check-differential-a selftest check-verifier rust-test
	@echo "ci: all reference-facing gates passed"

ci-guard:
	@for p in $(REF_PORT) $(REF_MKV_PORT); do \
		curl -sf -o /dev/null --max-time 3 \
			"http://127.0.0.1:$$p/local/hls/content/tiny_3s.mp4/index.m3u8" || { \
			echo "ci: no reference reachable on :$$p"; \
			echo "    build and start them first (tests/README.md):"; \
			echo "      make reference && docker run -d --name vod-ref -p $(REF_PORT):8001 vod-reference"; \
			echo "      make reference-mkv && docker run -d --name vod-ref-mkv -p $(REF_MKV_PORT):8001 vod-reference-mkv"; \
			exit 2; }; \
	done

ci-server: ci check-server

check-server:
	@test -n "$(BASE)" || { echo "check-server: pass BASE=http://127.0.0.1:<port> (a running vod-test-server)"; exit 2; }
	@# No KNOWN_REFERENCE_DEFECTS here: that flag buckets the REFERENCE's defects.
	@# vod is expected to PASS them, so any failure must stay a failure.
	@REFERENCE_MKV=1 BASE=$(BASE) bash $(HERE)/run_reference.sh
	@python3 $(HERE)/verifier/verify_grammar.py "$(BASE)/local/hls/content/avc_aac.mp4/index.m3u8"
	@python3 $(HERE)/verifier/verify_grammar.py "$(BASE)/local/dash/content/avc_aac.mp4/manifest.mpd"
	@echo "check-server: vod-server gates passed"

rust-test:
	@cd $(HERE)/.. && VOD_TEST_CORPUS=$(CORPUS) cargo test -p vod --locked

# Transcode tests with a real ffmpeg on PATH. This target fails, and does not
# skip, when ffmpeg is missing. The Go end-to-end gates TG2-TG11 were removed
# with the Go code (git tag `go-final`); porting them is a TODO.md item.
check-transcode:
	@command -v ffmpeg >/dev/null 2>&1 && command -v ffprobe >/dev/null 2>&1 || { \
		echo "check-transcode: ffmpeg and ffprobe must be on PATH; this gate does not skip"; exit 2; }
	@cd $(HERE)/.. && VOD_TEST_CORPUS=$(CORPUS) cargo test -p vod --locked transcode

# B8 hardware gate: the real-backend probe with HW=<backend> forced. The run
# fails, and does not skip, when the backend is missing or fails its probe.
check-transcode-hw:
	@test -n "$(HW)" || { echo "check-transcode-hw: set HW=<backend>, e.g. HW=videotoolbox"; exit 2; }
	@command -v ffmpeg >/dev/null 2>&1 && command -v ffprobe >/dev/null 2>&1 || { \
		echo "check-transcode-hw: ffmpeg and ffprobe must be on PATH; this gate does not skip"; exit 2; }
	@cd $(HERE)/.. && VOD_HW=$(HW) cargo test -p vod --locked test_real_backend -- --nocapture

# Subtitles (harness gap H2). The reference serves subtitles as SIDE-FILE assets:
# a .vtt is segmentable like media (index.m3u8 with .vtt segments, and a DASH
# Text adaptation set pointing at a whole-file sub-.vtt). The Go server returns
# 404 for the TTML (smpte-tt) requests; see TODO.md.
check-subtitles:
	@python3 $(HERE)/verifier/verify_subtitles.py --base http://127.0.0.1:$(REF_PORT)

check-subtitles-server:
	@test -n "$(BASE)" || { echo "check-subtitles-server: pass BASE=http://127.0.0.1:<port> (a running vod-test-server)"; exit 2; }
	@python3 $(HERE)/verifier/verify_subtitles.py --base $(BASE)

# The oracle's static file server is needed by check-webm and check-player (they
# fetch manifests over HTTP). Start it once if nothing answers on the port.
serve-if-needed:
	@curl -sf -o /dev/null --max-time 2 "http://127.0.0.1:$(PORT)/" || $(MAKE) --no-print-directory serve

# H1: WebM timing, with the ffmpeg oracle as ground truth (both VP9/Opus
# fixtures; the oracle is the generator, so a failure here means the parser is
# wrong, not ffmpeg).
check-webm:
	@python3 $(HERE)/verifier/verify_timing.py "http://127.0.0.1:$(PORT)/vp9_opus.mp4/dash/manifest.mpd" --max-segments 8
	@python3 $(HERE)/verifier/verify_timing.py "http://127.0.0.1:$(PORT)/vp9_opus.mkv/dash/manifest.mpd" --max-segments 8

# H5: decode every stream with ffmpeg (the player), frame-account against the
# source, and check A/V sync. Builds vod-test-server and runs it on its own port.
check-player:
	@bash $(HERE)/player/run.sh

# Real-world fixture (opt-in): 277 MB, user-supplied, not baked into the
# reference images. See tests/corpus/make_real_fixture.sh.
check-real:
	@bash $(HERE)/real/run.sh

check-player-url:
	@test -n "$(URL)" || { echo "usage: make check-player-url URL=http://host/index.m3u8"; exit 2; }
	@python3 $(HERE)/player/validate_playback.py "$(URL)"

# H6: the scoreboard. GO_BASE must point at a running vod-test-server; without one the
# vod rows report UNMEASURED (never a silent pass).
GO_BASE ?= http://127.0.0.1:8080
scoreboard:
	@python3 $(HERE)/progress.py --go-base $(GO_BASE)

scoreboard-json:
	@python3 $(HERE)/progress.py --go-base $(GO_BASE) --json $(HERE)/progress/report.json

scoreboard-baseline:
	@python3 $(HERE)/progress.py --go-base $(GO_BASE) --update-baseline

# Functional parity audit (not part of `ci`: it gates the PORT, and it is expected
# to report the open gaps listed in docs/backlog.md section A until they close).
record-parity:
	@python3 $(HERE)/parity/probe_matrix.py record --base http://127.0.0.1:$(REF_PORT)

# The reference runs vod_ignore_edit_list on, so start the vod under test with
# -ignore-edit-list for a like-for-like comparison (same for ci-server).
check-parity:
	@test -n "$(BASE)" || { echo "check-parity: pass BASE=http://127.0.0.1:<port> (a running vod-test-server)"; exit 2; }
	@python3 $(HERE)/parity/probe_matrix.py compare --base $(BASE) \
		--golden $(HERE)/parity/goldens/reference.json

dump:
	@$(PYTHON) $(HERE)/tools/mp4dump.py $(FILE)

clean:
	rm -rf $(ORACLE) $(HERE)/reports