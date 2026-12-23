import { MemoryRouter } from 'react-router'
import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { Drawer, DrawerCancel, sheetCloses } from './Drawer'

afterEach(cleanup)

test('a drag down closes the sheet past 30% of its height or on a fast flick, and springs back otherwise', () => {
  expect(sheetCloses(119, 400, 0)).toBe(false)
  expect(sheetCloses(120, 400, 0)).toBe(true)
  expect(sheetCloses(40, 400, 0.8)).toBe(true)
  expect(sheetCloses(6, 400, 2)).toBe(false)
  expect(sheetCloses(-200, 400, 2)).toBe(false)
})

test('a touch drag past the threshold closes the sheet; a short one springs back', async () => {
  const onClose = vi.fn()
  render(<Drawer variant="bottom" title="Pilot" onClose={onClose}><p>Body</p></Drawer>)
  const panel = document.querySelector<HTMLElement>('.drawer-bottom')!
  Object.defineProperty(panel, 'offsetHeight', { value: 400 })
  const grab = panel.querySelector('.drawer-grab')!
  const drag = (to: number) => {
    fireEvent.touchStart(grab, { touches: [{ clientY: 100 }], timeStamp: 0 })
    fireEvent.touchMove(grab, { touches: [{ clientY: 100 + to / 2 }], timeStamp: 400 })
    fireEvent.touchMove(grab, { touches: [{ clientY: 100 + to }], timeStamp: 800 })
    fireEvent.touchEnd(grab, { changedTouches: [{ clientY: 100 + to }], timeStamp: 1000 })
  }
  drag(10) // too short for a flick or the threshold (jsdom gives the events no real time stamps)
  expect(onClose).not.toHaveBeenCalled()
  expect(panel.style.translate).toBe('')
  drag(300) // the sheet moves from the first step it takes: 150 of its 400px
  await vi.waitFor(() => expect(onClose).toHaveBeenCalled()) // nothing moves in jsdom, so it closes at once
})

/** jsdom has no Web Animations: these stand still until `finish`. */
function heldAnimations() {
  const made: { finish: () => void }[] = []
  Object.defineProperty(HTMLElement.prototype, 'animate', { configurable: true, value: () => {
    let finish!: () => void
    const finished = new Promise<void>((resolve) => { finish = resolve })
    const animation = { finished, currentTime: 0, cancel: () => undefined, onfinish: undefined as (() => void) | undefined }
    made.push({ finish: () => { animation.onfinish?.(); finish() } })
    return animation
  } })
  return { finishAll: async () => { made.splice(0).forEach((m) => m.finish()); await new Promise((r) => setTimeout(r)) } }
}
afterEach(() => { Reflect.deleteProperty(HTMLElement.prototype, 'animate') })

/** Drags the sheet far enough to close it. */
function dragClosed(panel: HTMLElement) {
  Object.defineProperty(panel, 'offsetHeight', { value: 400 })
  const grab = panel.querySelector('.drawer-grab')!
  fireEvent.touchStart(grab, { touches: [{ clientY: 100 }] })
  fireEvent.touchMove(grab, { touches: [{ clientY: 110 }] })
  fireEvent.touchMove(grab, { touches: [{ clientY: 310 }] })
  fireEvent.touchEnd(grab, { changedTouches: [{ clientY: 310 }] })
}

test('a sheet dragged closed slides out first, and the drag does not press what is under the finger', async () => {
  const { finishAll } = heldAnimations()
  const onClose = vi.fn()
  const press = vi.fn()
  render(<Drawer variant="bottom" title="Pilot" onClose={onClose}><button type="button" onClick={press}>Play</button></Drawer>)
  dragClosed(document.querySelector<HTMLElement>('.drawer-bottom')!)
  fireEvent.click(screen.getByRole('button', { name: 'Play' }))
  expect(press).not.toHaveBeenCalled()
  expect(onClose).not.toHaveBeenCalled()
  await finishAll()
  expect(onClose).toHaveBeenCalledTimes(1)
})

test('a sheet removed while it slides out does not call onClose', async () => {
  const { finishAll } = heldAnimations()
  const onClose = vi.fn()
  const { unmount } = render(<Drawer variant="bottom" title="Pilot" onClose={onClose}><p>Body</p></Drawer>)
  dragClosed(document.querySelector<HTMLElement>('.drawer-bottom')!)
  unmount()
  await finishAll()
  expect(onClose).not.toHaveBeenCalled()
})

test('a sheet says when it rests: in its place, with no finger on it, and not on its way out', async () => {
  const { finishAll } = heldAnimations()
  const onRest = vi.fn()
  render(<Drawer variant="bottom" title="Pilot" onRest={onRest} onClose={() => undefined}><p>Body</p></Drawer>)
  const panel = document.querySelector<HTMLElement>('.drawer-bottom')!
  const grab = panel.querySelector('.drawer-grab')!
  const said = () => { const calls = onRest.mock.calls.map(([resting]) => resting as boolean); onRest.mockClear(); return calls }
  expect(said()).toEqual([]) // it comes in
  await finishAll()
  expect(said()).toEqual([true])
  fireEvent.touchStart(grab, { touches: [{ clientY: 100 }] })
  expect(said()).toEqual([false])
  fireEvent.touchEnd(grab, { changedTouches: [{ clientY: 100 }] })
  expect(said()).toEqual([true]) // a tap
  Object.defineProperty(panel, 'offsetHeight', { value: 400 })
  fireEvent.touchStart(grab, { touches: [{ clientY: 100 }] })
  fireEvent.touchMove(grab, { touches: [{ clientY: 110 }] })
  fireEvent.touchMove(grab, { touches: [{ clientY: 118 }] })
  fireEvent.touchEnd(grab, { changedTouches: [{ clientY: 118 }] })
  expect(said()).toEqual([false]) // it springs back
  await finishAll()
  expect(said()).toEqual([true])
  dragClosed(panel)
  await finishAll()
  expect(said()).toEqual([false])
})

test('a drag goes on when what is under the finger leaves the page', async () => {
  const onClose = vi.fn()
  const { rerender } = render(<Drawer variant="bottom" title="Pilot" onClose={onClose}><p key="bar" data-testid="bar">Loading</p></Drawer>)
  const panel = document.querySelector<HTMLElement>('.drawer-bottom')!
  Object.defineProperty(panel, 'offsetHeight', { value: 400 })
  const bar = screen.getByTestId('bar')
  fireEvent.touchStart(bar, { touches: [{ clientY: 100 }] })
  fireEvent.touchMove(bar, { touches: [{ clientY: 110 }] })
  rerender(<Drawer variant="bottom" title="Pilot" onClose={onClose}><p key="text">Text</p></Drawer>)
  fireEvent.touchMove(bar, { touches: [{ clientY: 310 }] })
  expect(panel.style.translate).toBe('0 50%')
  fireEvent.touchEnd(bar, { changedTouches: [{ clientY: 310 }] })
  await vi.waitFor(() => expect(onClose).toHaveBeenCalledTimes(1))
})

test('a second finger in a drag sends the sheet back to its place', () => {
  const onClose = vi.fn()
  render(<Drawer variant="bottom" title="Pilot" onClose={onClose}><p>Body</p></Drawer>)
  const panel = document.querySelector<HTMLElement>('.drawer-bottom')!
  Object.defineProperty(panel, 'offsetHeight', { value: 400 })
  const grab = panel.querySelector('.drawer-grab')!
  fireEvent.touchStart(grab, { touches: [{ clientY: 100 }] })
  fireEvent.touchMove(grab, { touches: [{ clientY: 110 }] })
  fireEvent.touchMove(grab, { touches: [{ clientY: 310 }] })
  fireEvent.touchStart(grab, { touches: [{ clientY: 310 }, { clientY: 200 }] })
  expect(panel.style.translate).toBe('')
  expect(panel).not.toHaveAttribute('data-dragging')
  expect(onClose).not.toHaveBeenCalled()
})

test('the X and Cancel slide the sheet out, and close it once', async () => {
  const { finishAll } = heldAnimations()
  const onClose = vi.fn()
  render(<Drawer variant="bottom" title="Pilot" onClose={onClose} footer={<DrawerCancel />}><p>Body</p></Drawer>)
  fireEvent.click(screen.getByRole('button', { name: 'Close' }))
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
  expect(onClose).not.toHaveBeenCalled()
  await finishAll()
  expect(onClose).toHaveBeenCalledTimes(1)
})

test('a sheet with changes that are not saved stays in its place and asks, after the X and after a drag', async () => {
  const { finishAll } = heldAnimations()
  const onClose = vi.fn()
  render(<MemoryRouter><Drawer variant="bottom" title="Pilot" onClose={onClose} unsaved><p>Body</p></Drawer></MemoryRouter>)
  const panel = document.querySelector<HTMLElement>('.drawer-bottom')!
  const keep = () => fireEvent.click(screen.getByRole('button', { name: 'Keep editing' }))
  fireEvent.click(screen.getByRole('button', { name: 'Close' }))
  keep()
  dragClosed(panel)
  await finishAll()
  keep()
  expect(onClose).not.toHaveBeenCalled()
  expect(panel.style.translate).toBe('')
  expect(panel).not.toHaveAttribute('data-closing')
})

test.each([
  ['the close button', () => fireEvent.click(document.querySelector('.drawer-close')!)],
  ['Escape', () => fireEvent.keyDown(document.querySelector('dialog')!, { key: 'Escape' })],
  ['the backdrop', () => {
    const backdrop = document.querySelector('.drawer-backdrop')!
    fireEvent.pointerDown(backdrop)
    fireEvent.click(backdrop)
  }],
])('a fading modal closed with %s stays until it has faded out, then closes once', (_name, close) => {
  vi.useFakeTimers()
  // jsdom has no style sheet, so the panel gets its fade here.
  vi.spyOn(window, 'getComputedStyle').mockImplementation(() => ({ transitionProperty: 'opacity', transitionDuration: '0.22s', transitionDelay: '0s' }) as CSSStyleDeclaration)
  const onClose = vi.fn()
  render(<Drawer variant="modal" fade title="Pilot" onClose={onClose}><p>Body</p></Drawer>)
  close()
  vi.advanceTimersByTime(200)
  close()
  expect(onClose).not.toHaveBeenCalled()
  vi.advanceTimersByTime(100)
  expect(onClose).toHaveBeenCalledTimes(1)
  vi.restoreAllMocks()
  vi.useRealTimers()
})

test('a mouse press on a link in the grab area leaves the pointer to the link; only a drag takes it', async () => {
  const onClose = vi.fn()
  render(<Drawer variant="bottom" title="Film" onClose={onClose}><div data-drawer-grab=""><a href="#/title/1">Open</a><p>Name</p></div></Drawer>)
  const panel = document.querySelector<HTMLElement>('.drawer-bottom')!
  Object.defineProperty(panel, 'offsetHeight', { value: 400 })
  let held = false
  panel.setPointerCapture = () => { held = true }
  panel.hasPointerCapture = () => held
  const mouse = (type: string, target: Element, clientY: number, buttons = 1) =>
    fireEvent(target, new PointerEvent(type, { bubbles: true, pointerId: 1, pointerType: 'mouse', button: 0, buttons, clientY }))

  const link = screen.getByRole('link', { name: 'Open' })
  mouse('pointerdown', link, 100)
  mouse('pointermove', link, 103)
  expect(held).toBe(false)
  mouse('pointerup', link, 103, 0)

  // Let go outside the sheet: the next move without a button is not a drag.
  const name = screen.getByText('Name')
  mouse('pointerdown', name, 100)
  mouse('pointermove', name, 200, 0)
  mouse('pointermove', name, 300)
  expect(held).toBe(false)

  mouse('pointerdown', name, 100)
  mouse('pointermove', name, 110)
  expect(held).toBe(true)
  mouse('pointermove', name, 310)
  mouse('pointerup', name, 310, 0)
  await vi.waitFor(() => expect(onClose).toHaveBeenCalledTimes(1))
})
