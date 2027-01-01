// Feature map: features/library-cards.md. The admin Libraries cards: a running job in the header (the counts under the
// name, the pill, the line on the header's lower edge), the unfolded details and the phone sheet, both read only.
// Run: node <skill>/bin/verify-kownip.mjs launch, then drive library-cards, and drive library-cards --phone
export default async function libraryCards({ open, app, expect, step, evidence, saveJson, api, phone }) {
  const admin = await api()
  const page = await open('admin', { phone })
  const cards = page.getByRole('list', { name: 'Libraries', exact: true })

  step('lc-idle: the Libraries page, no job asked for yet')
  await page.goto(app('/admin/library'))
  await expect(cards.getByRole('listitem').first()).toBeVisible()
  const libraries = (await admin.get('/api/v1/libraries')).items
  saveJson('lc-libraries', libraries.map(({ id, name, kind }) => ({ id, name, kind })))
  await evidence(page, 'lc-idle')

  step('lc-running: start a metadata refresh and a scan of every library; a card shows the job in its header')
  for (const lib of libraries) {
    await admin.post(`/api/v1/libraries/${lib.id}/metadata/refresh`)
    await admin.post(`/api/v1/libraries/${lib.id}/scan`)
  }
  const line = cards.getByRole('progressbar').first()
  await expect(line).toBeVisible({ timeout: 60_000 })
  const card = cards.getByRole('listitem').filter({ has: page.getByRole('progressbar') }).first()
  await evidence(page, 'lc-running.folded')
  // The line is the card's lower rim: two pixels high and as wide as the card.
  const [lineBox, cardBox] = [await line.boundingBox(), await card.boundingBox()]
  saveJson('lc-running.boxes', { line: lineBox, card: cardBox })
  expect(Math.round(lineBox.height)).toBe(2)
  expect(Math.abs(lineBox.width - cardBox.width)).toBeLessThan(1)

  step('lc-open: the details of a library hold facts and no setting')
  const first = cards.getByRole('listitem').first()
  if (phone) {
    // The phone row's toggle has no box of its own (its ::after covers the row), so tap the row where a finger would.
    const box = await first.boundingBox()
    await page.touchscreen.tap(box.x + box.width / 2, box.y + 20)
  } else {
    await first.getByRole('button').first().click()
  }
  const details = page.getByRole('group', { name: /details$/ })
  await expect(details).toBeVisible()
  // The details unfold with an animation: wait until their height stops changing before the picture.
  let last = -1
  await expect.poll(async () => {
    const height = (await details.boundingBox())?.height ?? 0
    const still = height > 0 && height === last
    last = height
    return still
  }, { intervals: [250] }).toBe(true)
  if (phone) {
    await evidence(page, 'lc-open.sheet-overview')
    await page.getByRole('tab', { name: 'Schedule', exact: true }).click()
    await expect(details.getByText('Scan Schedule', { exact: true })).toBeVisible()
    await expect(details.getByText('Metadata Lookup', { exact: true })).toBeVisible()
    await evidence(page, 'lc-open.sheet-schedule')
  } else {
    await expect(details.getByText('Scan Schedule', { exact: true })).toBeVisible()
    await expect(details.getByText('Metadata Lookup', { exact: true })).toBeVisible()
    await expect(details.getByRole('button', { name: 'Scan Library', exact: true })).toBeVisible()
    await evidence(page, 'lc-open.details', { fullPage: true })
  }
  await expect(details.getByRole('switch')).toHaveCount(0)
  await expect(details.getByRole('combobox')).toHaveCount(0)
}
