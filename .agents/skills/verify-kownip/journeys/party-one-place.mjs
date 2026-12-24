// Feature map: features/party-one-place.md. One account has one place in a Watch Party room. The same person opens the room on two
// computers and a phone: one row in the list, and the last device that starts to watch is the only one that plays.
// Run after `launch --fresh`: node <skill>/bin/verify-kownip.mjs drive party-one-place
const FILM = 'Test Movie'
const MESSAGE = 'You are watching on another device.'

export default async function partyOnePlace({ open, app, expect, step, evidence, saveJson, api }) {
  const admin = await api('admin')
  const films = (await admin.get('/api/v1/libraries')).items.find((l) => l.name === 'Films')
  const film = films && (await admin.get(`/api/v1/libraries/${films.id}/titles`)).items.find((t) => t.title === FILM)
  if (!film) throw new Error(`precondition: no movie ${FILM}; use launch --fresh`)
  const room = () => admin.get('/api/v1/watch-party/rooms/current')
  // The streams of this drive: moss lists the ones of a browser that was killed for some minutes more.
  const listed = async () => (await admin.get('/api/v1/admin/streams')).items.map((x) => x.id)
  const earlier = await listed()
  const streams = async () => (await listed()).filter((id) => !earlier.includes(id)).length
  const video = (p) => p.locator('video')
  const at = (p) => video(p).evaluate((v) => (v.paused ? -1 : v.currentTime))
  /** The picture moves on this page, at `from` seconds or later. Returns where it is. */
  const plays = async (p, from = 0) => {
    await expect.poll(() => at(p), { message: 'the film plays', timeout: 30_000 }).toBeGreaterThan(from)
    return at(p)
  }
  /** The room plays on this page, and nowhere else. */
  const onlyOn = async (here, there) => {
    await expect(video(here), 'the new device has the player').toHaveCount(1, { timeout: 30_000 })
    await expect(video(there), 'the old device has no player').toHaveCount(0)
    await expect(there.getByText(MESSAGE), 'the old device says why').toBeVisible()
    await expect.poll(streams, { message: 'one open stream for the account' }).toBe(1)
    expect(String((await room()).item?.id), 'the room keeps its title').toBe(String(film.id))
  }
  const oneRow = async (list) => {
    await expect(list, 'one row for the person').toHaveCount(1)
    await expect(list).toContainText('(you)')
  }

  step('op-start: the first computer makes a room and plays the film in it')
  const first = await open('admin')
  await first.goto(app('/watch-party'))
  // A room from an earlier drive: the person enters it by itself, so end it.
  if ((await first.request.get(app('/').replace(/\/app\/.*$/, '/api/v1/watch-party/rooms/current'))).ok()) {
    await first.getByRole('button', { name: 'Leave Room' }).click()
    await first.getByRole('alertdialog').getByRole('button', { name: 'End room' }).click()
    await expect(first.getByRole('button', { name: 'Create room' })).toBeVisible()
    // The room's player stays open in the corner after the room ends, and its Play is not the title's: load the page again.
    await first.goto(app('/watch-party'))
    await first.reload()
  }
  const create = first.getByRole('button', { name: 'Create room' })
  await create.click()
  await create.click()
  await expect(first.locator('.dk-plist li')).toHaveCount(1)
  await first.goto(app(`/title/${film.id}`))
  await first.getByRole('button', { name: /^Play/ }).first().click()
  await expect(video(first)).toHaveCount(1, { timeout: 30_000 })
  await expect.poll(streams).toBe(1)
  // A room starts a new title paused at 0: the host presses Play.
  const player = first.locator('.pl')
  await expect(player).not.toHaveAttribute('data-boot', /.*/, { timeout: 30_000 })
  await expect(player).not.toHaveAttribute('data-opening', /.*/, { timeout: 30_000 })
  await expect.poll(() => video(first).evaluate((v) => v.paused && v.readyState > 2), { message: 'the room is ready' }).toBe(true)
  await first.mouse.move(400, 300)
  await first.mouse.move(440, 320)
  await player.getByRole('button', { name: 'Play', exact: true }).click()
  await plays(first, 1)

  step('op-idle: the second computer opens the room. It has one row, and it does not take the place')
  const second = await open('admin')
  await second.goto(app('/watch-party'))
  const watchHere = second.locator('.dk-stage').getByRole('button', { name: 'Watch here' })
  await expect(watchHere).toBeVisible({ timeout: 15_000 })
  await oneRow(second.locator('.dk-plist li'))
  await expect(video(second)).toHaveCount(0)
  await expect(video(first)).toHaveCount(1)
  await evidence(second, 'op-idle-second')

  step('op-take: Watch here on the second computer takes the place, and the first player stops')
  const before = await plays(first)
  await watchHere.click()
  await onlyOn(second, first)
  // The room goes on: the new player starts where the old one was, not at the start, and nobody presses Play.
  await plays(second, before + 1)
  await evidence(first, 'op-take-first')
  await evidence(second, 'op-take-second')
  await oneRow(second.locator('.dk-plist li'))

  step('op-back: Watch here in the message takes it back')
  await first.getByRole('status').filter({ hasText: MESSAGE }).getByRole('button', { name: 'Watch here' }).click()
  await onlyOn(first, second)
  await plays(first, before + 2)
  await oneRow(second.locator('.dk-plist li'))
  await evidence(second, 'op-back-second')
  await evidence(first, 'op-back-first')

  step('op-phone: the same on a phone. Its list has one row, and Join takes the place')
  const phone = await open('admin', { phone: true })
  await phone.goto(app('/watch-party'))
  // The join notice covers the top of the page.
  const notice = phone.locator('.wp-mob-notice')
  await notice.getByRole('button', { name: 'Dismiss' }).click()
  await expect(notice).toHaveCount(0)
  const join = phone.getByRole('region', { name: 'Queue' }).getByRole('button', { name: /^Join/ })
  await expect(join).toBeVisible({ timeout: 15_000 })
  await expect(phone.locator('.wp-members .wp-member')).toHaveCount(1)
  await expect(video(phone)).toHaveCount(0)
  await evidence(phone, 'op-phone-idle')
  await join.click()
  await onlyOn(phone, first)
  const there = await plays(phone, before + 3)
  await evidence(phone, 'op-phone-watches')
  await evidence(first, 'op-phone-first')

  step('op-stay: nothing takes the place back by itself')
  // Both computers stay connected. A tab that answered a take-over with its own `here` would do it in this time.
  await first.waitForTimeout(4000)
  await plays(phone, there + 3)
  await expect(video(phone)).toHaveCount(1)
  await expect(video(first)).toHaveCount(0)
  await expect(video(second)).toHaveCount(0)
  expect(await streams()).toBe(1)
  await evidence(phone, 'op-stay-phone')
  saveJson('op-room', await room())
}
