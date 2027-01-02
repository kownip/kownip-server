// Feature map: features/search-request.md. A title no library holds: its details window, the Request dialog, Request
// and the #/discover/<id> link. It writes one request, to the run's copy only (no indexers, no clients).
// Run: node <skill>/bin/verify-kownip.mjs drive search-request   (once per launch: a second run finds it requested)
const QUERY = 'Frieren'
const esc = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
/** An open request of the title, as the card counts one (openRequest in kow/apps/app/src/search/requests.ts). A
    cancelled request stays in the list. */
const isOpen = (id) => (r) => r.metadata_id === id && ['pending', 'wanted', 'grabbed'].includes(r.state)

export default async function searchRequest({ page, open, app, expect, step, evidence, saveJson, api }) {
  const viewer = await api('viewer')
  // The card's state line. It is a role="status", but a toast is one too and shows inside the dialog: the class tells
  // them apart (features/search-request.md, Gotchas).
  const stateOf = (dialog) => dialog.locator('.rqa-note p')

  step(`req-card: "${QUERY}" lists a title no library holds; it opens its request card`)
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
  const card = page.getByRole('dialog', { name: hit.title })
  await expect(card).toBeVisible()
  await expect(stateOf(card)).toHaveText(/joins your library as soon as it is found\.$/)
  await expect(card.getByRole('button', { name: /^Choose / })).toBeVisible()
  await expect(card.getByRole('button', { name: 'Request', exact: true })).toBeVisible()
  await expect(page).toHaveURL(/#\/search\?q=/)
  await evidence(page, 'req-card')

  step('req-options: as a viewer, Choose Quality opens the Request dialog with Library only; Cancel requests nothing')
  const heading = hit.kind === 'series' ? 'Request Series' : 'Request Movie'
  const cancelled = async (p, who) => {
    const list = await (await api(who)).get('/api/v1/requests')
    expect(list.items?.some(isOpen(hit.id)) ?? false).toBe(false)
  }
  await card.getByRole('button', { name: /^Choose / }).click()
  const dialog = page.getByRole('dialog', { name: heading })
  await expect(dialog).toBeVisible({ timeout: 15000 })
  await expect(dialog.getByText('Library', { exact: true })).toBeVisible()
  // The quality profile, the tags and More options need the `request_advanced` permission, which a viewer has not.
  await expect(dialog.getByRole('button', { name: /^More Options/ })).toHaveCount(0)
  await evidence(page, 'req-options.viewer')
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  await expect(card.getByRole('button', { name: 'Request', exact: true })).toBeVisible()
  await cancelled(page, 'viewer')

  step('req-options: as the admin (request_advanced), More options opens a second view; Done and Cancel go back')
  const admin = await open('admin')
  await admin.goto(app(`/discover/${hit.id}`))
  const adminCard = admin.getByRole('dialog', { name: hit.title })
  await adminCard.getByRole('button', { name: /^Choose / }).click()
  const adminDialog = admin.getByRole('dialog', { name: heading })
  await expect(adminDialog).toBeVisible({ timeout: 15000 })
  await adminDialog.getByRole('button', { name: /^More Options/ }).click()
  const more = admin.getByRole('dialog', { name: 'More Options' })
  await expect(more).toBeVisible()
  await evidence(admin, 'req-options.admin-more')
  await more.getByRole('button', { name: 'Done' }).click()
  await expect(adminDialog).toBeVisible()
  await adminDialog.getByRole('button', { name: 'Cancel' }).click()
  await expect(adminCard.getByRole('button', { name: 'Request', exact: true })).toBeVisible()
  await cancelled(admin, 'admin')
  await admin.close()

  step('req-quick: Request creates the request; the status shows its state')
  const created = page.waitForResponse((r) => r.url().endsWith('/api/v1/requests') && r.request().method() === 'POST')
  await card.getByRole('button', { name: 'Request', exact: true }).click()
  const res = await created
  expect(res.status()).toBeLessThan(300)
  saveJson('req-quick.post-requests', await res.json())
  await expect(card.getByRole('button', { name: 'Requested', exact: true })).toBeVisible({ timeout: 15000 })
  await expect(card.getByRole('button', { name: 'Request', exact: true })).toHaveCount(0)
  const mine = await viewer.get('/api/v1/requests')
  saveJson('req-quick.get-requests', mine)
  expect(mine.items.some(isOpen(hit.id))).toBe(true)
  await evidence(page, 'req-quick')

  step('req-discover: #/discover/<id> opens the card over the search page, with the request state; Close shows search')
  await page.goto(app(`/discover/${hit.id}`))
  const linked = page.getByRole('dialog', { name: hit.title })
  await expect(linked).toBeVisible()
  await expect(linked.getByRole('button', { name: 'Requested', exact: true })).toBeVisible({ timeout: 15000 })
  await expect(linked.getByRole('button', { name: 'Request', exact: true })).toHaveCount(0)
  await evidence(page, 'req-discover.card')
  await linked.getByRole('button', { name: 'Close' }).click()
  await expect(linked).toBeHidden()
  // Close goes back in the app's history, or to #/search when the link was the first page.
  await expect(page).toHaveURL(/#\/search/)
  await evidence(page, 'req-discover.closed')

  step('req-cancel: Cancel request on the card cancels the open request; the card offers Request again')
  await page.goto(app(`/discover/${hit.id}`))
  const again = page.getByRole('dialog', { name: hit.title })
  const [deleted] = await Promise.all([
    page.waitForResponse((r) => r.request().method() === 'DELETE' && /\/api\/v1\/requests\/[^/]+$/.test(r.url())),
    again.getByRole('button', { name: 'Cancel Request' }).click(),
  ])
  expect(deleted.status()).toBeLessThan(300)
  saveJson('req-cancel.delete-request', await deleted.json().catch(() => null))
  await expect(again.getByRole('button', { name: 'Request', exact: true })).toBeVisible({ timeout: 15000 })
  expect((await viewer.get('/api/v1/requests')).items.some(isOpen(hit.id))).toBe(false)
  await evidence(page, 'req-cancel')
}
