export const IDLE_MS = 3000
export const SKIP = 10
/** The loading screen on every way into the player page, however ready the stream already is: the ring turns for one whole
    turn (`--dur-loop`), then closes into a circle (`--dur-base`) and the play button takes its place. */
export const TURN_MS = 1100
export const CLOSE_MS = 220
/** True for a place where keys type text: a text input, a textarea, a select or editable content. Not the volume slider. */
export const isTextEntry = (target: EventTarget | null) => {
  if (!(target instanceof Element)) return false
  if (target.closest('textarea, select, [contenteditable]:not([contenteditable="false"])')) return true
  const input = target.closest('input')
  return !!input && !['range', 'checkbox', 'radio', 'button', 'submit', 'reset', 'color', 'file'].includes(input.type)
}
export const ROOM_HOLD_MAX = 15_000 // the longest the loading screen waits for a Watch Party room's sync
export const FADE_MS = 220 // the picture's fade-in (`--dur-base`), before it starts playing
export const HOLD_MS = 300 // how long the play button stays over the picture once it is playing, before it turns into Pause
export const TALLY_MS = 900 // taps closer together than this add up in the skipped total
export const TALLY_FADE_MS = 220 // the total's fade-out (`--dur-base`)
export const DOUBLE_TAP_MS = 400 // two taps or clicks on the same side within this window seek
/** The controls grow with the player's box (the window, or the stage): by the smaller of its width over `width` and its height over
    `height`, from 1x up to `max`. A short, wide box grows by its height, so the controls keep their share of it. */
export const CONTROLS_SCALE = { width: 1440, height: 900, max: 1.9 }
export const TAP_ACT_MS = 200 // a single touch tap in a side zone acts after this long; a second tap until DOUBLE_TAP_MS still seeks
export const LATE_MS = 700 // how long a shortcut's animations wait for the controls to come up (`--dur-base`), plus their own time

/** A round glass button: its own pane floating over the picture, never inside another glass. */
/** Keys that answer with an animation on the controls. */
export const SHORTCUTS: Record<string, true> = { ' ': true, k: true, j: true, l: true, ArrowLeft: true, ArrowRight: true, m: true, f: true }
export const playerKeys = (skip: number): [string, string][] => [
  ['?', 'Show keyboard shortcuts'], ['Space / K', 'Play or pause'], ['J / L', `Back or forward ${skip} seconds`],
  ['← / →', `Back or forward ${skip} seconds`], ['↑ / ↓', 'Adjust volume'], ['M', 'Mute or unmute'],
  ['F', 'Fullscreen'], ['A', 'Audio'], ['S', 'Subtitles'], ['V', 'Video quality'],
  ['I', 'Miniplayer'], ['C', 'AirPlay / Cast'], ['⇧P', 'Previous episode'],
  ['⇧N', 'Next episode'], ['Esc', 'Close a menu or the player'],
]
export const PLAYER_KEYS = playerKeys(SKIP)
