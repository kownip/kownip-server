import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { useState } from 'react'
import { Link, Route, Routes, unstable_HistoryRouter as HistoryRouter, useLocation, useNavigate } from 'react-router'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { Drawer } from '../components/Drawer'
import { Menu } from '../components/Menu'
import { ConfirmDialog } from '../components/ConfirmDialog'
import { TOUCH_QUERY } from '../layoutQueries'
import { browserMoved, createLayerHistory, onForward, onLeave, pageIndex, replaceAddress } from './layerHistory'

/** A page with a panel, a dialog over the panel, and the ways out of both. */
function Page() {
  const navigate = useNavigate()
  const { pathname, search } = useLocation()
  const [open, setOpen] = useState(false)
  const [asks, setAsks] = useState(false)
  const [text, setText] = useState('')
  return (
    <>
      <output>{pathname + search}</output>
      <Link to="/list">List</Link>
      <button type="button" onClick={() => setOpen(true)}>Open panel</button>
      <Menu label="Page menu" triggerClassName="btn" items={[{ label: 'Panel from menu', onSelect: () => setOpen(true) }, { label: 'Title from menu', onSelect: () => void navigate('/title/2') }]}>Open menu</Menu>
      <button type="button" onClick={() => void navigate('?add=', { replace: true })}>Panel by address</button>
      {search === '?add=' && <Drawer title="By address" onClose={() => void navigate(pathname, { replace: true })}>Here</Drawer>}
      {open && (
        <Drawer title="Panel" variant="modal" unsaved={text !== ''} onClose={() => setOpen(false)}>
          <input aria-label="Name" value={text} onChange={(e) => setText(e.target.value)} />
          <button type="button" onClick={() => setAsks(true)}>Delete</button>
          <Link to="/title/1">Title</Link>
          <button type="button" onClick={() => void navigate('?tab=two', { replace: true })}>Second tab</button>
          <button type="button" onClick={() => { setOpen(false); void navigate(-1) }}>Close and go back</button>
          {asks && <ConfirmDialog title="Sure?" confirmLabel="Yes" onConfirm={() => setAsks(false)} onCancel={() => setAsks(false)}>Gone for good.</ConfirmDialog>}
        </Drawer>
      )}
    </>
  )
}

const at = (address: string) => waitFor(() => expect(screen.getByRole('status', { hidden: true })).toHaveTextContent(new RegExp(`^${address.replace('?', '\\?')}$`)))
const press = (name: string) => fireEvent.click(screen.getByText(name, { selector: 'button, a' }))
/** The steps of a browser are done later, and ours can answer with one more. */
const move = (by: number) => act(async () => { window.history.go(by); await new Promise((done) => setTimeout(done, 60)) })
const rest = () => act(() => new Promise((done) => setTimeout(done, 60)))
const panel = () => screen.queryByLabelText('Name')
const layer = () => (window.history.state as { kowLayer?: number }).kowLayer ?? 0

let before = 0
beforeEach(async () => {
  // jsdom keeps one history for the file: a new entry starts each test, and what lay after it is gone.
  window.history.pushState(null, '', '#/start')
  const history = createLayerHistory()
  render(<HistoryRouter history={history} useTransitions={false}><Routes><Route path="*" element={<Page />} /></Routes></HistoryRouter>)
  press('List')
  await at('/list')
  before = pageIndex()!
})
afterEach(async () => { cleanup(); await rest(); vi.unstubAllGlobals() })

test('Back closes the panel and leaves the page; Back again leaves the page', async () => {
  press('Open panel')
  await rest()
  expect(layer()).toBe(1)
  await move(-1)
  expect(panel()).toBeNull()
  await at('/list')
  await move(-1)
  await at('/start')
})

test('an address that changes under an open panel is there when the panel closes, also for a reload', async () => {
  replaceAddress('#/list?t=1')
  press('Open panel')
  await rest()
  replaceAddress('#/list?t=2')
  expect(layer()).toBe(1)
  await move(-1)
  expect(panel()).toBeNull()
  expect(window.location.hash).toBe('#/list?t=2')
  expect(layer()).toBe(0)
  expect(pageIndex()).toBe(before)
})

test('Back closes the dialog over the panel first, then the panel', async () => {
  press('Open panel')
  await rest()
  press('Delete')
  await rest()
  await move(-1)
  expect(screen.queryByText('Gone for good.')).toBeNull()
  expect(panel()).not.toBeNull()
  await move(-1)
  expect(panel()).toBeNull()
  await at('/list')
})

test('a fast second Back closes the panel under the dialog, and no more', async () => {
  press('Open panel')
  await rest()
  press('Delete')
  await rest()
  // jsdom runs two steps that are asked for at once as one, so the second is asked for as soon as the first is done.
  await act(async () => {
    window.history.back()
    while (layer() === 2) await new Promise((done) => setTimeout(done))
    window.history.back()
    await new Promise((done) => setTimeout(done, 60))
  })
  expect(panel()).toBeNull()
  await at('/list')
})

test('a panel that closes by itself takes its entry with it, and Forward opens nothing', async () => {
  press('Open panel')
  await rest()
  fireEvent.click(screen.getByRole('button', { name: 'Close', hidden: true }))
  await rest()
  expect(layer()).toBe(0)
  expect(pageIndex()).toBe(before)
  await move(1)
  expect(layer()).toBe(0)
  expect(panel()).toBeNull()
  await at('/list')
  await move(-1)
  await at('/start')
})

test('Back asks about changes, and asks again after "Keep editing"', async () => {
  press('Open panel')
  await rest()
  fireEvent.change(panel()!, { target: { value: 'Ada' } })
  for (let i = 0; i < 2; i++) {
    await move(-1)
    expect(panel()).toHaveValue('Ada')
    press('Keep Editing')
    await rest()
    expect(screen.queryByText('Discard your changes?')).toBeNull()
  }
  await move(-1)
  press('Discard')
  await rest()
  expect(panel()).toBeNull()
  expect(layer()).toBe(0)
  await at('/list')
})

test('Back from a page that a link in the panel opened goes to the page under the panel', async () => {
  press('Open panel')
  await rest()
  press('Title')
  await at('/title/1')
  expect(pageIndex()).toBe(before + 1)
  await move(-1)
  await at('/list')
  await move(-1)
  await at('/start')
})

test('a replaced address stays after the panel closes, with nothing of the old one behind it', async () => {
  press('Open panel')
  await rest()
  press('Second tab')
  await at('/list?tab=two')
  await move(-1)
  expect(panel()).toBeNull()
  await at('/list?tab=two')
  expect(window.location.hash).toBe('#/list?tab=two')
  await move(-1)
  await at('/start')
})

test('a panel that the address opens closes on Back, and its address goes too', async () => {
  press('Panel by address')
  await at('/list?add=')
  await rest()
  await move(-1)
  expect(screen.queryByText('By address')).toBeNull()
  await at('/list')
  await move(-1)
  await at('/start')
})

test('the app going back from a panel leaves the page, not only the panel', async () => {
  press('Open panel')
  await rest()
  press('Close and go back')
  await rest()
  await at('/start')
  expect(layer()).toBe(0)
})

test('an address that is typed over the app is a page of its own', async () => {
  press('Open panel')
  await rest()
  act(() => { window.location.hash = '#/typed' })
  await rest()
  await at('/typed')
  await move(-1)
  await at('/list')
  expect(layer()).toBe(0)
})

test('a page that is opened from a typed address counts as one after it', async () => {
  await act(async () => { window.location.hash = '#/typed'; await new Promise((done) => setTimeout(done, 60)) })
  await at('/typed')
  expect(pageIndex() ?? 0).toBe(0)
  press('List')
  await at('/list')
  expect(pageIndex()).toBe(1)
})

test('a panel neither takes nor loses what is noted on the entry of its page', async () => {
  const noted = () => (window.history.state as { scrollId?: string }).scrollId
  window.history.replaceState({ ...window.history.state, scrollId: 'here' }, '')
  press('Open panel')
  await rest()
  press('Second tab')
  await at('/list?tab=two')
  await move(-1)
  expect([layer(), noted()]).toEqual([0, 'here'])
  press('Open panel')
  await rest()
  press('Title')
  await at('/title/1')
  expect(noted()).toBeUndefined()
  await move(-1)
  await at('/list?tab=two')
  expect(noted()).toBe('here')
})

/** A touch screen, or a wide window with a mouse. */
const pointer = (touch: boolean) => vi.stubGlobal('matchMedia', (query: string) => ({ matches: touch && query === TOUCH_QUERY, media: query, addEventListener: () => {}, removeEventListener: () => {} }))
const menu = () => screen.queryByRole('menu', { hidden: true })

test('on touch, Back closes an open menu and leaves the page; Back again leaves the page', async () => {
  pointer(true)
  press('Open menu')
  await rest()
  expect(layer()).toBe(1)
  await move(-1)
  expect(menu()).toBeNull()
  await at('/list')
  await move(-1)
  await at('/start')
})

test('on touch, a menu that closes by itself, opens a panel or opens a page leaves no step behind', async () => {
  pointer(true)
  press('Open menu')
  await rest()
  fireEvent.keyDown(document.body, { key: 'Escape' })
  await rest()
  expect(layer()).toBe(0)
  expect(pageIndex()).toBe(before)

  press('Open menu')
  await rest()
  press('Panel from menu')
  await rest()
  expect(layer()).toBe(1)
  await move(-1)
  expect(panel()).toBeNull()
  await at('/list')

  press('Open menu')
  await rest()
  press('Title from menu')
  await at('/title/2')
  expect(pageIndex()).toBe(before + 1)
  await move(-1)
  await at('/list')
  await move(-1)
  await at('/start')
})

test('with a mouse a menu has no entry: Back leaves the page', async () => {
  pointer(false)
  press('Open menu')
  await rest()
  expect(layer()).toBe(0)
  await move(-1)
  await at('/start')
})

test('on touch, an address changed under an open menu is on the page\'s own entry when the menu goes', async () => {
  pointer(true)
  press('Open menu')
  await rest()
  replaceAddress('#/list?t=1')
  await move(-1)
  expect(menu()).toBeNull()
  expect(window.location.hash).toBe('#/list?t=1')
  press('Open menu')
  await rest()
  replaceAddress('#/list?t=2')
  fireEvent.keyDown(document.body, { key: 'Escape' })
  await rest()
  expect(window.location.hash).toBe('#/list?t=2')
  expect(layer()).toBe(0)
  await move(-1)
  await at('/start')
})

test('a layer with an address shows it while it is open, and Forward opens it again', async () => {
  const again = vi.fn()
  function Episode() {
    const [open, setOpen] = useState(true)
    return open ? <Drawer variant="page" title="Episode" address="#/list?episode=e1" onClose={() => setOpen(false)}>Here</Drawer> : null
  }
  const view = render(<Episode />)
  await rest()
  expect(window.location.hash).toBe('#/list?episode=e1')
  await move(-1)
  expect(screen.queryByText('Here')).toBeNull()
  expect(window.location.hash).toBe('#/list')
  const forget = onForward('#/list?episode=e1', again)
  await move(1)
  expect(again).toHaveBeenCalledTimes(1)
  forget()
  view.unmount()
})

test('a page with a route slides out before the router hears of Back, and one Back is one step', async () => {
  let left = () => {}
  const asked = vi.fn((_hash: string, done: () => void) => { left = done; return true })
  const forget = onLeave(asked)
  await move(-1)
  expect(asked).toHaveBeenCalledExactlyOnceWith('#/start', expect.any(Function))
  expect(window.location.hash).toBe('#/start')
  await at('/list') // still on the screen
  act(() => left())
  await at('/start')
  forget()
})

test('a step that the browser showed itself moves nothing a second time', async () => {
  const asked = vi.fn(() => true)
  const forget = onLeave(asked)
  const seen: boolean[] = []
  const after = () => { seen.push(browserMoved()) }
  const own = Object.getOwnPropertyDescriptor(PopStateEvent.prototype, 'hasUAVisualTransition')
  Object.defineProperty(PopStateEvent.prototype, 'hasUAVisualTransition', { configurable: true, get: () => true })
  window.addEventListener('popstate', after)
  await move(-1)
  window.removeEventListener('popstate', after)
  if (own) Object.defineProperty(PopStateEvent.prototype, 'hasUAVisualTransition', own)
  else Reflect.deleteProperty(PopStateEvent.prototype, 'hasUAVisualTransition')
  expect(asked).not.toHaveBeenCalled()
  expect(seen).toEqual([true])
  await at('/start')
  expect(browserMoved()).toBe(false)
  forget()
})
