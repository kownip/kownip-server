// Feature map: features/party-queue-phone.md. The Watch Party page on a phone: no Now Playing card. What plays is the first card of a
// low queue, Join is in that card while the host waits for this person, and a tap anywhere on the card goes to the player.
// Run after `launch --fresh`: node <skill>/bin/verify-kownip.mjs drive party-queue-phone
const FILM = 'Test Movie'

export default async function partyQueuePhone({ open, app, expect, step, evidence, api }) {
  const admin = await api('admin')
  const films = (await admin.get('/api/v1/libraries')).items.find((l) => l.name === 'Films')
  const film = films && (await admin.get(`/api/v1/libraries/${films.id}/titles`)).items.find((t) => t.title === FILM)
  if (!film) throw new Error(`precondition: no movie ${FILM}; use launch --fresh`)

  step('pq-room: a person on a computer makes a room, the phone joins it, and then the host plays a film')
  const host = await open('viewer', { phone: false })
  await host.goto(app('/watch-party'))
  const create = host.getByRole('button', { name: 'Create room' })
  await create.click()
  await create.click()
  await expect(host.getByRole('button', { name: 'Leave Room' })).toBeVisible()
  const viewer = await api('viewer')
  await viewer.put(`/api/v1/items/${film.id}/progress`, { position_ms: 0, duration_ms: 20_000 }) // no question about the place
  const page = await open('admin', { phone: true })
  await page.goto(app('/watch-party'))
  await page.getByRole('button', { name: /^Join (?!with)/ }).first().tap()
  await expect(page.getByRole('region', { name: 'Rooms to join' })).toHaveCount(0)
  await host.goto(app(`/title/${film.id}`))
  await host.getByRole('button', { name: /^(Play|Resume)/ }).first().click()

  step('pq-row: what plays comes first, in a low row, with Join')
  const queue = page.getByRole('region', { name: 'Queue' })
  const first = queue.locator('li').first()
  await expect(first).toHaveAttribute('data-now', /.*/)
  await expect(first).toHaveAttribute('data-join', /.*/)
  await expect(page.locator('.wp-now')).toHaveCount(0)
  await expect(page.locator('video')).toHaveCount(0)
  await page.waitForTimeout(600) // the card grows to its width
  expect((await first.boundingBox()).height).toBeLessThanOrEqual(48)
  expect((await queue.boundingBox()).height).toBeLessThanOrEqual(100)
  await evidence(page, 'pq-row')

  step('pq-open: a tap on the picture of the card, not on Join, goes to the player')
  await first.tap({ position: { x: 20, y: 20 } })
  await expect(page.locator('.pl video')).toBeAttached()
  await expect(page).toHaveURL(new RegExp(`#/watch/${film.id}`))
  await evidence(page, 'pq-open')

  step('pq-back: after joining, the card has no Join')
  await page.goto(app('/watch-party'))
  await expect(first).toHaveAttribute('data-now', /.*/)
  await expect(first).not.toHaveAttribute('data-join', /.*/)
  await expect(queue.getByRole('button', { name: /^Join/ })).toHaveCount(0)
  await evidence(page, 'pq-back')
}
