#!/usr/bin/env python3
"""Check that every frame of a file arrives exactly once over HLS fMP4.

Reads the media playlist of each video and audio track from a running
vod-test-server, downloads the init segment and every segment it lists, and
compares the packets with those of the source file (ffprobe reads both): the
bytes of each packet by hash, their order, and their presentation times.

  check_delivery.py --base http://127.0.0.1:8001 --root DIR [FILE ...]

FILE is a path under DIR, the server's -root; without one, every media file
under DIR is checked. Audio stored before the first video frame is not served
(the module notes of httpx/cues.rs), so frames missing from the start of an
audio track are reported and allowed. Exit 1 when a track differs.
"""
import argparse
import json
import os
import subprocess
import sys
import tempfile
import urllib.error
import urllib.parse
import urllib.request
from collections import Counter

MEDIA = (".mkv", ".mp4", ".m4v", ".mov", ".webm")
# A time in a Matroska file is rounded to its timescale, 1 ms as a rule.
TIME_SLACK = 0.0021


def packets(path, stream):
    out = subprocess.run(
        ["ffprobe", "-v", "error", "-select_streams", stream, "-show_data_hash", "CRC32",
         "-show_entries", "packet=pts_time,size,data_hash,flags", "-of", "json", path],
        capture_output=True, text=True, check=True).stdout
    return json.loads(out).get("packets", [])


def streams(path):
    out = subprocess.run(
        ["ffprobe", "-v", "error", "-show_entries",
         "stream=codec_type,codec_name:stream_disposition=attached_pic", "-of", "json", path],
        capture_output=True, text=True, check=True).stdout
    kinds = {"video": [], "audio": []}
    for s in json.loads(out)["streams"]:
        if s["codec_type"] in kinds and not s.get("disposition", {}).get("attached_pic"):
            kinds[s["codec_type"]].append(s["codec_name"])
    return kinds


def fetch(url):
    with urllib.request.urlopen(url, timeout=120) as r:
        return r.read()


def deliver(base, name, track, out):
    """Write the init segment and all segments of `track` (v1, a2) to `out`.
    The number of segments, and an error for each that failed."""
    root = f"{base}/hlsfmp4/{urllib.parse.quote(name)}/"
    lines = fetch(f"{root}index-{track}.m3u8").decode().splitlines()
    init = next(l.split('URI="')[1].split('"')[0] for l in lines if l.startswith("#EXT-X-MAP"))
    segments = [l for l in lines if l and not l.startswith("#")]
    out.write(fetch(urllib.parse.urljoin(root, init)))
    errors = []
    for uri in segments:
        try:
            out.write(fetch(urllib.parse.urljoin(root, uri)))
        except urllib.error.HTTPError as e:
            errors.append(reason(e))
    out.flush()
    return len(segments), errors


def reason(e):
    name = e.url.rsplit("/", 1)[1]
    return f"{name}: HTTP {e.code} {e.read()[:90].decode().strip()}"


def compare(source, got, audio):
    """The problems of a delivered track, and a note."""
    key = lambda p: (p["data_hash"], p["size"])
    want, have = [key(p) for p in source], [key(p) for p in got]
    lead = 0
    if audio and have and have[0] in want:
        lead = want.index(have[0])
        # Frames of silence are the same bytes: take the lead that leaves as
        # many as arrived, when they match.
        if want[len(want) - len(have):] == have:
            lead = len(want) - len(have)
    want, source = want[lead:], source[lead:]
    note = f"{lead} frames before the video left out" if lead else ""
    if want != have:
        lost, extra = Counter(want) - Counter(have), Counter(have) - Counter(want)
        problems = [f"{sum(lost.values())} lost, {sum(extra.values())} not in the source"]
        if not lost and not extra:
            problems = ["the order differs"]
        left = Counter(lost)
        for p in source:
            if left[key(p)] > 0:
                left[key(p)] -= 1
                problems.append(f"first lost at {p.get('pts_time')} s ({p['size']} bytes)")
                break
        return problems, note
    shifts = [float(b["pts_time"]) - float(a["pts_time"]) for a, b in zip(source, got)
              if "pts_time" in a and "pts_time" in b]
    if shifts:
        middle = sorted(shifts)[len(shifts) // 2]
        off, at = max((abs(s - middle), i) for i, s in enumerate(shifts))
        if off > TIME_SLACK:
            return [f"a time is off by {off * 1000:.1f} ms at {source[at]['pts_time']} s"], note
    return [], note


def check(base, root, name):
    path, failed = os.path.join(root, name), False
    for kind, codecs in streams(path).items():
        for n, codec in enumerate(codecs, 1):
            label = f"{name} {kind[0]}{n} {codec}"
            with tempfile.NamedTemporaryFile(suffix=".mp4") as tmp:
                try:
                    count, errors = deliver(base, name, f"{kind[0]}{n}", tmp)
                except urllib.error.HTTPError as e:
                    # A track that fMP4 cannot carry is refused with a 4xx.
                    failed |= e.code >= 500
                    print(f"{'FAIL' if e.code >= 500 else 'SKIP'} {label}: {reason(e)}")
                    continue
                got = packets(tmp.name, "0")
            source = packets(path, f"{kind[0]}:{n - 1}")
            problems, note = compare(source, got, kind == "audio")
            if errors:
                problems.append(f"{len(errors)} segments failed, first {errors[0]}")
            failed |= bool(problems)
            print(f"{'FAIL' if problems else 'ok  '} {label}: {len(got)} of {len(source)} frames,"
                  f" {count} segments" + "".join(f"; {p}" for p in [*problems, note] if p),
                  flush=True)
    return failed


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--base", required=True)
    ap.add_argument("--root", required=True)
    ap.add_argument("files", nargs="*")
    args = ap.parse_args()
    files = args.files or sorted(
        os.path.relpath(os.path.join(d, f), args.root)
        for d, _, names in os.walk(args.root, followlinks=True)
        for f in names if f.lower().endswith(MEDIA))
    failed = [f for f in files if check(args.base.rstrip("/"), args.root, f)]
    print(f"{len(files) - len(failed)} of {len(files)} files have no lost frame")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
