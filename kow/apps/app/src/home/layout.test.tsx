import { afterEach, expect, test, vi } from 'vitest'
import { act, cleanup, renderHook } from '@testing-library/react'
import { writeStored } from '@kow/shared'
import { HOME_LAYOUT, PREFS_OWNER } from '../storageKeys'
import { useHomeLayout } from './layout'

let user = 'u1'
vi.mock('../events/EventStream', () => ({ useFollowsUser: () => true }))
vi.mock('@kow/shared', async (original) => ({ ...(await original()), useAuth: () => ({ state: { status: 'signedIn', user: { id: user } } }) }))
afterEach(() => { cleanup(); localStorage.clear(); user = 'u1' })

test('the layout is not known until moss answers for the person who is signed in, and says nothing about anyone else', () => {
  const { result, rerender } = renderHook(() => useHomeLayout()[0])
  expect(result.current.known).toBe(false)
  act(() => { writeStored(PREFS_OWNER, 'u1'); writeStored(HOME_LAYOUT, { heroBanner: false, rowOrder: 'custom', customOrder: ['library:l1'] }) })
  expect(result.current).toEqual({ known: true, heroBanner: false, continueWatching: true, rowOrder: 'custom', customOrder: ['library:l1'] })
  user = 'u2'
  rerender()
  expect(result.current).toEqual({ known: false, heroBanner: true, continueWatching: true, rowOrder: 'default', customOrder: [] })
})
