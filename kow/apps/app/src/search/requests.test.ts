import { expect, test } from 'vitest'
import { draftFrom } from './requests'

type Options = Parameters<typeof draftFrom>[0]

const options = (libraryId: string | null): Options => ({
  metadata_id: 'm1',
  kind: 'movie',
  advanced: false,
  needs_approval: false,
  libraries: [
    { id: 'a', name: 'Alpha', profile_id: null, default: libraryId === 'a', seasons: [] },
    { id: 'z', name: 'Zeta', profile_id: null, default: libraryId === 'z', seasons: [] },
  ],
  profiles: [],
  clients: [],
  tags: [],
  seasons: [],
  defaults: {
    library_id: libraryId, profile_id: null, client_id: null, tags: [], folder: null, search: true,
    monitor: null, monitor_new_seasons: null, series_type: null, minimum_availability: 'released', seasons: [],
  },
} as Options)

test('a request takes moss default library, never the first by name', () => {
  expect(draftFrom(options('z')).library_id).toBe('z')
  expect(draftFrom(options(null)).library_id).toBeNull()
})
