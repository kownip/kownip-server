// Feature map: features/player-leave.md. Leaving a player that was opened by a link stays in kownip.
// Run: node <skill>/bin/verify-kownip.mjs drive player-leave [--phone]   (after `launch --fresh`)
const FILM = 'Track Test'

export default async function playerLeave({ page, open, app, expect, step, evidence, api, phone }) {
  const viewer = await api('viewer')
  const films = (await viewer.get('/api/v1/libraries')).items.find((l) => l.name === 'Films')
  const film = films && (await viewer.get(`/api/v1/libraries/${films.id}/titles`)).items.find((t) => t.title === FILM)
  if (!film) throw new Error(`precondition: no movie ${FILM}; use launch --fresh`)
  await page.setViewportSize(phone ? { width: 384, height: 673 } : { width: 1400, height: 860 })
  const player = page.locator('.pl[aria-label="Player"]')
  const video = player.locator('video')
  const root = app('/').split('#')[0]
  const button = async (name) => {
    if ((await player.getAttribute('data-up')) === null) await (phone ? video.tap() : page.mouse.move(700, 400).then(() => page.mouse.move(710, 410)))
    await player.getByRole('button', { name, exact: true }).click()
  }
  /** Opens the player by its address, after a page of another site. */
  const byLink = async () => {
    await page.goto('about:blank')
    await page.goto(app(`/watch/${film.id}`))
    await expect(player).not.toHaveAttribute('data-opening', /.*/, { timeout: 60_000 })
    expect(await page.evaluate(() => history.length)).toBeGreaterThan(1)
  }
  const atHome = () => expect.poll(() => page.url()).toBe(`${root}#/`)

  step('lv-minimise: Minimise on a player opened by a link: Home, and the film plays in the corner')
  await byLink()
  await button('Minimise to a small window')
  await atHome()
  await expect(player).toHaveAttribute('data-mode', 'mini')
  await evidence(page, 'lv-minimise')

  step('lv-reload: the same after a reload on the player page')
  await byLink()
  await page.reload()
  await expect(player).not.toHaveAttribute('data-opening', /.*/, { timeout: 60_000 })
  await button('Minimise to a small window')
  await atHome()
  await expect(player).toHaveAttribute('data-mode', 'mini')

  step('lv-back: Back closes the film and goes to Home')
  await byLink()
  await button('Back')
  await atHome()
  await expect(player).toHaveCount(0)
  await evidence(page, 'lv-back')

  step('lv-inside: from the title page, and after a reload, Minimise goes back to the title')
  await page.goto(app(`/title/${film.id}`))
  await (phone ? page.getByRole('dialog', { name: FILM }) : page.getByRole('main')).getByRole('button', { name: /^(Play|Resume)/ }).first().click()
  await expect(player).not.toHaveAttribute('data-opening', /.*/, { timeout: 60_000 })
  await page.reload()
  await expect(player).not.toHaveAttribute('data-opening', /.*/, { timeout: 60_000 })
  await button('Minimise to a small window')
  await expect(page).toHaveURL(new RegExp(`#/title/${film.id}`))
  await expect(player).toHaveAttribute('data-mode', 'mini')
  await evidence(page, 'lv-inside')
  await page.goto('about:blank')

  step('lv-delete: Delete on a title page opened by a link: Home, and moss has deleted the title')
  const boss = await api('admin')
  const gone = (await boss.get(`/api/v1/libraries/${films.id}/titles`)).items.find((t) => t.title === 'Test Movie')
  if (!gone) throw new Error('precondition: no movie Test Movie; use launch --fresh')
  const admin = await open('admin', { phone })
  await admin.goto('about:blank')
  await admin.goto(app(`/title/${gone.id}`))
  const scope = phone ? admin.getByRole('dialog', { name: 'Test Movie' }) : admin.getByRole('main')
  await scope.getByRole('button', { name: phone ? 'More' : 'More actions', exact: true }).first().click()
  await admin.getByRole('menuitem', { name: /^Delete/ }).click()
  const ask = admin.getByRole('dialog', { name: 'Delete Movie' })
  await ask.getByText('Delete the movie folder and its files').click() // the files stay: the scan below brings the title back
  await expect(ask.getByRole('checkbox', { name: 'Delete the movie folder and its files' })).not.toBeChecked()
  await ask.getByRole('button', { name: 'Delete', exact: true }).click()
  await expect.poll(() => admin.url()).toBe(`${root}#/`)
  await expect.poll(async () => (await boss.get(`/api/v1/libraries/${films.id}/titles`)).items.some((t) => t.id === gone.id), { timeout: 15_000 }).toBe(false)
  await evidence(admin, 'lv-delete')
  await boss.post(`/api/v1/libraries/${films.id}/scan`, {})
  await expect.poll(async () => (await boss.get(`/api/v1/libraries/${films.id}/titles`)).items.some((t) => t.title === 'Test Movie'), { timeout: 30_000 }).toBe(true)
}
