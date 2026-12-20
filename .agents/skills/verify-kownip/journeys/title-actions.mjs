// Feature map: features/title-actions.md. Every button and every menu entry of a film's and a series' title page, as
// a viewer and as an admin, on desktop and on a phone: each one opens what it names, and a choice menu (Video, Audio,
// Subtitles, an episode's Subtitles) has exactly one checked row after each pick, the row that was picked.
// Run after `launch --fresh`: node <skill>/bin/verify-kownip.mjs drive title-actions (and --phone)
const FILM = 'Track Test' // two English audio tracks, one French, two English subtitles (launch --fresh, makeTracksMovie)
const SERIES = 'Test Show'
const CLOSE = /^(Close|Cancel|Done|Keep|No)$/
// Escape closes a menu or a dialog; on the title page itself it goes back (closeTitle), so it is pressed only while a
// menu or a dialog is open.

export default async function titleActions({ page, open, app, expect, step, evidence, saveJson, api, phone }) {
  const admin = await api('admin')
  const libs = (await admin.get('/api/v1/libraries')).items
  const titleOf = async (lib, name) => (await admin.get(`/api/v1/libraries/${libs.find((l) => l.name === lib).id}/titles`)).items.find((t) => t.title === name)
  const film = await titleOf('Films', FILM)
  const series = await titleOf('Shows', SERIES)
  if (!film || !series) throw new Error(`precondition: no ${FILM} or ${SERIES}; use launch --fresh`)
  // An earlier run can have left them part watched: the page then says Resume, not Play.
  const { items: episodes } = await admin.get(`/api/v1/series/${series.id}/episodes`)
  for (const who of [admin, await api('viewer')]) for (const { id } of [film, ...episodes.filter((e) => e.id)]) await who.del(`/api/v1/items/${id}/progress`).catch(() => {})
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

  // A failed check is kept and the journey goes on, so one run covers every control; the journey still fails at the
  // end with every failure listed (nothing is loosened).
  const failures = []
  const soft = async (id, fn) => {
    try { await fn() } catch (e) {
      failures.push(`${id}: ${String(e.message ?? e).split('\n')[0]}`)
      step(`FAILED ${id}: ${String(e.message ?? e).split('\n')[0]}`)
      await evidence(currentPage, `${id}.failed`).catch(() => {})
      // Close a menu or dialog the failure left open. Escape only then: on the title page itself Escape goes back.
      const cp = currentPage
      const extra = await cp.getByRole('menu').or(cp.getByRole('alertdialog')).count() +
        (await cp.getByRole('dialog').count()) - (await cp.getByRole('dialog', { name: FILM, exact: true }).or(cp.getByRole('dialog', { name: SERIES, exact: true })).count())
      if (extra > 0) await cp.keyboard.press('Escape').catch(() => {})
    }
  }
  let currentPage = page

  /** The rows of the menu that `trigger` opens, with their role and checked state. */
  const rowsOf = async (p, trigger) => {
    await trigger.click()
    const menu = p.getByRole('menu').last()
    await expect(menu).toBeVisible()
    const rows = await menu.locator('[role=menuitemradio], [role=menuitem], [role=menuitemcheckbox]').evaluateAll((els) =>
      els.map((e) => ({ role: e.getAttribute('role'), name: (e.getAttribute('aria-label') ?? e.textContent ?? '').trim(), checked: e.getAttribute('aria-checked'), disabled: e.getAttribute('aria-disabled') })))
    return { menu, rows }
  }

  /** Picks each row of a choice menu in turn; after each pick exactly one row is checked, the one picked. */
  const choiceMenu = async (p, id, trigger) => {
    const { rows } = await rowsOf(p, trigger)
    await evidence(p, `${id}.menu`)
    saveJson(`${id}.rows`, rows)
    await p.keyboard.press('Escape')
    const radios = rows.filter((r) => r.role === 'menuitemradio')
    await soft(`${id}.one-checked`, async () => expect(radios.filter((r) => r.checked === 'true').map((r) => r.name), 'one row checked when the menu opens').toHaveLength(1))
    for (const [i, row] of radios.entries()) {
      await soft(`${id}.pick-${i + 1}`, async () => {
        await trigger.click()
        await p.getByRole('menu').last().getByRole('menuitemradio').nth(i).click()
        await sleep(400)
        const after = (await rowsOf(p, trigger)).rows.filter((r) => r.role === 'menuitemradio')
        await p.keyboard.press('Escape')
        saveJson(`${id}.after-pick-${i + 1}`, after)
        expect(after.filter((r) => r.checked === 'true').map((r) => r.name), `after picking "${row.name}" exactly that row is checked`).toEqual([row.name])
      })
    }
    return radios
  }

  /** Chooses `name` in the menu of `trigger` and returns what it did: a dialog, a new address, a download, a toggled
      state (Set Watched turns into Set Unwatched; it is turned back) or nothing. */
  const runEntry = async (p, id, trigger, name) => {
    const before = p.url()
    const open0 = await p.getByRole('dialog').or(p.getByRole('alertdialog')).count()
    const toggle = { 'Set Watched': 'Set Unwatched', 'Set Unwatched': 'Set Watched', 'Add to calendar': 'Remove from calendar', 'Remove from calendar': 'Add to calendar' }[name]
    if (toggle) {
      await trigger.click()
      await p.getByRole('menu').last().getByRole('menuitem', { name, exact: true }).click()
      await sleep(600)
      await trigger.click()
      const flipped = p.getByRole('menu').last().getByRole('menuitem', { name: toggle, exact: true })
      const ok = await flipped.waitFor({ timeout: 5000 }).then(() => true).catch(() => false)
      if (ok) await flipped.click(); else await p.keyboard.press('Escape')
      return ok ? `toggled to "${toggle}" and back` : 'nothing'
    }
    await trigger.click()
    const item = p.getByRole('menu').last().getByRole('menuitem', { name, exact: true })
    const download = p.waitForEvent('download', { timeout: 2500 }).catch(() => null)
    await item.click()
    // On a phone the title page is itself a dialog: a new dialog is one more than were open before.
    const dialogs = p.getByRole('dialog').or(p.getByRole('alertdialog'))
    const dialog = dialogs.last()
    const opened = await expect.poll(() => dialogs.count(), { timeout: 2500 }).toBeGreaterThan(open0).then(() => true).catch(() => false)
    if (opened) {
      const label = await dialog.getAttribute('aria-label') ?? await dialog.evaluate((d) => document.getElementById(d.getAttribute('aria-labelledby') ?? '')?.textContent ?? '')
      await evidence(p, `${id}.dialog`)
      const close = dialog.getByRole('button', { name: CLOSE }).first()
      if (await close.count()) await close.click(); else await p.keyboard.press('Escape')
      await expect.poll(() => dialogs.count()).toBe(open0)
      return `dialog "${label.trim()}"`
    }
    if ((await download)) return 'download'
    if (p.url() !== before) {
      await evidence(p, `${id}.page`)
      const to = p.url()
      await p.goto(before)
      await sleep(800)
      return `page ${to.split('#')[1]}`
    }
    return 'nothing'
  }

  /** Runs every entry of the menu of `trigger`; each must open something. */
  const everyEntry = async (p, id, trigger, prepare = async () => {}) => {
    await prepare()
    const { rows } = await rowsOf(p, trigger)
    await evidence(p, `${id}.menu`)
    await p.keyboard.press('Escape')
    const done = []
    for (const r of rows.filter((x) => x.role === 'menuitem' && x.disabled !== 'true')) {
      await soft(`${id}.${r.name.replace(/\W+/g, '-').toLowerCase()}`, async () => {
        await prepare() // an entry that left the page (Play from beginning) closed a sheet the trigger is in
        const what = await runEntry(p, `${id}.${r.name.replace(/\W+/g, '-').toLowerCase()}`, trigger, r.name)
        done.push({ entry: r.name, opened: what })
        expect(what, `"${r.name}" opens something`).not.toBe('nothing')
      })
    }
    saveJson(`${id}.entries`, { rows, done })
    return done
  }

  for (const who of ['viewer', 'admin']) {
    const p = who === 'viewer' ? page : await open('admin', { phone })
    currentPage = p
    const scope = phone ? p.getByRole('dialog', { name: FILM }) : p.getByRole('region', { name: FILM })

    step(`ta-film-${who}: the film's title page and its buttons`)
    await p.goto(app(`/title/${film.id}`))
    await expect(scope.getByRole('button', { name: 'Play', exact: true })).toBeVisible({ timeout: 30_000 })
    await evidence(p, `ta-film-${who}`)

    await soft(`ta-film-${who}.title-button`, async () => {
      await scope.getByRole('heading', { level: 1 }).getByRole('button', { name: FILM }).click()
      const info = p.getByRole('dialog').last()
      await expect(info.getByRole('status')).toContainText('In your library.')
      await expect(info.getByRole('link', { name: 'Open', exact: true }), 'no Open link from the title page').toHaveCount(0)
      await evidence(p, `ta-film-${who}.title-dialog`)
      await info.getByRole('button', { name: 'Close' }).first().click()
    })

    await soft(`ta-film-${who}.watched`, async () => {
      const watched = scope.getByRole('button', { name: /^Set (Watched|Unwatched)$/ })
      const was = await watched.getAttribute('aria-pressed')
      await watched.click()
      await expect(watched).toHaveAttribute('aria-pressed', was === 'true' ? 'false' : 'true')
      await watched.click()
      await expect(watched).toHaveAttribute('aria-pressed', was ?? 'false')
    })

    if (who === 'viewer') {
      step('ta-film-audio: the Audio menu: every row once, one checked after each pick')
      await choiceMenu(p, 'ta-film-audio', scope.getByRole('button', { name: /^Audio: / }))
      step('ta-film-subtitles: the Subtitles menu: Off and each track, one checked after each pick')
      await choiceMenu(p, 'ta-film-subtitles', scope.getByRole('button', { name: /^Subtitles: / }))
      if (!phone) {
        step('ta-film-video: the Video field: one file is a static group, not a menu')
        await soft('ta-film-video', async () => expect(scope.getByRole('group', { name: /^Video: / })).toBeVisible())
      }
    }

    step(`ta-film-more-${who}: every More actions entry opens what it names`)
    const more = phone ? scope.getByRole('group', { name: 'Title actions' }).getByRole('button', { name: 'More', exact: true }) : scope.getByRole('button', { name: 'More actions' })
    const filmEntries = await everyEntry(p, `ta-film-more-${who}`, more)
    step(`ta-film-more-${who}: ${filmEntries.map((e) => `${e.entry} → ${e.opened}`).join('; ')}`)

    if (who === 'viewer') {
      step('ta-film-play: Play starts the player; Back returns to the title page')
      await soft('ta-film-play', async () => {
        const req = p.waitForRequest((r) => /\/api\/v1\/items\/[^/]+\/playback$/.test(r.url()) && r.method() === 'POST')
        req.catch(() => {}) // awaited below; a failed click must not leave it unhandled
        await scope.getByRole('button', { name: 'Play', exact: true }).click()
        saveJson('ta-film-play.request', (await req).postDataJSON())
        const player = p.getByLabel('Player', { exact: true })
        await expect(player).toBeVisible()
        await expect(player).not.toHaveAttribute('data-boot', /.*/, { timeout: 60_000 })
        await p.mouse.move(200, 200)
        await player.getByRole('button', { name: 'Back', exact: true }).click({ force: true })
        await expect(player).toHaveCount(0)
      })
    }

    step(`ta-series-${who}: the series page, its buttons, the season chip and an episode row`)
    await p.goto(app(`/title/${series.id}`))
    const sscope = phone ? p.getByRole('dialog', { name: SERIES }) : p.getByRole('region', { name: SERIES })
    await expect(sscope.getByRole('button', { name: /^(Play|Resume) S1·E1\b/ })).toBeVisible({ timeout: 30_000 })
    await evidence(p, `ta-series-${who}`)
    await soft(`ta-series-${who}.watched`, async () => {
      const watched = sscope.getByRole('button', { name: /^Set (Watched|Unwatched)/ }).first()
      const was = await watched.getAttribute('aria-pressed')
      await watched.click()
      await expect(watched).toHaveAttribute('aria-pressed', was === 'true' ? 'false' : 'true')
      await watched.click()
      await expect(watched).toHaveAttribute('aria-pressed', was ?? 'false')
    })
    if (!phone) {
      await soft(`ta-series-${who}.hero-toggle`, async () => {
        // The collapsed hero is a bar outside the "Test Show" region, so these are found on the page.
        await p.getByRole('button', { name: 'Collapse hero' }).click()
        await expect(p.getByRole('button', { name: 'Expand hero' })).toHaveAttribute('aria-expanded', 'false')
        await evidence(p, `ta-series-${who}.collapsed`)
        await p.getByRole('button', { name: 'Expand hero' }).click()
        await expect(p.getByRole('button', { name: 'Collapse hero' })).toHaveAttribute('aria-expanded', 'true')
      })
    }
    const smore = phone ? sscope.getByRole('group', { name: 'Title actions' }).getByRole('button', { name: 'More', exact: true }) : sscope.getByRole('button', { name: 'More actions' })
    const seriesEntries = await everyEntry(p, `ta-series-more-${who}`, smore)
    step(`ta-series-more-${who}: ${seriesEntries.map((e) => `${e.entry} → ${e.opened}`).join('; ')}`)

    await soft(`ta-series-${who}.season-chip`, async () => {
      await expect(p.getByRole('group', { name: 'Season' }).getByRole('button', { name: /^Season 1/ })).toHaveAttribute('aria-pressed', 'true')
    })
    if (!phone) {
      const row = p.getByRole('region', { name: 'Episodes' }).getByRole('listitem').first()
      await soft(`ta-episode-${who}.subtitles`, async () => {
        const subs = row.getByRole('button', { name: /^Subtitles: / })
        if (await subs.count()) await choiceMenu(p, `ta-episode-${who}.subtitles`, subs)
      })
      const kebab = row.getByRole('button', { name: /^Actions for / })
      const epEntries = await everyEntry(p, `ta-episode-${who}.actions`, kebab)
      step(`ta-episode-${who}.actions: ${epEntries.map((e) => `${e.entry} → ${e.opened}`).join('; ')}`)
    } else {
      await soft(`ta-episode-${who}.sheet`, async () => {
        const sheet = p.getByRole('dialog', { name: /^S1 · E1/ })
        const openSheet = async () => {
          if (await sheet.count()) return
          await p.getByRole('button', { name: /Episode 1$/ }).first().click()
          await expect(sheet).toBeVisible()
        }
        await openSheet()
        await expect(sheet.getByRole('button', { name: /^(Play|Resume)/ }).first()).toBeVisible()
        await evidence(p, `ta-episode-${who}.sheet`)
        const acts = sheet.getByRole('group', { name: 'Episode actions' })
        const subs = acts.getByRole('button', { name: /^Subtitles: / })
        if (await subs.count()) await choiceMenu(p, `ta-episode-${who}.subtitles`, subs)
        const epEntries = await everyEntry(p, `ta-episode-${who}.more`, acts.getByRole('button', { name: 'More', exact: true }), openSheet)
        step(`ta-episode-${who}.more: ${epEntries.map((e) => `${e.entry} → ${e.opened}`).join('; ')}`)
        expect(epEntries.length, 'the episode sheet has More entries').toBeGreaterThan(0)
        if (await sheet.count()) await sheet.getByRole('button', { name: 'Close' }).first().click()
      })
    }
  }

  step('ta-details-open: from search, a held film opens the details dialog; its Open link opens the title page')
  currentPage = page
  // Breaking Bad: the TMDB stub matches it. Search finds a title by its metadata; Test Movie and Track Test stay
  // unmatched on a fresh install and are no search hits (features/title-actions.md, Gotchas).
  const matched = await titleOf('Shows', 'Breaking Bad')
  await soft('ta-details-open', async () => {
    await page.goto(app('/search?q=Breaking'))
    await page.getByRole('region', { name: 'In your library', exact: true }).getByRole('button', { name: /^Breaking Bad/ }).first().click()
    const dlg = page.getByRole('dialog', { name: 'Breaking Bad' })
    await expect(dlg.getByRole('status')).toHaveText('In your library.')
    await evidence(page, 'ta-details-open')
    // A phone taps: a mouse click on Open in the bottom sheet does nothing (features/title-actions.md, Gotchas).
    const openLink = dlg.getByRole('link', { name: 'Open', exact: true })
    await (phone ? openLink.tap() : openLink.click())
    await expect(page).toHaveURL(new RegExp(`#/title/${matched.id}`))
  })

  saveJson('ta-failures', failures)
  expect(failures, 'every control does what it names').toEqual([])
}
