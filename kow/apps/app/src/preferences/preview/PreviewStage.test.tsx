import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { MemoryRouter } from 'react-router'
import { TabSection } from '../PreferenceTabs'
import type { Tab } from '../plan'
import { DrawnArt } from './DrawnArt'
import { PreviewStage } from './PreviewStage'

/* jsdom has no animations and no layout: the test plays both. */
let see: { box: Element; tell: (on: boolean) => void }[] = []
let ends: { finish: () => void; cancel: () => void }[] = []

beforeEach(() => {
  see = []
  ends = []
  vi.stubGlobal('IntersectionObserver', class {
    tell: (entries: { isIntersecting: boolean }[]) => void
    constructor(tell: (entries: { isIntersecting: boolean }[]) => void) { this.tell = tell }
    observe(box: Element) { see.push({ box, tell: (on) => this.tell([{ isIntersecting: on }]) }) }
    disconnect() {}
  })
  Element.prototype.getAnimations = function () {
    let finish!: () => void, cancel!: () => void
    const finished = new Promise<void>((done, fail) => { finish = done; cancel = () => fail(new Error('cancelled')) })
    ends.push({ finish, cancel })
    return [{ finished, effect: { getComputedTiming: () => ({ endTime: 800 }) } }] as unknown as Animation[]
  }
})
afterEach(() => {
  // Frees the turn for the next test.
  for (const end of ends) end.finish()
  cleanup()
  vi.unstubAllGlobals()
  delete (Element.prototype as Partial<Element>).getAnimations
  document.documentElement.removeAttribute('data-reduced-motion')
})

const settle = () => act(async () => { for (let i = 0; i < 10; i++) await Promise.resolve() })
const playing = (n = 0) => see[n]!.box.hasAttribute('data-playing')
const inView = async (n: number, on = true) => { see[n]!.tell(on); await settle() }

test('a row draws its preview under its text: the caption is read, the art is not', () => {
  const tab: Tab = {
    id: 't', label: 'T', about: '', groups: [{ rows: [
      { id: 'a', name: 'With', desc: 'x', kind: 'switch', value: true, preview: <PreviewStage caption="Posters with a mark"><DrawnArt /></PreviewStage> },
      { id: 'b', name: 'Without', desc: 'x', kind: 'switch', value: true },
    ] }],
  }
  render(<MemoryRouter><TabSection tab={tab} /></MemoryRouter>)
  const figure = screen.getByRole('figure')
  expect(figure).toHaveTextContent('Posters with a mark')
  expect(figure.closest('[data-setting]')).toHaveAttribute('data-setting', 'a')
  expect(figure.querySelector('svg')!.closest('[aria-hidden="true"]')).toBeTruthy()
  expect(figure.querySelector('svg')!.closest('[inert]')).toBeTruthy()
})

test('a scene plays once in view, again when the setting changes or the pointer enters, and never by itself', async () => {
  const { rerender } = render(<PreviewStage caption="" play="a">art</PreviewStage>)
  expect(playing()).toBe(false)
  await inView(0)
  expect(playing()).toBe(true)
  ends[0]!.finish()
  await settle()
  expect(playing()).toBe(false)
  await inView(0, false)
  await inView(0)
  expect(playing()).toBe(false)

  rerender(<PreviewStage caption="" play="b">art</PreviewStage>)
  expect(playing()).toBe(true)
  ends[1]!.finish()
  await settle()
  expect(playing()).toBe(false)
  fireEvent.pointerEnter(see[0]!.box)
  expect(playing()).toBe(true)
})

test('several scenes in view play one after another, and one that leaves the view stops and makes way', async () => {
  render(<><PreviewStage caption="1">1</PreviewStage><PreviewStage caption="2">2</PreviewStage></>)
  see[0]!.tell(true)
  await inView(1)
  expect([playing(0), playing(1)]).toEqual([true, false])
  see[0]!.tell(false)
  expect(playing(0)).toBe(false)
  // The browser cancels the animations when the attribute goes.
  ends[0]!.cancel()
  await settle()
  expect(playing(1)).toBe(true)
  ends[1]!.finish()
  await inView(0)
  expect(playing(0)).toBe(true)
})

test('a hidden tab stops the motion, and Reduce motion has none', async () => {
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(false)
  const { rerender } = render(<PreviewStage caption="" play={1}>art</PreviewStage>)
  await inView(0)
  hidden.mockReturnValue(true)
  fireEvent(document, new Event('visibilitychange'))
  expect(playing()).toBe(false)
  hidden.mockRestore()
  document.documentElement.setAttribute('data-reduced-motion', '')
  rerender(<PreviewStage caption="" play={2}>art</PreviewStage>)
  expect(playing()).toBe(false)
})
