---
name: verify-stream-negotiation
description: "Verify kownip's playback negotiation: when moss answers a start with a direct play, a remux (direct stream), an audio-only transcode or a transcode, the client can decode every part of that stream as its profile states it (transport, video codec, profile, level, bit depth, HDR, size, audio codec, channels, bitrate). Property tests and an exhaustive sweep run the real selection against vod's real can_serve and transcode output. Use before finishing any change to crates/playback/src/selection/, the profile kow sends (kow/apps/app/src/title/capabilities.ts, playback.ts), vod's capability table (crates/vod/src/capability/mod.rs, crates/vod/src/api/capability.rs) or what a vod transcode outputs (crates/vod/src/transcode/spec.rs, ffargs.rs, ffargs/profile.rs)."
---

# Verify the stream negotiation

A client starts playback with `POST /api/v1/playback/...` and sends a `ClientProfile`: the protocols, packagers, codecs, limits and direct containers it plays. moss picks tracks and a stream in `selection::select_with_defaults`, and asks vod (`can_serve`) whether it can make that stream. The answer is a direct play, a remux ("direct stream"), an audio-only transcode, or a full transcode.

**The promise (N1):** when selection answers with a stream, the client can decode every part of it, as the profile states it.
**The harm when it breaks:** the player gets a stream it cannot decode. It shows an error, a black picture or silence, where a transcode or a clear refusal was possible.

**The second promise (N2):** when the request names an audio track (`audio_track`, in `Preferences.audio_track`) and selection answers with a stream, that stream carries that track (`Selection.audio` and `target.audio`), whatever the audio languages say.
**The harm when it breaks:** the viewer picks the second English track and hears the first one.

**The third promise (N3):** when the request names no audio track, selection does not convert the audio while the client plays another track of the same language as it is, with the same surround sound (up to 5.1). A commentary never stands in for the film's sound, and a stereo track can be one, whatever its title says.
**The harm when it breaks:** a film whose first track is TrueHD plays as converted AAC, although its AC-3 track plays untouched. Or the viewer hears the commentary.

**The fourth promise (N4):** a full transcode of the quality `auto` has a height that the server is expected to convert in time (`Verdict.speed` of at least 1.2, or not known; a top speed (`Speed::AtMost`) under 1.2 is too slow, and above that it says nothing; a software conversion that nothing measured (`Speed::NotMeasured`) is in time up to 1080 lines) and that is below `below_height`, or it is the lowest height there is. It is lower than the file only for one of those reasons, and `lowered_for_speed` says so. No other quality is lowered.
**The harm when it breaks:** the picture stops every few seconds, or the viewer gets a small picture that the server did not need, or not the quality they picked.

**The fifth promise (N5):** while the engine still tests its ffmpeg after a start (which encoders work, then which tone maps, then what a conversion costs), selection answers `Error::NotTested` with the part it needs, or the same target as after the test. It never takes "not known yet" for "no".
**The harm when it breaks:** an HDR film is refused in the first seconds after the server started, and plays a moment later.

**The sixth promise (N6):** a conversion that `auto` lowers so that the server keeps up is the conversion at the full height, only smaller: the same video codec (so HDR stays HDR), the same audio and the same packaging. It may keep HDR where the full height cannot, for a client that shows HDR only up to a level. The lower bitrate of the smaller picture is not a cap that the client asked for, so it takes no surround sound away.
**The harm when it breaks:** a server that is a little too slow costs the viewer the HDR or the 5.1 sound, which cost it nothing.

This skill checks N1 on the real code, not on a model:

- `select_with_defaults` runs against vod's real `capability_matrix`, `transcode_entries`, `transcode_capabilities_for` and `can_serve_with` (re-exported for tests as `moss_vodengine::real`).
- What the client receives comes from vod's rules: `pick_track` for the tracks a target sends, `spec::output_size`, `spec::level` and `spec::codecs_attr` for a transcode's picture, and the `-c:a aac -ac 2 -b:a 160k` audio of `ffargs::build`. A transcode can also carry its audio as a rendition of its own: the source track as it is (`copy`) or E-AC-3.
- The oracle (`fits`) is written apart from selection's own matching (`codec_allowed`, `limits::video_misfit`). It knows one more thing than the profile's words: a `dolby_vision` picture (no compatible base layer) is purple and green on any other decoder, so a profile must list it. The generators make each track's facts first, then write the probe's codec string from them (`avc1.PPCCLL`, `hvc1.P.6.L…`, `dvh1…`, `av01.P.LLM.DD`, bare `vp9`), so the oracle knows the truth without selection's parser.

Property tests were chosen over a model checker because the negotiation is one pure function with no concurrency: no order of events can go wrong, only inputs. A TLA+ model would be a hand copy of that function. Kani cannot get through the `String`, `Vec` and closure-heavy code. A proptest and an exhaustive sweep run the code itself.

**Sync commit:** `d901958a`.

## When this skill applies

Run `git diff --name-only d901958a..HEAD` and `git status --short`. If a file in the coverage record changed, follow this skill before you call the change done.

## Coverage record

| Check | Covered files and symbols | What it verifies |
| --- | --- | --- |
| proptest `prop_client_plays_what_it_is_sent` in [negotiation.rs](../../../crates/playback/src/selection/tests/negotiation.rs) | `crates/playback/src/selection/mod.rs`: `select_with_defaults`, `Picker::{rungs, try_transcode, keeps_hdr, copied_audio, surround_rendition, surround_spec, try_audio_transcode}`, `leave_room`, `playable_twin`, `direct_fits`, `takes_hevc_entry`, `takes_packaged`, `only_in_mpegts`, `audio_takes`, `tracks_fit_profile`, `codec_allowed`, `codec_family`, `codec_detailed`, `same_codec_family`, `codec_list_allows`, `video_within_limits`, `bitrate_over`, `profile_allows`, `caps_supports`, `transcode_supports`, `transcode_spec`, `transcode_profile`, `transcode_height`, `video_bitrate_cap`, `converted_channels`, `audio_transcode_spec`, `choose_video`, `choose_audio`, `misfit_reason`<br>`crates/playback/src/selection/limits.rs`: `video_detail`, `video_misfit`, `audio_misfit`, `max_channels`<br>`crates/vod/src/api/capability.rs`: `can_serve_with`, `can_serve_transcode`, `can_serve_audio_transcode`, `track_verdict`, `pick_track`, `selected_indexes`, `transcode_capabilities_for`, `transcode_entries`, `audio_only_codecs`, `transcode_video_inputs`, `old_video_inputs`<br>`crates/vod/src/capability/mod.rs`: `table`, `serves`<br>`crates/vod/src/transcode/spec.rs`: `output_size`, `level`, `codecs_attr`, `default_bitrate`, `keeps_hdr`<br>`crates/vod/src/transcode/ffargs.rs` (`build`: the audio of a transcode) and `ffargs/profile.rs` (`encoder_args`, `pixel_filter`: H.264 High, 8-bit, and HEVC Main 10) | N1 on 3,000,000 random negotiations in a release build (about 35 s; 300,000 missed a case that one in some million hits; 1,000 under `make check`, which builds without optimisation). Each varies the engine (transcode on or off, HDR tone mapping, an E-AC-3 encoder, a 10-bit HEVC encoder, a missing decoder), the profile (protocols, packagers, codec lists in several spellings, sizes, video and audio limits, direct containers, a bitrate cap), the file (0–2 video tracks of 6 codecs with profile, level, depth, HDR and size, 0–3 audio tracks of 12 codecs, text and picture subtitles, 5 containers, a bitrate) and the request (quality preset, burn-in, subtitle mode, audio language, an explicit audio track that can be past the file's last one, the height of a conversion that did not keep up) and how fast the engine converts (not known, in software or in hardware, or 0.1 to 9 times real time at 1080 lines, measured or as a top speed). N2 to N6 on the same cases. |
| `exhaustive_client_plays_what_it_is_sent` (ignored under `make check`) | as above | N1 for every combination, within bounds, of file video codec (6) × audio codec (11 or none) × container (3) × every subset of the bare video names {h264, hevc, av1, vp9} × every subset of the audio names {aac, ac3, eac3, flac, opus, mp3} × 3 transports (kow's HLS, HLS with direct play, DASH with WebM direct play) × transcoding on or off: 1,327,104 negotiations. Every profile kow can send is among them. |
| `open_findings_still_reproduce` | `Picker::try_transcode`, `transcode_spec` | F1 and F2 below still happen. It fails when one is fixed, so that its exemption is removed. |
| mutants in `scripts/mutants/*.patch` | `crates/playback/src/selection/mod.rs`, `crates/playback/src/selection/limits.rs` | Each is a broken copy of the real code, and one of N1 to N6 must catch each one. See "Broken variants". |

**Not covered:**

- **The client's own half.** N1 takes the profile as true. When the profile claims more than the device decodes, the server follows the profile and the stream fails. See K1. Neither kow's probe nor what a browser decodes is checked here.
- Subtitles. A remux lists every text subtitle as a WebVTT rendition (`all_subtitles`), and a direct-play client reads them from the file. `ClientProfile.subtitle_formats` is validated but selection does not read it.
- What a direct play and a remux send is taken from the probe: the bytes of the copied tracks are not read. Bitrate is the file's `bitrate_bps`, and for an audio-only transcode it is the file's bitrate too (the converted audio can be larger than the source audio).
- The sample entry a remux writes: vod names HEVC `hvc1` for every client. What a direct play sends is checked: an `hev1` file does not go to a client that lists `hvc1` alone.
- Whether a hardware encoder is free. Selection asks for 10-bit HEVC (`hevc10`) to keep an HDR picture, and vod refuses it when no encoder takes a new stream (`Engine::check_encoder`). Selection then asks for H.264. The test's engine has the encoder or does not have it.
- Which file of an item `start::choose_file` picks, quality names in the player, and the start endpoint's HTTP layer. `start::plan_on` hands the selection to `location` unchanged, and `start_item` uses that selection as it is.
- How long a start waits for the ffmpeg test, and what it answers after that: `start::plan_on`, tested in `start/engine_test_tests.rs`.
- How true `Verdict.speed` is: `transcode/pace.rs` and `Manager::expected_speed` in vod have their own tests.
- The probe itself: track facts are generated, not read from media.

## How to run the check

From the repository root, with cargo:

```sh
bash .agents/skills/verify-stream-negotiation/scripts/check.sh            # N1, the sweep and the replays: ~1 min warm, ~3 min cold
bash .agents/skills/verify-stream-negotiation/scripts/check.sh --mutants  # also every broken variant: ~2 min each, ~30 min in all
bash .agents/skills/verify-stream-negotiation/scripts/check.sh --strict   # fail on the open findings too
```

The script runs `cargo test --release -p moss-playback --lib selection::tests::negotiation -- --include-ignored`. More random cases: `NEGOTIATION_CASES=200000`. Exit 0 means all of the following:

- N1 holds on every random case and every swept case, except the open findings, which are counted and printed (`open findings seen: {"F1": …, "F2": …}`).
- The open findings still reproduce.
- With `--mutants`, every broken variant failed N1. The script copies `selection/mod.rs` and `selection/limits.rs` first and puts them back afterwards, also on Ctrl-C, so your uncommitted edits to it stay.

A line marked `FAIL` says what changed. A counterexample prints the reason in words (`video h264 (avc1.640029) is not in video_codecs`), the mode and transcode reason, the target and the stream the client got. proptest shrinks it to a small case first.

## Reading a failure

Ask in this order:

1. **Is the stream in the counterexample one the code makes?** Check `delivered` against vod. If vod's transcode output, `pick_track` or the capability table changed, `delivered` must follow. An error here is a modeling error: fix `delivered` and say why in its comment.
2. **Does the oracle read the profile as the API documents it?** `family`, `detailed` and `admits` say what a codec entry admits: a bare name admits every stream of that codec, and a detailed string (`avc1.640028`) admits only that exact string, or a stream whose string has no detail. `api/openapi.yaml` (`ClientProfile`) and the doc comments of `ClientProfile`, `VideoLimit` and `AudioLimit` are the contract. If the oracle disagrees with them, fix the oracle. If the code disagrees with them, it is a real bug.
3. **Otherwise it is a real bug.** Replay it as a plain unit test in `crates/playback/src/selection/tests.rs` with the counterexample's profile and tracks, then fix the code. Never weaken `fits`, narrow a generator or add an exemption to make a check pass. An exemption in `open_findings` is only for a finding the user has seen and chosen to leave open.

An example of step 1 found while this skill was built: the oracle first read `"H.264"` as a detailed spelling, because of the dot, and flagged correct remuxes. `detailed` now folds `h.26x` before it looks for a dot, as `selection::codec_detailed` does.

## Open findings

The check runs on the code as it is, and these two violations are counted but not failed (`open_findings` in the test). Each was found by the sweep and the property, and `open_findings_still_reproduce` replays it.

- **F1. A full transcode sends H.264 and AAC without asking the profile.** `Picker::try_transcode` asks vod for H.264 video, except for an HDR picture that it can keep, and vod adds stereo AAC when the audio is neither copied nor converted to E-AC-3. Nothing checks that `video_codecs` and `audio_codecs` admit them. *Counterexample:* a profile with `video_codecs: ["hevc"]` and `audio_codecs: ["opus"]` starts an AV1 file with Opus audio. AV1 is not in the list, so selection transcodes (`codec_unsupported`) and sends `avc1.640029` with `mp4a.40.2`, neither of which the client listed. The sweep sees it in 241,596 of 1,327,104 negotiations, all of them profiles without `h264` or without `aac`. kow always lists both, so kow does not hit F1. A client that lists only what it probed does.
- **F2. A full transcode ignores the profile's H.264 limit.** `transcode_spec` sets no profile or level. vod's `encoder_args` writes `-profile:v high` and `-level:v` from `spec::level`: 4.1 up to 1088 lines, 5.1 above. *Counterexample:* a profile with `video_limits: [{codec: "h264", max_level: 40}]` starts a 1080p H.264 file at level 5.1. Selection transcodes it because of that limit (`codec_level`), and the transcode comes back at level 4.1, still over the limit. The same happens with `profiles: ["main"]` or `["baseline"]` (vod sends High), and with a 4K source under `max_level: 42` (vod sends 5.1).

A fix for each belongs in selection: before a transcode, check that the profile admits H.264 at the output's level and High profile and admits AAC stereo, or refuse with `cannot_play`. After the fix, remove the finding's arm in `open_findings` and its block in `open_findings_still_reproduce`, run `check.sh`, and move the finding to "Fixed findings".

## Client-side findings (not checked)

- **K1. kow claims all of H.264, HEVC and AV1.** `kow/apps/app/src/title/capabilities.ts` always lists `h264` and `aac`, and lists `hevc` and `av1` after one probe of an 8-bit string (`hvc1.1.6.L93.B0`, `av01.0.05M.08`). It sends no `video_limits`. moss reads a bare name as "every stream of this codec", so the profile claims 10-bit H.264 (High 10, common in anime releases), 4:2:2 and 4:4:4 H.264, HEVC range extensions and 10-bit AV1. Safari on iOS decodes none of the H.264 ones. *Result:* a High 10 H.264 file in MKV is remuxed to HLS fMP4 for iOS. N1 passes, because the stream is inside the profile, and the iPhone cannot play it. This is the most likely cause of an iOS client getting "a codec it can't watch". The fix is in kow: send `video_limits` for the variants that were not probed, for example `{codec: "h264", profiles: ["baseline", "main", "high"], max_bit_depth: 8}`, and probe 10-bit HEVC and AV1 strings before claiming them.

## Fixed findings

- **`hev1` and `hvc1` were one codec to the negotiation (was K2).** Apple's players show no picture for a file with the `hev1` sample entry (measured in AVPlayer: 0 frames, and 97 for the same video as `hvc1`). vod now names every remuxed HEVC track `hvc1`. A profile that lists `hvc1`, without `hevc` or `hev1`, gets a remux of an `hev1` file and not the file. MP3 has a rule of the same kind: `mp4a.40.34` alone says "in MPEG-TS only".

- **An MP4 file with MP3 was a direct play for a client that has MP3 in MPEG-TS only.** `direct_fits` read `mp4a.40.34` as MP3 anywhere, and Apple's players are silent with it in a file. The oracle let a direct play pass on purpose (`stream.container.is_none()`), so N1 did not see it. Both now read the name as "in MPEG-TS only".

- **The audio choice ignored the video's container.** `playable_twin` asked whether the client plays an audio track in any packaging. A VP8 or VP9 file goes to some clients only in WebM, which has no AAC, so the AAC track was converted although an Opus track of its language plays there. The rule now looks at the packagings that carry the video (or at HLS with fMP4, when the video is converted).

## Broken variants

Each patch in `scripts/mutants/` breaks one rule in `crates/playback/src/selection/mod.rs` or `limits.rs`. `check.sh --mutants` applies each one, and one of N1 to N6 must fail as a new violation (not as F1 or F2):

| Mutant | The broken rule | Caught by |
| --- | --- | --- |
| `remux_ignores_audio` | `excluded` leaves out `audio_excluded`: audio the client lacks is remuxed | prop: `audio opus (opus) is not in audio_codecs` |
| `direct_ignores_codecs` | `direct_fits` does not check the tracks against the profile | prop: `audio ac3 (ac-3) is not in audio_codecs` |
| `remux_ignores_limits` | `tracks_fit_profile` drops `limits::video_misfit` | prop: `video hevc profile main is not in ["high10"]` |
| `remux_ignores_size` | `video_within_limits` is always true | prop: `video is 1440x1080, over the profile's 0x720` |
| `bitrate_ignored` | `bitrate_over` is always false | prop: `stream is 3000000 bit/s, over the profile's 2000000` |
| `audio_transcode_skips_aac_check` | `try_audio_transcode` converts to AAC for a client without AAC | prop: `audio aac (mp4a.40.2) is not in audio_codecs` |
| `audio_transcode_ignores_channels` | `converted_channels` ignores the `max_channels` of the codec it converts to | prop: `audio aac has 6 channels, over 2` (8 of 8 runs at 300,000 cases; 2 of 5 at 20,000) |
| `transcode_ignores_height` | `transcode_spec` ignores `max_height` | prop: `video is 1440x1080, over the profile's 0x720` |
| `detail_ignored` | `same_codec_family` admits a detailed entry for any stream of its codec | prop: `video av1 (av01.0.04M.08) is not in video_codecs` |
| `packager_ignored` | `profile_allows` checks only the protocol | prop: `hls+fmp4 is not in the profile's protocols and packagers` |
| `transcode_ignores_bitrate_cap` | `video_bitrate_cap` is always 0 | prop: `stream is 4000000 bit/s, over the profile's 2000000` |
| `dolby_vision_unclaimed` | `video_misfit` lets a profile that says nothing about Dolby Vision have a picture without a compatible base layer | prop: `video hevc is dolby_vision, which the profile does not claim` |
| `audio_track_ignored` | the explicit `audio_track` is dropped: the language picks the track | prop (N2): `the request named audio track 2, the stream carries 1` |
| `audio_track_fit_on_language_pick` | the profile check of the audio uses the track the language picks, not the explicit one | prop (N1): `audio … is not in audio_codecs` |
| `eac3_for_every_client` | `surround_spec` does not ask whether the client names E-AC-3 | prop: `audio eac3 (ec-3) is not in audio_codecs` |
| `playable_twin_ignored` | the audio is the one the language picks, although the client plays another track of that language as it is | prop (N3): `audio track 1 is converted, but track 2 of the same language plays as it is` |
| `hdr_kept_for_every_client` | `keeps_hdr` does not ask whether the client shows the HEVC it makes | prop: `video hevc … is not in video_codecs` |
| `hev1_file_to_hvc1_client` | `takes_hevc_entry` is always true | prop: `direct play of an hev1 file to a client of hvc1` |
| `mp3_in_fmp4_to_ts_client` | `takes_packaged` is always true | prop: `mp3 to a client that has it in MPEG-TS only` |
| `mp3_file_to_ts_client` | `direct_fits` does not ask `only_in_mpegts` | prop: `mp3 to a client that has it in MPEG-TS only` |
| `auto_ignores_speed` | `auto` takes the file's height whatever the expected speed is | prop (N4): `… lines are too slow, and 480 are left` |
| `auto_ignores_below` | `auto` may answer with the height that did not keep up | prop (N4): `… lines are too slow, and 480 are left` |
| `original_is_lowered` | `original` goes down like `auto` | prop (N4): `lowered without a conversion of the quality auto` |
| `top_speed_is_unknown` | a host that was too slow to be timed counts as fast enough | prop (N4): `… lines are too slow, and 480 are left` |
| `not_measured_is_unknown` | a software conversion that nothing measured takes the file's height | prop (N4): `… lines are too slow, and 480 are left` |
| `untested_is_a_refusal` | an ability that is not tested yet refuses the transcode | prop (N5): `the answer guesses during the ffmpeg test: Encoders` |
| `measuring_is_unknown` | a speed that is still being measured holds nothing back | prop (N5): `the answer guesses during the ffmpeg test: Pace` |
| `lowered_loses_surround` | a lower height of `auto` counts its bitrate as the client's cap | prop (N6): `the lower conversion changes more than its size` |
| `lowered_loses_hdr` | the HDR goes when `below_height` rules out the full height | prop (N6): `the lower conversion changes more than its size` |

## Workflow when code changes

1. **Compare the diff with the coverage record.** Use `git diff d901958a..HEAD` on the covered files.
2. **Keep `delivered` true to vod.** When vod's transcode output, its capability table or `pick_track` changes, change `delivered` or the `Engine` in the test so that they describe the new code. They call vod's functions wherever vod has one. Copy a constant only where vod writes it inline (the `aac -ac 2 -b:a 160k` audio), and name the place in a comment.
3. **Keep the generators reaching the new input.** A rule that needs several rare inputs at once is reached only if the generator weights them: the AAC channel limit of an audio-only transcode was missed at 20,000 cases until `profile()` made AAC stereo limits common. Also: a new codec, limit, profile field, container, quality or transcode path gets a generator value, and a new codec name gets a row in `spellings` and in the sweep's lists if a client can list it.
4. **Run `check.sh`, then `check.sh --mutants` if `selection/mod.rs` or `limits.rs` changed.** Read each failure with "Reading a failure" above.
5. **Show that a new rule can fail.** For a new rule in selection, add a mutant: break the rule in `selection/mod.rs` or `limits.rs`, save `git diff -- crates/playback/src/selection > .agents/skills/verify-stream-negotiation/scripts/mutants/<name>.patch`, restore the file, and add a row above. If a mutant no longer applies after a change, make it again on the new code.
6. **Move the sync commit.** Do this only after you commit, confirm that `delivered`, the `Engine` and the oracle describe the code at the new commit, and see `check.sh` exit 0 (and `--mutants`, if selection changed).
