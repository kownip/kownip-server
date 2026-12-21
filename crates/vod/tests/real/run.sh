#!/usr/bin/env bash
#
# Real-world fixture check (opt-in): a 60 s cut of a 1080p H.264 + 2x FLAC
# Matroska file, served through every protocol.
#
#   bash tests/real/run.sh                 # builds and starts its own server
#   BASE=http://127.0.0.1:8080 bash tests/real/run.sh
#   STRICT=1 bash tests/real/run.sh        # known defects fail too
#
# Why this fixture is not in the reference sweeps: the reference images bake
# tests/corpus/files at build time, and a `.mkv`'s ground truth is the ffmpeg
# oracle, not the reference (which cannot read Matroska at all in its shipped
# build). See tests/corpus/make_real_fixture.sh for provenance and hashes.
#
# Expected result, measured on 2026-10-20 after A4/A5/A6 were fixed:
#   hls (TS)          video 200, FLAC carried as 0x15 (the reference's mapping)
#   hlsfmp4           init 200 + segments 200, both tracks, decodes
#   dash              video 200, FLAC outside the DASH mask, fragments decode
#
# This script no longer tolerates any known defect. If one regresses, it fails.
set -uo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
# Where cargo builds: the workspace (two levels above this crate) asks cargo, never assumes ./target.
TARGET="$("$ROOT/../../scripts/cargo-target-dir.sh")" || { echo "cannot ask cargo for its target folder" >&2; exit 2; }
PORT="${VOD_PORT:-18093}"
BASE="${BASE:-http://127.0.0.1:$PORT}"
STRICT="${STRICT:-0}"
FIXTURE="real_world_1min.mkv"
MEDIA="$ROOT/tests/corpus/real/$FIXTURE"
EXPECT_BYTES=290355635

pass=0; known=0; fail=0
declare -a FAILED

ok()   { pass=$((pass + 1));  printf '  PASS  %s\n' "$1"; }
note() { known=$((known + 1)); printf '  KNOWN %s\n' "$1"; }
bad()  { fail=$((fail + 1)); FAILED+=("$1"); printf '  FAIL  %s\n' "$1"; }

TMPBODY="$(mktemp)"
probe() { # url -> status; body in TMPBODY
  curl -s -o "$TMPBODY" -w '%{http_code}' "$1"
}

cleanup() {
  rm -f "$TMPBODY"
  if [ "${STARTED:-0}" = 1 ]; then
    kill "${PID:-0}" 2>/dev/null
    rm -rf "${GOBIN_DIR:-}"
  fi
}
trap cleanup EXIT

# ---------------------------------------------------------------- fixture
if [ ! -f "$MEDIA" ]; then
  echo "real: fixture missing: $MEDIA" >&2
  echo "      build it with: bash tests/corpus/make_real_fixture.sh" >&2
  exit 2
fi
actual="$(wc -c < "$MEDIA" | tr -d ' ')"
if [ "$actual" = "$EXPECT_BYTES" ]; then
  ok "fixture size matches the pin ($EXPECT_BYTES bytes)"
else
  bad "fixture size $actual != pinned $EXPECT_BYTES (regenerate it; see make_real_fixture.sh)"
fi

# ---------------------------------------------------------------- server
STARTED=0
if ! curl -sf -o /dev/null --max-time 2 "$BASE/local/hls/content/$FIXTURE/master.m3u8"; then
  echo "building the vod server..."
  GOBIN="$TARGET/release/vod-test-server"
  if ! (cd "$ROOT" && cargo build -p vod --release --locked --features test-server --bin vod-test-server); then
    echo "real: cargo build failed" >&2
    exit 2
  fi
  "$GOBIN" -root "$ROOT/tests/corpus/real" -listen "127.0.0.1:$PORT" -ignore-edit-list >/tmp/vod-real-run.log 2>&1 &
  PID=$!
  STARTED=1
  for _ in $(seq 1 30); do
    grep -q "listening on" /tmp/vod-real-run.log && break
    sleep 0.5
  done
  if ! grep -q "listening on" /tmp/vod-real-run.log; then
    echo "real: server did not bind (see /tmp/vod-real-run.log)" >&2
    exit 2
  fi
  grep "listening on" /tmp/vod-real-run.log | sed 's/^/  /'
fi

# ---------------------------------------------------------------- HLS over TS
echo "hls (MPEG-TS):"
st="$(probe "$BASE/local/hls/content/$FIXTURE/master.m3u8")"
if [ "$st" = "200" ] && grep -q "RESOLUTION=1920x1080" "$TMPBODY" && grep -q "fLaC" "$TMPBODY"; then
  ok "master: 200, 1080p, advertises fLaC"
else
  bad "master: status=$st (want 200 with RESOLUTION=1920x1080 and fLaC)"
fi

st="$(probe "$BASE/local/hls/content/$FIXTURE/index-v1-a1.m3u8")"
SEG_URL=""
if [ "$st" = "200" ]; then
  SEG_URL="$(grep -v '^#' "$TMPBODY" | head -1)"
  read -r nseg total < <(python3 -c '
import re, sys
t = open(sys.argv[1]).read()
d = [float(x) for x in re.findall(r"#EXTINF:([\d.]+)", t)]
print(len(d), round(sum(d), 3))' "$TMPBODY")
  if [ "$nseg" -lt 10 ]; then
    bad "index: only $nseg segments (want >=10 for a 60 s clip)"
  elif python3 -c "import sys; sys.exit(0 if abs($total-60.184)<0.5 else 1)"; then
    ok "index: $nseg segments, EXTINF total ${total}s matches the source (60.184s)"
  else
    bad "index: $nseg segments, EXTINF total ${total}s (want 60.184+/-0.5)"
  fi
else
  bad "index: status=$st"
fi

[ -n "$SEG_URL" ] || SEG_URL="$BASE/local/hls/content/$FIXTURE/seg-1-v1-a1.ts"
st="$(probe "$SEG_URL")"
syncb="$(head -c1 "$TMPBODY" | od -An -tx1 | tr -d ' ')"
if [ "$st" = "200" ] && [ "$syncb" = "47" ]; then
  ok "segment: 200, TS sync byte"
else
  bad "segment: status=$st sync=0x$syncb"
fi
w="$(ffprobe -v error -select_streams v:0 -show_entries stream=width,height -of csv=p=0 "$TMPBODY" 2>/dev/null | head -1)"
frames="$(ffprobe -v error -count_frames -select_streams v:0 -show_entries stream=nb_read_frames -of csv=p=0 "$TMPBODY" 2>/dev/null | head -1)"
if [ "$w" = "1920,1080" ] && [ -n "$frames" ] && [ "$frames" -gt 0 ]; then
  ok "decodes: ${w} ${frames} frames"
else
  bad "decode: dimensions=${w:-?} frames=${frames:-?}"
fi
types="$(python3 - "$TMPBODY" <<'PY2'
import sys
d = open(sys.argv[1], 'rb').read()
for i in range(0, len(d) - 187, 188):
    p = d[i:i+188]
    if p[0] != 0x47 or not ((p[1] >> 6) & 1):
        continue
    pid = ((p[1] & 0x1f) << 8) | p[2]
    if pid != 0xfff:
        continue
    pl = p[5:]
    if pl[0] != 2:
        continue
    tlen = int.from_bytes(pl[1:3], 'big') & 0x3ff
    o = 12 + (int.from_bytes(pl[10:12], 'big') & 0xfff)
    end = 3 + tlen - 4
    out = []
    while o + 5 <= end:
        out.append('0x%02x' % pl[o])
        o += 5 + (int.from_bytes(pl[o+3:o+5], 'big') & 0xfff)
    print('+'.join(out))
    break
PY2
)"
if [ "$types" = "0x1b+0x15" ]; then
  ok "PMT: H.264 (0x1b) + FLAC carried as 0x15, the reference's mapping (byte-identical on the corpus FLAC fixture)"
else
  bad "PMT stream types: ${types:-none} (expected 0x1b+0x15)"
fi

# ---------------------------------------------------------------- HLS fMP4
echo "hlsfmp4:"
st="$(probe "$BASE/local/hlsfmp4/content/$FIXTURE/init-v1-a1.mp4")"
if [ "$st" = "200" ]; then
  cp "$TMPBODY" /tmp/real_init.mp4
  st_seg="$(probe "$BASE/local/hlsfmp4/content/$FIXTURE/seg-1-v1-a1.m4s")"
  cp "$TMPBODY" /tmp/real_seg.m4s
  if [ "$st_seg" = "200" ]; then
    cat /tmp/real_init.mp4 /tmp/real_seg.m4s > /tmp/real_join.mp4
    streams="$(ffprobe -v error -show_entries stream=codec_name,codec_type -of csv=p=0 /tmp/real_join.mp4 2>/dev/null | tr '\n' ' ')"
    aud_dec="$(ffmpeg -v error -i /tmp/real_join.mp4 -map 0:a -frames:a 2 -f null - 2>&1 | head -1)"
    if printf '%s' "$streams" | grep -q "h264,video" && printf '%s' "$streams" | grep -q "flac,audio" && [ -z "$aud_dec" ]; then
      ok "init+segment: 200, decodes h264 + flac audio"
    else
      bad "init+segment: streams=[${streams}] audio_err=${aud_dec:-none}"
    fi
  else
    bad "segment after a 200 init: status=$st_seg"
  fi
  rm -f /tmp/real_init.mp4 /tmp/real_seg.m4s /tmp/real_join.mp4
else
  bad "init: status=$st (want 200; A4)"
fi
st="$(probe "$BASE/local/hlsfmp4/content/$FIXTURE/seg-1-v1-a1.m4s")"
if [ "$st" = "200" ]; then
  trafs="$(python3 -c "import sys;print(open(sys.argv[1],'rb').read().count(b'traf'))" "$TMPBODY")"
  if [ "$trafs" = "2" ]; then
    ok "segment: 200, 2 traf (video + audio) - muxing is complete"
  else
    bad "segment: 200 but traf=$trafs (expected 2: video + audio)"
  fi
else
  bad "segment: status=$st"
fi

# ---------------------------------------------------------------- DASH
echo "dash:"
st="$(probe "$BASE/local/dash/content/$FIXTURE/manifest.mpd")"
if [ "$st" = "200" ]; then
  sets="$(grep -c '<AdaptationSet' "$TMPBODY")"
  if [ "$sets" = "1" ] && grep -q 'codecs="avc1' "$TMPBODY" && grep -q '1920' "$TMPBODY"; then
    ok "manifest: 200, video AdaptationSet only (FLAC is outside the DASH mask)"
  else
    bad "manifest: $sets AdaptationSet(s); expected exactly one video set"
  fi
else
  bad "manifest: status=$st"
fi

read -r REP INIT_URL FRAG_URL < <(python3 -c '
import re, sys
t = open(sys.argv[1]).read()
rep = re.search(r"<Representation[^>]*\sid=\"([^\"]+)\"", t)
ini = re.search(r"initialization=\"([^\"]+)\"", t)
med = re.search(r"media=\"([^\"]+)\"", t)
def sub(u, rid):
    return u.replace("$RepresentationID$", rid).replace("$Number$", "1").replace("$Number%05d$", "00001")
if rep and ini and med:
    rid = rep.group(1)
    print(rid, sub(ini.group(1), rid), sub(med.group(1), rid))' "$TMPBODY")

if [ -n "${FRAG_URL:-}" ]; then
  st_init="$(probe "$INIT_URL")"
  cp "$TMPBODY" /tmp/dash_init.bin
  st_frag="$(probe "$FRAG_URL")"
  cp "$TMPBODY" /tmp/dash_frag.bin
  ff=""
  if [ "$st_init" = "200" ]; then
    cat /tmp/dash_init.bin /tmp/dash_frag.bin > /tmp/dash_join.mp4
    ff="$(ffprobe -v error -count_frames -select_streams v:0 -show_entries stream=nb_read_frames -of csv=p=0 /tmp/dash_join.mp4 2>/dev/null)"
  fi
  rm -f /tmp/dash_init.bin /tmp/dash_frag.bin /tmp/dash_join.mp4
  if [ "$st_frag" = "200" ] && [ "$st_init" = "200" ] && [ -n "$ff" ] && [ "$ff" -gt 0 ]; then
    ok "fragment: init 200 + fragment 200, $ff video frames (repr $REP)"
  else
    bad "fragment: init=$st_init fragment=$st_frag frames=${ff:-?} (repr ${REP:-?})"
  fi
else
  bad "manifest has no fragment template to fetch"
fi

# ---------------------------------------------------------------- summary
echo
echo "real: passed $pass, known $known, failed $fail (fixture $FIXTURE)"
if [ "$fail" -gt 0 ]; then
  printf '  failed: %s\n' "${FAILED[*]}"
  exit 1
fi
[ "$known" -gt 0 ] && echo "  known items above are open backlog entries, not silent skips"
exit 0
