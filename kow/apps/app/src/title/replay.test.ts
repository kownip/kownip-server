import { expect, test } from 'vitest'
import type { EpisodeListItem } from './detail/model'
import { seasonCurrent } from './detail/EpisodeDetails'
import { isPartial, resumeAt } from './playback'

const at = (position_ms: number, watched: boolean, replay?: boolean) => ({ position_ms, duration_ms: 1000, watched, ...(replay ? { replay } : {}) })

test('a watched title resumes only while it is played again', () => {
  expect(resumeAt(at(300, false))).toBe(300)
  expect(resumeAt(at(300, true, true))).toBe(300)
  expect(isPartial(at(950, true))).toBe(false) // watched to the credits
  expect(isPartial(at(0, true, true))).toBe(false)
})

test('an episode that is played again does not move the place in the season', () => {
  const items = ['e1', 'e2', 'e3'].map((id, i) => ({ id, number: i + 1, season_number: 1, availability: 'available', files: [] }) as unknown as EpisodeListItem)
  const seen = [['e1', at(300, true, true)], ['e2', at(1000, true)]] as const
  expect(seasonCurrent(items, new Map(seen))?.id).toBe('e3')
  expect(seasonCurrent(items, new Map([...seen, ['e3', at(200, false)]]))?.id).toBe('e3')
})
