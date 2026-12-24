import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, cleanup, render } from '@testing-library/react'
import type { Auth } from '@kow/shared'
import { writeStored } from '@kow/shared'
import { PREFS_OWNER } from '../storageKeys'
import { BADGE_CHOICES } from './model'
import { BadgeNames, PosterBadges } from './PosterBadges'

vi.mock('../events/EventStream', () => ({ useFollowsUser: () => true }))
vi.mock('@kow/shared', async (original) => ({ ...(await original<object>()), useAuth: (): Pick<Auth, 'state'> => ({ state: { status: 'signedIn', user: { id: 'u1' } } as Auth['state'] }) }))

beforeEach(() => localStorage.clear())
afterEach(cleanup)

test('a poster has no badge until the choices of this person are known, and then their own', () => {
  const { container } = render(<><PosterBadges facts={{ resolution: '2160p' }} /><BadgeNames facts={{ resolution: '2160p' }} /></>)
  expect(container).toBeEmptyDOMElement()
  // The choices that another person left on this browser are not theirs.
  act(() => { writeStored(PREFS_OWNER, 'u0'); writeStored(BADGE_CHOICES, { look: 'accent' }) })
  expect(container).toBeEmptyDOMElement()
  act(() => { writeStored(PREFS_OWNER, 'u1'); writeStored(BADGE_CHOICES, { look: 'light' }) })
  expect(container.querySelector('.pb')).toHaveAttribute('data-look', 'light')
  expect(container).toHaveTextContent('4K')
})
