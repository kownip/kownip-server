import { useEffect, useEffectEvent, useRef, type ReactNode } from 'react'
import { reducedMotion } from '@kow/shared'
import './preview.css'

/** The motion of previews that come into view together: one after another, so a tab full of them stays calm. */
let turn: Promise<unknown> = Promise.resolve()

/** Runs the scene's motion once: while it runs the stage has `data-playing`. Resolves when the last animation ends, or when
    `stop` ends it early. An animation without an end does not hold it. */
async function run(stage: HTMLElement): Promise<void> {
  if (reducedMotion() || typeof stage.getAnimations !== 'function') return
  stage.removeAttribute('data-playing')
  // Read a size between the two writes, so that a scene that is still playing starts again.
  void stage.offsetWidth
  const id = String(performance.now())
  stage.dataset.playing = id
  const ends = stage.getAnimations({ subtree: true }).filter((a) => a.effect?.getComputedTiming().endTime !== Infinity)
  await Promise.allSettled(ends.map((a) => a.finished))
  // A newer run took over: it ends itself.
  if (stage.dataset.playing === id) stop(stage)
}
const stop = (stage: HTMLElement) => stage.removeAttribute('data-playing')

/** The picture of a setting: what it does with the option that is chosen now. Give it to a row as `preview` (plan.tsx).
    - `children` is drawn art (PreviewScreen, DrawnArt, or the real component with made-up data). It is hidden from screen
      readers, and nothing in it can be pressed.
    - `caption` says in one sentence what the picture shows now. Only screen readers get it.
    - The art follows the setting: draw it from the setting's value and let CSS transitions move it to the new state.
    - A scene that needs more (a banner that turns a page) puts its `animation` under `[data-playing]`. It plays once when it
      comes into view, when `play` changes, and when the pointer enters it or a finger taps it. It must end, in less than
      5 seconds, in the state that is drawn without `data-playing`: that is all people with Reduce motion see. */
export function PreviewStage({ caption, play, size = 'regular', children }: {
  caption: string
  /** The value of the setting. */
  play?: string | number | boolean
  size?: 'regular' | 'tall'
  children: ReactNode
}) {
  const stage = useRef<HTMLDivElement>(null)
  const inView = useRef(false)

  useEffect(() => {
    const box = stage.current
    if (!box || typeof IntersectionObserver !== 'function') return
    // Whether the scene has played since the page opened; one that was cut short plays again.
    let seen = false
    let alive = true
    let waiting = false
    const ready = () => alive && inView.current && !document.hidden
    const arrive = () => {
      if (seen || waiting || !ready()) return
      waiting = true
      turn = turn.then(async () => {
        waiting = false
        if (seen || !ready()) return
        await run(box)
        seen = ready()
      })
    }
    const watch = new IntersectionObserver((entries) => {
      inView.current = entries.at(-1)!.isIntersecting
      if (inView.current) arrive()
      else stop(box)
    }, { threshold: 0.6 })
    const hidden = () => (document.hidden ? stop(box) : arrive())
    const point = () => { if (!box.dataset.playing) void run(box) }
    watch.observe(box)
    document.addEventListener('visibilitychange', hidden)
    box.addEventListener('pointerenter', point)
    return () => {
      alive = false
      watch.disconnect()
      document.removeEventListener('visibilitychange', hidden)
      box.removeEventListener('pointerenter', point)
      stop(box)
    }
  }, [])

  // The first value is not a change.
  const drawn = useRef(play)
  const changed = useEffectEvent(() => {
    if (drawn.current === play) return
    drawn.current = play
    if (stage.current && inView.current) void run(stage.current)
  })
  useEffect(() => changed(), [play])

  return (
    <figure className="pf-stage" data-size={size}>
      <div ref={stage} className="pf-stage-art" data-material="well" aria-hidden="true">
        <div className="pf-stage-scene" inert>{children}</div>
      </div>
      <figcaption>{caption}</figcaption>
    </figure>
  )
}

/** A miniature window of kownip on the stage. Size what is in it in `cqw` and `cqh`: 1cqw is 1% of the window's width. */
export function PreviewScreen({ className, children }: { className?: string; children: ReactNode }) {
  return <div className={className ? `pf-screen ${className}` : 'pf-screen'}>{children}</div>
}
