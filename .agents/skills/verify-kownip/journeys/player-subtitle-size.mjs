// Feature map: features/player-subtitle-size.md. ASS cues in the viewer's style keep their size and place against the
// picture when the window changes shape.
// Run: node <skill>/bin/verify-kownip.mjs drive player-subtitle-size
const SERIES = /JUJUTSU KAISEN/i
const QUERY = 'jujutsu'
// The menu shows the format as a tag beside the language (`.pm-opt-badge`), not in brackets.
const LANGUAGE = /^English$/
const FORMAT = /^ASS$/
// Width x height, and a label. The tall and the very wide windows put bars around the 16:9 picture.
const WINDOWS = [[1280, 720, 'wide'], [700, 1100, 'tall'], [1500, 500, 'very-wide'], [1280, 720, 'wide-again']]

export default async function playerSubtitleSize({ page, app, expect, step, evidence, saveJson }) {
  step('sub-size-play: open the series and play its first episode')
  await page.setViewportSize({ width: 1280, height: 720 })
  await page.goto(app(`/search?q=${encodeURIComponent(QUERY)}`))
  await page.getByRole('region', { name: 'In Your Library', exact: true }).getByRole('button', { name: SERIES }).first().click()
  // A search hit opens its details dialog; the Open link goes to the title page (since 8340a2bc).
  await page.getByRole('dialog').getByRole('link', { name: 'Open', exact: true }).click()
  await expect(page).toHaveURL(/#\/title\/[^/?]+/)
  await page.getByRole('button', { name: /^(Play|Resume|Continue)/ }).first().click()
  await expect(page).toHaveURL(/#\/watch\/[^/?]+/)
  const player = page.getByLabel('Player', { exact: true })
  await expect(player).not.toHaveAttribute('data-boot', /.*/, { timeout: 60_000 })
  await expect(player).not.toHaveAttribute('data-opening', /.*/, { timeout: 30_000 })

  step('sub-size-track: pick the English ASS track in Playback settings')
  await page.mouse.move(640, 360)
  await page.getByRole('button', { name: 'Playback Settings' }).first().click()
  await page.getByRole('tab', { name: 'Subtitles' }).click()
  const options = page.getByRole('tabpanel', { name: 'Subtitles' }).getByRole('menuitemradio')
  saveJson('sub-size-track.options', await options.allInnerTexts())
  await evidence(page, 'sub-size-track')
  // Picking an option closes the menu. Escape would ask to close the player.
  await options.filter({ has: page.locator('.pm-opt-label', { hasText: LANGUAGE }) }).filter({ has: page.locator('.pm-opt-badge', { hasText: FORMAT }) }).first().click()

  step('sub-size-cue: wait for a cue in the viewer\'s style, then pause on it')
  const cue = player.locator('.kow-subtitle').first()
  await expect(cue).toBeVisible({ timeout: 120_000 })
  await player.locator('video').evaluate((v) => v.pause())
  await page.mouse.move(5, 5)
  await expect(cue).toBeVisible()

  // The picture's box inside the `object-fit: contain` video, the cue layer's box, and the cue's font size.
  const measure = () => page.evaluate(() => {
    const v = document.querySelector('.pl-video')
    const vr = v.getBoundingClientRect()
    const s = Math.min(vr.width / v.videoWidth, vr.height / v.videoHeight)
    const pic = { x: vr.x + (vr.width - v.videoWidth * s) / 2, y: vr.y + (vr.height - v.videoHeight * s) / 2, w: v.videoWidth * s, h: v.videoHeight * s }
    const lr = document.querySelector('.pl-subs').getBoundingClientRect()
    const c = document.querySelector('.kow-subtitle')
    const fontPx = parseFloat(getComputedStyle(c).fontSize)
    return { viewport: [innerWidth, innerHeight], picture: pic, layer: { x: lr.x, y: lr.y, w: lr.width, h: lr.height }, fontPx, fontOverPicture: fontPx / pic.h, text: c.innerText }
  })

  const results = []
  for (const [w, h, label] of WINDOWS) {
    step(`sub-size-window: ${label} ${w}x${h}`)
    await page.setViewportSize({ width: w, height: h })
    // The layer follows a ResizeObserver; wait until it sits on the picture.
    await expect.poll(async () => { const m = await measure(); return Math.abs(m.layer.h - m.picture.h) <= 1 && Math.abs(m.layer.w - m.picture.w) <= 1 }).toBe(true)
    results.push({ label, ...(await measure()) })
    await evidence(page, `sub-size-${label}`)
  }
  saveJson('sub-size-window.measurements', results)

  const ratios = results.map((r) => r.fontOverPicture)
  const spread = Math.max(...ratios) / Math.min(...ratios)
  step(`sub-size-window: font / picture height ${ratios.map((r) => r.toFixed(4)).join(', ')}, spread ${spread.toFixed(3)}`)
  expect(spread, 'the cue keeps its size against the picture').toBeLessThanOrEqual(1.02)
  for (const r of results) {
    expect(Math.abs(r.layer.x - r.picture.x), `layer on the picture at ${r.label}`).toBeLessThanOrEqual(1)
    expect(Math.abs(r.layer.y - r.picture.y), `layer on the picture at ${r.label}`).toBeLessThanOrEqual(1)
  }
}
