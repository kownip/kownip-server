import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import type { components } from '@kow/shared'
import { acquisitionClient } from '../../../testAcquisition'
import { adminPath } from '../../router'
import { PagesMount } from '../../testMount'
import { runningWords, taskKindName, waitingTitle } from '../taskWords'
import { finishedChart, holdText, runningRows, stateSentence, stateText } from './activityModel'
import { clock } from '../../dates'

type Queue = components['schemas']['Queue']
type Work = Queue['work'][number]
type Running = Queue['running_tasks'][number]

const NAMES: [Work['id'], string][] = [
  ['files', 'Library files'], ['details', 'Posters and details'], ['download_checks', 'New download checks'],
  ['intros', 'Intros and credits'], ['heavy', 'Heavy processing'], ['other', 'Searches and upkeep'],
]
const work = (changes: Partial<Record<Work['id'], Partial<Work>>> = {}): Work[] =>
  NAMES.map(([id, name]) => ({ id, name, state: 'idle', running: 0, limit: id === 'other' ? null : 2, waiting: 0, held: 0, ...changes[id] }))

const START = Date.parse('2026-01-01T00:00:00Z')
const hours = (entries: Record<number, Queue['finished'][number]['work']> = {}): Queue['finished'] =>
  Array.from({ length: 24 }, (_, n) => ({ start: new Date(START + n * 3_600_000).toISOString(), work: entries[n] ?? [] }))

const idle: Queue = {
  work: work(), lanes: [{ name: 'workers', used: 0, capacity: 4, waiting: 0 }],
  pending: { idle: 0, background: 0, normal: 0, requested: 0 }, running: 0, running_tasks: [], next: [], finished: hours(),
}
const started_at = new Date(Date.now() - 8000).toISOString()
const probe = (id: string, subject: string): Running => ({
  id, job_id: 'j-scan', kind: 'probe', key: `${id}@9`, work: 'files', subject, priority: 'requested', started_at,
  job: { kind: 'scan', subject: 'Anime', done: 212, total: 340 },
})
const UNTIL = '2026-01-02T01:00:00Z'
const busy: Queue = {
  ...idle,
  work: work({
    files: { state: 'working', running: 1, limit: 4, waiting: 28 },
    details: { state: 'working', running: 1, waiting: 6 },
    download_checks: { state: 'working', running: 1 },
    intros: { state: 'on_hold', waiting: 12, held: 12, hold: { reason: 'quiet_hours', until: UNTIL } },
  }),
  lanes: [{ name: 'workers', used: 3, capacity: 4, waiting: 46 }],
  running: 3,
  running_tasks: [
    probe('t1', 'Frieren · S01E03'),
    { id: 't2', job_id: 'j-meta', kind: 'metadata.series_details', key: 's-1', work: 'details', subject: 'Severance', priority: 'normal', started_at, job: { kind: 'metadata', subject: 'Shows', done: 0, total: 1 } },
    { id: 't3', kind: 'usenet-health.check', key: 'f-9', work: 'download_checks', subject: 'Dune: Part Two', priority: 'normal', started_at },
  ],
  next: [
    { id: 'n1', kind: 'scan.walk', key: 'lib-1', work: 'files', subject: 'Movies', priority: 'requested' },
    { id: 'n2', kind: 'metadata.series_details', key: 's-2', work: 'details', subject: 'Andor', priority: 'background' },
    { id: 'n3', job_id: 'j-prune', kind: 'tasks.prune', key: 'tasks.prune', work: 'other', priority: 'idle', job: { kind: 'tasks.prune', done: 0, total: 1 } },
  ],
  finished: hours({ 3: [{ id: 'files', done: 40, failed: 0 }, { id: 'details', done: 5, failed: 2 }], 20: [{ id: 'other', done: 1, failed: 1 }] }),
}

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status })
type Answers = Record<string, () => Response | Promise<Response>>
function open(queue: Queue | (() => Response | Promise<Response>), { answers = {}, acquisition = false }: { answers?: Answers; acquisition?: boolean } = {}) {
  const all: Answers = {
    '/api/v1/admin/queue': typeof queue === 'function' ? queue : () => json(queue),
    '/api/v1/admin/queue/logs/stream': () => json({ error: { code: 'forbidden', message: 'no' } }, 403),
    '/api/v1/admin/schedules': () => json({ items: [] }),
    '/api/v1/server': () => json({ name: '', acquisition }),
    ...answers,
  }
  const fetchMock = vi.fn(async (url: RequestInfo | URL) => all[String(url)]?.() ?? json({ items: [] }))
  vi.stubGlobal('fetch', fetchMock)
  const config = { defaultOptions: { queries: { retry: false } } }
  render(
    <QueryClientProvider client={acquisition ? acquisitionClient(config) : new QueryClient(config)}>
      <MemoryRouter initialEntries={[adminPath('/jobs/activity')]}><PagesMount /></MemoryRouter>
    </QueryClientProvider>,
  )
  return { asked: () => fetchMock.mock.calls.map(([url]) => String(url)) }
}
const region = (name: string) => screen.findByRole('region', { name })

beforeEach(() => localStorage.clear())
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

test('a busy server: the state, the running work with its progress, the kinds of work and what comes next', async () => {
  open(busy)
  expect(await screen.findByText('3 tasks running, 46 waiting. One kind of work is on hold.')).toBeInTheDocument()

  const running = await region('Running now')
  expect(within(running).getByRole('meter', { name: 'Tasks at once' })).toHaveAttribute('aria-valuetext', '3 of 4 at once')
  const rows = within(within(running).getByRole('list', { name: 'Running now' })).getAllByRole('listitem')
  expect(rows).toHaveLength(3)
  expect(rows[0]).toHaveTextContent('Scanning Anime')
  expect(rows[0]).toHaveTextContent('Frieren · S01E03 · a person asked for this')
  expect(rows[0]).toHaveTextContent('212 of 340 done')
  expect(within(rows[0]!).getByRole('link', { name: 'Scanning Anime' })).toHaveAttribute('href', '/admin/jobs/j-scan')
  expect(rows[1]).toHaveTextContent('Getting details for Severance')
  expect(rows[1]).toHaveTextContent(/Cast, seasons and episodesRunning for \d+ s$/)
  expect(rows[2]).toHaveTextContent('Checking a new download')
  expect(rows[2]).toHaveTextContent('Dune: Part Two · are all parts still on Usenet')
  expect(within(rows[2]!).getByRole('link')).toHaveAttribute('href', '/admin/tasks/t3')

  const kinds = within(await region('By kind of work')).getAllByRole('row').map((row) => row.textContent)
  expect(kinds).toEqual([
    'WorkRunningWaitingStatus',
    'Library files1 running, up to 428 waitingWorking',
    'Posters and details1 running, up to 26 waitingWorking',
    'New download checks1 running, up to 20 waitingWorking',
    `Intros and credits0 running, up to 212 waitingOn hold until quiet hours, ${clock(new Date(UNTIL))}`,
    'Heavy processing0 running, up to 20 waitingNothing to do',
    'Searches and upkeep0 running0 waitingNothing to do',
  ])

  const next = within(await region('Up next'))
  expect(next.getByText('46 waiting')).toBeInTheDocument()
  expect(next.getAllByRole('listitem').map((li) => li.textContent)).toEqual([
    'Scan MoviesAsked for', 'Details for AndorAutomatic', 'Clean up old job historyWhen idle',
  ])
})

test('the page prints no code of moss', async () => {
  open(busy)
  await screen.findByText('Scanning Anime')
  const text = document.querySelector('.act-page')!.textContent
  expect(text).not.toMatch(/probe|metadata|usenet-health|tasks\.prune|scan\.walk|tmdb|segments|workers|lib-1|@9/)
})

test('the chart has the finished work by kind, marks the failures and reads as a table', async () => {
  open(busy)
  const card = within(await region('Finished in the last 24 hours'))
  expect(await card.findByText(/46 tasks finished/)).toBeInTheDocument()
  expect(card.getByRole('link', { name: '3 failed' })).toHaveAttribute('href', '/admin/jobs?show=failed')
  const legend = within(card.getByRole('list', { name: 'Legend' })).getAllByRole('listitem').map((li) => li.textContent)
  expect(legend).toEqual(['Library files', 'Posters and details', 'Searches and upkeep', 'Failed'])
  expect(document.querySelectorAll('.act-page .chart-failed')).toHaveLength(2)
  const table = card.getByRole('table', { hidden: true })
  expect(within(table).getAllByRole('columnheader', { hidden: true }).map((th) => th.textContent))
    .toEqual(['Hour', 'Library files', 'Posters and details', 'Searches and upkeep', 'Total', 'Failed'])
  expect(within(table).getAllByRole('row', { hidden: true })).toHaveLength(25)
})

test('an idle server says so, shows the next timers and asks for no log', async () => {
  const { asked } = open(idle, { answers: {
    '/api/v1/admin/schedules': () => json({ items: [
      { id: 'b', label: 'Log cleanup', next_run: '2026-01-03T00:00:00Z', last_run: null, schedule: '24h0m0s', cadence_s: 86400, scope: 'server', runs_as_task: true },
      { id: 'a', label: 'Scan Movies', next_run: '2026-01-02T00:00:00Z', last_run: null, schedule: '24h0m0s', cadence_s: 86400, scope: 'library', runs_as_task: true },
      { id: 'c', label: 'Never', next_run: null, last_run: null, schedule: 'manual', cadence_s: null, scope: 'server', runs_as_task: true },
    ] }),
  } })
  expect(await screen.findByText('Nothing is running or waiting.')).toBeInTheDocument()
  expect(await region('Running now')).toHaveTextContent('kownip starts work by itself')
  const timers = await screen.findByRole('list', { name: 'Next timers' })
  expect(within(timers).getAllByRole('listitem').map((li) => li.firstChild?.textContent)).toEqual(['Scan Movies', 'Log cleanup'])
  expect(screen.getByText('No task finished in the last 24 hours.')).toBeInTheDocument()
  expect(within(await region('By kind of work')).getAllByText('Nothing to do')).toHaveLength(6)
  expect(asked().some((url) => url.includes('/logs/stream'))).toBe(false)
})

test('all waiting work on hold: the page says what it waits for', async () => {
  open({ ...idle, work: work({ intros: { state: 'on_hold', waiting: 12, held: 12, hold: { reason: 'transcoding' } } }) })
  expect(await screen.findByText('Nothing is running, 12 tasks waiting. One kind of work is on hold.')).toBeInTheDocument()
  expect(await region('By kind of work')).toHaveTextContent('On hold while a stream is transcoded')
  expect(await region('Up next')).toHaveTextContent('All waiting work is on hold, or waits to try again.')
})

test('while it loads the page has its cards, and an error can be retried', async () => {
  let fail = true
  let answer!: (response: Response) => void
  open(() => (fail ? new Promise<Response>((resolve) => { answer = resolve }) : json(idle)))
  expect(await region('Running now')).toBeInTheDocument()
  expect(screen.queryByText('Nothing is running')).toBeNull()
  await waitFor(() => expect(answer).toBeTypeOf('function'))
  answer(json({ error: { code: 'internal', message: 'broken' } }, 500))
  expect(await screen.findByText("Couldn't load the activity")).toBeInTheDocument()
  expect(screen.queryByRole('region', { name: 'Running now' })).toBeNull()
  fail = false
  fireEvent.click(screen.getByRole('button', { name: 'Retry' }))
  expect(await screen.findByText('Nothing is running')).toBeInTheDocument()
})

describe('Downloads', () => {
  const live = { status: 'downloading', total_bytes: 4 * 1024 ** 3, remaining_bytes: 2 * 1024 ** 3, eta_seconds: 60, message: null, seeding: false, step: null, step_percent: null }
  const items = [
    { id: 'g1', state: 'downloading', live, client_error: null },
    { id: 'g2', state: 'importing', live: null, client_error: null },
    { id: 'g3', state: 'import_failed', live: null, client_error: null },
  ]

  test('with acquisition the queue is summed up, with a link to it', async () => {
    open(idle, { acquisition: true, answers: { '/api/v1/admin/download-queue': () => json({ items }) } })
    const card = within(await region('Downloads'))
    expect(await card.findByText('1 · 2.0 GB left')).toBeInTheDocument()
    expect(card.getAllByRole('listitem').map((li) => li.textContent)).toEqual(['Downloading1 · 2.0 GB left', 'Waiting to import1', 'Needs attention1'])
    expect(card.getByRole('link', { name: 'Open queue' })).toHaveAttribute('href', '/admin/download')
  })

  test('without acquisition there is no card, and moss is not asked', async () => {
    const { asked } = open(idle)
    await screen.findByText('Nothing is running')
    expect(screen.queryByRole('region', { name: 'Downloads' })).toBeNull()
    expect(asked().some((url) => url.includes('download-queue'))).toBe(false)
  })
})

test('the live log is folded; its stream opens with it and closes with it', async () => {
  const { asked } = open(idle)
  const log = within(await region('Live log'))
  const toggle = log.getByRole('button', { name: /Live log/ })
  expect(toggle).toHaveAttribute('aria-expanded', 'false')
  fireEvent.click(toggle)
  await waitFor(() => expect(asked()).toContain('/api/v1/admin/queue/logs/stream'))
  expect(log.getByRole('button', { name: 'Lowest level: Info and up' })).toBeInTheDocument()
  fireEvent.click(toggle)
  expect(log.queryByRole('button', { name: /^Lowest level/ })).toBeNull()
})

describe('the words', () => {
  test('each reason for a hold, with the time when moss knows it', () => {
    const at = clock(new Date(UNTIL))
    expect(holdText({ reason: 'quiet_hours', until: UNTIL })).toBe(`On hold until quiet hours, ${at}`)
    expect(holdText({ reason: 'transcoding' })).toBe('On hold while a stream is transcoded')
    expect(holdText({ reason: 'unavailable', until: UNTIL })).toBe(`On hold until ${at}, a service did not answer`)
    expect(holdText({ reason: 'unavailable' })).toBe('On hold, a service did not answer')
  })

  test('the state of a kind', () => {
    const [files] = work()
    expect(stateText({ ...files!, state: 'working', held: 12 })).toBe('Working, 12 on hold')
    expect(stateText({ ...files!, state: 'waiting' })).toBe('Waiting for its turn')
  })

  test('the sentence counts in the singular too', () => {
    expect(stateSentence({ ...idle, running: 1 })).toBe('1 task running, nothing waiting.')
    expect(stateSentence({ ...idle, work: work({ files: { state: 'waiting', waiting: 1 } }) })).toBe('Nothing is running, 1 task waiting.')
    const held = { state: 'on_hold', waiting: 1, held: 1, hold: { reason: 'transcoding' } } as const
    expect(stateSentence({ ...idle, work: work({ intros: held, heavy: held }) })).toBe('Nothing is running, 2 tasks waiting. 2 kinds of work are on hold.')
  })

  test('the running tasks of a job are one row that names the first two things', () => {
    const rows = runningRows([probe('t1', 'A'), probe('t2', 'B'), probe('t3', 'C'), probe('t4', 'A')])
    expect(rows).toHaveLength(1)
    expect(rows[0]).toMatchObject({ title: 'Scanning Anime', detail: 'A, B and 1 more · a person asked for this', progress: { done: 212, total: 340 } })
  })

  test('a task without a subject, the only task of a job, and a kind this page does not know', () => {
    const task = { id: 't', key: 'k', work: 'other', priority: 'normal' } as const
    expect(waitingTitle({ ...task, kind: 'probe' })).toBe('Read a file')
    expect(waitingTitle({ ...task, kind: 'rss-sync.run' })).toBe('Read new releases')
    expect(waitingTitle({ ...task, kind: 'new.thing' })).toBe('Background work')
    expect(runningWords({ ...task, kind: 'new.thing', subject: 'Andor' })).toEqual({ title: 'Andor' })
    expect(taskKindName('new.thing')).toBe('Background work')
  })
})

test('a kind keeps its colour in the chart whatever else finished', () => {
  const only = finishedChart({ ...busy, finished: hours({ 1: [{ id: 'other', done: 1, failed: 0 }] }) }, new Date(START))
  expect(only.series).toEqual([{ id: 'other', name: 'Searches and upkeep', color: '6' }])
  expect(finishedChart(busy, new Date(START)).series.map((s) => s.color)).toEqual(['1', '2', '6'])
})
