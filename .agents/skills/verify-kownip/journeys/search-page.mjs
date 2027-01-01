// Feature map: features/search-page.md. The full search page (#/search), as a viewer.
// Run: node <skill>/bin/verify-kownip.mjs drive search-page
const SERIES = "Frieren: Beyond Journey's End"
const QUERY = 'Frieren'
const MISS = 'qzxvykw'

export default async function searchPage({ page, app, expect, step, evidence, saveJson }) {
  // exact: a region name matches by substring, and "Not in your library" contains it.
  const owned = page.getByRole('region', { name: 'In Your Library', exact: true })
  const online = page.getByRole('region', { name: 'Not in your library' })
  const form = page.getByRole('search')

  step(`page-query: typing "${QUERY}" and pressing Search puts it in the address and lists the series`)
  await page.goto(app('/search'))
  await expect(page.getByRole('heading', { name: 'Search', level: 1 })).toBeVisible()
  await expect(page.getByText('Type a title, library or setting.')).toBeVisible()
  const catalog = page.waitForResponse((r) => r.url().includes('/api/v1/search?') && r.url().includes(`q=${QUERY}`))
  const providers = page.waitForResponse((r) => r.url().includes('/api/v1/search/online?') && r.url().includes(`q=${QUERY}`), { timeout: 30_000 })
  await form.getByRole('searchbox', { name: 'Search' }).fill(QUERY)
  await form.getByRole('button', { name: 'Search', exact: true }).click()
  await expect(page).toHaveURL(new RegExp(`#/search\\?q=${QUERY}$`))
  saveJson('page-query.search', await (await catalog).json())
  const series = owned.getByRole('button', { name: new RegExp(`^${SERIES}`) }).first()
  await expect(series).toBeVisible()
  await expect(series.getByText('In Anime')).toBeVisible()

  step('page-online: the providers answer, and the outcome shows under "Not in your library"')
  const res = await providers
  const body = await res.json().catch(() => ({}))
  saveJson('page-online.search-online', { status: res.status(), body })
  await expect(online.getByText('Searching online…')).toBeHidden({ timeout: 30_000 })
  if (res.ok()) {
    const outcome = online.getByRole('button').first().or(online.getByText('Nothing found.'))
    await expect(outcome).toBeVisible()
  } else {
    await expect(online.getByRole('alert')).toBeVisible()
  }
  await evidence(page, 'page-online')

  step('page-kind: Advanced, Type "Movies" filters the series out and writes kind=movie to the address')
  await form.getByRole('button', { name: 'Advanced' }).click()
  const filters = page.getByRole('region', { name: 'Advanced Search' })
  await filters.getByRole('checkbox', { name: 'Movies' }).check()
  await expect(page).toHaveURL(/kind=movie/)
  await expect(owned.getByText('No library has a match.')).toBeVisible()
  await evidence(page, 'page-kind')
  await filters.getByRole('checkbox', { name: 'Movies' }).uncheck()
  await expect(page).not.toHaveURL(/kind=/)
  await expect(series).toBeVisible()

  step('page-kind-offline: only "Episodes" ticked turns the online search off; its results go away')
  await filters.getByRole('checkbox', { name: 'Episodes' }).check()
  await expect(page).toHaveURL(/kind=episode/)
  await expect(owned.getByRole('button', { name: /^Frieren the Slayer/ })).toBeVisible()
  await expect(series).toBeHidden()
  await expect(online).toBeHidden()
  await evidence(page, 'page-kind-offline')
  await filters.getByRole('checkbox', { name: 'Episodes' }).uncheck()
  await expect(series).toBeVisible()

  step('page-view: "Cards" shows the results as a poster grid; "List" brings the list back')
  const views = page.getByRole('radiogroup', { name: 'Show Results As' })
  await views.getByRole('radio', { name: 'Cards' }).check({ force: true })
  // In cards, a film or a series is a button that opens its details dialog (other kinds are links).
  await expect(owned.getByRole('button', { name: new RegExp(SERIES) }).first()).toBeVisible()
  await evidence(page, 'page-view.cards')
  await views.getByRole('radio', { name: 'List' }).check({ force: true })
  await expect(series).toBeVisible()

  step('page-open: choosing the series opens its details dialog; its Open link opens the title page')
  await series.click()
  const details = page.getByRole('dialog', { name: SERIES })
  await expect(details.getByRole('status')).toHaveText('In your library.')
  await evidence(page, 'page-open.dialog')
  await details.getByRole('link', { name: 'Open', exact: true }).click()
  await expect(page).toHaveURL(/#\/title\/[^/?]+/)
  await expect(page.getByText(SERIES).first()).toBeVisible()

  step(`page-miss: "${MISS}" gives the empty state in the library section`)
  await page.goto(app(`/search?q=${MISS}`))
  await expect(owned.getByText('No library has a match.')).toBeVisible()
  await evidence(page, 'page-miss')

  step('page-library: Library "Silver Screen" leaves no match; it also skips the online search')
  await page.goto(app(`/search?q=${QUERY}`))
  await expect(series).toBeVisible()
  await form.getByRole('button', { name: 'Advanced' }).click()
  await filters.getByRole('combobox', { name: 'Library' }).selectOption({ label: 'Silver Screen' })
  await expect(page).toHaveURL(/library=/)
  await expect(owned.getByText('No library has a match.')).toBeVisible()
  await expect(online).toBeHidden()
  await filters.getByRole('combobox', { name: 'Library' }).selectOption({ label: 'All Libraries' })
  await expect(page).not.toHaveURL(/library=/)
}
