// Feature map: features/player-controls.md. Every control of the full player, every key, every Playback settings tab
// and row, the mini player's buttons, the episode steps and the error card: each does what it names, and after each
// pick in a Playback settings tab exactly one row is checked, the row that was picked.
// Run after `launch --fresh`: node <skill>/bin/verify-kownip.mjs drive player-controls (and --phone)
const FILM = 'Track Test' // E-AC-3 5.1 and AC-3 2.0 in English, AAC in French, two English SRT tracks (makeTracksMovie)

export default async function playerControls({ page, app, expect, step, evidence, saveJson, api, phone }) {
  const admin = await api('admin')
  const libs = (await admin.get('/api/v1/libraries')).items
  const titleOf = async (lib, name) => (await admin.get(`/api/v1/libraries/${libs.find((l) => l.name === lib).id}/titles`)).items.find((t) => t.title === name)
  const film = await titleOf('Films', FILM)
  const series = await titleOf('Shows', 'Test Show')
  if (!film || !series) throw new Error('precondition: use launch --fresh')
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

  // A failed check is kept and the journey goes on, so one run covers every control; it still fails at the end.
  const failures = []
  const soft = async (id, fn) => {
    try { await fn() } catch (e) {
      failures.push(`${id}: ${String(e.message ?? e).split('\n')[0]}`)
      step(`FAILED ${id}: ${String(e.message ?? e).split('\n')[0]}`)
      await evidence(page, `${id}.failed`).catch(() => {})
      if (await page.getByRole('dialog', { name: 'Playback settings' }).count()) await page.keyboard.press('Escape').catch(() => {})
      // A playback error card covers every control: start the film again so the next check has a player.
      if (await errorCard().count().catch(() => 0)) await openFilm().catch(() => {})
    }
  }
  const errorCard = () => page.getByRole('alert').filter({ has: page.getByRole('button', { name: 'Retry' }) })

  const player = page.getByLabel('Player', { exact: true }).and(page.locator('[data-mode]'))
  const video = player.locator('video')
  const v = (f) => video.evaluate(f)
  const time = () => v((x) => x.currentTime)
  /** Brings the controls up: a mouse move, or on a phone a tap in the centre when they are down. */
  const wake = async () => {
    const box = await video.boundingBox()
    if (phone) {
      if (!(await player.getAttribute('data-up'))) await page.touchscreen.tap(box.x + box.width / 2, box.y + box.height / 2)
    } else await page.mouse.move(box.x + box.width / 2 + Math.random() * 20, box.y + box.height / 2)
    await expect(player).toHaveAttribute('data-up', /.*/)
  }
  const button = (name) => player.getByRole('button', { name, exact: true })
  const press = async (name) => { await wake(); await button(name).click() }
  const started = async () => {
    await expect(player).toBeVisible({ timeout: 30_000 })
    await expect(player).not.toHaveAttribute('data-boot', /.*/, { timeout: 60_000 })
    await expect(player).not.toHaveAttribute('data-opening', /.*/, { timeout: 30_000 })
  }
  // From the title page, so the player has a page under it: Back and the mini player go back to it (a /watch/
  // address opened straight has none, and minimising then goes back to about:blank).
  const openFilm = async () => {
    await page.goto(app(`/title/${film.id}`))
    // A phone shows the title page as a sheet over Home (whose hero has its own Resume button).
    const titlePage = page.getByRole(phone ? 'dialog' : 'region', { name: FILM, exact: true })
    await titlePage.getByRole('button', { name: /^(Play|Resume)\b/ }).first().click()
    await started()
  }
  /** Picks a row of a Playback settings tab and waits for the player to start again. */
  const pickRow = async (tab, name) => {
    await openTab(tab)
    await menu.getByRole('tabpanel', { name: tab }).getByRole('menuitemradio', { name }).click()
    await expect(player).not.toHaveAttribute('data-boot', /.*/, { timeout: 60_000 })
    if (await menu.count()) await page.keyboard.press('Escape')
  }
  const menu = page.getByRole('dialog', { name: 'Playback settings' })
  const openTab = async (tab) => {
    if (!(await menu.count())) await press('Playback settings')
    await menu.getByRole('tab', { name: tab, exact: true }).click()
    return menu.getByRole('tabpanel', { name: tab })
  }

  step('pc-open: the film opens in the full player; every button is there')
  await openFilm()
  await wake()
  await evidence(page, 'pc-open')
  const names = ['Back', 'Back 10 seconds', 'Pause', 'Forward 10 seconds', 'Minimise to a small window', 'Playback speed', 'Mute', 'Playback settings', 'Fullscreen']
  for (const n of names) await soft(`pc-open.${n}`, async () => expect(button(n)).toBeVisible())
  await soft('pc-open.seek', async () => expect(player.getByRole('slider', { name: 'Seek' })).toBeVisible())
  // The volume slider opens when the pointer is on Mute; a phone has none (the device buttons set the volume).
  await soft('pc-open.volume', async () => {
    if (phone) return expect(player.getByRole('slider', { name: 'Volume' })).toBeHidden()
    await button('Mute').hover()
    await expect(player.getByRole('slider', { name: 'Volume' })).toBeVisible()
  })

  // The checks of the buttons and keys play the French AAC track: the browser plays it as it is (remux). The
  // default English E-AC-3 track is transcoded, and the end of that stream is checked on its own (pc-play-end).
  await soft('pc-remux-track', async () => pickRow('Audio', /^French/))

  step('pc-buttons: Pause and Play, Back and Forward, speed, mute, volume, seek, fullscreen')
  await soft('pc-pause', async () => {
    await press('Pause')
    await expect.poll(() => v((x) => x.paused)).toBe(true)
    await press('Play')
    await expect.poll(() => v((x) => x.paused)).toBe(false)
  })
  await soft('pc-skip', async () => {
    await v((x) => { x.currentTime = 2 })
    await expect.poll(time).toBeLessThan(3)
    const t0 = await time()
    await press('Forward 10 seconds')
    await expect.poll(time).toBeGreaterThan(t0 + 7)
    const t1 = await time()
    await press('Back 10 seconds')
    await expect.poll(time).toBeLessThan(t1 - 7)
  })
  await soft('pc-speed', async () => {
    const seen = []
    for (let i = 0; i < 8; i++) {
      await press('Playback speed')
      const rate = await v((x) => x.playbackRate)
      seen.push(rate)
      if (rate === 1) break
    }
    saveJson('pc-speed', seen)
    expect(seen.length, 'the speed cycles through other rates and back to 1').toBeGreaterThan(1)
    expect(seen.at(-1)).toBe(1)
  })
  await soft('pc-mute', async () => {
    await press('Mute')
    await expect.poll(() => v((x) => x.muted)).toBe(true)
    await press('Unmute')
    await expect.poll(() => v((x) => x.muted)).toBe(false)
  })
  if (!phone) {
    await soft('pc-volume', async () => {
      await wake()
      await button('Mute').hover()
      const bar = await player.getByRole('slider', { name: 'Volume' }).boundingBox()
      await page.mouse.click(bar.x + bar.width * 0.25, bar.y + bar.height / 2)
      await expect.poll(() => v((x) => x.volume)).toBeLessThan(0.5)
      await page.mouse.click(bar.x + bar.width - 1, bar.y + bar.height / 2)
      await expect.poll(() => v((x) => x.volume)).toBeGreaterThan(0.9)
    })
  }
  await soft('pc-seek', async () => {
    await wake()
    const bar = await player.getByRole('slider', { name: 'Seek' }).boundingBox()
    const duration = await v((x) => x.duration)
    await page.mouse.click(bar.x + bar.width * 0.6, bar.y + bar.height / 2)
    await expect.poll(time).toBeGreaterThan(duration * 0.45)
  })
  await soft('pc-fullscreen', async () => {
    await press('Fullscreen')
    await expect.poll(() => page.evaluate(() => !!document.fullscreenElement)).toBe(true)
    await evidence(page, 'pc-fullscreen')
    await wake()
    await player.getByRole('button', { name: /fullscreen/i }).click()
    await expect.poll(() => page.evaluate(() => !!document.fullscreenElement)).toBe(false)
  })

  step('pc-menu: every Playback settings tab and row; one row checked after each pick')
  const rows = async (panel) => panel.getByRole('menuitemradio').evaluateAll((els) => els.map((e) => ({ name: (e.getAttribute('aria-label') ?? e.textContent).trim(), checked: e.getAttribute('aria-checked') })))
  for (const tab of ['Video quality', 'Audio', 'Subtitles']) {
    const panel = await openTab(tab)
    const before = await rows(panel)
    saveJson(`pc-menu.${tab.toLowerCase().replace(/\W+/g, '-')}.rows`, before)
    await evidence(page, `pc-menu.${tab.toLowerCase().replace(/\W+/g, '-')}`)
    await soft(`pc-menu.${tab}.one-checked`, async () => expect(before.filter((r) => r.checked === 'true')).toHaveLength(1))
    for (const [i, row] of before.entries()) {
      await soft(`pc-menu.${tab}.pick-${i + 1}`, async () => {
        const p = await openTab(tab)
        const answer = page.waitForResponse((r) => /\/api\/v1\/items\/[^/]+\/playback$/.test(r.url()) && r.request().method() === 'POST', { timeout: 8000 }).catch(() => null)
        await p.getByRole('menuitemradio').nth(i).click()
        const res = await answer
        if (res) saveJson(`pc-menu.${tab.toLowerCase().replace(/\W+/g, '-')}.pick-${i + 1}.playback`, { request: res.request().postDataJSON(), status: res.status(), tracks: (await res.json().catch(() => ({}))).tracks })
        await expect(player).not.toHaveAttribute('data-boot', /.*/, { timeout: 60_000 })
        await sleep(800)
        const after = await rows(await openTab(tab))
        saveJson(`pc-menu.${tab.toLowerCase().replace(/\W+/g, '-')}.after-pick-${i + 1}`, after)
        await page.keyboard.press('Escape')
        expect(after.filter((r) => r.checked === 'true').map((r) => r.name), `after picking "${row.name}" exactly that row is checked`).toEqual([row.name])
      })
    }
    if (await menu.count()) await page.keyboard.press('Escape')
  }
  await soft('pc-menu.debug', async () => {
    const panel = await openTab('Other settings')
    const sw = panel.getByRole('switch', { name: /Debug info/ })
    const was = await sw.isChecked()
    await sw.click()
    await expect(sw).toBeChecked({ checked: !was })
    await evidence(page, 'pc-menu.debug')
    await sw.click()
    await expect(sw).toBeChecked({ checked: was })
    await page.keyboard.press('Escape')
  })

  if (!phone) {
    step('pc-keys: every shortcut of the full player')
    const key = async (k) => { await page.locator('body').click({ position: { x: 5, y: 5 } }).catch(() => {}); await page.keyboard.press(k) }
    await soft('pc-key-space', async () => { const was = await v((x) => x.paused); await key('Space'); await expect.poll(() => v((x) => x.paused)).toBe(!was); await key('k'); await expect.poll(() => v((x) => x.paused)).toBe(was) })
    for (const [k, dir] of [['l', 1], ['j', -1], ['ArrowRight', 1], ['ArrowLeft', -1]]) {
      await soft(`pc-key-${k}`, async () => {
        const from = dir > 0 ? 2 : 13 // room for 10 s in the 16 s film
        await video.evaluate((x, t) => { x.currentTime = t }, from)
        await expect.poll(async () => Math.abs((await time()) - from)).toBeLessThan(1)
        const t0 = await time()
        await key(k)
        if (dir > 0) await expect.poll(time).toBeGreaterThan(t0 + 7)
        else await expect.poll(time).toBeLessThan(t0 - 7)
      })
    }
    await soft('pc-key-volume', async () => {
      await key('ArrowDown'); await expect.poll(() => v((x) => x.volume)).toBeLessThan(0.95)
      await key('ArrowUp'); await expect.poll(() => v((x) => x.volume)).toBeGreaterThan(0.95)
    })
    await soft('pc-key-m', async () => { await key('m'); await expect.poll(() => v((x) => x.muted)).toBe(true); await key('m'); await expect.poll(() => v((x) => x.muted)).toBe(false) })
    await soft('pc-key-f', async () => { await key('f'); await expect.poll(() => page.evaluate(() => !!document.fullscreenElement)).toBe(true); await key('f'); await expect.poll(() => page.evaluate(() => !!document.fullscreenElement)).toBe(false) })
    await soft('pc-key-help', async () => {
      await key('Shift+Slash')
      await expect(page.getByRole('dialog', { name: 'Keyboard shortcuts' })).toBeVisible()
      await evidence(page, 'pc-key-help')
      await page.keyboard.press('Shift+Slash')
      await expect(page.getByRole('dialog', { name: 'Keyboard shortcuts' })).toBeHidden()
    })
    for (const [k, tab] of [['a', 'Audio'], ['s', 'Subtitles'], ['v', 'Video quality']]) {
      await soft(`pc-key-${k}`, async () => {
        await key(k)
        await expect(menu.getByRole('tab', { name: tab, exact: true })).toHaveAttribute('aria-selected', 'true')
        await page.keyboard.press('Escape')
        await expect(menu).toBeHidden()
      })
    }
    await soft('pc-key-c', async () => { await key('c'); await expect(page.getByRole('status').filter({ hasText: 'AirPlay / Cast is unavailable' })).toBeVisible() })
    await soft('pc-key-escape', async () => {
      await key('Escape')
      const confirm = page.getByRole('dialog', { name: 'Close the player?' }).or(page.getByRole('alertdialog', { name: 'Close the player?' }))
      await expect(confirm).toBeVisible()
      await evidence(page, 'pc-key-escape')
      await confirm.getByRole('button', { name: /^(Cancel|Keep watching|Stay)/ }).click()
      await expect(confirm).toBeHidden()
      await expect(player).toHaveAttribute('data-mode', 'full')
    })
    await soft('pc-key-i', async () => {
      await key('i')
      await expect(page.locator('.pl[data-mode="mini"]')).toBeVisible()
      await page.locator('.pl[data-mode="mini"]').getByRole('button', { name: 'Open player' }).click()
      await expect(player).toHaveAttribute('data-mode', 'full')
    })
  }

  step('pc-mini: the mini player: size, skip, pause, open, close')
  // On a phone the page under it is a dialog, and the browser makes all that is outside a dialog inert. The controls of
  // the mini player are then a group of their own inside the dialog, over the picture (features/mini-player-sheet.md).
  const picture = player.and(page.locator('[data-mode="mini"]'))
  const mini = phone ? page.getByRole('group', { name: 'Mini player' }) : picture
  await soft('pc-mini', async () => {
    await press('Minimise to a small window')
    await expect(picture).toBeVisible()
    await expect(mini).toBeVisible()
    await evidence(page, 'pc-mini')
    // The mini player sits on top of the page it went back to (on a phone that page is a sheet).
    const onTop = await mini.evaluate((el) => {
      const r = el.getBoundingClientRect()
      const hit = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2)
      return { box: [r.x, r.y, r.width, r.height].map(Math.round), viewport: [innerWidth, innerHeight], hit: hit && !el.contains(hit) ? `${hit.tagName.toLowerCase()}.${[...hit.classList].join('.')}` : 'mini' }
    })
    saveJson('pc-mini.on-top', onTop)
    expect(onTop.hit, 'the mini player is not covered').toBe('mini')
    if (!phone) await mini.hover()
    const size = mini.getByRole('button', { name: /^(Small|Medium|Large) window$/ })
    const sizes = []
    for (let i = 0; i < 3; i++) { sizes.push(await size.getAttribute('aria-label')); const w0 = (await mini.boundingBox()).width; await size.click(); await expect.poll(async () => (await mini.boundingBox()).width).not.toBe(w0) }
    saveJson('pc-mini.sizes', sizes)
    // The size button works during the opening of the player; Play does nothing until the opening is over.
    await expect(picture).not.toHaveAttribute('data-opening', /.*/)
    for (let i = 0; i < 2; i++) {
      const was = await v((x) => x.paused)
      await mini.getByRole('button', { name: was ? 'Play' : 'Pause', exact: true }).click()
      await expect.poll(() => v((x) => x.paused)).toBe(!was)
    }
    // The card has the skip buttons from 300 px. A phone has two sizes, so the three presses above end on its small one.
    if ((await mini.boundingBox()).width < 300) await size.click()
    await video.evaluate((x) => { x.currentTime = 13 })
    await expect.poll(time).toBeGreaterThan(12)
    const t0 = await time()
    await mini.getByRole('button', { name: 'Back 10 seconds' }).click()
    await expect.poll(time).toBeLessThan(t0 - 5)
    await mini.getByRole('button', { name: 'Open player' }).click()
    await expect(player).toHaveAttribute('data-mode', 'full')
    await press('Minimise to a small window')
    if (!phone) await mini.hover()
    await mini.getByRole('button', { name: 'Close', exact: true }).click()
    await expect(mini).toHaveCount(0)
    await expect(player).toHaveCount(0)
  })

  step('pc-back: Back leaves the player for the title page')
  await openFilm()
  await soft('pc-back', async () => {
    await press('Back')
    await expect(player).toHaveCount(0)
    await expect(page).toHaveURL(new RegExp(`/title/${film.id}`))
  })

  step('pc-episode: a one-episode series: Previous and Next episode are there and disabled')
  await page.goto(app(`/title/${series.id}`))
  await page.getByRole(phone ? 'dialog' : 'region', { name: 'Test Show', exact: true }).getByRole('button', { name: /^(Play|Resume) S1·E1\b/ }).first().click()
  await started()
  await soft('pc-episode', async () => {
    await wake()
    const prev = player.getByRole('button', { name: /^Previous episode/ })
    const next = player.getByRole('button', { name: /^Next episode/ })
    await expect(prev).toBeDisabled()
    await expect(next).toBeDisabled()
    expect(await prev.getAttribute('title')).toBe('First episode')
    expect(await next.getAttribute('title')).toBe('Last episode')
    await evidence(page, 'pc-episode')
  })

  step('pc-error: a stream that cannot load shows the error card; Technical details, Report problem, Retry, Close')
  await page.route(/\.(m3u8|m4s|ts|mp4|mkv)(\?|$)|\/video\//, (r) => r.abort())
  await page.goto(app(`/watch/${film.id}?title=${encodeURIComponent(FILM)}`))
  const card = page.getByRole('alert').filter({ has: page.getByRole('button', { name: 'Retry' }) })
  await soft('pc-error', async () => {
    await expect(card).toBeVisible({ timeout: 60_000 })
    await evidence(page, 'pc-error')
    const details = card.getByRole('button', { name: 'Technical details' })
    if (await details.count()) { await details.click(); await expect(details).toHaveAttribute('aria-expanded', 'true') }
    await card.getByRole('button', { name: 'Report problem' }).click()
    const report = page.getByRole('dialog').or(page.getByRole('alertdialog')).last()
    await expect(report).toBeVisible()
    await evidence(page, 'pc-error.report')
    await report.getByRole('button', { name: /^(Cancel|Close)$/ }).first().click()
    await card.getByRole('button', { name: 'Retry' }).click()
    await expect(card).toBeVisible({ timeout: 60_000 })
    await card.getByRole('button', { name: 'Close' }).click()
    await expect(player).toHaveCount(0)
  })
  await page.unroute(/\.(m3u8|m4s|ts|mp4|mkv)(\?|$)|\/video\//)

  step('pc-play-end: the transcoded English E-AC-3 track plays to the end with no error card')
  await openFilm()
  // Media answers of 400 and up while this check runs (moss logs say why: `transcode:` lines).
  const bad = []
  const onMedia = (r) => { if (r.status() >= 400 && /\/video\/|\.(m3u8|m4s|ts|mp4)(\?|$)/.test(r.url())) bad.push({ status: r.status(), url: r.url().replace(/[?#].*/, '') }) }
  page.on('response', onMedia)
  await soft('pc-play-end', async () => {
    await pickRow('Audio', /^English\s*E-AC-3/)
    await wake()
    const bar = await player.getByRole('slider', { name: 'Seek' }).boundingBox()
    await page.mouse.click(bar.x + bar.width * 0.5, bar.y + bar.height / 2)
    await expect.poll(async () => (await errorCard().count()) ? 'error card' : (await v((x) => x.ended || x.currentTime > x.duration - 0.5)) ? 'ended' : 'playing', { timeout: 45_000 }).toBe('ended')
    await page.waitForTimeout(3000) // the player can reach the end before a failed last segment shows the card
    saveJson('pc-play-end.bad-media', bad)
    expect(bad, 'every media request of the stream is answered').toEqual([])
    await expect(errorCard()).toHaveCount(0)
  })
  page.off('response', onMedia)
  await evidence(page, 'pc-play-end')

  saveJson('pc-failures', failures)
  expect(failures, 'every control does what it names').toEqual([])
}
