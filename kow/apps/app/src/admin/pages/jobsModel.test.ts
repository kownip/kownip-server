import { expect, test } from 'vitest'
import type { Job } from '../api/queries/jobs'
import { jobDescription, jobState, jobTarget, jobTitle, KIND_ABOUT, matchesFilter, resultSummary } from './jobsModel'
import { type QueueTask, runningJobTitle, runningWords, waitingTitle } from './taskWords'

const job = (over: Partial<Job>): Job => ({
  id: 'j1', kind: 'scan', key: 'lib', subject: null, state: 'completed', priority: 'normal',
  created_at: '2026-01-01T00:00:00Z', tasks: { total: 0, done: 0, failed: 0 },
  ...over,
} as Job)

test('a job whose key is not a library names what it works on, never "Removed library"', () => {
  expect(jobTarget(job({ kind: 'rss-sync', key: 'rss-sync' }), undefined)).toBe('Enabled indexers')
  expect(jobTarget(job({ kind: 'export_strm', key: 'export_strm' }), undefined)).toBe('Every library')
  expect(jobTarget(job({ kind: 'usenet-health', key: 'usenet-health' }), undefined)).toBe('Usenet streams')
  expect(jobTarget(job({ kind: 'segments.now', key: 'season:s1', subject: 'Lost · Season 2' }), undefined)).toBe('Lost · Season 2')
  expect(jobTarget(job({ kind: 'segments.now', key: 'file:f1' }), undefined)).toBe('A file')
  // a library job whose library is gone still says so
  expect(jobTarget(job({ kind: 'scan', key: 'gone' }), undefined)).toBe('Removed library')
})

test('every kind of result reads as what the job did', () => {
  expect(resultSummary(job({ kind: 'segments', result: { files: 12, with_segments: 9, segments: 21 } as Job['result'] })))
    .toBe('12 files checked · 9 with segments · 21 segments found')
  expect(resultSummary(job({ kind: 'reindex', result: { done: 40, total: 40 } as Job['result'] }))).toBe('40 of 40 titles indexed')
  expect(resultSummary(job({ kind: 'usenet-health', result: { checked: 10, healthy: 8, missing: 2, inconclusive: 0, left: 0 } as Job['result'] })))
    .toBe('10 files checked · 8 healthy · 2 missing articles')
  expect(resultSummary(job({ kind: 'export_strm', result: { state: 'ok', message: '', written: 5, removed: 1, errors: [] } as Job['result'] })))
    .toBe('5 files written · 1 old file removed')
  expect(resultSummary(job({ kind: 'download-client-redownload', result: { files: 4, removed: 4, failed: 0, searched: 2 } as Job['result'] })))
    .toBe('4 of 4 files removed · 2 titles searched again')
})

test('the upkeep jobs report what they did, so a kept one never says "Nothing to do"', () => {
  const read = (kind: Job['kind'], result: object) => resultSummary(job({ kind, result: result as Job['result'] }))
  expect(read('db.backup', { path: '/data/backups/moss-20261218T030000-daily.db', removed: 1 }))
    .toBe('Wrote moss-20261218T030000-daily.db · 1 old snapshot deleted')
  expect(read('db.backup', { path: '/data/backups/moss-1-daily.db', removed: 0 })).toBe('Wrote moss-1-daily.db')
  expect(read('tasks.prune', { jobs: 3, tasks: 12, log_lines: 840 })).toBe('Deleted 3 jobs · 12 tasks · 840 log lines')
  expect(read('tasks.prune', { jobs: 0, tasks: 0, log_lines: 0 })).toBe('Nothing to delete')
  expect(read('metadata.sweep', { refreshed: 4, deleted: 1, failed: 0 })).toBe('4 titles refreshed · 1 title deleted')
  expect(read('metadata.sweep', { refreshed: 0, deleted: 0, failed: 0 })).toBe('No stored title data was stale')
  expect(read('logs.purge', { by_age: 100, by_size: 0, issues: 2 })).toBe('100 log lines deleted for age · 2 resolved issues deleted')
  expect(read('logs.purge', { by_age: 0, by_size: 0, issues: 0 })).toBe('Nothing to delete')
  expect(read('usenet.layouts', { kept: 5, removed: 1, adopted: 0, waiting: 2, partials: 0, failed: 0 }))
    .toBe('5 post lists kept · 1 removed · 2 waiting for their library')
  // A snapshot that was written is never described as "Nothing to do".
  expect(jobDescription(job({ kind: 'db.backup', result: { path: '/d/b.db', removed: 0 } as Job['result'] }))).toBe('Wrote b.db')
})

test('the download and request jobs report what they did, and what still waits', () => {
  const read = (kind: Job['kind'], result: object) => resultSummary(job({ kind, result: result as Job['result'] }))
  expect(read('downloads.refresh', { checked: 1, imported: 1, failed: 0, lost: 0 })).toBe('1 open download checked · 1 imported')
  expect(read('downloads.refresh', { checked: 4, imported: 0, failed: 1, lost: 2 })).toBe('4 open downloads checked · 1 failed · 2 gone from their client')
  expect(read('downloads.held', { grabbed: 1, failed: 1, dropped: 2, waiting: 3 }))
    .toBe('1 sent to a download client · 1 did not start and will be tried again · 2 no longer needed · 3 still waiting')
  expect(read('downloads.held', { grabbed: 0, failed: 0, dropped: 0, waiting: 0 })).toBe('No release waits')
  expect(read('requests.sweep', { searched: 0, grabbed: 0 })).toBe('No wanted request was due for a search')
  expect(read('requests.sweep', { searched: 1, grabbed: 0 })).toBe('1 request searched again · 0 grabbed')
  expect(read('title-search', { wanted: 2, searched: 2, grabbed: 0, held: 2, nothing_found: 0, failed: 0, searches: [] })).toBe('2 waiting before the download')
  expect(read('rss-sync', { indexers: [], new_items: 5, matched: 1, grabbed: 0, held: 1, nothing_accepted: 0, failed: 0 }))
    .toContain('1 waiting before the download')
})

test('a job without a result still says something specific', () => {
  expect(jobDescription(job({ kind: 'segments', state: 'completed' })))
    .toBe(`Nothing to do. ${KIND_ABOUT.segments}.`)
  expect(jobDescription(job({ kind: 'segments', state: 'completed', tasks: { total: 9, done: 9, failed: 0 } })))
    .toBe(`9 tasks done. ${KIND_ABOUT.segments}.`)
  expect(jobDescription(job({ kind: 'rss-sync', state: 'queued' }))).toBe(`${KIND_ABOUT['rss-sync']}.`)
  expect(jobDescription(job({ kind: 'scan', state: 'failed', error: 'disk gone' }))).toBe('Failed: disk gone')
  expect(jobDescription(job({ kind: 'segments', state: 'running', tasks: { total: 3, done: 1, failed: 0 } })))
    .toBe('Detecting segments · 1 of 3 done')
  expect(jobDescription(job({
    kind: 'segments', state: 'running', tasks: { total: 3, done: 1, failed: 0 },
    result: { files: 1, with_segments: 1, segments: 2 } as Job['result'],
  }))).toBe('Detecting segments · 1 of 3 done · 1 file checked · 1 with segments · 2 segments found')
})

test('a job that reads files again says which details, and how many files it read', () => {
  const reread = (over: Partial<Job>) => job({ kind: 'reread', key: '1', subject: 'Dolby Vision details of 56 files', ...over })
  expect(jobTitle({ job: reread({}), library: undefined })).toBe('Read files again · Dolby Vision details of 56 files')
  expect(jobDescription(reread({ state: 'running', tasks: { total: 56, done: 12, failed: 1 } })))
    .toBe('Reading files again · 12 of 56 · 1 could not be read')
  expect(jobDescription(reread({ finished_at: '2026-01-01T01:00:00Z', tasks: { total: 56, done: 55, failed: 1 } })))
    .toBe('55 files read again · 1 could not be read')
  expect(jobDescription(reread({ finished_at: '2026-01-01T01:00:00Z', tasks: { total: 1, done: 1, failed: 0 } }))).toBe('1 file read again')
})

test('the queue names the files that are read again', () => {
  const work = { id: 't1', kind: 'reread', key: 'f1@v1#1' }
  expect(waitingTitle({ ...work, subject: 'Dune (2021)' } as QueueTask)).toBe('Read Dune (2021) again')
  expect(runningWords(work as QueueTask).title).toBe('Reading a file again')
  expect(runningJobTitle({ kind: 'reread', subject: 'Dolby Vision details of 56 files', done: 1, total: 56 }))
    .toBe('Reading Dolby Vision details of 56 files again')
})

test('a job that succeeded with failed tasks says so in its state, its line and the Failed filter', () => {
  const some = job({ kind: 'segments', state: 'completed', tasks: { total: 9, done: 7, failed: 2 } })
  expect(jobState(some)).toBe('partly-failed')
  expect(matchesFilter(some, 'failed')).toBe(true)
  expect(jobDescription(some)).toMatch(/^7 tasks done · 2 tasks failed\. /)
  const none = job({ kind: 'segments', state: 'completed', tasks: { total: 9, done: 9, failed: 0 } })
  expect(jobState(none)).toBe('succeeded')
  expect(matchesFilter(none, 'failed')).toBe(false)
})
