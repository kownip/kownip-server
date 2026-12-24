// Feature map: features/mini-player-sheet.md. The mini player stays in sight and in use over a sheet and a dialog.
// Run: node <skill>/bin/verify-kownip.mjs drive mini-player-sheet [--phone]   (after `launch --fresh`)
const FILM = 'Track Test' // 20 seconds long, with the tracks that give the sheet all its buttons

export default async function miniPlayerSheet({ page, app, expect, step, evidence, saveJson, api, phone }) {
  const viewer = await api('viewer')
  const films = (await viewer.get('/api/v1/libraries')).items.find((l) => l.name === 'Films')
  const film = films && (await viewer.get(`/api/v1/libraries/${films.id}/titles`)).items.find((t) => t.title === FILM)
  if (!film) throw new Error(`precondition: no movie ${FILM}; use launch --fresh`)
  await viewer.del(`/api/v1/items/${film.id}/progress`).catch(() => {})
  await page.setViewportSize(phone ? { width: 384, height: 673 } : { width: 1400, height: 860 })

  const player = page.locator('.pl[aria-label="Player"]')
  const video = player.locator('video')
  const card = page.getByRole('group', { name: 'Mini player' })
  const press = (l) => (phone ? l.tap() : l.click())
  const time = () => video.evaluate((v) => v.currentTime)
  /** The film is short: each check starts near its beginning. */
  const plays = async () => {
    await video.evaluate((v) => { v.currentTime = 1 })
    await expect.poll(time).toBeLessThan(3)
    const t = await time(); await expect.poll(time, { timeout: 10_000 }).toBeGreaterThan(t)
  }
  /** What a finger finds at the middle of `locator`: true when it is that element. */
  const reachable = (locator) => locator.evaluate((el) => {
    const r = el.getBoundingClientRect()
    const at = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2)
    return !!at && (el === at || el.contains(at))
  })
  /** The buttons of the open dialog that the card covers. */
  const covered = () => card.evaluate((el) => {
    const c = el.getBoundingClientRect()
    return [...el.closest('dialog').querySelectorAll('button, a[href]')].filter((b) => !el.contains(b)).filter((b) => {
      const r = b.getBoundingClientRect()
      return r.width > 2 && r.top < innerHeight && r.bottom > 0 && r.left < c.right && r.right > c.left && r.top < c.bottom && r.bottom > c.top
    }).map((b) => b.getAttribute('aria-label') ?? b.textContent)
  })
  const boxes = async () => ({ picture: await player.boundingBox(), controls: await card.boundingBox() })

  const openInfo = async () => {
    await press(page.getByRole('button', { name: 'More actions' }).first())
    await press(page.getByRole('menuitem', { name: 'Get Info' }))
  }
  /** The card over the open dialog: the film plays, the picture lies under the controls, and they cover no button. */
  const cardWorks = async (label) => {
    await expect(page.locator('dialog[open]')).toHaveCount(1)
    await expect(card).toBeVisible()
    await page.waitForTimeout(800) // the entrances of the sheet and the card
    await plays()
    const at = await boxes()
    const over = await covered()
    saveJson(`${label}.boxes`, { ...at, covered: over })
    expect(at.picture).toEqual(at.controls)
    expect(over).toEqual([])
    for (const name of ['Pause', 'Close', 'Open player']) expect(await reachable(card.getByRole('button', { name, exact: true })), name).toBe(true)
    await evidence(page, label)
  }
  /** The card on the page, after the dialog closed. */
  const cardOnPage = async (label) => {
    await expect(page.locator('dialog[open]')).toHaveCount(0)
    await expect(card).toHaveCount(0)
    await expect(player).toHaveAttribute('data-mode', 'mini')
    if (!phone) await player.hover()
    expect(await reachable(player.getByRole('button', { name: 'Pause' }))).toBe(true)
    await plays()
    await evidence(page, label)
  }
  const swipe = async (x, y, by, during) => {
    const touch = await page.context().newCDPSession(page)
    const send = (type, ty) => touch.send('Input.dispatchTouchEvent', { type, touchPoints: ty === undefined ? [] : [{ x, y: ty }] })
    await send('touchStart', y)
    for (let i = 1; i <= 12; i++) { await send('touchMove', y + (by * i) / 12); await page.waitForTimeout(16) }
    await during?.()
    await send('touchEnd')
  }

  step('mpd-play: open the title, press Play')
  await page.goto(app('/'))
  await page.goto(app(`/title/${film.id}`))
  // On a phone the title is a sheet over Home, which can have a Play button of its own.
  await press((phone ? page.getByRole('dialog', { name: FILM }) : page.getByRole('main')).getByRole('button', { name: 'Play', exact: true }))
  await expect(page).toHaveURL(/#\/watch\//)
  await expect(player).not.toHaveAttribute('data-opening', /.*/, { timeout: 60_000 })
  await plays()

  step('mpd-back: the browser Back; the film plays on, and its card is on top of what is open')
  await page.goBack()
  await expect(page).toHaveURL(/#\/title\//)
  await expect(player).toHaveAttribute('data-mode', 'mini')
  if (!phone) await openInfo() // the title is a page here, and its information is a dialog over it
  await cardWorks('mpd-back')
  if (phone) {
    const sheet = page.getByRole('dialog', { name: FILM })
    await expect(sheet.getByRole('button', { name: 'Open player' }).first()).toBeVisible()
    await expect(sheet.getByRole('button', { name: /^Resume/ })).toHaveCount(0)
  }

  step('mpd-pause: Pause and Play on the card')
  if (!phone) await card.hover()
  await press(card.getByRole('button', { name: 'Pause' }))
  await expect.poll(() => video.evaluate((v) => v.paused)).toBe(true)
  await press(card.getByRole('button', { name: 'Play', exact: true }))
  await plays()

  step('mpd-drag: a drag straight up or down moves the card, not the sheet')
  const before = await card.boundingBox()
  const x = before.x + before.width * 0.22, y = before.y + before.height / 2
  const by = y < 330 ? 120 : -120
  if (phone) {
    await swipe(x, y, by)
  } else {
    await page.mouse.move(x, y); await page.mouse.down(); await page.mouse.move(x, y + by, { steps: 10 }); await page.mouse.up()
  }
  const after = await boxes()
  saveJson('mpd-drag.boxes', { before, after })
  expect(Math.abs(after.controls.y - before.y - by)).toBeLessThan(8)
  expect(after.picture).toEqual(after.controls)
  await expect(page.locator('dialog[open]')).toHaveCount(1)
  await expect(player).toHaveAttribute('data-mode', 'mini')
  await evidence(page, 'mpd-drag')

  if (phone) {
    step('mpd-nested: a second dialog over the sheet: the card is on that one, and goes back when it closes')
    await press(page.getByRole('dialog', { name: FILM }).getByRole('button', { name: 'More', exact: true }))
    await press(page.getByRole('menuitem', { name: 'Get Info' }))
    await expect(page.locator('dialog[open]')).toHaveCount(2)
    await expect(card).toHaveCount(1)
    await page.waitForTimeout(800)
    expect(await reachable(card.getByRole('button', { name: 'Pause' }))).toBe(true)
    await evidence(page, 'mpd-nested')
    await page.keyboard.press('Escape')
    await expect(page.locator('dialog[open]')).toHaveCount(1)
    expect(await reachable(card.getByRole('button', { name: 'Pause' }))).toBe(true)
    await plays()
  }

  step('mpd-escape: Escape with focus on the card closes the dialog; the card stays on the page and plays')
  await card.getByRole('button', { name: 'Pause' }).focus()
  await page.keyboard.press('Escape')
  await cardOnPage('mpd-escape')

  step('mpd-minimise: Minimise from the full player: the card is over the dialog in the same way')
  if (phone) await page.goto(app(`/title/${film.id}`))
  await press((phone ? page.getByRole('dialog', { name: FILM }) : page.getByRole('main')).getByRole('button', { name: 'Open player' }).first())
  await expect(player).toHaveAttribute('data-mode', 'full')
  await expect(player).not.toHaveAttribute('data-opening', /.*/, { timeout: 30_000 })
  if ((await player.getAttribute('data-up')) === null) await (phone ? video.tap() : player.hover())
  await press(player.getByRole('button', { name: 'Minimise to a small window' }))
  await expect(page).toHaveURL(/#\/title\//)
  if (!phone) await openInfo()
  await cardWorks('mpd-minimise')

  step('mpd-dismiss: the sheet is dragged down (desktop: closed by its X): the card stays all the time')
  if (phone) {
    await swipe(192, 20, 420, async () => {
      expect(await reachable(card.getByRole('button', { name: 'Pause' }))).toBe(true)
      await evidence(page, 'mpd-dismiss-dragging')
    })
  } else await page.locator('dialog[open]').getByRole('button', { name: 'Close', exact: true }).first().click()
  await cardOnPage('mpd-dismiss')

  if (phone) {
    step('mpd-open: a sheet opened under the card: the card leaves the X of the sheet free, and the X closes the sheet')
    await page.evaluate((id) => { location.hash = `/title/${id}` }, film.id)
    const sheet = page.getByRole('dialog', { name: FILM })
    const x = sheet.getByRole('button', { name: 'Close', exact: true }).first()
    await page.waitForTimeout(1200)
    expect(await covered()).not.toContain('Close')
    await evidence(page, 'mpd-open')
    const at = await x.boundingBox()
    await page.touchscreen.tap(at.x + at.width / 2, at.y + at.height / 2)
    await cardOnPage('mpd-open-closed')
  }

  step('mpd-close: Close on the card, over the dialog, ends the film; the title offers it again')
  if (phone) await page.goto(app(`/title/${film.id}`))
  else { await openInfo(); await card.hover() }
  await press(card.getByRole('button', { name: 'Close', exact: true }))
  await expect(page.locator('video')).toHaveCount(0)
  await expect(page.locator('dialog[open]')).toHaveCount(1)
  await evidence(page, 'mpd-close')
}
