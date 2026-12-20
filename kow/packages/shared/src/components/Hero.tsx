import { useEffect, useLayoutEffect, useRef, useState, type ButtonHTMLAttributes, type CSSProperties, type ReactNode, type Ref, type RefObject } from 'react'
import { Menu, type MenuEntry } from './Menu'
import { Select } from './Fields'
import { ChevronIcon } from '../icons'
import { afterTransition } from '../motion/afterTransition'
import { useStateChange } from '../motion/stateChange'
import './Hero.css'

export interface HeroProps {
  /** Accessible name of the hero. */
  label: string
  /** A CSS `background` value for the picture: a `url(...)` or a gradient. */
  art: string
  /** 0-360. The scrim fades into this hue, so the text reads on any picture. */
  hue?: number
  /** Lives over the picture's top-left corner (a back button, a breadcrumb). */
  top?: ReactNode
  sectionRef?: Ref<HTMLElement>
  /** A `view-transition-name`, so a card the user clicked can morph into this hero. */
  transitionName?: string
  /** Skip the fade-in: the hero arrives already on screen (a card has just grown into it). */
  still?: boolean
  /** Show the next item: a chevron that fades in on the right of the picture when the pointer is there (always visible
      where there is no hover), and is a button for the keyboard. Leave unset for a hero with nothing to step through. */
  onNext?: () => void
  /** Show a matching control for the previous item. */
  onPrevious?: () => void
  /** The chevron's accessible name, e.g. "Next: Saltmarsh". */
  nextLabel?: string
  previousLabel?: string
  /** Direction and sequence of an explicit carousel step. */
  slide?: { direction: number; sequence: number }
  /** Optional adjacent carousel cards, rendered outside the visible area. */
  carouselPrevious?: ReactNode
  carouselNext?: ReactNode
  /** A keyboard stop for the hero as a whole, between `top` and the text block's buttons in the tab order. It rings the
      hero while focused, and Space or Enter calls `onToggle` (it is a button, `expanded` says what it has opened). */
  stop?: { label: string; expanded: boolean; onToggle: () => void }
  /** The text block: an eyebrow, `h1`, meta lines, then a `HeroActions`. */
  children: ReactNode
}

/** Text that picks its ink from the art right behind it. The picture is drawn at the hero's height, flush right, and its
    left edge is stretched to fill the rest (see Hero.css), so a point in the hero maps to a point in the picture.
    Each text element gets `data-ink="dark"` where that patch is bright enough that light text would not read. The blur
    layers darken what they show (see TitleDetail.css), so the sample is scaled by the same amount. Nothing is set for a
    gradient or a picture that cannot be read (no CORS): the default light text stays. */
const INK_TARGETS = '.hero-copy h1, .hero-meta, .hero-lede, .td-facts, .td-specs, .td-lede-toggle, [data-hero-ink]'
const SAMPLE_W = 64, SAMPLE_H = 36

type ArtPixels = { art: string; data: Uint8ClampedArray; ratio: number }

function paintInk(copy: RefObject<HTMLElement | null>, art: string, px: ArtPixels | null) {
    const root = copy.current?.closest<HTMLElement>('.hero')
    if (!root) return
    for (const el of root.querySelectorAll<HTMLElement>(INK_TARGETS)) delete el.dataset.ink
    if (!px || px.art !== art) { root.style.removeProperty('--hero-tint'); return }
    const box = root.getBoundingClientRect()
    if (!box.width || !box.height) return
    const imgW = box.height * px.ratio, imgLeft = box.width - imgW
    // The colour the blur at the bottom fades into: the average of the art under the text block, as the left edge's blur is on desktop.
    const copyTop = copy.current ? copy.current.getBoundingClientRect().top - box.top : box.height * 0.5
    const ty0 = Math.min(SAMPLE_H - 1, Math.max(0, Math.floor((copyTop / box.height) * SAMPLE_H)))
    const tx0 = Math.min(SAMPLE_W - 1, Math.max(0, Math.floor(((0 - imgLeft) / imgW) * SAMPLE_W))), tx1 = Math.min(SAMPLE_W - 1, Math.max(tx0, Math.ceil(((box.width - imgLeft) / imgW) * SAMPLE_W) - 1))
    let tr = 0, tg = 0, tb = 0, tn = 0
    for (let y = ty0; y < SAMPLE_H; y++) for (let x = tx0; x <= tx1; x++) {
      const i = (y * SAMPLE_W + x) * 4
      tr += px.data[i] ?? 0; tg += px.data[i + 1] ?? 0; tb += px.data[i + 2] ?? 0; tn++
    }
    if (tn) root.style.setProperty('--hero-tint', `rgb(${Math.round(tr / tn)} ${Math.round(tg / tn)} ${Math.round(tb / tn)})`)
    for (const el of root.querySelectorAll<HTMLElement>(INK_TARGETS)) {
      const r = el.getBoundingClientRect()
      if (!r.width || !r.height) continue
      const x0 = Math.min(1, Math.max(0, (r.left - box.left - imgLeft) / imgW)), x1 = Math.min(1, Math.max(0, (r.right - box.left - imgLeft) / imgW))
      const y0 = Math.min(1, Math.max(0, (r.top - box.top) / box.height)), y1 = Math.min(1, Math.max(0, (r.bottom - box.top) / box.height))
      const cx0 = Math.min(SAMPLE_W - 1, Math.floor(x0 * SAMPLE_W)), cx1 = Math.min(SAMPLE_W - 1, Math.max(cx0, Math.ceil(x1 * SAMPLE_W) - 1))
      const cy0 = Math.min(SAMPLE_H - 1, Math.floor(y0 * SAMPLE_H)), cy1 = Math.min(SAMPLE_H - 1, Math.max(cy0, Math.ceil(y1 * SAMPLE_H) - 1))
      let sum = 0, n = 0
      for (let y = cy0; y <= cy1; y++) for (let x = cx0; x <= cx1; x++) {
        const i = (y * SAMPLE_W + x) * 4
        sum += 0.2126 * (px.data[i] ?? 0) + 0.7152 * (px.data[i + 1] ?? 0) + 0.0722 * (px.data[i + 2] ?? 0)
        n++
      }
      if (n && (sum / n / 255) * 0.8 > 0.5) el.dataset.ink = 'dark'
    }
}

/** The soft backdrop of each art, as a tiny pre-blurred picture that the wide layer stretches. A CSS blur over a
    layer that wide is drawn tile by tile in Safari: each 512px tile is blurred on its own, which leaves seams and
    black squares behind the glass over it. The CSS blur stays as the fallback for art that cannot be read. */
const SOFT = new Map<string, string>()

const SOFT_W = 256, SOFT_H = 144

/** A blurred copy of `img`, SOFT_W x SOFT_H, as a data URL ('' where the canvas cannot be read). */
function soften(img: HTMLImageElement): string {
  const canvas = document.createElement('canvas')
  canvas.width = SOFT_W; canvas.height = SOFT_H
  const ctx = canvas.getContext('2d', { willReadFrequently: true })
  if (!ctx) return ''
  ctx.imageSmoothingQuality = 'high'
  ctx.drawImage(img, 0, 0, SOFT_W, SOFT_H)
  const image = ctx.getImageData(0, 0, SOFT_W, SOFT_H)
  const px = image.data
  const line = new Float32Array(Math.max(SOFT_W, SOFT_H) * 3)
  /** One box pass of radius `r` along each row (`along` = 'x') or each column, edges clamped, with a running sum. */
  const box = (along: 'x' | 'y', r: number) => {
    const [n, lines] = along === 'x' ? [SOFT_W, SOFT_H] : [SOFT_H, SOFT_W]
    const at = (l: number, i: number) => (along === 'x' ? l * SOFT_W + i : i * SOFT_W + l) * 4
    for (let l = 0; l < lines; l++) {
      for (let i = 0; i < n; i++) for (let k = 0; k < 3; k++) line[i * 3 + k] = px[at(l, i) + k] ?? 0
      for (let k = 0; k < 3; k++) {
        let sum = 0
        for (let i = -r; i <= r; i++) sum += line[Math.min(n - 1, Math.max(0, i)) * 3 + k] ?? 0
        for (let i = 0; i < n; i++) {
          px[at(l, i) + k] = sum / (2 * r + 1)
          sum += (line[Math.min(n - 1, i + r + 1) * 3 + k] ?? 0) - (line[Math.max(0, i - r) * 3 + k] ?? 0)
        }
      }
    }
  }
  // Three box passes each way come close to a Gaussian about as wide as the CSS blur(80px) on the stretched layer.
  for (let pass = 0; pass < 3; pass++) { box('x', 8); box('y', 8) }
  ctx.putImageData(image, 0, 0)
  return canvas.toDataURL()
}

/** The wide blur layer for `art`: its soft picture once there is one, else the art under the CSS blur. The key makes a
    new element when the soft picture arrives: React updating `background` in place would reset the size and repeat. */
function WideBlur({ art }: { art: string }) {
  const soft = SOFT.get(art)
  return <div key={soft ? 'soft' : 'css'} className="hero-art hero-wide-blur" aria-hidden="true"
    style={{ background: soft ? `url("${soft}")` : art, backgroundSize: '115% 100%', backgroundPosition: '35% center', backgroundRepeat: 'no-repeat', filter: soft ? 'none' : undefined }} />
}

function useArtInk(art: string, copy: RefObject<HTMLElement | null>) {
  const pixels = useRef<ArtPixels | null>(null)
  const [, setSoftened] = useState<string>()
  useEffect(() => {
    const apply = () => paintInk(copy, art, pixels.current)
    const src = /url\(\s*(?:"([^"]+)"|'([^']+)'|([^)\s]+))\s*\)/.exec(art)
    const url = src?.[1] ?? src?.[2] ?? src?.[3]
    if (!url) return
    let live = true
    const img = new Image()
    img.crossOrigin = 'anonymous'
    img.onload = () => {
      try {
        const canvas = document.createElement('canvas')
        canvas.width = SAMPLE_W; canvas.height = SAMPLE_H
        const ctx = canvas.getContext('2d', { willReadFrequently: true })
        if (!ctx || !live) return
        ctx.drawImage(img, 0, 0, SAMPLE_W, SAMPLE_H)
        pixels.current = { art, data: ctx.getImageData(0, 0, SAMPLE_W, SAMPLE_H).data, ratio: img.naturalWidth / img.naturalHeight }
        apply()
        if (!SOFT.has(art)) {
          const soft = soften(img)
          if (soft) {
            if (SOFT.size >= 32) SOFT.delete(SOFT.keys().next().value ?? '')
            SOFT.set(art, soft)
            setSoftened(art)
          }
        }
      } catch { /* a tainted canvas: leave the default */ }
    }
    img.src = url
    return () => { live = false; img.onload = null }
  }, [art, copy])
  // The text changes with the page (a new season, a longer description) and with the width, so measure after each render too.
  useEffect(() => { paintInk(copy, art, pixels.current) })
  useEffect(() => {
    const el = copy.current?.closest<HTMLElement>('.hero')
    if (!el || typeof ResizeObserver === 'undefined') return
    const watch = new ResizeObserver(() => paintInk(copy, art, pixels.current))
    watch.observe(el)
    return () => watch.disconnect()
  }, [art, copy])
}

/** The billboard at the top of Home and of a title's page. The picture sits on the right, over a blurred
    extension that gives the copy a quieter background. */
export function Hero({ label, art, hue = 0, top, sectionRef, transitionName, still, onNext, onPrevious, nextLabel, previousLabel, slide, carouselPrevious, carouselNext, stop, children }: HeroProps) {
  const copy = useRef<HTMLDivElement>(null)
  const [artTransition, setArtTransition] = useState<{ art: string; hue: number; outgoing?: { art: string; hue: number } }>({ art, hue })
  if (artTransition.art !== art || artTransition.hue !== hue) {
    setArtTransition({ art, hue, outgoing: artTransition.art === art ? artTransition.outgoing : { art: artTransition.art, hue: artTransition.hue } })
  }
  useArtInk(art, copy)
  const fill = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    if (!slide) return
    const elements = [fill.current, copy.current].filter((el): el is HTMLDivElement => !!el)
    for (const el of elements) {
      el.classList.remove('hero-sliding')
      el.dataset.slid = ''
      el.style.setProperty('--hero-slide-from', slide.direction > 0 ? '8%' : '-8%')
      // Offset the zoom so the backdrop enters from the selected direction.
      el.style.setProperty('--hero-art-slide-from', slide.direction > 0 ? '8%' : '-18%')
      void el.offsetWidth // restart the animation on repeated steps in the same direction
      el.classList.add('hero-sliding')
    }
    // `reduced-fade` is the same step under reduced motion.
    const done = (event: AnimationEvent) => { if (['hero-slide', 'hero-slide-art', 'reduced-fade'].includes(event.animationName)) (event.currentTarget as HTMLElement).classList.remove('hero-sliding') }
    elements.forEach((el) => el.addEventListener('animationend', done))
    return () => elements.forEach((el) => el.removeEventListener('animationend', done))
  }, [slide])
  const [foot, setFoot] = useState(300) // the text block's height: the blur starts where the text does
  useLayoutEffect(() => {
    const el = copy.current
    if (!el) return
    setFoot(el.offsetHeight)
    const watch = typeof ResizeObserver === 'undefined' ? undefined : new ResizeObserver(() => setFoot(el.offsetHeight))
    // The border box: on Home the block's padding follows the first shelf's height, which arrives after the text.
    watch?.observe(el, { box: 'border-box' })
    return () => watch?.disconnect()
  }, [])
  return (
    <section ref={sectionRef} className="hero" tabIndex={-1} data-material="tile" style={{ '--foot': `${foot}px`, viewTransitionName: transitionName } as CSSProperties} aria-label={label}>
      <div ref={fill} className={`hero-fill${still ? ' is-still' : ''}`} style={{ '--hh': hue } as CSSProperties}>
        <WideBlur art={art} />
        <div className="hero-art hero-blur"><div className="hero-edge-frame"><div className="hero-edge" style={{ background: art, backgroundSize: 'auto 100%', backgroundPosition: 'left center', backgroundRepeat: 'no-repeat' }} /></div></div>
        <div key={`picture:${art}`} className="hero-art hero-picture" style={{ background: art, backgroundSize: 'auto 100%', backgroundPosition: 'right center', backgroundRepeat: 'no-repeat' }} />
        <div className="hero-deep hero-deep-1" aria-hidden="true">
          <div className="hero-art hero-blur"><div className="hero-edge-frame"><div className="hero-edge" style={{ background: art, backgroundSize: 'auto 100%', backgroundPosition: 'left center', backgroundRepeat: 'no-repeat' }} /></div></div>
          <div className="hero-art hero-picture" style={{ background: art, backgroundSize: 'auto 100%', backgroundPosition: 'right center', backgroundRepeat: 'no-repeat' }} />
        </div>
        <div className="hero-deep hero-deep-2" aria-hidden="true">
          <div className="hero-art hero-blur"><div className="hero-edge-frame"><div className="hero-edge" style={{ background: art, backgroundSize: 'auto 100%', backgroundPosition: 'left center', backgroundRepeat: 'no-repeat' }} /></div></div>
          <div className="hero-art hero-picture" style={{ background: art, backgroundSize: 'auto 100%', backgroundPosition: 'right center', backgroundRepeat: 'no-repeat' }} />
        </div>
        {artTransition.outgoing && <div key={art} className="hero-outgoing" aria-hidden="true" style={{ '--hh': artTransition.outgoing.hue } as CSSProperties}>
          <WideBlur art={artTransition.outgoing.art} />
          <div className="hero-art hero-picture" style={{ background: artTransition.outgoing.art, backgroundSize: 'auto 100%', backgroundPosition: 'right center', backgroundRepeat: 'no-repeat' }} />
        </div>}
        {[...(artTransition.outgoing ? [artTransition.outgoing.art] : []), art].map((layerArt) => (
          <div key={`safari:${layerArt}`} className={`hero-safari-layer${artTransition.outgoing && layerArt === art ? ' is-entering' : ''}`} aria-hidden="true">
            <WideBlur art={layerArt} />
            <div className="hero-art hero-picture" style={{ background: layerArt, backgroundSize: 'auto 100%', backgroundPosition: 'right center', backgroundRepeat: 'no-repeat' }} />
          </div>
        ))}
        <div className="hero-scrim" />
      </div>
      {top && <div className="hero-top">{top}</div>}
      {stop && <button type="button" className="hero-stop" aria-label={stop.label} aria-expanded={stop.expanded} onClick={stop.onToggle} />}
      <div ref={copy} className="hero-copy">{children}</div>
      {carouselPrevious && <div className="hero-carousel-neighbor hero-carousel-previous" aria-hidden="true">{carouselPrevious}</div>}
      {carouselNext && <div className="hero-carousel-neighbor hero-carousel-next" aria-hidden="true">{carouselNext}</div>}
      {onPrevious && (
        <button type="button" className="hero-next hero-previous" aria-label={previousLabel ?? 'Previous'} onClick={onPrevious}>
          <span className="hero-next-disc" data-material="control"><ChevronIcon /></span>
        </button>
      )}
      {onNext && (
        <button type="button" className="hero-next" aria-label={nextLabel ?? 'Next'} onClick={onNext}>
          <span className="hero-next-disc" data-material="control"><ChevronIcon /></span>
        </button>
      )}
    </section>
  )
}

/** The row under the text: buttons first, then (for a movie) the selectors after a divider. */
export function HeroActions({ children, className }: { children: ReactNode; className?: string }) {
  return <div className={['hero-actions', className].filter(Boolean).join(' ')}>{children}</div>
}

/** The artwork replaces the heading's text while preserving its accessible name. With `onOpen` the title is a button
    (it opens the title's information), named by the title. */
export function HeroTitle({ title, src, onOpen }: { title: string; src?: string; onOpen?: () => void }) {
  const [failed, setFailed] = useState(false)
  const content = src && !failed ? <img className="hero-logo" src={src} alt={title} onError={() => setFailed(true)} /> : <span className="hero-title-text">{title}</span>
  // The release of a press pops the clear art past its size and back (Hero.css). The information opens when that ends,
  // so the pop is seen. A click with no press in it (a key, reduced motion) leaves the art at its size and opens at once.
  const cancelOpen = useRef<() => void>(undefined)
  useEffect(() => () => cancelOpen.current?.(), [])
  const open = (button: HTMLButtonElement) => {
    cancelOpen.current?.()
    const scale = getComputedStyle(button).scale
    if (scale === 'none' || scale === '' || scale === '1') { onOpen?.(); return }
    cancelOpen.current = afterTransition(button, 'scale', () => onOpen?.())
  }
  return <h1>{onOpen ? <button type="button" className="hero-title-btn" aria-haspopup="dialog" title="Title information" onClick={(event) => open(event.currentTarget)}>{content}</button> : content}</h1>
}

export function HeroDivider() {
  return <i className="hero-vr" aria-hidden="true" />
}

interface HeroButtonProps extends Omit<ButtonHTMLAttributes<HTMLButtonElement>, 'className'> {
  /** The one filled action in the hero. */
  primary?: boolean
}

/** The state of a button that turns one over: `aria-pressed`, when it has it. */
const stateOf = (pressed: ButtonHTMLAttributes<HTMLButtonElement>['aria-pressed']) => (pressed === undefined ? undefined : String(pressed))

/** A hero action with a word on it: 52px tall, radius 14. */
export function HeroButton({ primary, children, ...rest }: HeroButtonProps) {
  const button = useStateChange<HTMLButtonElement>(stateOf(rest['aria-pressed']))
  return <button ref={button} type="button" className={`btn hero-btn${primary ? ' primary' : ''}`} data-material={primary ? undefined : 'control'} {...rest}>{children}</button>
}

/** A hero action that is only an icon, as tall as `HeroButton`. `tip` is read by a page-level tooltip, if it has one. */
export function HeroIconButton({ label, tip, children, ...rest }: Omit<ButtonHTMLAttributes<HTMLButtonElement>, 'className' | 'aria-label'> & { label: string; tip?: boolean }) {
  const button = useStateChange<HTMLButtonElement>(stateOf(rest['aria-pressed']))
  return <button ref={button} type="button" className="btn hero-btn hero-icon" data-material="control" aria-label={label} data-tip={tip ? label : undefined} {...rest}>{children}</button>
}

/** The hero's "more" menu: an icon button that opens a menu. */
export function HeroMenu({ label, items, children }: { label: string; items: MenuEntry[]; children: ReactNode }) {
  return <Menu label={label} items={items} alignStart triggerClassName="btn hero-btn hero-icon" triggerMaterial="control" triggerLabel={label}>{children}</Menu>
}

/** One playback choice: a pill that shows the current value and opens a short list. With one choice or none it shows
    the value and does not open, so the pill still says what will play. */
export function HeroSelector({ name, value, items }: { name: string; value: string; items: MenuEntry[] }) {
  return <Select name={name} value={value} items={items} className="hero-sel" glass />
}
