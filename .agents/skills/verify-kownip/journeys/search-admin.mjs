// Feature map: features/search-admin.md. The Server Settings filter of the Home search pane: an admin has it, a viewer has not.
// Run: node <skill>/bin/verify-kownip.mjs drive search-admin
const QUERY = 'users'

export default async function searchAdmin({ page, open, app, expect, step, evidence, saveJson }) {
  // The pane has no ARIA role (search-pane.md, Gotchas): it is found by its class. Its field has a unique placeholder.
  const pane = (p) => p.locator('.hm-finder')
  const openPane = async (p) => {
    // The one-time "/" tip covers the pane on a new profile. Mark it seen; search-pane checks the tip.
    await p.addInitScript(() => localStorage.setItem('kow.tip.slash', '1'))
    await p.goto(app('/'))
    await p.getByRole('toolbar', { name: 'Main' }).getByRole('button', { name: 'Search' }).click()
    await expect(pane(p)).toBeVisible()
    return pane(p).getByRole('group', { name: 'Filter results' })
  }

  step('sys-chip: a viewer has no Server Settings filter')
  const viewerChips = await openPane(page)
  await expect(viewerChips.getByRole('button', { name: 'Titles' })).toBeVisible()
  await expect(viewerChips.getByRole('button', { name: 'Server Settings' })).toHaveCount(0)
  await evidence(page, 'sys-chip.viewer')

  step('sys-chip: an admin has the Server Settings filter')
  const admin = await open('admin')
  const adminChips = await openPane(admin)
  await expect(adminChips.getByRole('button', { name: 'Server Settings' })).toBeVisible()

  step(`sys-hits: "${QUERY}" lists a Server Settings group whose count is the answer's (limit 5, as the pane asks)`)
  const answer = admin.waitForResponse((r) => r.url().includes('/api/v1/admin/search?') && r.url().includes(`q=${QUERY}`))
  await pane(admin).getByPlaceholder('Search titles, libraries, settings').fill(QUERY)
  const res = await answer
  expect(new URL(res.url()).searchParams.get('limit')).toBe('5')
  const body = await res.json()
  saveJson('sys-hits.admin-search', body)
  expect(body.items.length).toBeGreaterThan(0)
  await expect(pane(admin).locator('.hm-lab', { hasText: /^Server Settings/ })).toHaveText(new RegExp(`^Server Settings\\s*${body.items.length}$`))
  await evidence(admin, 'sys-hits.all')

  step('sys-open: under Server Settings, the first result opens its admin page')
  await adminChips.getByRole('button', { name: 'Server Settings' }).click()
  const first = body.items[0]
  const want = first.kind === 'page' ? first.id.replace(/^admin\.pages\./, '') : null
  const route = first.kind === 'user' ? `/admin/users/${first.id}` : first.kind === 'setting' ? '/admin/settings' : first.kind === 'file' ? '/admin/library'
    : first.kind === 'job' ? `/admin/jobs/${first.id}` : want === 'activity' || want === 'streams' ? '/admin/dashboard' : `/admin/${want}`
  step(`sys-open: first hit is ${first.kind} ${first.id}: expect #${route}`)
  await evidence(admin, 'sys-open.system-chip')
  // Under the Server Settings filter the pane lists only Server Settings hits, in the answer's order. A hit is a plain button (.hm-hit).
  const hit = pane(admin).locator('.hm-hit').first()
  await expect(hit).toContainText(first.title)
  await hit.click()
  await expect(admin).toHaveURL(new RegExp(`#${route.replace(/[/]/g, '\\/')}$`))
  await expect(pane(admin)).toBeHidden()
  // The admin portal is its own chunk: the first visit compiles it in Vite. Wait for its page.
  await expect(admin.getByRole('heading', { level: 1 }).first()).toBeVisible({ timeout: 30000 })
  await evidence(admin, 'sys-open.page')
}
