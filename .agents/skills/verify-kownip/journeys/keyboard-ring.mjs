// Feature map: features/keyboard-ring.md. The keyboard focus ring shows only after an arrow key or Tab. A pointer
// opens a popup, Esc closes it, and focus goes back to the trigger by script: no ring may be drawn there.
// Run: node <skill>/bin/verify-kownip.mjs drive keyboard-ring            (use `launch --fresh`)
/** What focus adds to the focused element: an outline or a box-shadow that is gone after a blur. A glass edge is a
    shadow too, but it is there without focus, so only the difference counts. Reads the element and its ::after. */
function ringProbe() {
  const el = document.activeElement
  if (!el || el === document.body) return { focused: false }
  const look = () => [null, '::after', '::before'].map((pseudo) => {
    const cs = getComputedStyle(el, pseudo)
    return `${cs.outlineStyle} ${cs.outlineWidth} ${cs.outlineColor} | ${cs.boxShadow}`
  }).join(' || ')
  const withFocus = look()
  const what = `${el.tagName.toLowerCase()}${el.className ? '.' + String(el.className).trim().split(/\s+/).slice(0, 2).join('.') : ''} "${(el.getAttribute('aria-label') || el.textContent || '').trim().slice(0, 30)}"`
  const mode = document.documentElement.dataset.inputMode ?? 'pointer'
  el.blur()
  const ring = look() !== withFocus
  el.focus({ preventScroll: true })
  return { focused: true, what, mode, ring }
}

export default async function keyboardRing({ page, app, expect, step, evidence, saveJson }) {
  const seen = {}
  const settle = () => page.waitForTimeout(500) // the ring pulse is 300 ms: wait it out, then look
  /** Pointer opens `trigger`, Esc closes it, and the trigger gets focus back without a ring. */
  async function escapeKeepsRingOff(id, trigger, popup) {
    await page.mouse.move(5, 5)
    await trigger.click()
    await expect(popup).toBeVisible()
    await page.keyboard.press('Escape')
    await expect(popup).toBeHidden()
    await settle()
    const probe = await page.evaluate(ringProbe)
    seen[id] = probe
    step(`${id}: after Esc focus is on ${probe.what ?? 'nothing'}, mode ${probe.mode}, ring ${probe.ring}`)
    await evidence(page, id)
    expect(probe.mode ?? 'pointer', `${id}: Esc must not start keyboard mode`).toBe('pointer')
    expect(probe.ring, `${id}: no ring on ${probe.what}`).toBeFalsy()
  }

  await page.goto(app('/'))
  await expect(page.getByRole('button', { name: 'Account Menu' })).toBeVisible()

  step('kr-account-menu')
  await escapeKeepsRingOff('kr-account-menu', page.getByRole('button', { name: 'Account Menu' }), page.getByRole('menu'))

  step('kr-shortcuts')
  await escapeKeepsRingOff('kr-shortcuts', page.getByRole('button', { name: 'Keyboard Shortcuts' }), page.getByRole('dialog'))

  step('kr-title: Details opens the title page (a pointer click)')
  await page.getByRole('button', { name: 'Details' }).first().click()
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
  step('kr-title-dialog: the title heading opens the details dialog')
  await escapeKeepsRingOff('kr-title-dialog', page.getByRole('heading', { level: 1 }).getByRole('button'), page.getByRole('dialog'))
  step('kr-more-actions')
  await escapeKeepsRingOff('kr-more-actions', page.getByRole('button', { name: 'More Actions' }), page.getByRole('menu'))

  step('kr-controls: a navigation key still starts keyboard mode, and a pointer press ends it')
  await page.keyboard.press('ArrowDown')
  await settle()
  expect(await page.evaluate(() => document.documentElement.dataset.inputMode)).toBe('keyboard')
  await page.mouse.click(5, 5)
  expect(await page.evaluate(() => document.documentElement.dataset.inputMode)).toBeUndefined()
  await saveJson('keyboard-ring', seen)
}
