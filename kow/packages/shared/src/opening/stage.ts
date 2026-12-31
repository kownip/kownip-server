import { backdropCss, parseColor } from '../components/backdropCanvas'
import { OPENING_COLORS } from './colors'
import { NAME_DOT, NAME_LETTERS } from './name'
import { drawPuff, pictureWidth } from './puff'
import {
  CORE, GROUND, LEAVE, LOGO, LONGEST, OUT, PUFF, puffTrack, SHADE, SHIMMER, SKETCH_WIDTH, START, STILL_GROUND, STILL_LENGTH, STILL_LOGO,
  STROKE, unitFor, type Frame, type Track,
} from './script'
import type { SchemeId } from '../scheme'

export interface OpeningLook {
  scheme: SchemeId
  /** Reduced motion: the finished logo fades in and out, and nothing moves. */
  still: boolean
  /** Surfaces are solid (reduced transparency): the page has no colours behind it, so the opening has no light. */
  solid: boolean
}

export interface OpeningStage {
  /** There is something to see behind it: it goes as soon as the logo was seen as a whole. */
  ready: () => void
  /** The person does not want to wait: it goes now. */
  end: () => void
  /** Settles when it is out of the page. */
  gone: Promise<void>
}

/** Plays the opening over the page. Everything that moves is a layer of its own with only a transform or an opacity, and the browser gets
    the whole of it at once: the app loads behind it at the same time, and that work must not make it stutter. So a stroke that
    grows is a window that slides open or turns, not a dash that is drawn again. */
export function playOpening({ scheme, still, solid }: OpeningLook): OpeningStage {
  const colors = OPENING_COLORS[scheme]
  const cover = document.createElement('div')
  cover.className = 'kownip-opening'
  cover.ariaHidden = 'true'
  // `forced-color-adjust`: a high contrast mode would else draw every part of the logo as a block of one colour.
  cover.style.cssText = 'position:fixed;inset:0;z-index:2147483647;overflow:hidden;contain:strict;background:#000;touch-action:none;user-select:none;-webkit-user-select:none;cursor:default;forced-color-adjust:none'
  document.body.append(cover)

  const width = cover.clientWidth
  const u = unitFor(width)
  const px = (units: number) => `${+(units * u).toFixed(3)}px`
  /** A box of units in `parent`, on top of what is there. */
  const box = (parent: HTMLElement, x: number, y: number, w: number, h: number, css = '', html = '') => {
    const el = document.createElement('div')
    el.style.cssText = `position:absolute;left:${px(x)};top:${px(y)};width:${px(w)};height:${px(h)};${css}`
    el.innerHTML = html
    parent.append(el)
    return el
  }
  const css = (frame: Frame, all: Frame): Keyframe => ({
    offset: frame.at,
    easing: frame.ease,
    ...('opacity' in all && { opacity: frame.opacity }),
    ...(('x' in all || 'y' in all || 'wide' in all || 'turn' in all) && {
      transform: `translate(${px(frame.x ?? 0)},${px(frame.y ?? 0)}) rotate(${frame.turn ?? 0}deg) scale(${frame.wide ?? 1},${frame.high ?? 1})`,
    }),
  })
  const play = (el: HTMLElement, { from, length, ease, frames }: Track, more?: KeyframeAnimationOptions) => {
    const all: Frame = Object.assign({}, ...frames)
    return el.animate(frames.map((frame) => css(frame, all)), { delay: from - START, duration: length, easing: ease, fill: 'both', ...more })
  }

  // MARK: The light

  const ground = document.createElement('div')
  ground.style.cssText = 'position:absolute;inset:0'
  cover.append(ground)
  // With movement nobody sees the light before the hit. Its layers are large, and the app starts slower with them in the page, so they come in
  // on a clock, after the first work of the app. One that comes in late goes on from the right moment.
  const later: (() => void)[] = []
  const comesLater = (el: HTMLElement) => {
    el.style.display = 'none'
    later.push(() => { el.style.display = '' })
  }
  if (!still) comesLater(ground)
  /** With the middle of the logo at its origin. */
  const stage = document.createElement('div')
  stage.style.cssText = 'position:absolute;left:50%;top:46.875%'
  cover.append(stage)
  const fit = () => {
    ground.style.background = solid ? '#000' : backdropCss(colors.backdrop, cover.clientWidth, cover.clientHeight)
    // The layers keep the size they were made with: a phone that turns shows them larger or smaller.
    stage.style.scale = `${unitFor(cover.clientWidth) / u}`
  }
  fit()
  play(ground, still ? STILL_GROUND : GROUND)

  for (const light of still || solid ? [] : [PUFF, CORE]) {
    const picture = document.createElement('canvas')
    const size = pictureWidth(light)
    picture.style.cssText = `position:absolute;left:${px(0.1 * SKETCH_WIDTH - size / 2)};top:${px(-size / 2)};width:${px(size)};height:${px(size)}`
    stage.append(picture)
    play(picture, light === CORE ? puffTrack(CORE, PUFF) : puffTrack(light))
    comesLater(picture)
    later.push(() => drawPuff(picture, light, colors.backdrop.map((color) => parseColor(color).slice(0, 3))))
  }
  if (!still) {
    const [w, h] = [4 * 0.62 * SKETCH_WIDTH, 4 * 0.3 * SKETCH_WIDTH]
    const stops = Array.from({ length: 17 }, (_, i) => `rgba(0,0,0,${i === 16 ? 0 : (1 - (1 - 0.38 * Math.exp(-5.2 * (i / 16) ** 2)) ** (1 / 2.2)).toFixed(4)})`)
    const shade = box(stage, 0.02 * SKETCH_WIDTH - w / 2, -h / 2, w, h, `background:radial-gradient(closest-side,${stops.join()})`)
    play(shade, SHADE)
    comesLater(shade)
  }

  // MARK: The logo, in the coordinates of its drawing

  const logo = box(stage, -173.5, -60, 347, 120)
  const lockup = box(logo, 0, 0, 347, 120)
  const window_ = box(lockup, 98, 0, 260, 120, 'overflow:hidden')
  const stops = colors.logo.map((color, i) => `<stop offset="${i / 2}" stop-color="${color}"/>`).join('')
  const name = box(window_, 22.5, 36.5, 204, 55, '', `<svg viewBox="0 -43 204 55" width="100%" height="100%" style="display:block;overflow:visible"><linearGradient id="kownip-opening-dot" gradientUnits="userSpaceOnUse" x1="147.15" y1="-42.94" x2="156.33" y2="-34.43">${stops}</linearGradient><path fill="#fff" d="${NAME_LETTERS}"/><path fill="url(#kownip-opening-dot)" d="${NAME_DOT}"/></svg>`)

  const flight = box(lockup, 0, 0, 98, 120)
  const recoil = box(flight, 0, 0, 98, 120)
  const chevron = box(recoil, 0, 0, 98, 120)
  const inks = [44.125, 75.875].map((middle, i) => {
    const [w, h] = [STROKE + 18, 18]
    const turn = i ? 135 : 45
    const stroke = box(chevron, 47.625 - w / 2, middle - h / 2, w, h, `overflow:hidden;border-radius:${px(9)};transform:rotate(${turn}deg)`)
    const pen = box(stroke, 0, 0, w, h, `overflow:hidden;border-radius:${px(9)}`)
    const ink = box(pen, 0, -1, w, h + 2, `background:${strokeColor(colors.logo, 47.625, middle, w, h + 2, turn, u)}`)
    return { pen, ink }
  })

  const bar = box(lockup, 80, 18, 16, 84)
  const glass = box(bar, -2, -2, 20, 88, '', '<svg viewBox="-2 -2 20 88" width="100%" height="100%" style="display:block"><linearGradient id="kownip-opening-edge" x2="0" y2="1"><stop stop-color="#fff" stop-opacity=".75"/><stop offset=".5" stop-color="#fff" stop-opacity=".1"/><stop offset="1" stop-color="#fff" stop-opacity=".2"/></linearGradient><rect width="16" height="84" rx="8" fill="#fff" fill-opacity=".16" stroke="url(#kownip-opening-edge)" stroke-width="1.5"/></svg>')
  const inside = box(bar, 0, 0, 16, 84, `overflow:hidden;border-radius:${px(8)}`)
  const sheen = box(inside, -4, 0, 24, 46, `background:linear-gradient(#fff0,#fffffff2,#fff0);transform:translateY(${px(-60)})`)

  if (still) {
    play(logo, STILL_LOGO)
  } else {
    play(logo, LOGO.jolt)
    play(lockup, LOGO.lockup)
    play(name, LOGO.name)
    play(flight, LOGO.flight)
    play(recoil, LOGO.recoil)
    play(chevron, LOGO.paint)
    inks.forEach(({ pen, ink }, i) => {
      play(pen, LOGO.strokes[i]!)
      play(ink, LOGO.back[i]!)
    })
    play(bar, LOGO.bar)
    play(glass, LOGO.glass)
    play(sheen, LOGO.sheen)
    const light = box(bar, 0, 0, 16, 84)
    play(light, LOGO.light)
    // Each part of the line has a window, which ends where the parts beside it are. All windows lie on whole pixels, or a browser rounds
    // each of them in its own way and the line gets a step. The straight parts reach a little into the round ones, so no gap shows.
    const { floor, ceil } = Math
    const [upper, lower, out] = [floor(8 * u), ceil(76 * u), ceil(2 * u)]
    const part = (track: Track, x: number, y: number, right: number, bottom: number, path: string, turnsAt = 0) => {
      const place = (left: number, top: number) => `position:absolute;left:${left}px;top:${top}px;width:${right - x}px;height:${bottom - y}px`
      const [view, mover] = [document.createElement('div'), document.createElement('div')]
      view.style.cssText = `${place(x, y)};overflow:hidden`
      mover.style.cssText = `${place(0, 0)};transform-origin:${8 * u - x}px ${turnsAt * u - y}px`
      mover.innerHTML = `<svg viewBox="${x / u} ${y / u} ${(right - x) / u} ${(bottom - y) / u}" width="100%" height="100%" style="display:block"><path d="${path}" fill="none" stroke="#fff" stroke-width="2.6"/></svg>`
      view.append(mover)
      light.append(view)
      play(mover, track)
    }
    const [first, right, below, left, last] = LOGO.line
    part(first!, floor(8 * u), -out, ceil(16 * u) + out, upper, 'M7 0H8A8 8 0 0 1 16 8', 8)
    part(right!, floor(16 * u) - out, upper - 1, ceil(16 * u) + out, lower + 1, 'M16 0V84')
    part(below!, -out, lower, ceil(16 * u) + out, ceil(84 * u) + out, 'M16 76A8 8 0 0 1 0 76', 76)
    part(left!, -out, upper - 1, out, lower + 1, 'M0 0V84')
    part(last!, -out, -out, ceil(8 * u), upper, 'M0 8A8 8 0 0 1 8 0H9', 8)
  }

  // MARK: Time

  // Clocks of the browser's animations, so that they start with the first picture that is shown, as the rest does.
  const shown = cover.animate(null, still ? STILL_LENGTH : LEAVE - START)
  const due = cover.animate(null, LONGEST)
  let isShown = false
  let isReady = false
  let leaving = false
  const listeners = new AbortController()
  const { signal } = listeners
  let done = () => {}
  const gone = new Promise<void>((resolve) => { done = resolve })

  /** Gives way to the app. `quickly`: the person asked for it. */
  const leave = (quickly = false) => {
    if (leaving) return
    leaving = true
    const fade = quickly ? 150 : 320
    stage.animate({ opacity: [1, 0], ...(!quickly && !still && { transform: ['none', 'scale(1.12)'] }) }, { duration: fade, easing: OUT, fill: 'both' })
    const away = cover.animate({ opacity: [1, 0] }, { delay: quickly ? 0 : 130, duration: quickly ? 180 : 520, easing: OUT, fill: 'both' })
    void away.finished.then(() => {
      listeners.abort()
      cover.remove()
      done()
    })
  }

  // One thing at a time, so that none of it holds up the app.
  later.forEach((comes, i) => { void cover.animate(null, 250 + 20 * i).finished.then(comes) })
  void shown.finished.then(() => {
    isShown = true
    if (isReady) leave()
    else if (!still && !leaving) play(sheen, { ...SHIMMER, from: START }, { iterations: Infinity })
  })
  void due.finished.then(() => leave())

  window.addEventListener('resize', fit, { signal })
  // The click is the cover's own, so nothing below gets it, also not while it fades. A key goes on to the app, where the focus is.
  cover.addEventListener('click', () => leave(true), { signal })
  window.addEventListener('keydown', () => leave(true), { signal, capture: true })

  return {
    ready: () => {
      isReady = true
      if (isShown) leave()
    },
    end: () => leave(true),
    gone,
  }
}

/** The chevron's gradient, which runs from (19, 18) to (73, 102) of its drawing, for a box at (x, y) that is turned. */
function strokeColor(colors: readonly string[], x: number, y: number, w: number, h: number, turn: number, u: number): string {
  const [dx, dy] = [54, 84]
  const way = Math.hypot(dx, dy)
  const angle = (Math.atan2(dx, -dy) * 180) / Math.PI - turn
  const radians = (angle * Math.PI) / 180
  // CSS measures from where the line through the middle leaves the box.
  const half = (w * Math.abs(Math.sin(radians)) + h * Math.abs(Math.cos(radians))) / 2
  const first = half + ((19 - x) * dx + (18 - y) * dy) / way
  return `linear-gradient(${angle.toFixed(3)}deg,${colors.map((color, i) => `${color} ${((first + (way * i) / 2) * u).toFixed(2)}px`).join()})`
}
