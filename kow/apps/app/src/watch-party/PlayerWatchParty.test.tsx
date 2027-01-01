import { afterEach, expect, test, vi } from 'vitest'
import type { ReactNode } from 'react'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { WatchPartyContext, type WatchParty } from './useWatchParty'
import { PlayerWatchParty, PromptQueue, StageUpNext } from './PlayerWatchParty'
import { diffNotices, resolveJoinPrompt } from './roster'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { expectWire, makeWatchParty, makeMember, makeRoom } from './testing'

afterEach(() => { cleanup(); vi.useRealTimers(); vi.unstubAllGlobals() })

const withQuery = (ui: ReactNode) => <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>{ui}</QueryClientProvider>

const me = makeMember()
const sam = makeMember({ id: 'u2:d2', user_id: 'u2', name: 'Sam' })
const room = (watchParty: Partial<WatchParty> = {}, r = {}) => makeWatchParty({ room: makeRoom(r), memberId: 'u1:d1', members: [me, sam], ...watchParty })
const show = (l: WatchParty) => render(<WatchPartyContext.Provider value={l}><PlayerWatchParty /></WatchPartyContext.Provider>)

test('join prompt: wait for them, or keep playing', () => {
  const l = room({ joinPrompt: [sam] })
  l.send = vi.fn(expectWire)
  l.dismissJoinPrompt = vi.fn()
  render(<PromptQueue watchParty={l} />)
  fireEvent.click(screen.getByRole('button', { name: 'Wait for Them' }))
  expect(l.send).toHaveBeenCalledWith({ t: 'wait_for', user_id: 'u2' })
  expect(l.dismissJoinPrompt).toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: 'Keep Playing' }))
  expect(l.dismissJoinPrompt).toHaveBeenCalledTimes(2)
})

test('share prompt for a join: share or do not share', () => {
  const l = room({ sharePrompt: { t: 'share_prompt', kind: 'join', users: [{ user_id: 'u9', name: 'Kim' }], item_id: 'm1', shareable: true } })
  l.send = vi.fn(expectWire)
  l.dismissSharePrompt = vi.fn()
  vi.stubGlobal('fetch', vi.fn(async () => new Response('{}', { status: 500 })))
  render(withQuery(<PromptQueue watchParty={l} />))
  expect(screen.getByText(/Kim wants to join/)).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: 'Share It' }))
  expect(l.send).toHaveBeenCalledWith({ t: 'share_decision', user_id: 'u9', allow: true })
  expect(l.dismissSharePrompt).toHaveBeenCalled()
})

test('share prompt for the next episode: share, go without, or stop', () => {
  const l = room({ sharePrompt: { t: 'share_prompt', kind: 'next', users: [{ user_id: 'u9', name: 'Kim' }], item_id: 'm2', shareable: true } })
  l.send = vi.fn(expectWire)
  vi.stubGlobal('fetch', vi.fn(async () => new Response('{}', { status: 500 })))
  render(withQuery(<PromptQueue watchParty={l} />))
  fireEvent.click(screen.getByRole('button', { name: 'Go Without Them' }))
  expect(l.send).toHaveBeenCalledWith({ t: 'next_decision', choice: 'without' })
  fireEvent.click(screen.getByRole('button', { name: 'Stop Here' }))
  expect(l.send).toHaveBeenCalledWith({ t: 'next_decision', choice: 'stop' })
  fireEvent.click(screen.getByRole('button', { name: 'Share It' }))
  expect(l.send).toHaveBeenCalledWith({ t: 'next_decision', choice: 'share' })
})

test('the drift prompt: stay here answers stay and stops the countdown', () => {
  vi.useFakeTimers()
  const l = room({ drift: 8000 })
  l.answerPrompt = vi.fn()
  render(<PromptQueue watchParty={l} />)
  fireEvent.click(screen.getByRole('button', { name: 'Stay Here' }))
  act(() => { vi.advanceTimersByTime(8000) })
  expect(l.answerPrompt).toHaveBeenCalledTimes(1)
  expect(l.answerPrompt).toHaveBeenCalledWith('stay')
})

test('the drift prompt: sync now answers once, also after the countdown would have ended', () => {
  vi.useFakeTimers()
  const l = room({ drift: 8000 })
  l.answerPrompt = vi.fn()
  render(<PromptQueue watchParty={l} />)
  fireEvent.click(screen.getByRole('button', { name: 'Sync Now (5)' }))
  act(() => { vi.advanceTimersByTime(8000) })
  expect(l.answerPrompt).toHaveBeenCalledTimes(1)
  expect(l.answerPrompt).toHaveBeenCalledWith('sync')
})

test('waiting screen names who the room waits for; the host can resume now; hides self-waiting banner', () => {
  const l = room({}, { phase: 'waiting', waiting_on: ['u2'] })
  l.send = vi.fn(expectWire)
  show(l)
  expect(screen.getByText('Waiting for Sam…')).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: 'Resume Now' }))
  expect(l.send).toHaveBeenCalledWith({ t: 'resume_now' })
  cleanup()
  show(room({}, { phase: 'waiting', waiting_on: ['u1'] }))
  expect(screen.queryByText(/waiting for you/i)).toBeNull()
})

const snap = (members = [me, sam], r = {}) => ({ members, room: makeRoom({ rev: 1, phase: 'playing', ...r }) })
const next = (r = {}, members = [me, sam]) => ({ members, room: makeRoom({ rev: 2, phase: 'playing', ...r }) })

test('notices name who joined or left', () => {
  expect(diffNotices({ members: [me], room: null }, { members: [me, sam], room: null }, 'u1')).toEqual(['Sam joined'])
  expect(diffNotices({ members: [me, sam], room: null }, { members: [me], room: null }, 'u1')).toEqual(['Sam left'])
  expect(diffNotices({ members: [], room: null }, { members: [me], room: null }, 'u1')).toEqual([])
})

test('notices name the member who paused, resumed or skipped', () => {
  expect(diffNotices(snap(), next({ phase: 'paused', changed_by: 'u2' }), 'u1')).toEqual(['Sam paused'])
  expect(diffNotices(snap([me, sam], { phase: 'paused' }), next({ changed_by: 'u2' }), 'u1')).toEqual(['Sam resumed'])
  expect(diffNotices(snap([me, sam], { phase: 'paused' }), next({ phase: 'paused', position_ms: 724_000, changed_by: 'u2' }), 'u1')).toEqual(['Sam skipped to 12:04'])
  expect(diffNotices(snap([me, sam], { up_next: { item_id: 'm2' } }), next({ item_id: 'm2', changed_by: 'u2' }), 'u1')).toEqual(['Sam started the next episode'])
  expect(diffNotices(snap(), next({ item_id: 'm2', changed_by: 'u2' }), 'u1')).toEqual(['Sam changed the title'])
  expect(diffNotices(snap([me, sam], { item_id: null, file_id: null, phase: 'idle' }), next({ item_id: 'm2', changed_by: 'u2' }), 'u1')).toEqual(['Sam chose a title'])
})

test('an automatic change keeps the nameless text', () => {
  expect(diffNotices(snap(), next({ phase: 'waiting' }), 'u1')).toEqual(['Waiting for the room'])
  expect(diffNotices(snap([me, sam], { phase: 'waiting' }), next(), 'u1')).toEqual(['Playing again'])
})

test('a notice shows for a few seconds', () => {
  vi.useFakeTimers()
  const first = room()
  const view = render(<WatchPartyContext.Provider value={first}><PlayerWatchParty /></WatchPartyContext.Provider>)
  const third = makeMember({ id: 'u3:d3', user_id: 'u3', name: 'Kim' })
  view.rerender(<WatchPartyContext.Provider value={{ ...first, members: [me, sam, third] }}><PlayerWatchParty /></WatchPartyContext.Provider>)
  expect(screen.getByText('Kim joined')).toBeTruthy()
  act(() => { vi.advanceTimersByTime(4100) })
  expect(screen.queryByText('Kim joined')).toBeNull()
})

test('join prompt: moss names people by user id, and an empty list withdraws it', () => {
  const members = [makeMember(), makeMember({ id: 'u3:d3', user_id: 'u3', name: 'Kim' })]
  expect(resolveJoinPrompt(['u3'], members)?.map((m) => m.name)).toEqual(['Kim'])
  expect(resolveJoinPrompt([], members)).toBeNull()
  expect(resolveJoinPrompt(['gone'], members)).toBeNull()
})

const upNext = (at: number) => ({ up_next: { item_id: 'm2', at } })

test('up next: Play now and Cancel send next_now and cancel_next, and hover shows target details', () => {
  const l = room({ serverNow: () => 0 }, { phase: 'ended', ...upNext(10_000) })
  l.send = vi.fn(expectWire)
  render(withQuery(<PromptQueue watchParty={l} upNextTarget={{ id: 'm2', title: 'Secure a Wife', sub: 'Show · S1 E2', place: 'S1 E2', placeLong: 'Season 1 · Episode 2' }} />))
  const playBtn = screen.getByRole('button', { name: 'Play Now' })
  expect(playBtn).toHaveTextContent('Next Episode10 s')
  fireEvent.pointerEnter(playBtn, { pointerType: 'mouse' })
  expect(document.querySelector('.pl-ep-card')).toHaveTextContent('Season 1 · Episode 2Secure a Wife')
  fireEvent.click(playBtn)
  expect(l.send).toHaveBeenLastCalledWith({ t: 'next_now' })
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
  expect(l.send).toHaveBeenLastCalledWith({ t: 'cancel_next' })
})

test('the stage shows the room countdown: "Up next" for a title that is not the next episode, with Play now', () => {
  const l = room({ serverNow: () => 0 }, { phase: 'ended', ...upNext(7_000) })
  l.send = vi.fn(expectWire)
  render(withQuery(<WatchPartyContext.Provider value={l}><StageUpNext /></WatchPartyContext.Provider>))
  const playBtn = screen.getByRole('button', { name: 'Play Now' })
  expect(playBtn).toHaveTextContent('Up Next7 s')
  fireEvent.click(playBtn)
  expect(l.send).toHaveBeenLastCalledWith({ t: 'next_now' })
})

test('the stage shows no countdown while the room plays', () => {
  render(withQuery(<WatchPartyContext.Provider value={room()}><StageUpNext /></WatchPartyContext.Provider>))
  expect(screen.queryByRole('alertdialog', { name: 'Up Next' })).toBeNull()
})

test('a member on their own is told so and can rejoin', () => {
  const alone = makeMember({ gate: 'catch_up' })
  const l = room({ members: [alone, sam] })
  l.send = vi.fn(expectWire)
  render(<PromptQueue watchParty={l} />)
  expect(screen.getByText('The room no longer waits for you.')).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: 'Rejoin the Room' }))
  expect(l.send).toHaveBeenCalledWith({ t: 'rejoin_gate' })
})

test('share prompt for an item: share with them, continue without them, or cancel', () => {
  const l = room({ sharePrompt: { t: 'share_prompt', kind: 'item', users: [{ user_id: 'u2', name: 'Sam' }], item_id: 'm2', shareable: true } })
  l.send = vi.fn(expectWire)
  l.dismissSharePrompt = vi.fn()
  vi.stubGlobal('fetch', vi.fn(async () => new Response('{}', { status: 500 })))
  render(withQuery(<PromptQueue watchParty={l} />))
  expect(screen.getByRole('alertdialog', { name: 'Share This Title' }).textContent).toContain("Sam can't access this title.")
  fireEvent.click(screen.getByRole('button', { name: 'Share With Them' }))
  expect(l.send).toHaveBeenLastCalledWith({ t: 'next_decision', choice: 'share' })
  fireEvent.click(screen.getByRole('button', { name: 'Continue Without Them' }))
  expect(l.send).toHaveBeenLastCalledWith({ t: 'next_decision', choice: 'without' })
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
  expect(l.send).toHaveBeenLastCalledWith({ t: 'next_decision', choice: 'stop' })
  expect(l.dismissSharePrompt).toHaveBeenCalledTimes(3)
})

test('not_shareable shows for a few seconds, again for a new answer, and a join takes its place', () => {
  vi.useFakeTimers()
  const first = room()
  const tree = (l: Partial<WatchParty>) => <WatchPartyContext.Provider value={{ ...first, ...l }}><PlayerWatchParty /></WatchPartyContext.Provider>
  const view = render(tree({}))
  const text = () => screen.queryByRole('status')?.textContent ?? null
  const wait = (ms: number) => act(() => { vi.advanceTimersByTime(ms) })
  const problem = { code: 'not_shareable', n: 1 }
  view.rerender(tree({ problem }))
  expect(text()).toBe('This library cannot be shared.')
  wait(3900)
  expect(text()).toBe('This library cannot be shared.')
  view.rerender(tree({ problem })) // a render is not a new answer: the time goes on
  wait(200)
  expect(text()).toBeNull()
  view.rerender(tree({ problem: { code: 'not_shareable', n: 2 } }))
  wait(3000)
  view.rerender(tree({ problem: { code: 'not_shareable', n: 3 } })) // the same text again: the time starts again
  wait(3000)
  expect(text()).toBe('This library cannot be shared.')
  const members = [me, sam, makeMember({ id: 'u3:d3', user_id: 'u3', name: 'Kim' })]
  view.rerender(tree({ problem: { code: 'not_shareable', n: 4 }, members }))
  expect(text()).toBe('Kim joined')
  wait(4100)
  expect(text()).toBeNull()
  view.rerender(tree({ problem: { code: 'no_file', n: 5 }, members }))
  expect(text()).toBeNull()
})

const start = (r = {}) => ({ phase: 'waiting', resume: true, waiting_on: ['u2'], starting: { ready: ['u1'] }, ...r })
const readyRows = () => screen.getAllByRole('listitem').map((li) => [...li.children].map((c) => c.textContent).join(': '))

test('before the first title starts everybody sees who is ready and who is not, also a person the room waits for', () => {
  show(room({}, start()))
  expect(readyRows()).toEqual(['Alex: Ready', 'Sam: Not Ready'])
  cleanup()
  show(room({ memberId: 'u2:d2' }, start()))
  expect(readyRows()).toEqual(['Alex: Ready', 'Sam: Not Ready'])
})

test('Play now starts without the others, for everyone who may press Play', () => {
  const guest = (control: 'everyone' | 'host') => {
    const base = makeRoom()
    const l = room({ memberId: 'u2:d2' }, start({ settings: { ...base.settings, control } }))
    l.send = vi.fn(expectWire)
    show(l)
    return l
  }
  const l = guest('everyone')
  fireEvent.click(screen.getByRole('button', { name: 'Play Now' }))
  expect(l.send).toHaveBeenCalledWith({ t: 'resume_now' })
  cleanup()
  guest('host')
  expect(screen.queryByRole('button', { name: 'Play Now' })).toBeNull()
})

test('a person alone, and a member the room does not wait for, are not in the list', () => {
  show(room({ members: [me] }, start({ waiting_on: ['u1'], starting: { ready: [] } })))
  expect(screen.queryByRole('list')).toBeNull()
  cleanup()
  const kim = makeMember({ id: 'u3:d3', user_id: 'u3', name: 'Kim', connected: false })
  show(room({ members: [me, sam, kim] }, start()))
  expect(readyRows()).toEqual(['Alex: Ready', 'Sam: Not Ready'])
})
