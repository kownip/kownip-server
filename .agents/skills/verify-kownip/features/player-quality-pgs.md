# Player quality names and PGS subtitles

In the player, Playback settings → **Video quality** starts with **Automatic** (the default: moss picks the height of a
conversion so that it keeps up). The next entry names the file's own picture by its resolution (`4K`, `1080p`) and
tags it **Original** while its video plays as it is. moss can convert only the audio (TrueHD, DTS) and keep the video;
the tag stays then. Presets at or above the file's height are not offered. The **Subtitles** tab shows each track's
format as a tag (`PGS`, `ASS`) beside the language, not in brackets. A PGS track in a Matroska or WebM file is drawn by
the browser (libpgs) on a canvas over the video, in time with it. Before 2026-12-14 (`493ec7fd`) kow only burned PGS into the video,
and the menu showed a 4K file as "1080p".

## Sub-features

- `pq-4k` a 4K film: the options are `Automatic`, `4K` (tag `Original` exactly when the playback answer's video is `remux`), `1080p`,
  `720p`, `480p`; the first is checked.
- `pq-1080` a 1080p episode: `Automatic` (checked), `1080p`, `720p`, `480p`. No second 1080p.
- `pgs-menu` the Subtitles tab: no label has brackets, no Matroska PGS row says "burned in", and the English PGS track is
  the row `English` with the tag `PGS`, not picked yet.
- `pgs-pick` the pick sends `subtitle_track: 6` and no `burn_subtitle`; moss answers `subtitle.format: pgs` with
  `segments` (`seg-{index}-t6.sup`); kow fetches the ones near the playhead, and together they parse as PGS display sets.
- `pgs-draw` a `canvas.pl-pgs` is the next sibling of the video (so the controls are over it), and while a subtitle is
  due (a span from the `.sup`) the canvas has pixels.
- `pgs-sync` in a gap from the `.sup`, the canvas is empty.
- `pgs-back` a seek back to the first subtitle draws it again.
- `pgs-quality` after a change to 720p (a new stream, so new segments) the subtitle and the gap are right again.
- Not in the journey yet: a track that cannot be shown (unit test only: a 4K video asks before moss converts it, any other is burned in), PGS in an MP4 (burned in), PGS in the mini
  player, WebKit, and AirPlay or Safari's own fullscreen (no PGS there: it is not in the stream).

## How to get to it (user POV)

- Search a title, choose it under "In your library", Open in its details dialog, Play (an episode: its series page → the season chip → `Play <title>`).
- In the player: the `Playback settings` button (sliders icon) → the tab `Video quality` or `Subtitles`.

## Driving it with verify-kownip

Preconditions:

- A run from `launch` (a copy of the data). `doctor` all `ok`.
- The copied data has the movie `The Biggest Little Farm: The Return` (3840x2160 HEVC, in `Documentaries`) and the series
  `SPY x FAMILY` with S2 E1 as a local file (`SPY x FAMILY (2022) - S02E01.mkv`, 1920x1080 H.264, a one-minute clip) whose
  subtitle track 6 is English PGS (`PGS / Main`). Without them the journey fails at `pq-1080` with "precondition".
- A kow with the change: `VERIFY_KOW_DIR=<worktree>/kow` on every command when the change is on a branch.

```sh
node --no-warnings $V drive player-quality-pgs   # about 15 s
node --no-warnings $V drive player-quality-pgs --phone
```

Evidence: `pq-4k.playback.json` (the answer that decides the tag), `pq-*.options.json` (label, tag, checked),
`pgs-pick.request.json`, `pgs-pick.playback.json`, `pgs-pick.sup.json` (every display set with its time),
`pgs-draw.spans.json`, and `pgs-draw.png` / `pgs-sync.png` (the subtitle on the picture, then gone).

## Gotchas

- The first stream follows the viewer's Preferred quality. The journey deletes the viewer's `playback` preference first,
  so a preset saved by another journey (player-settings saves 720p) does not start the film on it.
- A pick in the player is saved per item (`item-subtitle-<id>`). The journey deletes it and the episode's progress first;
  without that, the second run starts with PGS on, the pick changes nothing, and `pgs-pick` times out.
- The tag of an option has no accessible handle of its own: the journey reads `.pm-opt-label` and `.pm-opt-badge`. The
  option's accessible name runs the two together.
- The canvas is `aria-hidden`; the journey reads `canvas.pl-pgs`. libpgs draws in a worker on an OffscreenCanvas, so the
  journey copies the page's canvas onto a new one to count its pixels.
- The seek bar is about 1.2 s per pixel on a 24-minute file, so the journey picks spans of 2 s or more and seeks to their
  middle. The `.sup` of this clip has 32 display sets; the first subtitle is at 2.2 s.
- In Chrome on a Mac, The Biggest Little Farm plays its HEVC video as it is and converts only the TrueHD audio, so the
  second row is `4K` + `Original`. Playwright's Chromium has no HEVC: there the video is converted and the row is `4K`
  with no tag. The journey takes the tag from the playback answer, so it checks both.
- The movie `Avengers: Endgame` (4K, PGS) is a `.kownip-stream` file: it plays only from Usenet, which a run on a copy has
  no client for.
