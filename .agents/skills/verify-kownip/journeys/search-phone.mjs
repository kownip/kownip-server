// Feature map: features/search-phone.md. Search at phone width: the top bar's field, the Advanced sheet, list only.
// Run: node <skill>/bin/verify-kownip.mjs drive search-phone --phone
const SERIES = "Frieren: Beyond Journey's End"
const QUERY = 'Frieren'
const esc = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')

export default async function searchPhone({ page, app, expect, step, evidence, phone }) {
  if (!phone) throw new Error('this journey is for the phone layout: drive search-phone --phone')
  // The top bar's field. The search page's own field is hidden at phone width, so it is the only searchbox.
  const field = page.getByRole('searchbox', { name: 'Search' })
  // exact: a region name matches by substring, and "Not in your library" contains it.
  const owned = page.getByRole('region', { name: 'In Your Library', exact: true })
  // A result in the list view is a button in `ul.sr-list`; in the cards view it is a poster link.
  const listed = owned.getByRole('button', { name: new RegExp(`^${esc(SERIES)}`) })

  step('phone-field: on Home the top bar Search button opens the search page with the cursor in its field')
  await page.goto(app('/'))
  await expect(page.getByRole('searchbox')).toHaveCount(0)
  await page.getByRole('button', { name: 'Search', exact: true }).click()
  await expect(page).toHaveURL(/#\/search$/)
  await expect(field).toBeFocused()
  await evidence(page, 'phone-field')

  step(`phone-query: "${QUERY}" and Enter put q= in the address and list the series`)
  await field.fill(QUERY)
  await field.press('Enter')
  await expect(page).toHaveURL(new RegExp(`[?&]q=${QUERY}`))
  await expect(listed).toBeVisible()
  await evidence(page, 'phone-query')

  step('phone-advanced: the gear opens the Advanced sheet; Movies sets the gear dot and filters the series out')
  const gear = page.getByRole('button', { name: 'Advanced Search' })
  await expect(gear.locator('.sr-gear-dot')).toHaveCount(0)
  await gear.click()
  const sheet = page.getByRole('dialog', { name: 'Advanced Search' })
  await expect(sheet).toBeVisible()
  await expect(sheet.getByRole('checkbox', { name: 'Movies' })).toBeVisible()
  await expect(sheet.getByRole('combobox', { name: 'Library' })).toBeVisible()
  // Year is there only while acquisition is on (a run on a copy has it on; search-page.md, Preconditions).
  await expect(sheet.getByRole('spinbutton', { name: 'Year' })).toBeVisible()
  await evidence(page, 'phone-advanced.sheet')
  await sheet.getByRole('checkbox', { name: 'Movies' }).check({ force: true })
  await expect(page).toHaveURL(/kind=movie/)
  await expect(gear.locator('.sr-gear-dot')).toHaveCount(1)
  await expect(listed).toBeHidden()
  await sheet.getByRole('checkbox', { name: 'Movies' }).uncheck({ force: true })
  await page.keyboard.press('Escape')
  await expect(sheet).toBeHidden()
  await expect(listed).toBeVisible()

  step('phone-list: a saved cards view still shows a list on a phone')
  await page.evaluate(() => localStorage.setItem('kow.search.view', '"cards"'))
  await page.reload()
  await expect(listed).toBeVisible()
  await expect(owned.locator('ul.sr-list')).toBeVisible()
  await expect(owned.getByRole('link', { name: new RegExp(esc(SERIES)) })).toHaveCount(0)
  await evidence(page, 'phone-list')

  step('phone-clear: Clear search empties the field and the query; Close search leaves search')
  await field.click()
  await page.getByRole('button', { name: 'Clear Search' }).click()
  await expect(field).toHaveValue('')
  await expect(page).not.toHaveURL(/[?&]q=/)
  await page.getByRole('button', { name: 'Close search' }).click()
  // Closing goes back in history (navigate(-1)), or to Home when there is none.
  await expect(page).not.toHaveURL(/#\/search/)
  await evidence(page, 'phone-clear.closed')
}
