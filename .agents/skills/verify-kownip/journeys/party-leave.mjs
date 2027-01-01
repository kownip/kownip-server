// Feature map: features/party-leave.md. Every way out of a Watch Party room leaves the picture as it was, the list of rooms is
// live, Resume in a room starts at the saved place, and a member hears why a key does nothing and that the page reconnects.
// Run after `launch --fresh`: node <skill>/bin/verify-kownip.mjs drive party-leave
const HINT = 'Only the host can do this'

export default async function partyLeave({ open, app, expect, step, evidence, api }) {
  const admin = await api('admin')
  const films = (await admin.get('/api/v1/libraries')).items.find((l) => l.name === 'Films')
  const titles = films ? (await admin.get(`/api/v1/libraries/${films.id}/titles`)).items : []
  const film = titles.find((t) => t.title === 'Test Movie')
  const other = titles.find((t) => t.title === 'Track Test')
  if (!film || !other) throw new Error('precondition: no Test Movie and Track Test; use launch --fresh')
  const host = await open('admin')
  const guest = await open('viewer')
  /** The guest's room socket goes through here, so that it can be cut and refused. */
  const net = { up: true, sockets: [] }
  await guest.routeWebSocket(/watch-party\/rooms\/.*\/ws/, (ws) => {
    if (!net.up) { void ws.close(); return }
    ws.connectToServer()
    net.sockets.push(ws)
  })
  /** The rooms that the guest's event stream named. */
  const told = []
  guest.on('websocket', (ws) => {
    if (!ws.url().includes('/api/v1/events')) return
    ws.on('framereceived', ({ payload }) => { const f = JSON.parse(String(payload)); if (f.kind === 'watch_party') told.push(...f.ids) })
  })

  const look = (p) => p.locator('video').evaluate((v) => ({ paused: v.paused, t: v.currentTime, rate: v.playbackRate }))
  const ready = async (p) => {
    await expect(p.locator('video')).toHaveCount(1, { timeout: 30_000 })
    await expect(p.locator('.pl')).not.toHaveAttribute('data-boot', /.*/, { timeout: 30_000 })
    await expect(p.locator('.pl')).not.toHaveAttribute('data-opening', /.*/, { timeout: 30_000 })
    await expect.poll(() => p.locator('video').evaluate((v) => v.readyState > 2), { timeout: 20_000 }).toBe(true)
  }
  const press = async (p, name) => {
    await p.mouse.move(400, 300)
    await p.mouse.move(440, 320)
    await p.locator('.pl').getByRole('button', { name, exact: true }).first().click()
  }
  const page = async (p) => { await p.evaluate(() => { location.hash = '#/watch-party' }); await expect(p.getByRole('button', { name: 'Leave Room' })).toBeVisible() }
  const leave = async (p, how) => {
    await page(p)
    await p.getByRole('button', { name: 'Leave Room' }).click()
    await p.getByRole('alertdialog').getByRole('button', { name: how, exact: true }).click()
  }
  const current = async (p) => (await p.request.get(app('/').replace(/\/app\/.*$/, '/api/v1/watch-party/rooms/current'))).ok()
  /** Both pages with no room and no player. */
  const clean = async () => {
    net.up = true
    net.sockets = []
    // The guest first: a guest whose host left is the host now. One of the two ends the room.
    for (const p of [guest, host]) {
      await p.goto(app('/'))
      await p.reload()
      await p.goto(app('/watch-party'))
      if (await current(p)) {
        await p.getByRole('button', { name: 'Leave Room' }).click()
        await p.getByRole('alertdialog').getByRole('button', { name: /^(Leave|End room)$/ }).last().click()
      }
      await expect(p.getByRole('button', { name: 'Create Room' })).toBeVisible()
      // The film of the room stays in the corner, as it must: a reload outside a room closes it.
      await p.reload()
      await expect(p.getByRole('button', { name: 'Create Room' })).toBeVisible()
      await expect(p.locator('video')).toHaveCount(0)
    }
  }
  const create = async () => {
    const button = host.getByRole('button', { name: 'Create Room' })
    await button.click()
    await button.click()
    await expect(host.locator('.dk-plist li')).toHaveCount(1)
  }
  /** The host plays the film in a new room, and the guest watches with them. */
  const together = async (playing) => {
    await clean()
    await admin.put(`/api/v1/items/${film.id}/progress`, { position_ms: 0, duration_ms: 20000 }) // 20 s long: always from the start
    await create()
    await guest.goto(app('/watch-party'))
    await guest.getByRole('button', { name: /^Join / }).first().click()
    await host.goto(app(`/title/${film.id}`))
    await host.getByRole('button', { name: /^(Play|Resume)/ }).first().click()
    // The first film waits for both and then plays by itself.
    await ready(host)
    await ready(guest)
    for (const p of [host, guest]) await expect.poll(async () => { const v = await look(p); return !v.paused && v.t > 1 }, { timeout: 20_000 }).toBe(true)
    if (playing) return
    await press(host, 'Pause')
    for (const p of [host, guest]) await expect.poll(async () => (await look(p)).paused).toBe(true)
    await host.waitForTimeout(600)
  }
  /** After the way out: the picture stays still, or it goes on at normal speed. */
  const stays = async (p, playing, was, what) => {
    await p.waitForTimeout(500)
    const a = await look(p)
    await p.waitForTimeout(2500)
    const b = await look(p)
    step(`${what}: ${JSON.stringify(was)} -> ${JSON.stringify(a)} -> ${JSON.stringify(b)}`)
    expect([a.paused, b.paused], what).toEqual([!playing, !playing])
    expect(b.rate, `${what}: speed`).toBe(1)
    if (playing) expect(b.t, `${what}: goes on`).toBeGreaterThan(a.t + 1.5)
    else for (const v of [a, b]) expect(Math.abs(v.t - was.t), `${what}: stays at its place`).toBeLessThan(0.3)
  }

  step('pl-list: the list of rooms is live')
  await clean()
  await guest.goto(app('/watch-party'))
  await expect(guest.getByText('No rooms to join right now.')).toBeVisible()
  const tiles = guest.locator('.dk-tile')
  await create()
  await expect(tiles, 'a room that opens shows').toHaveCount(1, { timeout: 5000 })
  await evidence(guest, 'pl-list-open')
  const access = async (from, to) => {
    if (!(await host.getByRole('button', { name: /^Who Can Join:/ }).count())) await host.locator('.dk-room').getByRole('button', { name: 'Settings', exact: true }).first().click()
    await host.getByRole('button', { name: `Who Can Join: ${from}` }).click()
    await host.getByRole('menuitemradio', { name: new RegExp(`^${to}`) }).click()
  }
  await access('Open', 'Hidden')
  await expect(tiles, 'a room that is hidden goes').toHaveCount(0, { timeout: 5000 })
  // While it is hidden, no event tells the guest of it.
  await guest.waitForTimeout(500)
  const before = told.length
  await host.goto(app(`/title/${film.id}`))
  await host.getByRole('button', { name: /^(Play|Resume)/ }).first().click()
  await ready(host)
  await guest.waitForTimeout(3000)
  expect(told.length, 'a hidden room is not told of').toBe(before)
  await page(host)
  await access('Hidden', 'Open')
  await expect(tiles).toHaveCount(1, { timeout: 5000 })
  await expect(tiles).toContainText('Test Movie')
  await leave(host, 'End Room')
  await expect(tiles, 'a room that ends goes').toHaveCount(0, { timeout: 5000 })

  for (const playing of [false, true]) {
    const how = playing ? 'playing' : 'paused'
    step(`pl-host: the host leaves, ${how}`)
    await together(playing)
    await page(host)
    let was = await look(host)
    await leave(host, 'Leave')
    await stays(host, playing, was, `host leaves, ${how}`)
    await evidence(host, `pl-host-${how}`)

    step(`pl-member: a member leaves, ${how}`)
    await together(playing)
    await page(guest)
    was = await look(guest)
    await leave(guest, 'Leave')
    await stays(guest, playing, was, `member leaves, ${how}`)

    step(`pl-end: the host ends the room, ${how}`)
    await together(playing)
    was = await look(guest)
    await leave(host, 'End Room')
    await Promise.all([stays(host, playing, was, `room ended, host, ${how}`), stays(guest, playing, was, `room ended, guest, ${how}`)])

    step(`pl-kick: the host removes the member, ${how}`)
    await together(playing)
    await page(host)
    was = await look(guest)
    await host.locator('.dk-plist li').nth(1).getByRole('button').click()
    await host.getByRole('menuitem', { name: 'Remove From Room' }).click()
    await host.getByRole('alertdialog').getByRole('button', { name: 'Remove From Room' }).click()
    await stays(guest, playing, was, `removed, ${how}`)

    step(`pl-lost: the member loses the connection and the room ends meanwhile, ${how}`)
    await together(playing)
    await page(guest)
    await expect(guest.locator('.dk-plist li').filter({ hasText: '(you)' })).toContainText('In Sync')
    was = await look(guest)
    net.up = false
    for (const ws of net.sockets) void ws.close()
    await expect(guest.locator('.dk-plist li').filter({ hasText: '(you)' }), 'the own row').toContainText('Reconnecting…')
    await expect(guest.locator('.dk-head-row')).toContainText('Reconnecting…')
    await evidence(guest, `pl-lost-${how}`)
    await leave(host, 'End Room')
    net.up = true
    await expect(guest.locator('.dk-plist'), 'the guest hears that the room ended').toHaveCount(0, { timeout: 30_000 })
    await stays(guest, playing, was, `connection lost, ${how}`)
  }

  step('pl-keys: a member hears why Space, K and the seek keys do nothing')
  await together(false)
  await guest.locator('.pl').getByRole('button', { name: 'Open Player' }).click() // the stage of the page takes no shortcuts
  await ready(guest)
  await page(host)
  await host.locator('.dk-room').getByRole('button', { name: 'Settings', exact: true }).first().click()
  await host.getByRole('tab', { name: 'Playback' }).click()
  await host.getByRole('button', { name: 'Who Controls Playback: Everyone' }).click()
  await host.getByRole('menuitemradio', { name: /^Host/ }).click()
  await expect(guest.locator('.pl').getByRole('button', { name: /^(Play|Pause)$/ }).first()).toBeDisabled({ timeout: 10_000 })
  for (const key of ['Space', 'k', 'ArrowRight']) {
    await guest.locator('.pl').first().focus()
    await guest.keyboard.press(key)
    await expect(guest.getByText(HINT, { exact: true }), key).toBeVisible()
    if (key === 'Space') await evidence(guest, 'pl-keys')
    await expect(guest.getByText(HINT, { exact: true })).toHaveCount(0, { timeout: 15_000 })
  }

  step('pl-address: an address of the player starts at the saved place, and a reload goes on')
  await clean()
  await admin.put(`/api/v1/items/${other.id}/progress`, { position_ms: 9000, duration_ms: 16021 })
  const starts = async (what, at) => {
    await ready(host)
    const { t } = await look(host)
    step(`${what}: ${t}`)
    expect(Math.abs(t - at), what).toBeLessThan(2.5) // it plays from there
  }
  await host.goto(app(`/watch/${other.id}`))
  await starts('a link with no position', 9)
  await host.goto(app('/'))
  await host.reload() // else the film goes on in the corner, and the address only opens it
  await host.goto(app(`/watch/${other.id}?t=0`))
  await starts('a link from the beginning', 0)
  if (!(await look(host)).paused) await press(host, 'Pause')
  await host.locator('video').evaluate((v) => { v.currentTime = 6 })
  await expect.poll(() => host.url()).toMatch(/[?&]t=6000\b/)
  await host.reload()
  await starts('a reload', 6)
  await evidence(host, 'pl-address')

  step('pl-resume: Resume in a room starts at the saved place, and the place is not lost')
  await clean() // first: a player that is still open saves its own place as the page goes
  await admin.put(`/api/v1/items/${other.id}/progress`, { position_ms: 9000, duration_ms: 20000 })
  await host.reload()
  await create()
  await host.goto(app(`/title/${other.id}`))
  await host.getByRole('button', { name: /^(Play|Resume).*left/ }).first().click() // a movie's button: Play, with the time left
  await host.getByRole('button', { name: 'from 0:09' }).click()
  await ready(host)
  await expect.poll(async () => (await look(host)).t, { timeout: 10_000 }).toBeGreaterThan(8.9)
  await press(host, 'Pause')
  await expect.poll(async () => (await look(host)).paused).toBe(true)
  const left = (await look(host)).t
  await evidence(host, 'pl-resume')
  await page(host)
  await leave(host, 'End Room')
  await host.waitForTimeout(1500)
  const saved = await admin.get(`/api/v1/items/${other.id}/progress`)
  step(`saved ${JSON.stringify(saved)}`)
  expect(Math.abs(saved.position_ms - left * 1000), 'the saved place').toBeLessThan(1500)

  step('pl-middle: who joins a room in the middle of a title loads the place of the room first')
  await clean()
  await admin.put(`/api/v1/items/${film.id}/progress`, { position_ms: 14000, duration_ms: 20000 }) // in the second segment
  await host.reload()
  await create()
  await host.goto(app(`/title/${film.id}`))
  await host.getByRole('button', { name: /^(Play|Resume).*left/ }).first().click()
  await host.getByRole('button', { name: 'from 0:14' }).click()
  await ready(host)
  await expect.poll(async () => (await look(host)).t, { timeout: 10_000 }).toBeGreaterThan(13.9)
  await press(host, 'Pause')
  const asked = []
  const note = (r) => { if (/\/video\/.*\.(m4s|ts|mp4)(\?|$)/.test(r.url())) asked.push(r.url().split('/').pop().split('?')[0]) }
  guest.on('request', note)
  await guest.goto(app('/watch-party'))
  await guest.getByRole('button', { name: /^Join / }).first().click()
  await ready(guest)
  await expect.poll(async () => Math.abs((await look(guest)).t - (await look(host)).t), { timeout: 10_000 }).toBeLessThan(0.5)
  guest.off('request', note)
  step(`the guest loaded ${asked.join(', ')}`)
  expect(asked.length).toBeGreaterThan(0)
  expect(asked.some((f) => f.startsWith('seg-1-')), 'the first segment is loaded').toBe(false)

  step('pl-no-library: a person who sees no library has no title to play, and reads why they leave a room')
  await clean()
  const libraries = (await admin.get('/api/v1/libraries')).items
  const path = (l) => `/api/v1/admin/libraries/${l.id}/access`
  const had = await Promise.all(libraries.map((l) => admin.get(path(l))))
  try {
    for (const l of libraries) await admin.put(path(l), { user_ids: [] })
    await guest.goto(app('/watch-party'))
    await guest.reload()
    const make = guest.getByRole('button', { name: 'Create Room' })
    await make.click()
    await make.click()
    await expect(guest.getByText('You have no library. Ask an administrator for access.')).toBeVisible()
    await evidence(guest, 'pl-no-library')
    await leave(guest, 'Leave')
    await create()
    const name = await host.locator('.dk-room-name').innerText() // the guest's own closed room can be listed for a moment
    await guest.getByRole('button', { name: `Join ${name}` }).click()
    await expect(guest.getByText(/ picks what to watch\.$/)).toBeVisible()
    await admin.put(`/api/v1/items/${film.id}/progress`, { position_ms: 0, duration_ms: 20000 }) // no question about the place
    await host.goto(app(`/title/${film.id}`))
    await host.getByRole('button', { name: /^(Play|Resume)/ }).first().click()
    await host.getByRole('button', { name: 'Continue Without Them' }).click()
    await expect(guest.getByText(/a title that you have no access to/).first()).toBeVisible()
    await guest.waitForTimeout(1500)
    await expect(guest.locator('main').getByText(/a title that you have no access to/), 'the reason stays').toBeVisible()
    await expect(guest.locator('.pl'), 'no player opens').toHaveCount(0)
    await evidence(guest, 'pl-no-access')
  } finally {
    for (const [i, l] of libraries.entries()) await admin.put(path(l), { user_ids: had[i].user_ids })
  }

  step('pl-phone: on a phone, Back closes the dialog, then the sheet of the room, and not the page')
  await clean()
  const phone = await open('admin', { phone: true })
  const drawer = phone.locator('.wp-drawer')
  const dialog = phone.getByRole('alertdialog')
  const make = phone.getByRole('button', { name: 'Create Room' })
  /** Goes back, and says which layers are left and which page is on the screen. */
  const back = async (what, layers, where) => {
    await phone.goBack()
    await phone.waitForTimeout(700)
    const now = [await drawer.count(), await dialog.count()]
    step(`Back from ${what}: ${phone.url().split('#')[1]}, sheets ${now[0]}, dialogs ${now[1]}`)
    expect(now, `Back from ${what}`).toEqual(layers)
    expect(phone.url(), `Back from ${what}`).toContain(where)
    expect(await current(phone), 'still in the room').toBe(true)
  }
  await phone.goto(app('/')) // the title page is a sheet over the tabs
  await phone.getByRole('link', { name: 'Watch Party' }).click()
  await make.click()
  await make.click()
  await expect.poll(() => current(phone)).toBe(true)
  await evidence(phone, 'pl-phone-room')
  await admin.put(`/api/v1/items/${film.id}/progress`, { position_ms: 0, duration_ms: 20000 }) // no question about the place
  await phone.goto(app(`/title/${film.id}`))
  await phone.getByRole('button', { name: /^(Play|Resume)/ }).first().click()
  await ready(phone)
  const pill = phone.locator('.wp-btn--player')
  const openSheet = async () => {
    if (!(await phone.locator('.pl[data-up]').count())) await phone.touchscreen.tap(195, 250) // the controls hide by themselves
    await pill.click()
    await expect(drawer).toBeVisible()
  }
  await openSheet()
  await evidence(phone, 'pl-phone-sheet')
  expect(phone.url(), 'the player has the name of the title').toContain('title=Test+Movie')
  await back('the sheet', [0, 0], '#/watch/')
  await openSheet()
  await drawer.getByRole('button', { name: 'Settings' }).click()
  await drawer.getByRole('button', { name: 'Leave Room' }).click()
  await expect(dialog).toBeVisible()
  await evidence(phone, 'pl-phone-leave')
  await back('the Leave dialog', [1, 0], '#/watch/')
  await drawer.getByRole('button', { name: 'Leave Room' }).click()
  await dialog.getByRole('button', { name: 'End Room', exact: true }).click()
  await expect.poll(() => current(phone)).toBe(false)
  await expect(drawer).toHaveCount(0)
  await phone.waitForTimeout(700)
  expect(phone.url(), 'the player stays after the room').toContain('#/watch/')
  await phone.goBack()
  await expect.poll(() => phone.url(), 'one Back leaves the player').toContain(`#/title/${film.id}`)
  await phone.waitForTimeout(700) // the page slides in

  // Joining the room of another person.
  await phone.goto(app('/'))
  await phone.reload()
  await guest.goto(app('/watch-party'))
  const guestMakes = guest.getByRole('button', { name: 'Create Room' })
  await guestMakes.click()
  await guestMakes.click()
  const theirs = await guest.locator('.dk-room-name').innerText()
  await phone.getByRole('link', { name: 'Watch Party' }).click()
  await phone.getByRole('button', { name: `Join ${theirs}` }).click()
  await expect.poll(() => current(phone)).toBe(true)
  await evidence(phone, 'pl-phone-joined')
  await phone.goBack()
  await expect.poll(() => phone.url(), 'Back from the page of the room').toMatch(/#\/$/)
  expect(await current(phone), 'Back does not leave the room').toBe(true)
}
