import { afterEach, expect, test, vi } from 'vitest'
import type { NavigateFunction } from 'react-router'
import { TITLE_ART, arrivedByCard, closeTitle, openTitle, restoreCardFocus, toggleTitleHero } from './transition'

afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals(); document.documentElement.removeAttribute('data-opening') })

const card = () => {
  const el = document.createElement('button')
  el.innerHTML = '<span class="hm-art"></span>'
  return el
}

test('reduced motion opens immediately without a view transition', () => {
  document.documentElement.setAttribute('data-reduced-motion', '')
  const transition = vi.fn()
  Object.defineProperty(document, 'startViewTransition', { configurable: true, value: transition })
  try {
    const navigate = vi.fn() as unknown as NavigateFunction
    openTitle(navigate, card(), '/title/t1', { shelf: 'Just added', id: 't1' })
    expect(navigate).toHaveBeenCalledWith('/title/t1')
    expect(transition).not.toHaveBeenCalled()
    expect(arrivedByCard()).toBe(true) // so nothing on the page fades in
    expect(document.documentElement).not.toHaveAttribute('data-opening')
    const toggle = vi.fn()
    toggleTitleHero(toggle, true)
    expect(toggle).toHaveBeenCalledOnce()
    expect(transition).not.toHaveBeenCalled()
    expect(document.documentElement).not.toHaveAttribute('data-title-folding')
  } finally {
    Reflect.deleteProperty(document, 'startViewTransition')
  }
})

test('Back includes the hero in the page fade and preserves card focus', () => {
  const hero = document.createElement('section')
  hero.className = 'hero'
  hero.style.viewTransitionName = TITLE_ART
  document.body.append(hero)
  const seen: string[] = []
  const transition = vi.fn((update: () => void) => { seen.push(hero.style.viewTransitionName); update(); return { finished: Promise.resolve() } })
  Object.defineProperty(document, 'startViewTransition', { configurable: true, value: transition })
  try {
    openTitle(vi.fn() as unknown as NavigateFunction, card(), '/title/t1', { shelf: 'Just added', id: 't1' })
    vi.spyOn(history, 'state', 'get').mockReturnValue({ idx: 2 })
    const navigate = vi.fn() as unknown as NavigateFunction
    closeTitle(navigate)
    expect(navigate).toHaveBeenCalledWith(-1)
    expect(seen).toEqual([TITLE_ART, 'none'])
    expect(restoreCardFocus('Continue watching', 't1')).toBe(false)
    expect(restoreCardFocus('Just added', 't1')).toBe(true)
  } finally {
    hero.remove()
    Reflect.deleteProperty(document, 'startViewTransition')
  }
})

test('closing a title that was opened by a link goes to Home, not to the site before the app', () => {
  vi.spyOn(history, 'length', 'get').mockReturnValue(3)
  vi.spyOn(history, 'state', 'get').mockReturnValue({ idx: 0 })
  const navigate = vi.fn()
  closeTitle(navigate as unknown as NavigateFunction)
  expect(navigate).toHaveBeenCalledExactlyOnceWith('/', { replace: true })
})

test('phone: Back shrinks the title header into the card it was opened from, and the name lasts only for the transition', async () => {
  vi.stubGlobal('matchMedia', vi.fn((query: string) => ({ matches: query.includes('max-width: 760px'), media: query })))
  let finish!: () => void
  const finished = new Promise<void>((resolve) => { finish = resolve })
  Object.defineProperty(document, 'startViewTransition', { configurable: true, value: vi.fn((update: () => void) => { update(); return { finished } }) })
  const { shrinkName } = await import('./transition')
  const navigate = vi.fn() as unknown as NavigateFunction
  const el = card()
  document.body.append(el)
  openTitle(navigate, el, '/title/t1', { shelf: 'Just added', id: 't1' })
  const top = Object.assign(document.createElement('div'), { className: 'td-ph-top' })
  document.body.append(top)
  closeTitle(navigate)
  expect(top.style.viewTransitionName).toBe(TITLE_ART)
  expect(shrinkName('Just added', 't1')).toBe(true)
  expect(shrinkName('Just added', 't2')).toBe(false)
  el.querySelector<HTMLElement>('.hm-art')!.style.viewTransitionName = TITLE_ART // the card took it back
  finish()
  await finished
  await Promise.resolve()
  expect(shrinkName('Just added', 't1')).toBe(false)
  expect(el.querySelector<HTMLElement>('.hm-art')!.style.viewTransitionName).toBe('')
  el.remove(); top.remove()
  delete (document as { startViewTransition?: unknown }).startViewTransition
})

test('closing the title sheet photographs only the sheet: the root is marked until the transition ends, and the sheet drops its name in the new state', async () => {
  let finish!: () => void
  const finished = new Promise<void>((resolve) => { finish = resolve })
  const layer = Object.assign(document.createElement('dialog'), { className: 'modal-layer drawer-layer' })
  layer.append(Object.assign(document.createElement('div'), { className: 'drawer td-sheet-page' }))
  document.body.append(layer)
  const seen: { marked: boolean; name: string }[] = []
  const root = document.documentElement
  Object.defineProperty(document, 'startViewTransition', { configurable: true, value: vi.fn((update: () => void) => {
    seen.push({ marked: root.hasAttribute('data-closing-sheet'), name: layer.style.viewTransitionName })
    update()
    seen.push({ marked: root.hasAttribute('data-closing-sheet'), name: layer.style.viewTransitionName })
    return { finished }
  }) })
  try {
    const back = vi.fn()
    closeTitle(back as unknown as NavigateFunction, '/library/l1')
    expect(back).toHaveBeenCalledExactlyOnceWith('/library/l1', { replace: true })
    expect(seen).toEqual([{ marked: true, name: '' }, { marked: true, name: 'none' }])
    finish()
    await finished
    await Promise.resolve()
    expect(root).not.toHaveAttribute('data-closing-sheet')
  } finally {
    layer.remove()
    Reflect.deleteProperty(document, 'startViewTransition')
  }
})

test('under reduced motion a wide screen opens on the finished page, and a later click or move wins over the wait', async () => {
  document.documentElement.setAttribute('data-reduced-motion', '')
  const navigate = vi.fn()
  const open = (id: string, ready: Promise<unknown>) => openTitle(navigate as unknown as NavigateFunction, card(), `/title/${id}`, { shelf: 'Just added', id }, ready)
  const waits = () => { let done!: () => void; const ready = new Promise<void>((r) => { done = r }); return { ready, done } }
  const flush = () => new Promise((r) => setTimeout(r))
  const first = waits()
  open('t1', first.ready)
  expect(navigate).not.toHaveBeenCalled()
  const second = waits()
  open('t2', second.ready)
  first.done(); second.done()
  await flush()
  expect(navigate.mock.calls).toEqual([['/title/t2']])

  const third = waits()
  open('t3', third.ready)
  history.pushState(null, '', '#/library')
  third.done()
  await flush()
  expect(navigate).toHaveBeenCalledTimes(1)
})
