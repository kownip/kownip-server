// Feature map: features/search-namesake.md. A result that no library has, and a library title without metadata that has its name and year.
// Run (after `launch --fresh` and `ACQUISITION=on ... drive set-acquisition`): node <skill>/bin/verify-kownip.mjs drive search-namesake [--phone]
import { cpSync, mkdirSync } from 'node:fs'
import { join } from 'node:path'

const LINE = 'Unsorted has a title with this name and year.'

export default async function searchNamesake({ page, api, app, expect, step, evidence, saveJson, state, phone }) {
  const admin = await api('admin')
  const viewer = await api('viewer')
  await page.setViewportSize(phone ? { width: 390, height: 844 } : { width: 1400, height: 860 })
  const press = (l) => (phone ? l.tap() : l.click())
  const outside = async (who) => (await who.get('/api/v1/search/online?q=Dune')).items.filter((h) => h.discovery)

  step('sn-setup: a library without metadata lookups holds Dune (1984), and the viewer has no access to it')
  let library = (await admin.get('/api/v1/libraries')).items.find((l) => l.name === 'Unsorted')
  if (!library) {
    const dir = join(state.root, 'unsorted')
    mkdirSync(join(dir, 'Dune (1984)'), { recursive: true })
    cpSync(join(state.root, 'films/Test Movie (2020)/Test Movie (2020).mp4'), join(dir, 'Dune (1984)/Dune (1984).mp4'))
    library = await admin.post('/api/v1/libraries', { name: 'Unsorted', kind: 'movies', root_path: dir })
    await admin.patch(`/api/v1/libraries/${library.id}`, { auto_metadata: false })
    await admin.post(`/api/v1/libraries/${library.id}/scan`)
  }
  const titles = async () => (await admin.get(`/api/v1/libraries/${library.id}/titles`)).items
  await expect.poll(async () => (await titles()).length, { timeout: 30_000 }).toBe(1)
  const [copy] = await titles()
  const url = `/api/v1/admin/libraries/${library.id}/access`
  const access = await admin.get(url)
  const viewerId = (await viewer.get('/api/v1/auth/me')).id
  const others = access.user_ids.filter((id) => id !== viewerId)

  step('sn-no-access: the answer for the viewer names no library')
  await admin.put(url, { ...access, user_ids: others })
  await expect.poll(async () => (await viewer.get('/api/v1/libraries')).items.some((l) => l.id === library.id)).toBe(false)
  const without = await outside(viewer)
  saveJson('sn-no-access', without)
  expect(without.some((h) => h.year === 1984)).toBe(true)
  expect(without.filter((h) => h.library_namesake)).toEqual([])

  step('sn-row: with access, only Dune (1984) names the library, under its result')
  await admin.put(url, { ...access, user_ids: [...others, viewerId] })
  await expect.poll(async () => (await viewer.get('/api/v1/libraries')).items.some((l) => l.id === library.id)).toBe(true)
  const named = await outside(viewer)
  saveJson('sn-access', named)
  expect(named.filter((h) => h.library_namesake).map((h) => [h.title, h.year, h.library_namesake.id])).toEqual([['Dune', 1984, copy.id]])
  await page.goto(app('/search?q=Dune'))
  const region = page.getByRole('region', { name: 'Not in your library', exact: true })
  const link = (at) => at.getByRole('link', { name: 'Open Dune in Unsorted', exact: true })
  await expect(region.getByText(LINE)).toHaveCount(1)
  const isTarget = async (l) => {
    const box = await l.boundingBox()
    expect(Math.min(box.width, box.height)).toBeGreaterThanOrEqual(44)
  }
  await isTarget(link(region))
  await link(region).evaluate((el) => el.scrollIntoView({ block: 'center' }))
  await evidence(page, 'sn-row')
  if (!phone) {
    await page.getByRole('radio', { name: 'Cards' }).check({ force: true })
    await expect(region.getByText(LINE)).toHaveCount(1)
    await link(region).evaluate((el) => el.scrollIntoView({ block: 'center' }))
    await evidence(page, 'sn-cards')
    await page.getByRole('radio', { name: 'List' }).check({ force: true })
  }

  step('sn-card: the card has the line and still offers a request; its link opens the library title')
  await press(region.getByRole('button', { name: /^Dune.*1984/ }))
  const card = page.getByRole('dialog', { name: 'Dune', exact: true })
  await expect(card.getByText(LINE)).toBeVisible()
  await expect(card.getByRole('button', { name: 'Request', exact: true })).toBeEnabled()
  await isTarget(link(card))
  await page.waitForTimeout(1200) // the art fades in
  await evidence(page, 'sn-card')
  await press(link(card))
  await expect(page).toHaveURL(new RegExp(`#/title/${copy.id}`))
  await evidence(page, 'sn-title')

  step('sn-back: Back goes to the results with no card, and the link of the row opens the title too')
  await page.waitForTimeout(600)
  await page.goBack()
  await expect(page).toHaveURL(/#\/search\?q=/)
  await expect(page.locator('dialog[open]')).toHaveCount(0)
  await press(link(region))
  await expect(page).toHaveURL(new RegExp(`#/title/${copy.id}`))
}
