import { expect, test, vi } from 'vitest'
import { goBack } from './origin'

test.each([
  ['a page of the app is behind', { idx: 2 }, [-1]],
  ['the app was opened here, from another site or a new tab', { idx: 0 }, ['/home', { replace: true }]],
  ['the address was typed over the page of the app', null, ['/home', { replace: true }]],
])('goBack: %s', (_, state, call) => {
  vi.spyOn(window.history, 'length', 'get').mockReturnValue(5) // counts the other sites of the tab too
  vi.spyOn(window.history, 'state', 'get').mockReturnValue(state)
  const navigate = vi.fn()
  goBack(navigate, '/home')
  expect(navigate).toHaveBeenCalledExactlyOnceWith(...call)
  vi.restoreAllMocks()
})
