// Feature map: features/segments.md. The Segments tab of the Library settings: reach it, choose what detection reads,
// open a series and its file, edit an intro by hand, and follow old /segments links.
// Run: node <skill>/bin/verify-kownip.mjs launch --fresh, then drive segments, and drive segments --phone
const TAB = '/admin/library/settings/segments'
const SERIES = 'Breaking Bad'
const LIBRARY = 'Shows'

export default async function segments({ open, app, expect, step, evidence, saveJson, api, phone, state }) {
  if (!state.fresh) throw new Error('this journey changes segments and needs a fresh install: `stop`, then `launch --fresh`')
  const admin = await api()
  const page = await open('admin', { phone })
  const tab = page.getByRole('tab', { name: 'Segments', exact: true })
  const rail = page.locator('.side-rail')
  /** Do something in the page and wait for moss's answer to the change that it sends. */
  const changed = async (method, path, act) => {
    const [res] = await Promise.all([
      page.waitForResponse((r) => r.request().method() === method && path.test(new URL(r.url()).pathname), { timeout: 10_000 }),
      act(),
    ])
    expect(res.status(), `${method} ${new URL(res.url()).pathname}`).toBe(200)
    return res.json()
  }

  step('seg-reach: from Library, through its Settings button, to the Segments tab')
  await page.goto(app('/admin/library'))
  await page.getByRole('button', { name: phone ? 'Library Settings' : 'Settings', exact: true }).click()
  if (phone) await tab.click()
  else await rail.getByRole('link', { name: 'Segments', exact: true }).click()
  await expect(page).toHaveURL(new RegExp(`${TAB}$`))
  await expect(tab).toHaveAttribute('aria-selected', 'true')
  expect(await page.getByRole('tab').allTextContents()).toEqual(['General', 'Metadata', 'Segments', 'Naming', 'Sharing'])
  if (!phone) {
    await expect(rail.getByRole('link', { name: 'Segments', exact: true })).toHaveCount(1) // only under Library
    await expect(rail.getByRole('link', { name: 'Segments', exact: true })).toHaveAttribute('aria-current', 'page')
  }
  for (const name of ['Detection', 'Libraries', 'Titles', 'Series With Their Own Rule', 'Community Sources']) {
    await expect(page.getByRole('heading', { name, exact: true })).toBeVisible()
  }
  await evidence(page, 'seg-reach.tab')

  step('seg-scope: a library reads new files only, with a daily budget, and keeps it after a reload')
  const scopePut = /\/admin\/segments\/scope\/libraries\//
  const mode = page.getByRole('radiogroup', { name: `${LIBRARY}: files that detection reads` })
  const budget = page.getByRole('textbox', { name: `${LIBRARY}: daily budget in GB` })
  const choose = (name) => mode.getByRole('radio', { name, exact: true }).click()
  await changed('PUT', scopePut, () => choose('New Files'))
  await budget.fill('20')
  await changed('PUT', scopePut, () => budget.press('Enter'))
  await page.reload()
  await expect(mode.getByRole('radio', { name: 'New Files' })).toBeChecked()
  await expect(budget).toHaveValue('20')
  const library = (await admin.get('/api/v1/libraries')).items.find((l) => l.name === LIBRARY)
  const scope = (await admin.get('/api/v1/admin/segments/scope')).libraries.find((l) => l.library_id === library.id)
  saveJson('seg-scope.library', scope)
  expect(scope).toMatchObject({ mode: 'new', budget_bytes: 20_000_000_000 })
  await mode.scrollIntoViewIfNeeded()
  await evidence(page, 'seg-scope.saved')
  await budget.fill('')
  await changed('PUT', scopePut, () => budget.press('Enter'))
  await changed('PUT', scopePut, () => choose('All Files'))

  step('seg-series: search opens the series; its own rule is then listed on the tab')
  await page.getByRole('searchbox', { name: 'Series, Movie or Episode' }).fill(SERIES)
  await page.getByRole('list', { name: 'Titles' }).getByRole('link', { name: SERIES }).first().click()
  await expect(page).toHaveURL(new RegExp(`${TAB}/series/`))
  await expect(page.getByRole('heading', { name: SERIES, level: 1 })).toBeVisible()
  if (!phone) await expect(rail.getByRole('link', { name: 'Segments', exact: true })).toHaveAttribute('aria-current', 'page')
  const rule = page.getByRole('radiogroup', { name: `${SERIES}: scheduled detection` })
  const rulePut = /\/admin\/segments\/scope\/series\//
  await changed('PUT', rulePut, () => rule.getByRole('radio', { name: 'Never' }).click())
  await evidence(page, 'seg-series.never')
  if (phone) await page.getByRole('button', { name: 'Back to Segments' }).click()
  else await page.getByRole('link', { name: 'Segments', exact: true }).and(page.locator('.crumb')).click()
  await expect(tab).toHaveAttribute('aria-selected', 'true')
  const ruled = page.getByRole('list', { name: 'Series Rules' }).getByRole('link', { name: SERIES })
  await expect(ruled).toContainText('Never')
  await ruled.scrollIntoViewIfNeeded()
  await evidence(page, 'seg-series.listed')
  await ruled.click()
  await changed('PUT', rulePut, () => rule.getByRole('radio', { name: 'As the Library' }).click())

  step('seg-edit: an intro set by hand is locked, and the player gets it; Reset removes it')
  const seriesId = new URL(page.url()).hash.split('/series/')[1]
  await page.getByRole('link', { name: 'Season 1, episode 1' }).click()
  await expect(page).toHaveURL(new RegExp(`${TAB}/files/`))
  const intro = page.getByRole('region', { name: 'Intro', exact: true })
  await intro.getByRole('button', { name: 'Edit Intro' }).click()
  const dialog = page.getByRole('dialog', { name: 'Edit Intro' })
  await dialog.getByRole('button', { name: 'Add Span' }).click()
  await dialog.getByLabel('Start 1').fill('0:02')
  await dialog.getByLabel('End 1').fill('0:08')
  await evidence(page, 'seg-edit.dialog')
  await changed('PUT', /\/admin\/segments\/files\/[^/]+\/intro$/, () => dialog.getByRole('button', { name: 'Save' }).click())
  await expect(dialog).toBeHidden()
  await expect(intro.getByRole('list', { name: 'Intro in use' })).toContainText('0:02 to 0:08')
  await expect(intro.getByRole('img', { name: 'locked' })).toBeVisible()
  const episode = (await admin.get(`/api/v1/admin/segments/series/${seriesId}`)).episodes[0]
  const played = await (await api('viewer')).get(`/api/v1/items/${episode.episode_id}/segments`)
  saveJson('seg-edit.viewer-segments', played)
  expect(JSON.stringify(played)).toMatch(/"start_ms":2000\b/)
  await evidence(page, 'seg-edit.saved')
  await changed('DELETE', /\/admin\/segments\/files\/[^/]+\/intro$/, () => intro.getByRole('button', { name: 'Reset Intro' }).click())
  await expect(intro.getByText('None found.')).toBeVisible()
  const filePath = new URL(page.url()).hash.slice(1)

  step('seg-old-links: old /segments addresses open the same pages')
  for (const old of ['/admin/segments', '/admin/segments/settings']) {
    await page.goto('about:blank')
    await page.goto(app(old))
    await expect(page).toHaveURL(new RegExp(`${TAB}$`))
    await expect(tab).toHaveAttribute('aria-selected', 'true')
  }
  await page.goto('about:blank')
  await page.goto(app(filePath.replace('/library/settings/segments/', '/segments/')))
  await expect(intro).toBeVisible()
  expect(new URL(page.url()).hash.slice(1), 'the query (the name and the series) is kept').toBe(filePath)
  await evidence(page, 'seg-old-links.file')

  step('seg-title: the episode menu on the series page opens Intro/Credits, and a check runs as a job')
  await page.goto('about:blank')
  await page.goto(app(`/title/${seriesId}`))
  const openDialog = async () => {
    if (phone) {
      await page.getByRole('button', { name: /^(S1 · )?E?1\b|Pilot/ }).first().click()
      await page.getByRole('button', { name: 'More for This Episode' }).or(page.getByRole('group', { name: 'Episode Actions' }).getByRole('button', { name: 'More' })).first().click()
    } else await page.getByRole('button', { name: /^Actions for / }).first().click()
    await page.getByRole('menuitem', { name: 'Intro/Credits', exact: true }).click()
  }
  await openDialog()
  const times = page.getByRole('dialog', { name: 'Intro/Credits' })
  await expect(times.getByRole('region', { name: 'Times in This Episode' })).toBeVisible()
  await evidence(page, 'seg-title.dialog')
  const [queued] = await Promise.all([
    page.waitForResponse((r) => r.request().method() === 'POST' && r.url().endsWith('/admin/segments/detect')),
    times.getByRole('button', { name: 'Check This Episode' }).click(),
  ])
  expect(queued.status()).toBe(202)
  const { job_id: jobId } = await queued.json()
  await expect(times.getByRole('status')).toContainText(/Done|could not check/, { timeout: 60_000 })
  const job = await admin.get(`/api/v1/jobs/${jobId}`)
  saveJson('seg-title.job', job)
  expect(job).toMatchObject({ kind: 'segments.now', key: `file:${episode.file_id}`, state: 'completed' })
  await evidence(page, 'seg-title.done')
  await changed('PUT', rulePut, () => times.getByRole('radio', { name: 'Never' }).click())
  await changed('PUT', rulePut, () => times.getByRole('radio', { name: 'Same As Library' }).click())

  step('seg-times: the times are set on a timeline, in the same dialog')
  await times.getByRole('button', { name: /^(Set|Change) times$/ }).click()
  const editor = page.getByRole('dialog', { name: 'Change Times' })
  await expect(editor.getByRole('tab', { name: 'Intro' })).toHaveAttribute('aria-selected', 'true')
  await editor.getByRole('button', { name: 'Add an Intro' }).click()
  await evidence(page, 'seg-times.added')
  const edge = editor.getByRole('slider', { name: 'End' })
  // Zoomed in, the handles can still be taken and dragged, and the number follows.
  for (let k = 0; k < 3; k++) await editor.getByRole('button', { name: 'Zoom in' }).click()
  await page.waitForTimeout(400)
  const startHandle = editor.getByRole('slider', { name: 'Start' })
  await startHandle.scrollIntoViewIfNeeded()
  const grab = await startHandle.boundingBox()
  const startField = editor.getByRole('textbox', { name: 'Start' })
  const startWas = await startField.inputValue()
  await page.mouse.move(grab.x + grab.width / 2, grab.y + grab.height / 2)
  await page.mouse.down()
  await page.mouse.move(grab.x + grab.width / 2 + 40, grab.y + grab.height / 2, { steps: 8 })
  await expect(startField, 'the number changes while the handle is held').not.toHaveValue(startWas)
  await page.mouse.up()
  await evidence(page, 'seg-times.zoomed')
  await editor.getByRole('button', { name: 'Reset Zoom' }).click()
  const before = Number(await edge.getAttribute('aria-valuenow'))
  const at = await edge.boundingBox()
  await page.mouse.move(at.x + 4, at.y + at.height / 2)
  await page.mouse.down()
  await page.mouse.move(at.x - 400, at.y + at.height / 2, { steps: 6 })
  await page.mouse.up()
  expect(Number(await edge.getAttribute('aria-valuenow')), 'the drag moves the end back').toBeLessThan(before)
  await editor.getByRole('textbox', { name: 'Start' }).fill('0:01')
  await editor.getByRole('textbox', { name: 'End' }).fill('0:04')
  await evidence(page, 'seg-times.edited')
  await changed('PUT', /\/admin\/segments\/files\/[^/]+\/intro$/, () => editor.getByRole('button', { name: 'Save' }).click())
  await expect(times.getByRole('region', { name: 'Times in This Episode' })).toContainText('0:01 to 0:04')
  await evidence(page, 'seg-times.saved')
  await times.getByRole('button', { name: 'Change Times' }).click()
  await editor.getByRole('button', { name: 'Back to Automatic' }).click()
  await changed('DELETE', /\/admin\/segments\/files\/[^/]+\/intro$/, () => editor.getByRole('button', { name: 'Save' }).click())
  await expect(times.getByText('kownip has not found an intro or credits in this episode yet.')).toBeVisible()
}
