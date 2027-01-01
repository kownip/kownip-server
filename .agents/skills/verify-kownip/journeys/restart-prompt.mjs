// Feature map: features/restart-prompt.md. A setting that applies after a restart shows a prompt on every admin page.
// Later hides it; Restart now restarts moss in place, waits for the new process and clears the prompt.
// Run: node <skill>/bin/verify-kownip.mjs launch --fresh, then drive restart-prompt (and --phone)
const SETTING = 'KOWNIP_METADATA_LANGUAGE'

export default async function restartPrompt({ open, app, expect, step, evidence, saveJson, api, phone }) {
  const admin = await api()
  const startedAt = async () => (await admin.get('/api/v1/admin/dashboard?jobs=0&activity=0&watching=0')).server.started_at
  const page = await open('admin', { phone })

  step('rp-none: with nothing saved, no admin page asks for a restart')
  await page.goto(app('/admin/dashboard'))
  await expect(page.getByRole('heading', { name: 'Dashboard' })).toBeVisible()
  await expect(page.getByText(/a restart to apply/)).toHaveCount(0)

  step('rp-set: a start-up setting is saved; moss says it needs a restart and that it can restart')
  const before = await startedAt()
  await admin.patch('/api/v1/admin/config', { [SETTING]: 'fr-FR' })
  const config = await admin.get('/api/v1/admin/config')
  saveJson('rp-set', { can_restart: config.can_restart, row: config.items.find((i) => i.key === SETTING) })
  expect(config.can_restart).toBe(true)
  expect(config.items.find((i) => i.key === SETTING).restart_required).toBe(true)

  step('rp-prompt: the prompt shows on a page that is not the settings page')
  // The setting was saved over the API, not in this page, so the page reads the settings again: a reload.
  await page.goto(app('/admin/jobs'))
  await page.reload()
  const prompt = page.getByRole('status').filter({ hasText: 'a restart to apply' })
  await expect(prompt).toHaveText(/1 setting needs a restart to apply\./)
  await expect(prompt.getByRole('button', { name: 'Restart Now' })).toBeVisible()
  await evidence(page, 'rp-prompt')

  step('rp-later: Later hides it on this and the next page, and it comes back after a reload')
  await prompt.getByRole('button', { name: 'Later' }).click()
  await expect(page.getByText(/a restart to apply/)).toHaveCount(0)
  await page.goto(app('/admin/dashboard'))
  await expect(page.getByText(/a restart to apply/)).toHaveCount(0)
  await evidence(page, 'rp-later')
  await page.reload()
  await expect(page.getByText('1 setting needs a restart to apply.')).toBeVisible()

  step('rp-restart: Restart now shows the progress, then the new process answers and the prompt is gone')
  await page.getByRole('button', { name: 'Restart Now' }).click()
  await expect(page.getByText('Restarting the server…').first()).toBeVisible()
  await evidence(page, 'rp-restarting')
  await expect(page.getByText('The server restarted')).toBeVisible({ timeout: 90_000 })
  await expect(page.getByText(/a restart to apply/)).toHaveCount(0)
  await evidence(page, 'rp-restarted')

  step('rp-after: moss runs a new process, and the setting is in effect with no restart pending')
  const after = await startedAt()
  const again = await admin.get('/api/v1/admin/config')
  saveJson('rp-after', { before, after, row: again.items.find((i) => i.key === SETTING) })
  expect(after).not.toBe(before)
  expect(again.items.find((i) => i.key === SETTING).restart_required).toBe(false)
}
