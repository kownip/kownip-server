import { Segmented, Switch } from '@kow/shared'
import { QUALITIES } from '../title/playback'
import {
  DEFAULT_HIDE_CONTROLS, DEFAULT_QUALITY, DEFAULT_SEEK_SECONDS, HIDE_CONTROLS_OPTIONS, PLAYBACK_DEFAULTS, SEEK_SECONDS_OPTIONS,
  usePlaybackDoc, type PlaybackQuality,
} from './playbackDoc'

/** The quality a stream starts at. The player's own menu still changes it for one stream. */
export function PreferredQualityControl() {
  const { doc, loading, saving, save } = usePlaybackDoc()
  const value = doc?.quality ?? DEFAULT_QUALITY
  const options = QUALITIES.filter((q): q is { id: PlaybackQuality; label: string } => q.id !== undefined)
  return (
    <Segmented
      label="Preferred Quality"
      options={options.map((q) => q.label)}
      value={options.find((q) => q.id === value)?.label ?? options[0]!.label}
      disabled={loading || saving}
      onChange={(next) => {
        const q = options.find((o) => o.label === next)
        if (q) save({ settings: { quality: q.id } })
      }}
    />
  )
}

/** How many seconds the skip buttons and double-tap jump. */
export function SeekSecondsControl() {
  const { doc, loading, saving, save } = usePlaybackDoc()
  const value = doc?.seek_seconds ?? DEFAULT_SEEK_SECONDS
  return (
    <Segmented
      label="Seek Interval"
      options={SEEK_SECONDS_OPTIONS.map((s) => `${s} s`)}
      value={`${value} s`}
      disabled={loading || saving}
      onChange={(next) => {
        const parsed = SEEK_SECONDS_OPTIONS.find((s) => `${s} s` === next)
        if (parsed !== undefined) save({ settings: { seek_seconds: parsed } })
      }}
    />
  )
}

const hideLabel = (s: number) => (s === 0 ? 'Never' : `${s} s`)

/** How long the controls stay up when nothing moves. */
export function HideControlsControl() {
  const { doc, loading, saving, save } = usePlaybackDoc()
  const value = doc?.hide_controls_seconds ?? DEFAULT_HIDE_CONTROLS
  return (
    <Segmented
      label="Hide Controls After"
      options={HIDE_CONTROLS_OPTIONS.map(hideLabel)}
      value={hideLabel(value)}
      disabled={loading || saving}
      onChange={(next) => {
        const parsed = HIDE_CONTROLS_OPTIONS.find((s) => hideLabel(s) === next)
        if (parsed !== undefined) save({ settings: { hide_controls_seconds: parsed } })
      }}
    />
  )
}

type Flag = keyof typeof PLAYBACK_DEFAULTS

/** An on/off setting of the playback document. */
function FlagSwitch({ flag, label }: { flag: Flag; label: string }) {
  const { doc, loading, saving, save } = usePlaybackDoc()
  return (
    <Switch label={label} checked={doc?.[flag] ?? PLAYBACK_DEFAULTS[flag]} disabled={loading || saving}
      onChange={(on) => save({ settings: { [flag]: on } })} />
  )
}

export const AutoplayNextControl = () => <FlagSwitch flag="autoplay_next_episode" label="Play Next Episode" />
export const SkipButtonsControl = () => <FlagSwitch flag="skip_buttons" label="Skip Intro Button" />
export const RememberVolumeControl = () => <FlagSwitch flag="remember_volume" label="Remember Volume" />
