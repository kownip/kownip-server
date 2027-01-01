import { useEffect, useEffectEvent, useImperativeHandle, useRef, useState, type ReactNode, type Ref } from 'react'
import { afterTransition, swallowNextClick } from '@kow/shared'
import './SwipeRow.css'

/** One thing a swipe does: its name and icon (shown in the strip the row uncovers), its colour, and the work. */
export interface SwipeChoice {
  label: string; icon: ReactNode; tone: 'accent' | 'positive' | 'warning'; run: () => void
}
export interface SwipeChoices { leftShort?: SwipeChoice; leftLong?: SwipeChoice; rightShort?: SwipeChoice; rightLong?: SwipeChoice }

type Dir = 'left' | 'right'
type Stage = 0 | 1 | 2
/** Swipes the row as a finger does, for a demonstration. `pull` moves the finger to `dx` px from where it landed (negative
    is left); `release` lifts it, which runs the action; `cancel` lifts it and runs nothing. */
export interface SwipeHand { pull: (dx: number) => void; release: () => void; cancel: () => void }
/** How far the row moves before a direction is taken, and before the short action counts. */
const SLOP = 10
const SHORT_AT = 72
/** The long action counts past this share of the row's width (and at least 60px past the short one). */
const LONG_SHARE = 0.55
/** With nothing on a side the row gives a little and springs back. */
const RESIST = 24

/** Where a pull of `pull` px (always positive) lands: 0 nothing, 1 the short action, 2 the long one. */
export function swipeStage(pull: number, width: number, short: boolean, long: boolean): Stage {
  if (long && pull >= Math.max(SHORT_AT + 60, width * LONG_SHARE)) return 2
  return short && pull >= SHORT_AT ? 1 : 0
}

/** A list row that a finger can pull sideways: the row slides and uncovers the action, a glass disc tinted in the action's colour, that a
    release would run (a short pull, then a long one further on). Release runs it and the row springs back. Touch only:
    a mouse and the keyboard use the row's own button, and every action is also in the episode's sheet. A swipe never
    opens the row. Vertical moves stay page scrolling, and once the row takes a drag the sheet under it does not. */
export function SwipeRow({ className, choices, hand, children, ...rest }: { className?: string; choices: SwipeChoices; hand?: Ref<SwipeHand>; children: ReactNode } & Record<`data-${string}`, string | undefined>) {
  const row = useRef<HTMLLIElement>(null)
  const over = useRef<HTMLDivElement>(null)
  // The listeners read the current choices without re-subscribing on every render.
  const sides = useEffectEvent((dir: Dir) => dir === 'left' ? { short: choices.leftShort, long: choices.leftLong } : { short: choices.rightShort, long: choices.rightLong })
  const [view, setView] = useState<{ dir: Dir; stage: Stage } | null>(null)
  const driver = useRef<SwipeHand>(null)
  useImperativeHandle(hand, () => ({
    pull: (dx) => driver.current?.pull(dx),
    release: () => driver.current?.release(),
    cancel: () => driver.current?.cancel(),
  }), [])

  useEffect(() => {
    const el = row.current
    const slider = over.current
    if (!el || !slider) return
    let drag: { x: number; y: number; mode: 'pending' | 'drag' | 'scroll'; dir: Dir; stage: Stage; shown: boolean } | null = null
    let cancelSwallow = () => {}
    let cancelSettle = () => {}
    const place = (x: number) => {
      el.style.setProperty('--sw-x', `${Math.abs(x)}px`)
      el.style.setProperty('--sw-move', `${x}px`)
    }
    // The row springs back; the strip goes once it is home, unless a new drag begins first.
    const release = () => {
      el.removeAttribute('data-sw-dragging')
      place(0)
      cancelSettle = afterTransition(slider, 'translate', () => setView(null))
    }
    const take = (d: NonNullable<typeof drag>) => {
      d.mode = 'drag'
      cancelSettle()
      el.setAttribute('data-sw-dragging', '')
    }
    const pullTo = (d: NonNullable<typeof drag>, dx: number) => {
      const dir: Dir = dx < 0 ? 'left' : 'right'
      const { short, long } = sides(dir)
      const width = el.offsetWidth || 1
      const raw = Math.abs(dx)
      // Past 80% of the width the row moves at a fifth of the finger's pace, so it never leaves the screen.
      const far = width * 0.8
      const pull = !short && !long ? Math.min(raw * 0.2, RESIST) : raw > far ? far + (raw - far) * 0.2 : raw
      const stage = swipeStage(pull, width, !!short, !!long)
      place(dir === 'left' ? -pull : pull)
      if (dir !== d.dir || stage !== d.stage || !d.shown) {
        d.shown = true
        d.dir = dir
        d.stage = stage
        setView({ dir, stage })
      }
    }
    const runFor = (d: NonNullable<typeof drag>) => {
      const { short, long } = sides(d.dir)
      const choice = d.stage === 2 ? long : d.stage === 1 ? short : undefined
      choice?.run()
    }
    const fresh = (x: number, y: number): NonNullable<typeof drag> => ({ x, y, mode: 'pending', dir: 'left', stage: 0, shown: false })
    const lift = (run: boolean) => {
      const d = drag
      drag = null
      if (!d || d.mode !== 'drag') return
      release()
      if (run) runFor(d)
    }
    driver.current = {
      pull: (dx) => {
        drag ??= fresh(0, 0)
        if (drag.mode !== 'drag') take(drag)
        pullTo(drag, dx)
      },
      release: () => lift(true),
      cancel: () => lift(false),
    }
    const start = (e: TouchEvent) => {
      const t = e.touches[0]
      drag = e.touches.length === 1 && t ? fresh(t.clientX, t.clientY) : null
    }
    const move = (e: TouchEvent) => {
      const t = e.touches[0]
      if (!drag || !t || drag.mode === 'scroll') return
      const dx = t.clientX - drag.x
      const dy = t.clientY - drag.y
      if (drag.mode === 'pending') {
        if (Math.abs(dy) >= SLOP && Math.abs(dy) >= Math.abs(dx)) { drag.mode = 'scroll'; return }
        if (Math.abs(dx) < SLOP || Math.abs(dx) < Math.abs(dy) * 1.2) return
        take(drag)
      }
      // The row has the drag: the page does not scroll and the sheet does not follow.
      if (e.cancelable) e.preventDefault()
      e.stopPropagation()
      pullTo(drag, dx)
    }
    const end = (e: TouchEvent) => {
      if (drag?.mode === 'drag') {
        e.stopPropagation()
        cancelSwallow = swallowNextClick(el)
      }
      lift(e.type !== 'touchcancel')
    }
    el.addEventListener('touchstart', start, { passive: true })
    el.addEventListener('touchmove', move, { passive: false })
    el.addEventListener('touchend', end)
    el.addEventListener('touchcancel', end)
    return () => {
      el.removeEventListener('touchstart', start)
      el.removeEventListener('touchmove', move)
      el.removeEventListener('touchend', end)
      el.removeEventListener('touchcancel', end)
      cancelSwallow()
      cancelSettle()
    }
  }, [])

  const side = view && (view.dir === 'left' ? { short: choices.leftShort, long: choices.leftLong } : { short: choices.rightShort, long: choices.rightLong })
  const shown = side && (view.stage === 2 ? side.long : side.short ?? side.long)
  return (
    <li ref={row} data-sideways="" className={['sw', className].filter(Boolean).join(' ')} {...rest}>
      {view && shown && (
        <div className="sw-under" aria-hidden="true" data-side={view.dir} data-stage={view.stage} data-tone={shown.tone}>
          <span key={`${view.stage}-${shown.label}`} className="sw-act">
            <span className="sw-disc" data-material="control">{shown.icon}</span>
            <span className="sw-name">{shown.label}</span>
          </span>
        </div>
      )}
      <div ref={over} className="sw-over">{children}</div>
    </li>
  )
}
