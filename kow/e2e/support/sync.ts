// The sync check shared by the sync, autoplay and hidden specs.
import { expect, type Page, type TestInfo } from '@playwright/test'
import { diffs, firstPlaying, median, relands, sampleSync, type Sample } from './measure'
import { pressAt, type Peer } from './watchParty'

/** Median |host - guest| must stay at or under this over the sample window, ms. */
export const MAX_MEDIAN_MS = 40
/** Firefox: each start is 30 to 50 ms early or late at random (measured 2026-11-23, room medians 9 to 101 ms), so
 * its limit is START_TOL, the offset above which the driver corrects. Decided by the user. */
export const FIREFOX_MAX_MEDIAN_MS = 100

/** The limit for the browser that runs this page. */
export function maxMedianMs(page: Page): number {
  return page.context().browser()?.browserType().name() === 'firefox' ? FIREFOX_MAX_MEDIAN_MS : MAX_MEDIAN_MS
}

export interface SyncResult { samples: Sample[]; medianMs: number; maxMs: number; clickedAt: number }

/** The host presses Play. Both positions are read every 500 ms for 20 s, from the click, with nothing left out. */
export async function playAndMeasure(host: Peer, guest: Peer, info: TestInfo): Promise<SyncResult> {
  return measureFrom(await pressAt(host.page, 'Play'), host, guest, info)
}

/** The same for a room that plays by itself since `clickedAt` (a new title in a playing room). */
export async function measureFrom(clickedAt: number, host: Peer, guest: Peer, info: TestInfo): Promise<SyncResult> {
  const samples = await sampleSync(host.page, guest.page, 20, 500)
  const d = diffs(samples)
  const result = { samples, medianMs: median(d), maxMs: Math.max(...d), clickedAt }
  await info.attach('sync-samples.json', { body: JSON.stringify(result, null, 1), contentType: 'application/json' })
  console.log(`  sync: median ${result.medianMs.toFixed(1)} ms, max ${result.maxMs.toFixed(1)} ms, n=${d.length}, ` +
    `both playing after ${Math.max((await firstPlaying(host.page, clickedAt)) ?? NaN, (await firstPlaying(guest.page, clickedAt)) ?? NaN)} ms`)
  return result
}

export async function expectInSync(_host: Peer, guest: Peer, r: SyncResult): Promise<void> {
  expect(r.samples.filter((s) => s.diff !== null).length, 'samples read').toBeGreaterThan(30)
  // A frozen host and guest would also read as "in sync", so the host must have moved.
  const moved = r.samples.flatMap((x) => (x.a === null ? [] : [x.a]))
  expect(Math.max(...moved) - Math.min(...moved), 'host position change in ms over the samples').toBeGreaterThan(5000)
  expect(r.medianMs, 'median |host - guest| in ms').toBeLessThanOrEqual(maxMedianMs(guest.page))
}

/** A re-land is a pause after the first `playing`, followed by playing again. The driver may do it once on purpose to
    catch up, so it is reported (as a test annotation), not failed on. */
export async function noteRelands(host: Peer, guest: Peer, r: SyncResult, info: TestInfo): Promise<void> {
  for (const [who, peer] of [['host', host], ['guest', guest]] as const) {
    const at = await relands(peer.page, r.clickedAt)
    if (at.length) info.annotations.push({ type: 're-land', description: `${who} paused and played again at ${at.join(', ')} ms after the click` })
  }
}
