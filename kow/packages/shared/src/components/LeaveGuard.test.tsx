import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { HashRouter, Route, Routes, useLocation } from 'react-router'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { LeaveGuard } from './LeaveGuard'

/** The browser's Navigation API: jsdom has none. `go` is a person who leaves; it gives whether the browser may go on. */
class FakeNavigation extends EventTarget {
  traverseTo = vi.fn()
  go(url: string, navigationType = 'push', more: object = {}) {
    const event = Object.assign(new Event('navigate', { cancelable: true }), { navigationType, destination: { url: new URL(url, window.location.href).href, key: 'before', sameDocument: true }, ...more })
    let free = true
    act(() => { free = this.dispatchEvent(event) })
    return free
  }
}

let navigation: FakeNavigation
const onDiscard = vi.fn()
const Where = () => <output>{useLocation().pathname}</output>
const setUp = () => render(<HashRouter><Where /><LeaveGuard what="The layout is not saved." onDiscard={onDiscard} /></HashRouter>)
const question = () => screen.queryByText('Discard your changes?')

beforeEach(() => {
  window.location.hash = '#/admin/dashboard'
  navigation = new FakeNavigation()
  vi.stubGlobal('navigation', navigation)
})
afterEach(() => {
  cleanup()
  onDiscard.mockReset()
  vi.unstubAllGlobals()
  window.location.hash = ''
})

it('asks before another page opens, and Keep editing stays', () => {
  setUp()
  expect(question()).not.toBeInTheDocument()
  expect(navigation.go('#/admin/jobs')).toBe(false)
  expect(question()).toBeInTheDocument()
  expect(screen.getByText(/The layout is not saved\./)).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Keep editing' }))
  expect(question()).not.toBeInTheDocument()
  expect(onDiscard).not.toHaveBeenCalled()
  expect(screen.getByRole('status')).toHaveTextContent('/admin/dashboard')
})

it('Discard drops the changes and goes on to that page', () => {
  setUp()
  navigation.go('#/admin/jobs?state=failed')
  fireEvent.click(screen.getByRole('button', { name: 'Discard' }))
  expect(onDiscard).toHaveBeenCalledOnce()
  expect(screen.getByRole('status')).toHaveTextContent('/admin/jobs')
  expect(window.location.hash).toBe('#/admin/jobs?state=failed')
})

it('the Back button asks too, and Discard goes to that entry of the history', () => {
  setUp()
  expect(navigation.go('#/admin/logs', 'traverse')).toBe(false)
  fireEvent.click(screen.getByRole('button', { name: 'Discard' }))
  expect(navigation.traverseTo).toHaveBeenCalledExactlyOnceWith('before')
})

it('another query on the same page keeps the changes, so it does not ask', () => {
  setUp()
  expect(navigation.go('#/admin/dashboard?x=1')).toBe(true)
  expect(question()).not.toBeInTheDocument()
})

it('a reload gets the question of the browser, until the changes are gone', () => {
  const leave = () => window.dispatchEvent(new Event('beforeunload', { cancelable: true }))
  const { unmount } = setUp()
  expect(leave()).toBe(false)
  unmount()
  expect(leave()).toBe(true)
  expect(navigation.go('#/admin/jobs')).toBe(true)
})

it('two forms with changes ask one question, not one each', () => {
  const Forms = () => <><LeaveGuard what="One." onDiscard={onDiscard} /><LeaveGuard what="Two." onDiscard={() => undefined} /></>
  render(<HashRouter><Where /><Routes><Route path="/admin/jobs" /><Route path="*" element={<Forms />} /></Routes></HashRouter>)
  // The router moves with history.pushState: the browser tells the guards of it, as here.
  const push = window.history.pushState.bind(window.history)
  vi.spyOn(window.history, 'pushState').mockImplementation((data, unused, url) => { if (navigation.go(String(url))) push(data, unused, url) })
  navigation.go('#/admin/jobs')
  expect(screen.getAllByText('Discard your changes?')).toHaveLength(1)
  fireEvent.click(screen.getByRole('button', { name: 'Discard' }))
  expect(question()).not.toBeInTheDocument()
  expect(screen.getByRole('status')).toHaveTextContent('/admin/jobs')
  vi.restoreAllMocks()
})
