#!/usr/bin/env python3
"""Check that the separate HLS fMP4 segments present their frames where the playlist says.

    check_presentation.py --base http://127.0.0.1:8004 --root DIR [--max-segments N] [FILE...]

The server serves DIR (vod-test-server -root DIR), a flat folder: the server
takes no subfolders (for a library, make a folder of links to its files). For
the first video and the first audio track of each media file, the check reads the segments of the
track's own playlist with mp4parse, which follows ISO/IEC 14496-12 (a version 0
trun has unsigned composition offsets; ffprobe reads them as signed and cannot
see that fault). It fails when a segment starts away from its place in the
playlist, does not continue the segment before it, or holds a frame outside of
the track. It prints one line for each track with a fault, then a summary.
"""
import argparse
import os
import sys
import urllib.error
import urllib.parse
import urllib.request

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "verifier"))
import mp4parse  # noqa: E402

MEDIA = (".mp4", ".m4v", ".mov", ".mkv")
# The time of a segment in the playlist is its first frame in decode order;
# a leading picture of an open GOP is presented a few frames before it.
START_TOLERANCE = 0.5
JOIN_TOLERANCE = 0.1


def get(url):
    with urllib.request.urlopen(url, timeout=120) as response:
        return response.read()


def playlist_segments(text):
    """[(start, duration, uri)] of a media playlist."""
    out, start, duration = [], 0.0, 0.0
    for line in text.splitlines():
        if line.startswith("#EXTINF:"):
            duration = float(line[8:].split(",")[0])
        elif line and not line.startswith("#"):
            out.append((start, duration, line))
            start += duration
    return out


def presentation(segment, timescale=90000.0):
    """(first, end, greatest frame duration) of a one-track fragment, in seconds."""
    first = end = None
    longest = 0
    for traf in mp4parse.find_path(segment, "moof/traf"):
        dts = 0
        for box in mp4parse.children(segment, traf):
            if box.type == b"tfdt":
                dts = mp4parse.parse_tfdt(segment, box)["base_media_decode_time"]
            elif box.type == b"trun":
                for sample in mp4parse.parse_trun(segment, box)["samples"]:
                    at = dts + sample.get("composition_offset", 0)
                    first = at if first is None else min(first, at)
                    end = at + sample["duration"] if end is None else max(end, at + sample["duration"])
                    longest = max(longest, sample["duration"])
                    dts += sample["duration"]
    if first is None:
        raise ValueError("a fragment without samples")
    return first / timescale, end / timescale, longest / timescale


def check_track(base, path, track, max_segments):
    """(faults, segments read), or None when the file has no such track."""
    url = "%s/hlsfmp4/%s/" % (base, urllib.parse.quote(path))
    try:
        segments = playlist_segments(get("%sindex-%s.m3u8" % (url, track)).decode())
    except urllib.error.HTTPError:
        return None
    total = sum(duration for _, duration, _ in segments)
    faults, last_end, read = [], None, 0
    for start, _, uri in segments[:max_segments]:
        try:
            first, end, longest = presentation(get(url + uri))
        except (urllib.error.HTTPError, ValueError) as error:
            faults.append("%s: %s" % (uri, error))
            last_end = None
            continue
        read += 1
        if abs(first - start) > START_TOLERANCE:
            faults.append("%s starts at %.3f, the playlist says %.3f" % (uri, first, start))
        elif last_end is not None and abs(first - last_end) > JOIN_TOLERANCE + longest:
            faults.append("%s starts at %.3f, the segment before it ends at %.3f" % (uri, first, last_end))
        if end > total + longest + START_TOLERANCE:
            faults.append("%s ends at %.3f, the track at %.3f" % (uri, end, total))
        last_end = end
    return faults, read


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--base", required=True)
    parser.add_argument("--root", required=True)
    parser.add_argument("--max-segments", type=int, default=None)
    parser.add_argument("files", nargs="*", help="names in DIR; all of its media when left out")
    args = parser.parse_args()
    files = args.files or sorted(name for name in os.listdir(args.root) if name.lower().endswith(MEDIA))
    tracks = segments = bad = 0
    unread = []
    for path in files:
        results = {track: check_track(args.base, path, track, args.max_segments) for track in ("v1", "a1")}
        if not any(results.values()):
            unread.append(path)
        for track, result in results.items():
            if result is None:
                continue
            faults, read = result
            tracks += 1
            segments += read
            if faults:
                bad += 1
                print("FAULT %s %s: %d, first: %s" % (path, track, len(faults), "; ".join(faults[:3])))
    for path in unread:
        print("no fMP4 playlist: %s" % path)
    print("%d files, %d tracks, %d segments, %d tracks with a fault" % (len(files), tracks, segments, bad))
    return 1 if bad or not tracks else 0


if __name__ == "__main__":
    sys.exit(main())
