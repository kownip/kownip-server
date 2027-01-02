// Feature map: features/search-request.md. A title no library holds: its page, the Request dialog, Request
// and the #/discover/<id> link. It writes one request, to the run's copy only (no indexers, no clients).
// Run: node <skill>/bin/verify-kownip.mjs drive search-request   (once per launch: a second run finds it requested)
const QUERY = 'Frieren'
const esc = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
/** An open request of the title, as the page counts one (openRequest in kow/apps/app/src/search/requests.ts). A
    cancelled request stays in the list. */
const isOpen = (id) => (r) => r.metadata_id === id && ['pending', 'wanted', 'grabbed'].includes(r.state)

export default async function searchRequest({ page, open, app, expect, step, evidence, saveJson, api }) {
  const viewer = await api('viewer')
  // The quiet line of the page. It is a role="status", but a toast is one too: the class tells them apart (features/search-request.md, Gotchas).
  const stateOf = (p) => p.locator('.tt-under [role=status]')
  /** An entry of the page's "…", with the menu open. */
  const entry = async (p, name) => {
    await p.getByRole('region', { name: hit.title, exact: true }).getByRole('button', { name: 'More Actions' }).click()
    return p.getByRole('menu').getByRole('menuitem', { name })
  }

  step(`req-card: "${QUERY}" lists a title no library holds; it opens its page`)
  const online = page.waitForResponse((r) => r.url().includes('/api/v1/search/online') && r.ok(), { timeout: 30000 })
  await page.goto(app(`/search?q=${QUERY}`))
  const body = await (await online).json()
  saveJson('req-card.search-online', body)
  // Online results change with TMDB: take the title at run time.
  const hit = body.items.find((h) => h.discovery && (h.kind === 'movie' || h.kind === 'series'))
  if (!hit) throw new Error(`the online answer for "${QUERY}" has no discovery title`)
  step(`req-card: the title is ${hit.kind} "${hit.title}" (${hit.id})`)
  const before = await viewer.get('/api/v1/requests')
  if (before.items?.some(isOpen(hit.id))) throw new Error('already requested in this run: stop and launch again')
  await page.getByRole('region', { name: 'Not in your library' }).getByRole('button', { name: new RegExp(`^${esc(hit.title)}`) }).first().click()
  await expect(page).toHaveURL(new RegExp(`#/discover/${hit.id}`))
  const top = (p) => p.getByRole('region', { name: hit.title, exact: true })
  await expect(top(page)).toBeVisible()
  await expect(stateOf(page)).toHaveText(/joins your library as soon as it is found\.$/)
  await expect(top(page).getByRole('button', { name: 'Request', exact: true })).toBeVisible()
  await evidence(page, 'req-card')

  step('req-options: as a viewer, Choose Quality opens the Request dialog with Library only; Cancel requests nothing')
  const heading = hit.kind === 'series' ? 'Request Series' : 'Request Movie'
  const cancelled = async (p, who) => {
    const list = await (await api(who)).get('/api/v1/requests')
    expect(list.items?.some(isOpen(hit.id)) ?? false).toBe(false)
  }
  await (await entry(page, /^Choose /)).click()
  const dialog = page.getByRole('dialog', { name: heading })
  await expect(dialog).toBeVisible({ timeout: 15000 })
  await expect(dialog.getByText('Library', { exact: true })).toBeVisible()
  // The quality profile, the tags and More options need the `request_advanced` permission, which a viewer has not.
  await expect(dialog.getByRole('button', { name: /^More Options/ })).toHaveCount(0)
  await evidence(page, 'req-options.viewer')
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  await expect(top(page).getByRole('button', { name: 'Request', exact: true })).toBeVisible()
  await cancelled(page, 'viewer')

  step('req-options: as the admin (request_advanced), More options opens a second view; Done and Cancel go back')
  const admin = await open('admin')
  await admin.goto(app(`/discover/${hit.id}`))
  await (await entry(admin, /^Choose /)).click()
  const adminDialog = admin.getByRole('dialog', { name: heading })
  await expect(adminDialog).toBeVisible({ timeout: 15000 })
  await adminDialog.getByRole('button', { name: /^More Options/ }).click()
  const more = admin.getByRole('dialog', { name: 'More Options' })
  await expect(more).toBeVisible()
  await evidence(admin, 'req-options.admin-more')
  await more.getByRole('button', { name: 'Done' }).click()
  await expect(adminDialog).toBeVisible()
  await adminDialog.getByRole('button', { name: 'Cancel' }).click()
  await expect(top(admin).getByRole('button', { name: 'Request', exact: true })).toBeVisible()
  await cancelled(admin, 'admin')
  await admin.close()

  step('req-quick: Request creates the request; the status shows its state')
  const created = page.waitForResponse((r) => r.url().endsWith('/api/v1/requests') && r.request().method() === 'POST')
  await top(page).getByRole('button', { name: 'Request', exact: true }).click()
  const res = await created
  expect(res.status()).toBeLessThan(300)
  saveJson('req-quick.post-requests', await res.json())
  await expect(top(page).getByRole('button', { name: 'Requested', exact: true })).toBeVisible({ timeout: 15000 })
  await expect(top(page).getByRole('button', { name: 'Request', exact: true })).toHaveCount(0)
  const mine = await viewer.get('/api/v1/requests')
  saveJson('req-quick.get-requests', mine)
  expect(mine.items.some(isOpen(hit.id))).toBe(true)
  await evidence(page, 'req-quick')

  step('req-discover: Back leads to the search the page was opened from; the link #/discover/<id> opens the page with the request state, and Back leads to Home')
  const back = (p) => top(p).getByRole('button', { name: 'Back', exact: true }).click()
  await back(page)
  await expect(page).toHaveURL(/#\/search\?q=/)
  await evidence(page, 'req-discover.back')
  await page.goto(app(`/discover/${hit.id}`))
  await expect(top(page).getByRole('button', { name: 'Requested', exact: true })).toBeVisible({ timeout: 15000 })
  await expect(top(page).getByRole('button', { name: 'Request', exact: true })).toHaveCount(0)
  await evidence(page, 'req-discover')
  await back(page)
  await expect(page).toHaveURL(/#\/$/)

  step('req-cancel: Cancel Request in the "…" cancels the open request; the page offers Request again')
  await page.goto(app(`/discover/${hit.id}`))
  await expect(top(page).getByRole('button', { name: 'Requested', exact: true })).toBeVisible({ timeout: 15000 })
  const cancel = await entry(page, /^Cancel Request/)
  const [deleted] = await Promise.all([
    page.waitForResponse((r) => r.request().method() === 'DELETE' && /\/api\/v1\/requests\/[^/]+$/.test(r.url())),
    cancel.click(),
  ])
  expect(deleted.status()).toBeLessThan(300)
  saveJson('req-cancel.delete-request', await deleted.json().catch(() => null))
  await expect(top(page).getByRole('button', { name: 'Request', exact: true })).toBeVisible({ timeout: 15000 })
  expect((await viewer.get('/api/v1/requests')).items.some(isOpen(hit.id))).toBe(false)
  await evidence(page, 'req-cancel')
}
