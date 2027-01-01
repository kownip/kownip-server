import { useRef, type KeyboardEvent, type PointerEvent } from 'react'
import type { SizeLimits } from '../api/queries/qualities'
import './SizeSlider.css'

/** The track ends here, in MB per minute. A maximum or preferred size at the end means no limit. */
export const SLIDER_TOP = 2000

/** The track is not linear, as on Radarr: a size sits at its value to the power 1/1.1 along the track, so small sizes
    get a little more room than large ones. */
const CURVE = 1.1
export const toTrack = (mb: number) => Math.pow(mb, 1 / CURVE)
/** The size at a point of the track, to 0.1 MB per minute. */
export const fromTrack = (point: number) => Math.round(Math.pow(Math.max(point, 0), CURVE) * 10) / 10
const TRACK_END = toTrack(SLIDER_TOP)

type Thumb = 'min' | 'preferred' | 'max'

const clamp = (value: number, low: number, high: number) => Math.min(Math.max(Math.round(value * 10) / 10, low), high)

/** Where a thumb sits: no preferred size and no maximum show at the end of the track. A preferred size never sits
    past the maximum. */
function positions(limits: SizeLimits) {
  const max = Math.min(limits.max ?? SLIDER_TOP, SLIDER_TOP)
  const min = Math.min(limits.min, max)
  const preferred = Math.min(Math.max(limits.preferred ?? SLIDER_TOP, min), max)
  return { min, preferred, max }
}

/** The limits after one thumb moves to `value`. The thumbs keep their order: minimum, preferred, maximum. */
export function moveThumb(limits: SizeLimits, thumb: Thumb, value: number): SizeLimits {
  const at = positions(limits)
  if (thumb === 'min') return { ...limits, min: clamp(value, 0, at.preferred) }
  if (thumb === 'preferred') {
    const next = clamp(value, Math.max(at.min, 1), at.max)
    return { ...limits, preferred: next >= SLIDER_TOP ? null : next }
  }
  const next = clamp(value, Math.max(limits.preferred ?? 0, at.min, 1), SLIDER_TOP)
  return { ...limits, max: next >= SLIDER_TOP ? null : next }
}

const THUMBS: { thumb: Thumb; label: string }[] = [
  { thumb: 'min', label: 'Minimum' },
  { thumb: 'preferred', label: 'Preferred' },
  { thumb: 'max', label: 'Maximum' },
]

const sayValue = (limits: SizeLimits, thumb: Thumb) => {
  const value = limits[thumb]
  if (thumb === 'min') return `${value} MB per minute`
  return value === null ? 'No Limit' : `${value} MB per minute`
}

/** Three thumbs on one track, as on Radarr's size page: minimum, preferred and maximum size in MB per minute.
    `onChange` runs for each step of a drag or key press; `onCommit` runs when a pointer drag ends. */
export function SizeSlider({
  limits,
  name,
  onChange,
  onCommit,
}: {
  limits: SizeLimits
  name: string
  onChange: (limits: SizeLimits) => void
  onCommit: (limits: SizeLimits) => void
}) {
  const track = useRef<HTMLDivElement>(null)
  const live = useRef(limits)
  const drag = useRef<Thumb | undefined>(undefined)
  const at = positions(limits)
  const percent = (value: number) => `${(toTrack(value) / TRACK_END) * 100}%`

  const valueAt = (clientX: number) => {
    const rect = track.current?.getBoundingClientRect()
    if (!rect || rect.width === 0) return 0
    return fromTrack(((clientX - rect.left) / rect.width) * TRACK_END)
  }

  const down = (thumb: Thumb) => (event: PointerEvent<HTMLElement>) => {
    event.currentTarget.setPointerCapture(event.pointerId)
    drag.current = thumb
    live.current = limits
    event.currentTarget.focus()
  }
  const move = (event: PointerEvent<HTMLElement>) => {
    if (!drag.current) return
    const next = moveThumb(live.current, drag.current, valueAt(event.clientX))
    if (next.min === live.current.min && next.preferred === live.current.preferred && next.max === live.current.max) return
    live.current = next
    onChange(next)
  }
  const up = (event: PointerEvent<HTMLElement>) => {
    if (!drag.current) return
    drag.current = undefined
    event.currentTarget.releasePointerCapture(event.pointerId)
    onCommit(live.current)
  }

  const key = (thumb: Thumb) => (event: KeyboardEvent<HTMLElement>) => {
    // A key press moves the thumb along the track, not along the sizes: 1 step, 10 with Shift, PageUp or PageDown.
    const step = event.shiftKey ? 10 : 1
    const now = toTrack(thumb === 'min' ? at.min : thumb === 'preferred' ? at.preferred : at.max)
    const target: Record<string, number> = {
      ArrowRight: fromTrack(now + step),
      ArrowUp: fromTrack(now + step),
      ArrowLeft: fromTrack(now - step),
      ArrowDown: fromTrack(now - step),
      PageUp: fromTrack(now + 10),
      PageDown: fromTrack(now - 10),
      Home: 0,
      End: SLIDER_TOP,
    }
    const to = target[event.key]
    if (to === undefined) return
    event.preventDefault()
    onChange(moveThumb(limits, thumb, to))
  }

  return (
    <div className="size-slider">
      <div className="size-track" ref={track}>
        <span className="size-fill" style={{ left: percent(at.min), width: percent(at.max - at.min) }} />
        {THUMBS.map(({ thumb, label }) => (
          <span
            key={thumb}
            className="size-thumb"
            data-thumb={thumb}
            role="slider"
            tabIndex={0}
            aria-label={`${label} size for ${name}`}
            aria-valuemin={0}
            aria-valuemax={SLIDER_TOP}
            aria-valuenow={at[thumb]}
            aria-valuetext={sayValue(limits, thumb)}
            style={{ left: percent(at[thumb]) }}
            onPointerDown={down(thumb)}
            onPointerMove={move}
            onPointerUp={up}
            onPointerCancel={up}
            onKeyDown={key(thumb)}
          />
        ))}
      </div>
    </div>
  )
}
