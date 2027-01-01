// Feature map: features/party-ready.md. The first film of a Watch Party room waits until everybody is ready and then plays by
// itself; everybody sees who is ready; Play now does not wait; a removed person stays out until the host invites them.
// Run after `launch --fresh`: node <skill>/bin/verify-kownip.mjs drive party-ready
export default async function partyReady({ open, app, expect, step, evidence, api, phone }) {
  const admin = await api('admin')
  const films = (await admin.get('/api/v1/libraries')).items.find((l) => l.name === 'Films')
  const titles = films ? (await admin.get(`/api/v1/libraries/${films.id}/titles`)).items : []
  const film = titles.find((t) => t.title === 'Test Movie')
  if (!film) throw new Error('precondition: no movie Test Movie; use launch --fresh')
  const room = () => admin.get('/api/v1/watch-party/rooms/current')
  const host = await open('admin', { phone: false, viewport: { width: 1400, height: 900 } })
  const guest = await open('viewer', { phone })
  /** While `held` is set, the guest's player gets no picture: a slow member. */
  let held = false
  const waiting = []
  await guest.route(/\/video\/.*\.(m4s|mp4|ts)(\?|$)/, async (route) => {
    if (held) await new Promise((go) => waiting.push(go))
    await route.continue().catch(() => {})
  })
  const release = () => { held = false; waiting.splice(0).forEach((go) => go()) }
  const plays = (p) => p.locator('video').evaluate((v) => !v.paused && v.currentTime > 0.5).catch(() => false)
  const names = (p) => p.getByRole('list', { name: 'Who Is Ready' }).locator('li')

  const wait = async () => {
    await admin.put(`/api/v1/items/${film.id}/progress`, { position_ms: 0, duration_ms: 20_000 })
    held = true
    await host.goto(app(`/title/${film.id}`))
    await host.getByRole('button', { name: /^(Play|Resume)/ }).first().click()
    await expect(names(host).filter({ hasText: 'Not Ready' }), 'the host sees who is not ready').toHaveCount(1, { timeout: 30_000 })
    await expect(names(host)).toHaveCount(2)
    // The guest has not opened the film: not ready. Now they do, and their player loads.
    await guest.getByRole('button', { name: /^Join/ }).first().click()
    await expect(names(guest), 'the guest sees it too').toHaveCount(2, { timeout: 30_000 })
    await expect(names(guest).filter({ hasText: /Not Ready$/ })).toHaveCount(1)
    await host.waitForTimeout(3000)
    expect([await plays(host), await plays(guest)], 'nothing plays while one is not ready').toEqual([false, false])
  }

  /** A new room with both in it. Returns its link. */
  const gather = async () => {
    await host.goto(app('/watch-party'))
    const create = host.getByRole('button', { name: 'Create Room' })
    await create.click()
    await create.click()
    await expect(host.locator('.dk-plist li')).toHaveCount(1)
    const to = app(`/watch-party/${(await room()).code}`)
    await guest.goto(to)
    await guest.getByRole('button', { name: 'Join Room' }).click()
    await expect(host.locator('.dk-plist li')).toHaveCount(2)
    return to
  }

  step('pr-wait: the film waits for the guest, and both see who is ready')
  const link = await gather()
  await wait()
  await evidence(host, 'pr-wait-host')
  await evidence(guest, 'pr-wait-guest')

  step('pr-start: the guest is ready, and the room plays by itself')
  release()
  for (const p of [host, guest]) await expect.poll(() => plays(p), { message: 'the room plays', timeout: 30_000 }).toBe(true)
  await expect(names(host)).toHaveCount(0)
  await evidence(host, 'pr-start-host')

  step('pr-removed: the host removes the guest, who stays out')
  await host.evaluate(() => { location.hash = '#/watch-party' })
  await host.getByRole('button', { name: /Actions$/ }).last().click()
  await host.getByRole('menuitem', { name: 'Remove From Room' }).click()
  const ask = host.getByRole('alertdialog')
  await expect(ask).toContainText('can join again only when you invite them')
  await evidence(host, 'pr-removed-question')
  await ask.getByRole('button', { name: 'Remove From Room' }).click()
  await expect(guest.getByText('The host removed you from the room. You can join again when the host invites you.').first()).toBeVisible()
  await guest.goto(link)
  await expect(guest.getByText('The host removed you from this room. Ask the host to invite you again.')).toBeVisible()
  await expect(guest.getByRole('button', { name: 'Join Room' })).toHaveCount(0)
  await evidence(guest, 'pr-removed-link')

  step('pr-invited: the host invites the guest, and the link lets them in')
  await host.locator('.dk-invite-btn').click()
  await host.getByRole('button', { name: /^Invite / }).first().click()
  await guest.reload()
  await guest.getByRole('button', { name: 'Join Room' }).click()
  await expect(host.locator('.dk-plist li')).toHaveCount(2)

  step('pr-now: Play now starts without the others')
  await host.reload() // closes the invite drawer
  await host.getByRole('button', { name: 'Leave Room' }).click()
  await host.getByRole('alertdialog').getByRole('button', { name: 'End Room', exact: true }).click()
  await expect(host.getByRole('button', { name: 'Create Room' })).toBeVisible()
  for (const p of [host, guest]) { // the film goes on in the corner until the page goes, and a reload on its address opens it
    await p.goto(app('/'))
    await p.reload()
  }
  await gather()
  await wait()
  await guest.getByRole('button', { name: 'Play Now' }).click()
  await expect.poll(() => plays(host), { message: 'the host plays', timeout: 15_000 }).toBe(true)
  await expect(names(host), 'the wait is over').toHaveCount(0)
  await evidence(host, 'pr-now-host')
  release()
}
