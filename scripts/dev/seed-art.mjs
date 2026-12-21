#!/usr/bin/env node
// Makes the base catalogue's images (seed/base/catalogue/images) that titles.json names and that do not exist yet:
// posters, backdrops and stills taken from the sample films and Pioneer One clips with ffmpeg, and simple gradient
// art for the made-up titles. A maintenance tool, run by hand when titles.json gains an image; the images are
// committed, so nothing else runs it.
//
//   node scripts/dev/seed-art.mjs --films DIR [--font FILE] [--force]
//
// DIR holds the films as seed-media.mjs caches them (download/, unpacked/; the cache itself works). Needs ffmpeg
// with libwebp and drawtext. Film stills keep the film's licence (seed/base/CREDITS.md).

import { spawnSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const here = path.dirname(fileURLToPath(import.meta.url))
const catalogue = path.resolve(here, '../../seed/base/catalogue')
const out = path.join(catalogue, 'images')

// Where each film image comes from: file under --films, and the second of the frame.
const FRAMES = {
  'big-buck-bunny-poster.webp': ['unpacked/big_buck_bunny_720p_h264.mov', 167],
  'big-buck-bunny-backdrop.webp': ['unpacked/big_buck_bunny_720p_h264.mov', 72],
  'sintel-poster.webp': ['unpacked/Sintel.2010.720p.mkv', 266],
  'sintel-backdrop.webp': ['unpacked/Sintel.2010.720p.mkv', 320],
  'tears-of-steel-poster.webp': ['download/tears_of_steel_720p.mov', 235],
  'tears-of-steel-backdrop.webp': ['download/tears_of_steel_720p.mov', 59],
  'elephants-dream-poster.webp': ['download/elephantsdream-720-h264-st-aac.mov', 40],
  'elephants-dream-backdrop.webp': ['download/elephantsdream-720-h264-st-aac.mov', 434],
  'pioneer-one-poster.webp': ['download/pioneer-one-s01e01-clip.mp4', 40],
  'pioneer-one-backdrop.webp': ['download/pioneer-one-s01e01-clip.mp4', 48],
  'pioneer-one-s01e01-still.webp': ['download/pioneer-one-s01e01-clip.mp4', 185],
  'pioneer-one-s01e02-still.webp': ['download/pioneer-one-s01e02-clip.mp4', 120],
  'pioneer-one-s01e03-still.webp': ['download/pioneer-one-s01e03-clip.mp4', 150],
  'pioneer-one-s01e04-still.webp': ['download/pioneer-one-s01e04-clip.mp4', 110],
  'pioneer-one-s01e05-still.webp': ['download/pioneer-one-s01e05-clip.mp4', 130],
  'pioneer-one-s01e06-still.webp': ['download/pioneer-one-s01e06-clip.mp4', 160],
}

// The output size and crop of each kind of image: posters 2:3, backdrops 16:9, stills 16:9 and small.
const SHAPES = {
  poster: { w: 500, h: 750 },
  backdrop: { w: 1280, h: 720 },
  still: { w: 480, h: 270 },
}

const args = process.argv.slice(2)
const opt = (name) => { const i = args.indexOf(name); return i >= 0 ? args[i + 1] : undefined }
const films = opt('--films')
const font = opt('--font') ?? '/System/Library/Fonts/Supplemental/Arial.ttf'
const force = args.includes('--force')
if (!films) { console.error('usage: seed-art.mjs --films DIR [--font FILE] [--force]'); process.exit(2) }

function ffmpeg(list) {
  const r = spawnSync('ffmpeg', ['-v', 'error', '-y', ...list], { encoding: 'utf8' })
  if (r.status !== 0) throw new Error(`ffmpeg ${list.join(' ')}:\n${r.stderr}`)
}

const shapeOf = (file) => (file.endsWith('-still.webp') ? 'still' : file.includes('-backdrop') ? 'backdrop' : 'poster')
// Fills the shape: scale so the frame covers it, then crop the middle.
const cover = ({ w, h }) => `scale=${w}:${h}:force_original_aspect_ratio=increase,crop=${w}:${h}`

function fromFilm(file, [source, second]) {
  const s = SHAPES[shapeOf(file)]
  ffmpeg(['-ss', String(second), '-i', path.join(films, source), '-frames:v', '1', '-vf', cover(s), '-c:v', 'libwebp', '-quality', '80', path.join(out, file)])
}

// Gradient art with a label: the title when it is short plain text, else the case name.
function art(file, title) {
  const s = SHAPES[shapeOf(file)]
  let seed = 0
  for (const c of file) seed = (seed * 31 + c.codePointAt(0)) >>> 0
  const label = /^[ -~]{1,28}$/.test(title.title) ? title.title : (title.case ?? title.title).replaceAll('-', ' ')
  const textfile = path.join(os.tmpdir(), `seed-art-${process.pid}.txt`)
  fs.writeFileSync(textfile, file.endsWith('-changed.webp') ? `${label} (changed)` : label)
  const size = Math.round(s.w / 14)
  ffmpeg([
    '-f', 'lavfi', '-i', `gradients=size=${s.w}x${s.h}:seed=${seed}:n=3:type=${seed % 3}`,
    '-frames:v', '1',
    '-vf', `drawtext=fontfile=${font}:textfile=${textfile}:fontsize=${size}:fontcolor=white:box=1:boxcolor=black@0.45:boxborderw=${Math.round(size / 3)}:x=(w-text_w)/2:y=h*0.72`,
    '-c:v', 'libwebp', '-quality', '75', path.join(out, file),
  ])
  fs.rmSync(textfile, { force: true })
}

fs.mkdirSync(out, { recursive: true })
const { titles } = JSON.parse(fs.readFileSync(path.join(catalogue, 'titles.json'), 'utf8'))
const files = new Map()
const slots = (images) => Object.values(images ?? {}).filter((v) => v?.file).map((v) => v.file)
for (const t of titles) {
  for (const f of [...slots(t.images), ...slots(t.changes_to?.images)]) files.set(f, t)
  for (const eps of Object.values(t.seasons ?? {})) for (const e of eps) if (e.still?.file) files.set(e.still.file, t)
}
for (const [file, title] of files) {
  if (!force && fs.existsSync(path.join(out, file))) continue
  if (FRAMES[file]) fromFilm(file, FRAMES[file])
  else if (title.id >= 990000000) art(file, title)
  else throw new Error(`${file}: a real title's image needs a frame in FRAMES`)
  console.log(`made ${file}  ${(fs.statSync(path.join(out, file)).size / 1024).toFixed(0)} KB`)
}
for (const f of fs.readdirSync(out)) if (!files.has(f)) console.log(`not named by titles.json: ${f}`)
