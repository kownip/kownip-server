// Feature map: features/player-refused.md. What the player says when a stream does not start, and that it ends when it is left.
// Run: node <skill>/bin/verify-kownip.mjs drive player-refused [--phone]   (after `launch --fresh`)
const NOWHERE = '00000000-0000-0000-0000-000000000000'

export default async function playerRefused({ page, app, expect, step, evidence, api, phone }) {
  const viewer = await api('viewer')
  const films = (await viewer.get('/api/v1/libraries')).items.find((l) => l.name === 'Films')
  const film = films && (await viewer.get(`/api/v1/libraries/${films.id}/titles`)).items.find((t) => t.title === 'Track Test')
  if (!film) throw new Error('precondition: no movie Track Test; use launch --fresh')
  await page.setViewportSize(phone ? { width: 384, height: 673 } : { width: 1400, height: 860 })
  const player = page.locator('.pl[aria-label="Player"]')
  const alert = player.getByRole('alert')

  step('ref-unknown: a link to a title that is not there')
  await page.goto(app('/'))
  await page.goto(app(`/watch/${NOWHERE}`))
  await expect(alert).toContainText('This title is not available to you, or it was removed.')
  await expect(alert.getByRole('button', { name: 'Retry' })).toHaveCount(0)
  await expect(alert.getByRole('button', { name: 'Report problem' })).toHaveCount(0)
  await expect(player.getByText('Playing', { exact: true })).toHaveCount(0)
  await evidence(page, 'ref-unknown')

  step('ref-leave: the browser Back ends it: no box on the page')
  await page.goBack()
  await expect(page).toHaveURL(/#\/$/)
  await expect(player).toHaveCount(0)
  await evidence(page, 'ref-leave')

  step('ref-offline: the server cannot be reached: Retry starts the film')
  const start = `**/api/v1/items/${film.id}/playback`
  await page.route(start, (r) => r.abort())
  await page.goto(app(`/watch/${film.id}`))
  await expect(alert).toContainText("The server can't be reached.")
  await expect(alert.getByRole('button', { name: 'Report problem' })).toBeVisible()
  await evidence(page, 'ref-offline')
  await page.unroute(start)
  await alert.getByRole('button', { name: 'Retry' }).click()
  await expect(player).not.toHaveAttribute('data-opening', /.*/, { timeout: 60_000 })
  await expect(alert).toHaveCount(0)

  step('ref-keys: the shortcuts work after Retry, without a click on the picture')
  const paused = () => player.locator('video').evaluate((v) => v.paused)
  expect(await paused()).toBe(false)
  await page.keyboard.press('Space')
  await expect.poll(paused).toBe(true)
  await page.keyboard.press('Space')
  await expect.poll(paused).toBe(false)
}
