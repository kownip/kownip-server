// Feature map: features/search-pane.md. The quick search pane on Home, as a viewer.
// Run: node <skill>/bin/verify-kownip.mjs drive search-pane
const MOVIE = 'The Biggest Little Farm: The Return'
const QUERY = 'biggest little'
const MISS = 'qzxvykw'

export default async function searchPane({ page, app, expect, step, evidence, saveJson }) {
  // The one-time "/" tip covers the pane on a new profile. Mark it seen; the tip is checked in its own step below.
  await page.addInitScript(() => localStorage.setItem('kow.tip.slash', '1'))
  // The pane has no ARIA role or name (Glass takes `role` as a material, not an ARIA role), so it is found by its
  // class. Its field has a unique placeholder; Home's other "Search" names are buttons.
  const pane = page.locator('.hm-finder')
  const field = pane.getByPlaceholder('Search titles, libraries, settings')

  step('pane-open: "/" on Home opens the pane with the cursor in its field')
  await page.goto(app('/'))
  await expect(page.getByRole('toolbar', { name: 'Main' })).toBeVisible()
  await page.locator('body').click({ position: { x: 5, y: 5 } })
  await page.keyboard.press('/')
  await expect(pane).toBeVisible()
  await expect(field).toBeFocused()
  await expect(field).toHaveValue('')

  step(`pane-titles: "${QUERY}" lists ${MOVIE} under Titles`)
  const answer = page.waitForResponse((r) => r.url().includes('/api/v1/search?') && decodeURIComponent(r.url()).replace(/\+/g, ' ').includes(`q=${QUERY}`))
  await field.fill(QUERY)
  const body = await (await answer).json()
  saveJson('pane-titles.search', body)
  if (!body.items.some((h) => h.title === MOVIE)) throw new Error(`moss did not return ${MOVIE} for "${QUERY}"`)
  const hit = pane.getByRole('button', { name: new RegExp(`^${MOVIE.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}`) })
  await expect(hit).toBeVisible()
  await expect(pane.getByRole('button', { name: new RegExp(`See all results for “${QUERY}”`) })).toBeVisible()
  await evidence(page, 'pane-titles')

  // moss ranks by how well the words match before it puts held titles first, so a title no library holds (stored by an
  // earlier online search) can come first. Enter opens whatever the answer lists first.
  const first = body.items[0]
  step(`pane-enter: Enter opens the first result, ${first.discovery ? 'the request card of' : 'the title page of'} "${first.title}"`)
  await field.press('Enter')
  await expect(pane).toBeHidden()
  if (first.discovery) {
    const card = page.getByRole('dialog', { name: first.title })
    await expect(card).toBeVisible()
    await evidence(page, 'pane-enter.card')
    await card.getByRole('button', { name: 'Close' }).click()
    await expect(card).toBeHidden()
  } else {
    await expect(page).toHaveURL(/#\/title\/[^/?]+/)
    await expect(page.getByText(first.title).first()).toBeVisible()
    await evidence(page, 'pane-enter.title')
  }

  step('pane-recent: the search is listed under Recent searches; Clear removes it')
  await page.goto(app('/'))
  await page.getByRole('toolbar', { name: 'Main' }).getByRole('button', { name: 'Search' }).click()
  await expect(pane).toBeVisible()
  await expect(pane.getByText('Recent searches')).toBeVisible()
  await expect(pane.getByRole('button', { name: QUERY, exact: true })).toBeVisible()
  await evidence(page, 'pane-recent')
  await pane.getByRole('button', { name: 'Clear', exact: true }).click()
  await expect(pane.getByText('Recent searches')).toBeHidden()

  step('pane-miss: a query with no match shows Titles 0 and still offers the full search')
  await field.fill(MISS)
  await expect(pane.getByText(/^Titles\s*0$/)).toBeVisible()
  await expect(pane.getByRole('button', { name: new RegExp(`See all results for “${MISS}”`) })).toBeVisible()
  await evidence(page, 'pane-miss')

  step('pane-chip: the Libraries filter shows library hits only')
  await field.fill('silver')
  await pane.getByRole('group', { name: 'Filter Results' }).getByRole('button', { name: 'Libraries' }).click()
  await expect(pane.getByRole('button', { name: /^Silver Screen/ })).toBeVisible()
  await expect(pane.locator('.hm-lab', { hasText: /^Titles/ })).toBeHidden() // the section label, not the Titles filter button
  await evidence(page, 'pane-chip')

  step('pane-page: Enter on an empty field opens the full search page')
  await field.fill('')
  await field.press('Enter')
  await expect(page).toHaveURL(/#\/search$/)
  await expect(page.getByRole('heading', { name: 'Search', level: 1 })).toBeVisible()
  await evidence(page, 'pane-page')

  step('pane-tip: on a profile that has not seen it, the "/" tip shows once')
  await page.evaluate(() => localStorage.removeItem('kow.tip.slash'))
  await page.goto(app('/'))
  await page.getByRole('toolbar', { name: 'Main' }).getByRole('button', { name: 'Search' }).click()
  await expect(page.getByText('Search From Anywhere')).toBeVisible()
  await evidence(page, 'pane-tip')
  expect(await page.evaluate(() => localStorage.getItem('kow.tip.slash'))).toBe('1')
}
