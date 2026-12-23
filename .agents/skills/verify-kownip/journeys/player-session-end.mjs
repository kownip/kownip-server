// Feature map: features/player-session-end.md. A page that goes away ends its playback session at once; a hidden page keeps it.
// Run: node <skill>/bin/verify-kownip.mjs drive player-session-end [--phone]   (after `launch --fresh`)
const FILM = 'Track Test'

export default async function playerSessionEnd({ page, app, expect, step, evidence, saveJson, api }) {
  const viewer = await api('viewer')
  const boss = await api('admin')
  const films = (await viewer.get('/api/v1/libraries')).items.find((l) => l.name === 'Films')
  const film = films && (await viewer.get(`/api/v1/libraries/${films.id}/titles`)).items.find((t) => t.title === FILM)
  if (!film) throw new Error(`precondition: no movie ${FILM}; use launch --fresh`)
  const context = page.context()
  // A journey that ran before can have left sessions: its browser was killed, which tells no page.
  const before = new Set((await boss.get('/api/v1/admin/streams')).items.map((s) => s.id))
  const streams = async () => (await boss.get('/api/v1/admin/streams')).items.filter((s) => !before.has(s.id))
  const count = async () => (await streams()).length
  /** The admin's list has `n` streams of this run, within two seconds. */
  const listed = (n) => expect.poll(count, { timeout: 2_000, intervals: [100] }).toBe(n)
  const video = (p) => p.locator('.pl video')
  const time = (p) => video(p).evaluate((v) => v.currentTime)
  const watch = async (p) => {
    await p.goto(app(`/watch/${film.id}?title=${encodeURIComponent(FILM)}`))
    await expect(p.locator('.pl')).not.toHaveAttribute('data-opening', /.*/, { timeout: 60_000 })
  }
  const position = async () => (await viewer.get(`/api/v1/items/${film.id}/progress`)).position_ms

  step('pse-two: two tabs, two sessions')
  await watch(page)
  await listed(1)
  const second = await context.newPage()
  await watch(second)
  await listed(2)
  saveJson('pse-two.streams', await streams())

  step('pse-close: one tab closes: its session is gone, its position is saved, and the other tab keeps its own')
  await video(second).evaluate((v) => { v.currentTime = 9 })
  await expect.poll(() => time(second)).toBeGreaterThan(9.3)
  await second.close({ runBeforeUnload: true })
  await listed(1)
  await expect.poll(position).toBeGreaterThan(9_000)
  const t = await time(page)
  await expect.poll(() => time(page)).toBeGreaterThan(t)

  step('pse-hidden: a hidden page keeps its session')
  await page.evaluate(() => {
    Object.defineProperty(document, 'visibilityState', { configurable: true, get: () => 'hidden' })
    document.dispatchEvent(new Event('visibilitychange'))
    delete document.visibilityState
  })
  await page.waitForTimeout(1500)
  expect(await count()).toBe(1)

  step('pse-reload: a reload ends the old session and starts one')
  const old = (await streams())[0].id
  await page.reload()
  await expect(page.locator('.pl')).not.toHaveAttribute('data-opening', /.*/, { timeout: 60_000 })
  await listed(1)
  expect((await streams())[0].id).not.toBe(old)

  step('pse-cache: back from the browser cache: a new session, at the same position, and it plays')
  await video(page).evaluate((v) => { v.currentTime = 6 })
  await expect.poll(() => time(page)).toBeGreaterThan(6.2)
  await page.evaluate(() => window.dispatchEvent(new PageTransitionEvent('pagehide', { persisted: true })))
  await listed(0)
  await page.evaluate(() => window.dispatchEvent(new PageTransitionEvent('pageshow', { persisted: true })))
  await listed(1)
  await expect.poll(() => video(page).evaluate((v) => v.readyState >= 3 && !v.paused && v.currentTime)).toBeGreaterThan(6)
  await evidence(page, 'pse-cache')

  step('pse-away: another address in the tab')
  await page.goto('about:blank')
  await listed(0)
}
