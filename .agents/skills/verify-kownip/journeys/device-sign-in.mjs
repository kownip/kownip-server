// Feature map: features/device-sign-in.md. A device with no keyboard starts a sign-in; its link only fills the code in;
// the viewer types its code in
// Preferences → Sign-in & security, sees the app and the device, and approves it; the device then gets the viewer's session.
// Run: node <skill>/bin/verify-kownip.mjs launch --fresh, then drive device-sign-in (and --phone)

export default async function deviceSignIn({ page, app, expect, step, evidence, saveJson, api, state, phone }) {
  const viewer = (await (await api('viewer')).get('/api/v1/auth/me')).username
  /** A call as the device: no cookie, no token. */
  const device = async (path, body) => {
    const res = await fetch(`${state.mossUrl}${path}`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) })
    return { status: res.status, body: await res.json() }
  }
  const name = phone ? 'Bedroom TV' : 'Living room TV'

  step('dsi-start: the device starts a sign-in and gets a secret and a six-digit code')
  const started = await device('/api/v1/auth/device-sign-in', { app_name: 'Infuse', app_version: '8.1', device_id: `tv-${Date.now()}`, device_name: name })
  saveJson('dsi-start', started)
  expect(started.status).toBe(201)
  expect(started.body.code).toMatch(/^\d{6}$/)
  const { secret, code } = started.body

  step('dsi-link: the page of the QR code has the code filled in, and nothing is approved')
  await page.goto(app(`/device/${code}`))
  await expect(page.getByRole('textbox', { name: 'Code' })).toHaveValue(code)
  await expect(page.getByRole('button', { name: 'Continue' })).toBeEnabled()
  await expect(page.getByRole('button', { name: 'Approve' })).toHaveCount(0)
  const linked = await device('/api/v1/auth/device-sign-in/poll', { secret })
  expect(linked.body.state).toBe('pending')
  await evidence(page, 'dsi-link')

  step('dsi-panel: Preferences → Sign-in & security has the Sign in a device panel')
  await page.goto(app('/preferences/security'))
  const field = page.getByRole('region', { name: 'Sign in a device' }).getByLabel('Code')
  await expect(field).toBeVisible()
  await field.scrollIntoViewIfNeeded()
  await evidence(page, 'dsi-panel', { fullPage: true })

  step('dsi-wrong: a code no device has shows the reason under the field')
  await field.fill(code === '000000' ? '000001' : '000000')
  await page.getByRole('button', { name: 'Continue' }).click()
  await expect(page.getByRole('alert')).toContainText('No device waits with this code.')
  await expect(field).toHaveAttribute('aria-invalid', 'true')
  await evidence(page, 'dsi-wrong')

  step('dsi-find: the right code shows the app and the device that ask')
  await field.fill(code)
  const [found] = await Promise.all([
    page.waitForResponse((r) => r.url().endsWith(`/api/v1/me/device-sign-in/${code}`)),
    page.getByRole('button', { name: 'Continue' }).click(),
  ])
  expect(found.status()).toBe(200)
  saveJson('dsi-find', await found.json())
  await expect(page.getByText('wants to sign in as you.')).toHaveText(`Infuse 8.1 on ${name} wants to sign in as you.`)
  await evidence(page, 'dsi-find')

  step('dsi-approve: Approve tells the user, and the device gets a session of the viewer')
  const [approved] = await Promise.all([
    page.waitForResponse((r) => r.url().endsWith(`/api/v1/me/device-sign-in/${code}/approve`)),
    page.getByRole('button', { name: 'Approve' }).click(),
  ])
  expect(approved.status()).toBe(200)
  await expect(page.getByText(`${name} can now sign in as you.`)).toBeVisible()
  await expect(field).toHaveValue('')
  await evidence(page, 'dsi-approve')
  const polled = await device('/api/v1/auth/device-sign-in/poll', { secret })
  expect(polled.status).toBe(200)
  expect(polled.body.state).toBe('approved')
  const redeemed = await device('/api/v1/auth/device-sign-in/redeem', { secret })
  expect(redeemed.status).toBe(200)
  expect(redeemed.body.user.username).toBe(viewer)
  const again = await device('/api/v1/auth/device-sign-in/redeem', { secret })
  expect(again.body.token).toBe(redeemed.body.token)
  saveJson('dsi-approve', { polled: polled.body, user: redeemed.body.user, same_token_on_retry: again.body.token === redeemed.body.token })
}
