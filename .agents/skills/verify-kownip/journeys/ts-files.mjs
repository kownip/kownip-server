// Feature map: features/ts-files.md. Transport stream files (.ts, .m2ts) play from the start, after a jump and to the end.
// Run: node <skill>/bin/verify-kownip.mjs drive ts-files (needs launch --fresh)
import { spawnSync } from 'node:child_process'
import { mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

const LENGTH = 60
const picture = ['-f', 'lavfi', '-i', `testsrc2=size=640x360:rate=24000/1001:duration=${LENGTH}`]
// Quiet: the browser plays it aloud.
const sound = ['-f', 'lavfi', '-i', `sine=frequency=440:sample_rate=48000:duration=${LENGTH}`, '-af', 'volume=0.02']
const h264 = ['-c:v', 'libx264', '-preset', 'ultrafast', '-pix_fmt', 'yuv420p', '-g', '72', '-bf', '2']

const FILMS = [
  // The clock of a transport stream starts again after 95,443.7 s: here 9 s into the file.
  { name: 'Wrapped Broadcast', ext: 'ts', args: [...h264, '-c:a', 'aac', '-output_ts_offset', '95433'], cut: 400_000 },
  { name: 'Camera Disc', ext: 'm2ts', args: [...h264, '-c:a', 'ac3'] },
  { name: 'New Broadcast', ext: 'ts', args: ['-c:v', 'libx265', '-preset', 'ultrafast', '-x265-params', 'log-level=error:keyint=72', '-c:a', 'ac3'] },
  { name: 'Old Broadcast', ext: 'ts', args: ['-c:v', 'mpeg2video', '-b:v', '2M', '-g', '24', '-bf', '2', '-c:a', 'mp2'] },
]
const DAMAGED = 'Damaged Broadcast'

export default async function tsFiles({ api, app, evidence, expect, page, saveJson, state, step }) {
  if (!state.fresh) throw new Error('ts-files makes its own films: launch --fresh')
  const admin = await api('admin')
  const films = (await admin.get('/api/v1/libraries')).items.find((l) => l.name === 'Films')
  const names = [...FILMS.map((f) => f.name), DAMAGED]
  const dir = (name) => join(state.root, 'films', `${name} (2019)`)
  const titles = async () => (await admin.get(`/api/v1/libraries/${films.id}/titles`)).items
  const scan = async (there) => {
    await admin.post(`/api/v1/libraries/${films.id}/scan`)
    for (let i = 0; ; i++) {
      const found = (await titles()).map((t) => t.title)
      if (names.every((name) => found.includes(name) === there)) return
      if (i > 200) throw new Error(`after the scan the library has ${found.join(', ')}`)
      await new Promise((done) => setTimeout(done, 300))
    }
  }

  step('ts-scan: make the films and scan them')
  try {
    for (const { name, ext, args, cut } of FILMS) {
      mkdirSync(dir(name), { recursive: true })
      const path = join(dir(name), `${name} (2019).${ext}`)
      const made = spawnSync('ffmpeg', ['-v', 'error', '-y', ...picture, ...sound, ...args, path], { encoding: 'utf8' })
      if (made.status !== 0) throw new Error(`ffmpeg could not make ${name}: ${made.error?.message ?? made.stderr}`)
      // A recording that began in the middle: no whole packet and no key frame at its start.
      if (cut) writeFileSync(path, readFileSync(path).subarray(cut + 77))
    }
    mkdirSync(dir(DAMAGED), { recursive: true })
    const noise = Buffer.alloc(188 * 5000, 0xa5)
    for (let at = 0; at < noise.length; at += 188) noise[at] = 0x47
    writeFileSync(join(dir(DAMAGED), `${DAMAGED} (2019).ts`), noise)
    await scan(true)

    const all = await titles()
    const id = (name) => all.find((t) => t.title === name).id
    for (const { name } of FILMS) await play(name, id(name))

    step('ts-damaged: a file with nothing to play says so')
    await page.goto(app(`/title/${id(DAMAGED)}`))
    await page.getByRole('button', { name: /^(Play|Resume|Continue)/ }).first().click()
    const error = page.getByRole('alert').first()
    await expect(error).toBeVisible({ timeout: 20_000 })
    step(`  the player says: ${(await error.innerText()).replaceAll('\n', ' | ')}`)
    await evidence(page, 'ts-damaged')
  } catch (error) {
    // Before the clean-up leaves the page.
    await evidence(page, 'ts-failed-here')
    throw error
  } finally {
    await page.goto(app('/'))
    for (const name of names) rmSync(dir(name), { recursive: true, force: true })
    await scan(false)
  }

  async function play(name, id) {
    const label = `ts-play-${name.toLowerCase().replaceAll(' ', '-')}`
    step(`${label}: start`)
    const streams = []
    const start = async (r) => {
      if (/\/api\/v1\/playback\//.test(r.url()) && r.request().method() === 'POST' && r.ok()) streams.push(await r.json().catch(() => null))
    }
    page.on('response', start)
    await page.goto(app(`/title/${id}`))
    await page.getByRole('button', { name: /^(Play|Resume|Continue)/ }).first().click()
    await expect(page).toHaveURL(/#\/watch\/[^/?]+/)
    const video = page.getByLabel('Player', { exact: true }).locator('video')
    const now = () => video.evaluate((v) => ({ at: v.currentTime, length: v.duration, width: v.videoWidth, frames: v.getVideoPlaybackQuality().totalVideoFrames, ended: v.ended }))
    /** The film shows new pictures from `from` on. */
    const runs = async (from) => {
      await expect.poll(async () => (await now()).at, { timeout: 30_000 }).toBeGreaterThan(from + 1)
      const { width, frames } = await now()
      expect(width).toBeGreaterThan(0)
      await expect.poll(async () => (await now()).frames).toBeGreaterThan(frames)
    }
    await runs(0)
    const { length } = await now()
    step(`  ${length.toFixed(2)} s long`)
    expect(length).toBeGreaterThan(LENGTH * 0.75)
    expect(length).toBeLessThan(LENGTH + 1)
    await evidence(page, `${label}-start`)

    step(`${label}: jump ahead, back, and play to the end`)
    for (const to of [35, 12]) {
      await video.evaluate((v, to) => { v.currentTime = to }, to)
      await runs(to)
      expect((await now()).at).toBeLessThan(to + 8)
    }
    await evidence(page, `${label}-jump`)
    await video.evaluate((v) => {
      v.addEventListener('ended', () => { window.tsEnded = v.currentTime }, { once: true })
      v.currentTime = v.duration - 3
    })
    await expect.poll(() => page.evaluate(() => window.tsEnded ?? 0), { timeout: 30_000 }).toBeGreaterThan(length - 0.5)
    // Leaving the player makes it the corner card, which stays when the film has ended.
    await page.goto(app('/'))
    const close = page.getByRole('button', { name: 'Close', exact: true })
    await close.click()
    await expect(close).toBeHidden()
    page.off('response', start)
    saveJson(label, streams)
  }
}
