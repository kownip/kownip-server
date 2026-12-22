// Feature map: features/home-waits-for-lookup.md. A new title stays off Home until its first metadata lookup ends;
// the library page lists it at once; Home then fills in with no reload.
// Run (after `launch --fresh`): node <skill>/bin/verify-kownip.mjs drive home-waits-for-lookup
import { cpSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { spawn } from 'node:child_process'

const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

export default async function homeWaitsForLookup({ page, api, app, expect, step, evidence, saveJson, state }) {
  // The run's state file holds the process ids and the stub's port; a journey is not given them.
  const kow = process.env.VERIFY_KOW_DIR ?? join(process.cwd(), 'kow')
  const STATE = join(kow, 'e2e/.state/verify-kownip/state.json')
  const run = JSON.parse(readFileSync(STATE, 'utf8'))
  const admin = await api()
  // The "/" tip may cover the page on a new profile; mark it seen.
  await page.addInitScript(() => localStorage.setItem('kow.tip.slash', '1'))
  const homeRows = async () => (await admin.get('/api/v1/rows/just_added?looked_up=true&limit=50')).items.map((t) => t.title)

  step('hw-down: the metadata provider goes down, then a library with one new film is added and scanned')
  process.kill(-run.pids[2], 'SIGTERM') // the TMDB stub: moss then cannot reach its provider
  await sleep(800)
  const dir = join(state.root, 'late')
  mkdirSync(join(dir, 'Brand New Film (2021)'), { recursive: true })
  cpSync(join(state.root, 'films/Test Movie (2020)/Test Movie (2020).mp4'), join(dir, 'Brand New Film (2021)/Brand New Film (2021).mp4'))
  await page.goto(app('/'))
  await page.locator('.hm-main').waitFor({ timeout: 30000 })
  const lib = await admin.post('/api/v1/libraries', { name: 'Late', kind: 'movies', root_path: dir })
  // The viewer sees only the libraries it was given at launch.
  const url = `/api/v1/admin/libraries/${lib.id}/access`
  const users = await admin.get('/api/v1/admin/users')
  const viewerId = (users.items ?? users).find((u) => u.username === run.viewer.username).id
  const access = await admin.get(url)
  await admin.put(url, { ...access, user_ids: [...access.user_ids, viewerId] })
  await admin.post(`/api/v1/libraries/${lib.id}/scan`)
  let listed = []
  for (let i = 0; i < 100 && !listed.length; i++) {
    listed = (await admin.get(`/api/v1/libraries/${lib.id}/titles`)).items.map((t) => t.title)
    await sleep(300)
  }
  saveJson('hw-library', listed)
  expect(listed).toEqual(['Brand New Film'])

  step('hw-wait: Home leaves the film out while its lookup cannot end; the unfiltered row has it')
  await sleep(4000) // the first attempt has failed by now
  const waiting = await homeRows()
  saveJson('hw-home-rows-waiting', waiting)
  expect(waiting).not.toContain('Brand New Film')
  const everything = (await admin.get('/api/v1/rows/just_added?limit=50')).items.map((t) => t.title)
  expect(everything).toContain('Brand New Film')
  await page.reload()
  await page.locator('.hm-main').waitFor({ timeout: 30000 })
  await expect(page.getByText('Brand New Film')).toHaveCount(0)
  await evidence(page, 'hw-home-waiting')

  step('hw-library: the library page lists the film at once')
  await page.goto(app(`/library/${lib.id}`))
  await expect(page.getByText('Brand New Film').first()).toBeVisible({ timeout: 30000 })
  await evidence(page, 'hw-library-page')

  step('hw-live: the provider is back; with Home open the film appears, with no reload')
  await page.goto(app('/'))
  await page.locator('.hm-main').waitFor({ timeout: 30000 })
  // A new process, in its own session so it outlives this drive. `stop` kills it by the pid in the state file.
  // The binary `launch` started (state.stubBin): the checkout the drive runs from may have no build of its own.
  const bin = run.stubBin
  if (!bin || !existsSync(bin)) throw new Error(`no kownip-mocks binary (the TMDB stub) in the run's state (${bin}): stop, then launch --fresh again`)
  const child = spawn('sh', ['-c', `nohup "${bin}" --tmdb-addr 127.0.0.1:${run.stubPort} </dev/null >/dev/null 2>&1 & echo $!`], { stdio: ['ignore', 'pipe', 'ignore'] })
  let pid = ''
  child.stdout.on('data', (d) => { pid += d })
  await new Promise((r) => child.on('close', r))
  const now = JSON.parse(readFileSync(STATE, 'utf8'))
  now.pids[2] = Number(pid.trim())
  writeFileSync(STATE, JSON.stringify(now, null, 2))
  await page.evaluate(() => { window.__noReload = true })
  // moss pauses the metadata lane for 3 minutes after an outage, then looks the film up again.
  await expect(page.getByText('Brand New Film').first()).toBeVisible({ timeout: 360000 })
  expect(await page.evaluate(() => window.__noReload)).toBe(true) // the same document
  const after = await homeRows()
  saveJson('hw-home-rows-after', after)
  expect(after).toContain('Brand New Film')
  await evidence(page, 'hw-home-filled')
}
