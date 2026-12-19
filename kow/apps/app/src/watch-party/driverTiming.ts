export const STEP_MS = 500
export const REPORT_MS = 5000
export const STALL_MS = 500
export const HOLD_MS = 2000 // after a user command, wait for the server before the controller corrects
export const EARLY_MS = 20 // setTimeout gets this close, then requestAnimationFrame
export const EXPECT_MS = 1000
export const HAVE_METADATA = 1
export const HAVE_CURRENT_DATA = 2
export const HAVE_FUTURE_DATA = 3
// An element that is paused, has metadata and no buffered range this long has not started to load by
// itself (native HLS in iOS Safari loads media only after play(); hls.js loads without it).
export const IDLE_MS = 1000
export const STUCK_PROBE_TIMEOUT = 8000 // a probe of an unloaded element must fetch segments first
export const STUCK_MS = 4000 // an element that should play has no frame data this long: ask for a tap
export const MEDIAN = 5
export const SAMPLE_STALE_MS = 500 // drop frame samples older than this so stalls never fabricate forward time
export const RATE_JUMP_WAIT_MS = 400 // measure actual clock advancement this long after changing playbackRate
export const RATE_JUMP_MS = 150 // clock jump on rate change (the engine flushes its pipeline) disables rate nudging
export const SOLO_REPORT_DRIFT_MS = 150 // re-anchor a solo watcher promptly when drift exceeds this
export const SOLO_REPORT_COOLDOWN_MS = 1000
export const MAX_DISPLAY_LEAD = 100 // ms; a display time further from the callback than this is not trusted
export const RESIDUAL_WAIT = 1000 // after the first frame, before the start error is read
export const MAX_PLAY_DELAY = 1000
// A start can come early too (native HLS in iOS Safari: 20 to 30 ms): then play() is called after the room's start.
export const MIN_PLAY_DELAY = -100
// The first start on an element has no learned play delay: engines differ by 80 ms or more (hls.js late, native
// early), and one tolerance for all starts would leave guests apart by that much. Later starts use START_TOL.
export const FIRST_START_TOL = 30
// A new element on a device that has measured a play delay already (the next title of a room): the delay is known, so
// what is left of the error is the element's own cold start, and a smaller one is worth a re-land. Without this a
// second title kept up to 30 ms of error on each device, and two devices could end 40 ms apart.
export const LEARNED_START_TOL = 15
// Where the play delay starts, before this device has measured one. Measured first-start errors with a
// zero delay: hls.js 63 to 95 ms late (its media clock starts after play()); native HLS 11 to 29 ms early.
// The first measured start replaces the seed.
export const HLSJS_PLAY_DELAY = 70
export const NATIVE_PLAY_DELAY = -15
export const PROBE_TIMEOUT = 2000 // the warm-up gives up after this and the element counts as warm
// Inaudible (-60 dB) but not zero: at volume 0 or muted the browser does not start its audio output, and
// that start (about 100 ms) then lands on the first real play. Measured: first start error 135-146 ms
// after a muted or volume-0 probe, 56-58 ms after this one.
export const PROBE_VOLUME = 0.001
export const PROBE_PLAY = 0.4 // seconds of media the probe plays: the decoder is warm after some frames, not the first
export const PROBE_SETTLE = 500 // without frame callbacks (hidden tab), pause this long after 'playing'
// Safari's own full-screen player (iPhone): the person's pause, play and seeks there become room commands once they
// have settled this long, so the pause of Done, which ends full screen a moment after, is none.
export const PERSON_SETTLE = 250
// A pause together with a seek (Safari's skip and scrub pause the element) waits this long for the play that ends it.
export const PERSON_SEEK_WAIT = 1000
// A settle that ends this much after its time: the page was frozen (the phone slept), and the system paused it.
export const PERSON_FROZEN = 1000
