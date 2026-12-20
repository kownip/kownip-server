import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { PlayIcon, TipShape, useStateChange } from '@kow/shared'
import { isPartial, type Progress } from '../playback'
import { left } from './model'

/* ---- pieces ---- */

/** A round icon button: quiet at rest, glass on hover, with a tip that is drawn outside any scroller. */
export function IconBtn({ label, onClick, pressed, children }: { label: string; onClick: () => void; pressed?: boolean; children: ReactNode }) {
  const button = useStateChange<HTMLButtonElement>(pressed)
  return (
    <button ref={button} type="button" className="td-ibtn quiet" data-material="control" data-tip={label} aria-label={label} aria-pressed={pressed} onClick={onClick}>{children}</button>
  )
}

/** The space between a tip and its host, room for the arrow. */
const TIP_GAP = 10
/** The arrow keeps this far from the tip's ends, off the round corners. */
const TIP_ARROW_INSET = 12

interface TipPlace { text: string; host: DOMRect; above: boolean }

/** The one tooltip for every `data-tip` on the page; fixed, so a scroller's clipping never cuts it. Its arrow points
    at the middle of what it names. A tip on a bar at the foot of the window, or one that must not cover what is under
    its host, opens upwards (data-tip-side="top"). */
export function Tip() {
  const ref = useRef<HTMLDivElement>(null)
  const [tip, setTip] = useState<TipPlace>()
  const [pos, setPos] = useState<{ left: number; top: number; arrow: number }>()
  useEffect(() => {
    let current: HTMLElement | null = null
    const show = (t: EventTarget | null) => {
      const host = t instanceof Element ? t.closest<HTMLElement>('[data-tip]') : null
      if (host === current) return
      current = host
      setTip(host ? { text: host.dataset.tip!, host: host.getBoundingClientRect(), above: host.dataset.tipSide === 'top' } : undefined)
    }
    const over = (e: Event) => show(e.target)
    const hide = () => { current = null; setTip(undefined) }
    document.addEventListener('pointerover', over)
    document.addEventListener('focusin', over)
    document.addEventListener('pointerdown', hide)
    document.addEventListener('focusout', hide)
    addEventListener('scroll', hide, true)
    return () => {
      document.removeEventListener('pointerover', over)
      document.removeEventListener('focusin', over)
      document.removeEventListener('pointerdown', hide)
      document.removeEventListener('focusout', hide)
      removeEventListener('scroll', hide, true)
    }
  }, [])
  // Placed once its size is known: centred on the host, kept inside the window, the arrow still on the host.
  useLayoutEffect(() => {
    const el = ref.current
    if (!tip || !el) return setPos(undefined)
    const { host: r } = tip
    const centre = r.left + r.width / 2
    const left = Math.min(Math.max(8, centre - el.offsetWidth / 2), innerWidth - el.offsetWidth - 8)
    setPos({
      left,
      top: tip.above ? r.top - el.offsetHeight - TIP_GAP : r.bottom + TIP_GAP,
      arrow: Math.min(Math.max(TIP_ARROW_INSET, centre - left), el.offsetWidth - TIP_ARROW_INSET),
    })
  }, [tip])
  if (!tip) return null
  return (
    <div ref={ref} className="td-tip" role="tooltip" style={pos ? { left: pos.left, top: pos.top } : { visibility: 'hidden' }}>
      <TipShape side={tip.above ? 'above' : 'below'} arrow={pos?.arrow ?? 0} />
      <span>{tip.text}</span>
    </div>
  )
}

/** The episode row's filled action: the time left sits beside it when the item is part way through. */
export function PlayBtn({ label, progress, onClick }: { label: string; progress?: Progress | null; onClick: () => void }) {
  const remaining = isPartial(progress) ? left(progress) : undefined
  // The name is set on the button, so it still says what it plays when a narrow row folds the words away.
  return (
    <button type="button" className="btn primary td-primary" aria-label={remaining ? `${label}, ${remaining}` : label} onClick={onClick}>
      <PlayIcon filled /><span className="td-plbl">{label}</span>{remaining && <span className="td-left">{remaining}</span>}
    </button>
  )
}
