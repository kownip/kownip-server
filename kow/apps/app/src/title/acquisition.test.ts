import { describe, expect, test } from 'vitest'
import {
  statusSteps, statusTone, activityLabel, ago, barMode, detailLine, duration, episodeActivity, scopeLine, titleArrival, type DownloadLive, type TitleAcquisition, type TitleAcquisitionGrab, type TitleAcquisitionRequest,
} from './acquisition'
import { GB, MB, formatBytes } from '../bytes'

const NOW = Date.parse('2026-11-27T12:00:00Z')

const req = (over: Partial<TitleAcquisitionRequest> = {}): TitleAcquisitionRequest => ({
  id: 'r1', state: 'wanted', user_id: 'u2', requested_by: 'Sam', mine: false, created_at: '2026-11-27T10:00:00Z', searched_at: null, searching: false, reason: null, next_search_at: null,
  job_id: null, episodes_total: null, episodes_covered: null, ...over,
})
const live = (over: Partial<DownloadLive> = {}): DownloadLive => ({
  status: 'downloading', total_bytes: 1400 * MB, remaining_bytes: 810 * MB, eta_seconds: 240, message: null, seeding: false, step: null, step_percent: null, ...over,
})
const grab = (over: Partial<TitleAcquisitionGrab> = {}): TitleAcquisitionGrab => ({
  id: 'g1', state: 'downloading', imported_at: null, release_title: 'Show.S01E02.1080p', indexer_name: 'NZBgeek', client_name: 'SABnzbd', protocol: 'usenet',
  size: 1_400_000_000, quality: 'webdl-1080p', quality_name: 'WEBDL-1080p', created_at: '2026-11-27T11:50:00Z', message: null, other_title: false, live: live(), client_error: null, can_pause: true, episodes: [], researching: false, ...over,
})
const item = (over: Partial<TitleAcquisition> = {}): TitleAcquisition => ({ season: 1, episodes: [2], request: null, grab: null, ...over })

describe('episodeActivity', () => {

  test('a series request with no season covers every season but the specials until moss splits it', () => {
    const items = [item({ season: null, episodes: [], request: req({ state: 'pending' }) })]
    const a = episodeActivity(items, 2, 4, false)
    expect(a?.kind).toBe('requested')
    expect(scopeLine(a!.item, a!.series)).toBe('All Seasons')
    expect(episodeActivity(items, 0, 1, false)).toBeNull()
  })

  test('an item with a grab wins over one with only a request', () => {
    const items = [item({ episodes: [], request: req() }), item({ grab: grab() })]
    expect(episodeActivity(items, 1, 2, false)?.kind).toBe('downloading')
  })

  test('paused, warning and failed client states', () => {
    const paused = episodeActivity([item({ grab: grab({ live: live({ status: 'paused' }) }) })], 1, 2, false)!
    expect(paused.kind).toBe('paused')
    expect(paused.progress).toBeCloseTo(0.4214, 3)
    const stalled = episodeActivity([item({ grab: grab({ live: live({ status: 'warning', message: 'No seeds' }) }) })], 1, 2, false)!
    expect(stalled).toMatchObject({ kind: 'stalled', message: 'No seeds' })
    expect(stalled.progress).toBeDefined()
    expect(episodeActivity([item({ grab: grab({ live: live({ status: 'failed', message: 'CRC error' }), message: 'other' }) })], 1, 2, false)).toMatchObject({ kind: 'failed', message: 'CRC error' })
    expect(episodeActivity([item({ grab: grab({ live: live({ status: 'failed' }), message: 'Import Failed' }) })], 1, 2, false)).toMatchObject({ kind: 'failed', message: 'Import Failed' })
  })

  test('an owned episode: upgrading with a grab, nothing with only a request', () => {
    expect(episodeActivity([item({ grab: grab() })], 1, 2, true)).toMatchObject({ kind: 'downloading', upgrading: true })
    expect(episodeActivity([item({ grab: grab() })], 1, 2, false)?.upgrading).toBe(false)
    expect(episodeActivity([item({ request: req() })], 1, 2, true)).toBeNull()
  })
})

describe('words', () => {
  test('sizes, durations and ages', () => {
    expect(formatBytes(590 * MB)).toBe('590 MB')
    expect(formatBytes(1.4 * GB)).toBe('1.4 GB')
    expect(formatBytes(512)).toBe('512 B')
    expect(duration(240)).toBe('4 min')
    expect(duration(3900)).toBe('1 h 5 min')
    expect(duration(20)).toBe('under 1 min')
    expect(ago('2026-11-27T11:48:00Z', NOW)).toBe('12 min ago')
    expect(ago('2026-11-27T10:00:00Z', NOW)).toBe('2 h ago')
    expect(ago('2026-11-27T11:59:30Z', NOW)).toBe('just now')
  })

  test('each stage: label, detail line and bar', () => {
    const at = (over: Partial<TitleAcquisition>) => episodeActivity([item(over)], 1, 2, false)!
    const stage = (a: ReturnType<typeof at>) => [activityLabel(a), detailLine(a, NOW), barMode(a)]
    expect(stage(at({ request: req({ state: 'pending' }) }))).toEqual(['Waiting for Approval', 'Requested by Sam', 'none'])
    expect(stage(at({ request: req({ state: 'pending', mine: true }) }))).toEqual(['Waiting for Approval', 'Requested by you', 'none'])
    expect(stage(at({ request: req({ state: 'pending', requested_by: null }) }))).toEqual(['Waiting for Approval', '', 'none'])
    expect(stage(at({ request: req({ searching: true }) }))).toEqual(['Searching', 'Searching indexers…', 'indeterminate'])
    expect(stage(at({ request: req({ reason: 'no releases were found', next_search_at: '2026-11-27T17:00:00Z' }) })))
      .toEqual(['Not Found Yet', 'No releases were found · Tries again in 5 h', 'none'])
    expect(stage(at({ request: req() }))).toEqual(['Not Found Yet', 'Waiting for the next search', 'none'])
    expect(stage(at({ grab: grab({ state: 'grabbed', live: null }) }))).toEqual(['Sent to SABnzbd', 'Waiting in SABnzbd', 'none'])
    expect(stage(at({ grab: grab({ state: 'grabbed', live: null, client_error: 'Client offline' }) }))).toEqual(['Sent to SABnzbd', 'Client offline', 'none'])
    expect(stage(at({ grab: grab() }))).toEqual(['Downloading 42%', '590 MB of 1.4 GB · 3.4 MB/s', 'progress'])
    expect(stage(at({ grab: grab({ live: live({ status: 'paused' }) }) }))).toEqual(['Paused · 42%', '590 MB of 1.4 GB', 'progress'])
    expect(stage(at({ grab: grab({ live: live({ status: 'failed' }) }) }))).toEqual(['Download Failed', 'The client stopped the download', 'none'])
    expect(stage(at({ grab: grab({ state: 'import_failed' }) }))).toEqual(['Import Failed', 'The download could not be imported', 'none'])
    expect(stage(at({ grab: grab({ state: 'importing' }) }))).toEqual(['Importing', 'Adding the file to your library', 'indeterminate'])
    expect(stage(at({ grab: grab({ state: 'imported' }) }))).toEqual(['Adding to Library', 'Reading the file…', 'indeterminate'])
  })
})

describe('statusTone and statusSteps', () => {
  test('each stage has its tone; green is not one', () => {
    expect(statusTone('searching')).toBe('look')
    expect(statusTone('requested')).toBe('wait')
    expect(statusTone('downloading')).toBe('bytes')
    expect(statusTone('verifying')).toBe('check')
    expect(statusTone('importing')).toBe('move')
    expect(statusTone('stalled')).toBe('hold')
    expect(statusTone('import_failed')).toBe('fail')
  })
  test('a failed import: every stage before it is done, the import failed, the library is still to come', () => {
    const a = episodeActivity([item({ request: req({ state: 'grabbed' }), grab: grab({ state: 'import_failed', message: 'No episode matches' }) })], 1, 2, false)!
    expect(statusSteps(a, NOW).map((s) => [s.key, s.state])).toEqual([
      ['requested', 'done'], ['searched', 'done'], ['grabbed', 'done'], ['downloaded', 'done'], ['verified', 'done'], ['imported', 'failed'], ['library', 'todo'],
    ])
  })
  test('a request that found nothing yet: searched is where moss is, nothing is grabbed', () => {
    const a = episodeActivity([item({ request: req({ state: 'wanted', searching: false }) })], 1, 2, false)!
    const steps = statusSteps(a, NOW)
    expect(steps.find((s) => s.key === 'searched')).toMatchObject({ label: 'Not Found Yet', state: 'now' })
    expect(steps.find((s) => s.key === 'grabbed')?.state).toBe('todo')
  })
})

describe('titleArrival', () => {
  test('the furthest stage speaks for the whole title, and several downloads in it count as their average', () => {
    const at = (episode: number, remaining: number) => item({ episodes: [episode], grab: grab({ id: `g${episode}`, live: live({ total_bytes: 100, remaining_bytes: remaining }) }) })
    const arrival = titleArrival([item({ episodes: [9], request: req() }), at(1, 20), at(2, 60)])!
    expect(arrival.count).toBe(2)
    expect(arrival.a.kind).toBe('downloading')
    expect(arrival.a.progress).toBeCloseTo(0.6)
    expect(arrival.a.etaSeconds).toBeUndefined() // each has its own
    expect(titleArrival([at(1, 20), item({ episodes: [9], request: req() })])).toMatchObject({ count: 1, a: { etaSeconds: 240 } })
    expect(titleArrival([])).toBeNull()
  })
})
