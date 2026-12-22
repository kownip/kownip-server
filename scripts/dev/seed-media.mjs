#!/usr/bin/env node
// Fetches, checks and generates the base seed's sample media (seed/base/media.toml) and lays it out as a library
// tree in moss's naming. See seed/base/README.md.
//
//   node scripts/dev/seed-media.mjs fetch  [--set lite|full] [--dest DIR]   download, check, unpack, generate, link
//   node scripts/dev/seed-media.mjs verify [--set lite|full] [--dest DIR]   re-check every file of the set; changes no file, no network
//   node scripts/dev/seed-media.mjs tree   [--set lite|full] [--dest DIR]   rebuild the library tree, no network
//   node scripts/dev/seed-media.mjs path   [--dest DIR]                     print the library folder (${SEED_MEDIA})
//
// The cache is <main checkout>/.seed-cache (found with `git rev-parse --git-common-dir`, so every worktree shares
// one copy); KOWNIP_SEED_MEDIA_CACHE or --dest DIR (for a host with no checkout) replace it. Node 22, no packages;
// generated media needs ffmpeg and ffprobe with libx264.

import { spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import fs from 'node:fs'
import fsp from 'node:fs/promises'
import path from 'node:path'
import { Readable, Transform } from 'node:stream'
import { pipeline } from 'node:stream/promises'
import { fileURLToPath } from 'node:url'
import zlib from 'node:zlib'

import { parseToml } from './seed-media-toml.mjs'

const here = path.dirname(fileURLToPath(import.meta.url))
export const BASE = path.resolve(here, '../../seed/base')

// ---------------------------------------------------------------------------------------------------------------
// Manifest and catalogue

export function loadManifest(file = path.join(BASE, 'media.toml')) {
  return parseToml(fs.readFileSync(file, 'utf8'))
}

export function loadCatalogue(file = path.join(BASE, 'catalogue', 'titles.json')) {
  return JSON.parse(fs.readFileSync(file, 'utf8'))
}

const expand = (template, vars) => template.replace(/\{(\w+)\}/g, (whole, name) => {
  if (vars[name] === undefined) throw new Error(`mirror ${template}: no {${name}} for this entry`)
  return vars[name]
})

const inSet = (entrySet, set) => set === 'full' || entrySet === set

function record(catalogue, kind, id) {
  const tmdbKind = kind === 'show' ? 'tv' : 'movie'
  const t = catalogue.titles.find((x) => x.id === id && x.kind === tmdbKind)
  if (!t) throw new Error(`catalogue has no ${tmdbKind} ${id}`)
  return t
}

const yearOf = (date) => (/^\d{4}/.test(date ?? '') ? Number(date.slice(0, 4)) : 0)

// ---------------------------------------------------------------------------------------------------------------
// moss's default naming (crates/release/src/naming, Sonarr and Radarr rules) for the names the seed uses: movie
// folder `{Movie Title} ({Release Year})`, movie file the same (no quality is known, and an unknown quality renders
// nothing), series folder `{Series Title}`, season folder `Season {season}` (season 0 is `Specials`), episode file
// `{Series Title} - S{season:00}E{episode:00} - {Episode Title}`, multi-episode style prefixed range (`S01E01-E02`),
// sidecar subtitles `<video name>.<lang>.srt`.

const BAD = [['\\', '+'], ['/', '+'], ['<', ''], ['>', ''], ['?', '!'], ['*', '-'], ['|', ''], ['"', '']]

// `clean_file_name` with the defaults (replace illegal characters, colon "smart").
export function cleanFileName(name) {
  let r = name.replaceAll(': ', ' - ').replaceAll(':', '-')
  for (const [bad, good] of BAD) r = r.replaceAll(bad, good)
  return r.replace(/^[ .]+/, '').replace(/ +$/, '')
}

const collapseSeparators = (s) => s.replace(/([- ._])\1+/g, '$1')
const replaceReserved = (s) => s.replace(/^(?:aux|com[1-9]|con|lpt[1-9]|nul|prn)\./i, (m) => m.replace('.', '_'))
// `finish_segment` (file names) and `clean_folder_name` (folders).
const finishFile = (s) => replaceReserved(collapseSeparators(s).replace(/[- ._]+$/, ''))
const finishFolder = (s) => replaceReserved(collapseSeparators(s).replace(/^[ .]+|[ .]+$/g, ''))
// A token value: trimmed, then cleaned.
const token = (v) => cleanFileName(String(v).trim())

// A movie's folder and file name (no extension). A movie with no year has neither parentheses nor year: moss's
// pattern would leave `Title ()`, which nobody names a folder.
export function movieName(title, year) {
  const base = year ? `${token(title)} (${year})` : token(title)
  return { folder: finishFolder(base), file: finishFile(base) }
}

export const seriesFolder = (title) => finishFolder(token(title))
export const seasonFolder = (season) => (season === 0 ? 'Specials' : `Season ${season}`)

// Sonarr's episode titles for one file: trailing ` .?` dropped; for several episodes, a part number `(1)` dropped
// and repeats removed, joined with ` + `.
function episodeTitle(titles) {
  const trim = (t) => t.replace(/[ .?]+$/, '')
  if (titles.length === 1) return trim(titles[0])
  const parts = []
  for (const t of titles) {
    const p = trim(t).replace(/\s*\(\d+\)$/, '').trim()
    if (!parts.includes(p)) parts.push(p)
  }
  return parts.join(' + ')
}

const pad = (n, w) => String(n).padStart(w, '0')

// An episode file's name (no extension) for the episodes `eps` ({season, number, name, absolute}) of one file.
export function episodeName(series, eps, { absolute = false } = {}) {
  const title = token(episodeTitle(eps.map((e) => e.name)))
  let number
  if (absolute) {
    number = eps.map((e) => pad(e.absolute, 3)).join('-')
  } else {
    number = `S${pad(eps[0].season, 2)}E${pad(eps[0].number, 2)}`
    if (eps.length > 1) number += `-E${pad(eps[eps.length - 1].number, 2)}`
  }
  return finishFile(title ? `${token(series)} - ${number} - ${title}` : `${token(series)} - ${number}`)
}

// ---------------------------------------------------------------------------------------------------------------
// The plan: what a set needs, as downloads, unpacks, rebuilds, generated files and library links.

export function plan(manifest, catalogue, set) {
  if (set !== 'lite' && set !== 'full') throw new Error(`unknown set ${set}: lite or full`)
  const downloads = []
  const unpacks = []
  const generated = []
  const links = [] // { rel: path in the library, from: { kind, file } }
  const mirrors = manifest.mirrors ?? []

  for (const film of manifest.film ?? []) {
    if (!inSet(film.set, set)) continue
    const file = path.posix.basename(film.path)
    const urls = (film.mirrors ?? mirrors).map((m) => expand(m, { path: film.path, file }))
    downloads.push({ file, size: film.size, sha256: film.sha256, urls })
    let video = { kind: 'download', file }
    if (film.unpacks_to) {
      unpacks.push({ zip: file, ...film.unpacks_to })
      video = { kind: 'unpacked', file: film.unpacks_to.file }
    }
    const name = movieName(film.title, film.year)
    const ext = path.posix.extname(video.file)
    links.push({ rel: `Movies/${name.folder}/${name.file}${ext}`, from: video })
    for (const sub of film.subtitles ?? []) {
      const subFile = path.posix.basename(sub.path)
      const subUrls = (sub.mirrors ?? film.mirrors ?? mirrors).map((m) => expand(m, { path: sub.path, file: subFile }))
      downloads.push({ file: subFile, size: sub.size, sha256: sub.sha256, urls: subUrls })
      links.push({ rel: `Movies/${name.folder}/${name.file}.${sub.lang}${path.posix.extname(subFile)}`, from: { kind: 'download', file: subFile } })
    }
  }

  for (const show of manifest.show ?? []) {
    if (!inSet(show.set, set)) continue
    const rec = record(catalogue, 'show', show.tmdb)
    for (const ep of show.episode ?? []) {
      const urls = (show.mirrors ?? mirrors).map((m) => expand(m, { file: ep.file }))
      const rebuild = show.rebuild_from && {
        source: { file: ep.source, size: ep.source_size, sha1: ep.source_sha1, urls: [expand(show.rebuild_from, { source: ep.source })] },
        cut_s: ep.cut_s,
        duration_s: ep.duration_s,
        streams: show.streams,
      }
      downloads.push({ file: ep.file, size: ep.size, sha256: ep.sha256, urls, rebuild })
      const e = episodeOf(rec, ep.season, ep.episode)
      const rel = `Shows/${seriesFolder(rec.title)}/${seasonFolder(ep.season)}/${episodeName(rec.title, [e])}${path.posix.extname(ep.file)}`
      links.push({ rel, from: { kind: 'download', file: ep.file } })
    }
  }

  const g = manifest.generated ?? {}
  for (const [index, entry] of (g.title ?? []).entries()) {
    const base = {
      source: entry.source, seconds: entry.seconds, container: entry.container ?? 'mkv',
      width: g.width, height: g.height, fps: g.fps, tone: 220 + 20 * index,
    }
    if (entry.kind === 'movie') {
      const rec = entry.tmdb ? record(catalogue, 'movie', entry.tmdb) : { title: entry.title, date: entry.year ? `${entry.year}` : '' }
      const name = movieName(rec.title, yearOf(rec.date))
      const file = `${entry.id}/${entry.id}.${base.container}`
      generated.push({ file, ...base })
      links.push({ rel: `Movies/${name.folder}/${name.file}.${base.container}`, from: { kind: 'generated', file } })
      continue
    }
    if (entry.kind !== 'show') throw new Error(`generated ${entry.id}: kind is movie or show`)
    const rec = record(catalogue, 'show', entry.tmdb)
    const groups = entry.files === 'all'
      ? Object.keys(rec.seasons).map(Number).sort((a, b) => a - b)
        .flatMap((s) => rec.seasons[s].map((e) => [episodeOf(rec, s, e.number)]))
      : entry.files.map((label) => {
        const m = /^S(\d+)E(\d+)(?:-E(\d+))?$/.exec(label)
        if (!m) throw new Error(`generated ${entry.id}: bad file ${label}`)
        const [s, first, last] = [Number(m[1]), Number(m[2]), Number(m[3] ?? m[2])]
        const eps = []
        for (let n = first; n <= last; n++) eps.push(episodeOf(rec, s, n))
        return eps
      })
    for (const [i, eps] of groups.entries()) {
      const label = `s${pad(eps[0].season, 2)}e${eps.map((e) => pad(e.number, 2)).join('-e')}`
      const file = `${entry.id}/${label}.${base.container}`
      generated.push({ file, ...base, tone: base.tone + 5 * i })
      const name = episodeName(rec.title, eps, { absolute: entry.naming === 'absolute' })
      links.push({ rel: `Shows/${seriesFolder(rec.title)}/${seasonFolder(eps[0].season)}/${name}.${base.container}`, from: { kind: 'generated', file } })
    }
  }

  const seen = new Map()
  for (const l of links) {
    const key = l.rel.normalize('NFC').toLowerCase() // the same name on a case- or normalisation-insensitive disk
    if (seen.has(key)) throw new Error(`two files want the library path ${l.rel}`)
    seen.set(key, l)
  }
  return { downloads, unpacks, generated, links }
}

function episodeOf(rec, season, number) {
  const e = rec.seasons?.[season]?.find((x) => x.number === number)
  if (!e) throw new Error(`catalogue ${rec.title} has no S${pad(season, 2)}E${pad(number, 2)}`)
  return { season, number, name: e.name ?? '', absolute: e.absolute }
}

// ---------------------------------------------------------------------------------------------------------------
// The cache

// The cache folder: --dest, else KOWNIP_SEED_MEDIA_CACHE, else .seed-cache in the main checkout of the git repo
// that holds `cwd` (a worktree resolves to its main checkout).
export function resolveCache({ dest, env = process.env, cwd = here } = {}) {
  if (dest) return path.resolve(dest)
  if (env.KOWNIP_SEED_MEDIA_CACHE) return path.resolve(env.KOWNIP_SEED_MEDIA_CACHE)
  const r = spawnSync('git', ['rev-parse', '--path-format=absolute', '--git-common-dir'], { cwd, encoding: 'utf8' })
  if (r.status !== 0) {
    throw new Error(`cannot find the main checkout from ${cwd} (git rev-parse --git-common-dir failed); use --dest DIR or KOWNIP_SEED_MEDIA_CACHE`)
  }
  return path.join(path.dirname(r.stdout.trim()), '.seed-cache')
}

// A record of the files that passed their check, so a later run trusts them without hashing again while their
// size, inode and mtime are unchanged. Only a file that passed is ever recorded.
class State {
  constructor(cache) {
    this.file = path.join(cache, 'state.json')
    try { this.entries = JSON.parse(fs.readFileSync(this.file, 'utf8')) } catch { this.entries = {} }
  }

  key(file) { return path.relative(path.dirname(this.file), file) }

  async trusted(file, check) {
    const e = this.entries[this.key(file)]
    if (!e || e.check !== check) return false
    const st = await fsp.stat(file).catch(() => null)
    return !!st && st.size === e.size && st.ino === e.ino && st.mtimeMs === e.mtimeMs
  }

  async mark(file, check) {
    const st = await fsp.stat(file)
    this.entries[this.key(file)] = { check, size: st.size, ino: st.ino, mtimeMs: st.mtimeMs }
    await this.save()
  }

  async save() {
    const tmp = `${this.file}.tmp`
    await fsp.writeFile(tmp, JSON.stringify(this.entries, null, 1))
    await fsp.rename(tmp, this.file)
  }

  forget(file) { delete this.entries[this.key(file)] }
}

// One run at a time per cache: worktrees share it.
function lock(cache) {
  const file = path.join(cache, '.lock')
  for (;;) {
    try {
      fs.writeFileSync(file, String(process.pid), { flag: 'wx' })
      return () => fs.rmSync(file, { force: true })
    } catch (e) {
      if (e.code !== 'EEXIST') throw e
      const pid = Number(fs.readFileSync(file, 'utf8'))
      let alive = false
      try { process.kill(pid, 0); alive = true } catch (k) { alive = k.code === 'EPERM' }
      if (alive && pid !== process.pid) throw new Error(`another seed-media run (pid ${pid}) is using ${cache}`)
      fs.rmSync(file, { force: true })
    }
  }
}

async function hashFile(file, algorithm) {
  const h = createHash(algorithm)
  await pipeline(fs.createReadStream(file), h)
  return h.digest('hex')
}

// Why `file` is not the pinned bytes, or null when it is.
async function checkBytes(file, { size, sha256, sha1 }) {
  const st = await fsp.stat(file).catch(() => null)
  if (!st) return 'missing'
  if (st.size !== size) return `size ${st.size}, expected ${size}`
  if (sha256 && (await hashFile(file, 'sha256')) !== sha256) return 'sha256 does not match'
  if (sha1 && (await hashFile(file, 'sha1')) !== sha1) return 'sha1 does not match'
  return null
}

// ---------------------------------------------------------------------------------------------------------------
// Downloads

const mb = (n) => `${(n / 1e6).toFixed(1)} MB`
const IDLE_MS = 60_000

// Fetches `url` into `partial`, resuming from what `partial` already holds unless `fresh`. Never writes more than
// `size` bytes. Returns { resumed } or { why }.
async function getInto(url, partial, size, { fresh, fetchImpl, progress, signal }) {
  let have = fresh ? 0 : (await fsp.stat(partial).catch(() => ({ size: 0 }))).size
  if (have > size) { await fsp.rm(partial, { force: true }); have = 0 }
  if (have === size) return { resumed: true }
  const controller = new AbortController()
  let idle = setTimeout(() => controller.abort(new Error('no data for 60 s')), IDLE_MS)
  try {
    let res
    try {
      res = await fetchImpl(url, { headers: have > 0 ? { range: `bytes=${have}-` } : {}, signal: signal ? AbortSignal.any([controller.signal, signal]) : controller.signal })
    } catch (e) {
      return { why: e.cause?.code ?? e.cause?.message ?? e.message }
    }
    if (res.status === 416 && have > 0) {
      await res.body?.cancel()
      clearTimeout(idle)
      return getInto(url, partial, size, { fresh: true, fetchImpl, progress, signal })
    }
    if (res.status === 206) {
      const m = /^bytes (\d+)-(\d+)\/(\d+|\*)$/.exec(res.headers.get('content-range') ?? '')
      if (!m || Number(m[1]) !== have) { await res.body?.cancel(); return { why: `bad Content-Range ${res.headers.get('content-range')}` } }
      if (m[3] !== '*' && Number(m[3]) !== size) { await res.body?.cancel(); return { why: `size ${m[3]}, expected ${size}` } }
    } else if (res.status === 200) {
      have = 0
      const length = res.headers.get('content-length')
      if (length !== null && Number(length) !== size) { await res.body?.cancel(); return { why: `size ${length}, expected ${size}` } }
    } else {
      await res.body?.cancel()
      return { why: `HTTP ${res.status}` }
    }
    let got = have
    const guard = new Transform({
      transform(chunk, _enc, done) {
        clearTimeout(idle)
        idle = setTimeout(() => controller.abort(new Error('no data for 60 s')), IDLE_MS)
        got += chunk.length
        if (got > size) return done(new Error(`more than ${size} bytes`))
        progress(got)
        done(null, chunk)
      },
    })
    try {
      await pipeline(Readable.fromWeb(res.body), guard, fs.createWriteStream(partial, { flags: have > 0 ? 'a' : 'w' }))
    } catch (e) {
      return { why: e.cause?.code ?? e.message }
    }
    if (got !== size) return { why: `ended after ${got} of ${size} bytes` }
    return { resumed: have > 0 }
  } finally {
    clearTimeout(idle)
  }
}

// Gets `item` ({file, size, sha256|sha1, urls}) into `dir`, trying each mirror in order. A file that fails its
// check is deleted and never used; when every mirror fails the error names each URL and why.
async function download(item, dir, ctx) {
  const final = path.join(dir, item.file)
  const check = item.sha256 ? 'sha256' : 'sha1'
  if (await ctx.state.trusted(final, check)) return { cached: true }
  if (fs.existsSync(final)) {
    const why = await checkBytes(final, item)
    if (!why) { await ctx.state.mark(final, check); return { cached: true } }
    ctx.log(`bad    ${item.file}: ${why}; deleted`)
    await fsp.rm(final, { force: true })
  }
  const partial = `${final}.partial`
  const failures = []
  for (const url of item.urls) {
    const host = new URL(url).host
    for (let fresh = false; ; fresh = true) {
      const progress = ctx.progress(item.file, item.size, host)
      const got = await getInto(url, partial, item.size, { fresh, fetchImpl: ctx.fetch, progress, signal: ctx.signal })
      progress.end()
      ctx.signal?.throwIfAborted() // what is in the .partial file is kept: the next run goes on from it
      if (got.why) { failures.push(`${url}: ${got.why}`); break }
      const why = await checkBytes(partial, item)
      if (!why) {
        await fsp.rename(partial, final)
        await ctx.state.mark(final, check)
        ctx.log(`ok     ${item.file}  ${mb(item.size)}  from ${host}`)
        return { cached: false }
      }
      await fsp.rm(partial, { force: true })
      // Bytes kept from an earlier run may be what failed: this mirror gets one more try from the first byte.
      if (got.resumed && !fresh) continue
      failures.push(`${url}: ${why}`)
      break
    }
  }
  throw new MirrorsFailed(item.file, failures)
}

export class MirrorsFailed extends Error {
  constructor(file, failures) {
    super(`${file}: every mirror failed\n${failures.map((f) => `  ${f}`).join('\n')}`)
    this.failures = failures
  }
}

// ---------------------------------------------------------------------------------------------------------------
// Zips: the central directory names the entry; its data is stored or deflated. No zip64 (every zip here is < 4 GB).

async function zipEntry(zip, name) {
  const fh = await fsp.open(zip)
  try {
    const { size } = await fh.stat()
    const tailLength = Math.min(size, 65557)
    const tail = Buffer.alloc(tailLength)
    await fh.read(tail, 0, tailLength, size - tailLength)
    const eocd = tail.lastIndexOf(Buffer.from([0x50, 0x4b, 0x05, 0x06]))
    if (eocd < 0) throw new Error(`${zip}: not a zip`)
    const count = tail.readUInt16LE(eocd + 10)
    const dirSize = tail.readUInt32LE(eocd + 12)
    const dirOffset = tail.readUInt32LE(eocd + 16)
    const dir = Buffer.alloc(dirSize)
    await fh.read(dir, 0, dirSize, dirOffset)
    for (let p = 0, i = 0; i < count; i++) {
      if (dir.readUInt32LE(p) !== 0x02014b50) throw new Error(`${zip}: bad central directory`)
      const method = dir.readUInt16LE(p + 10)
      const compressed = dir.readUInt32LE(p + 20)
      const nameLength = dir.readUInt16LE(p + 28)
      const extra = dir.readUInt16LE(p + 30)
      const comment = dir.readUInt16LE(p + 32)
      const local = dir.readUInt32LE(p + 42)
      const entry = dir.toString('utf8', p + 46, p + 46 + nameLength)
      p += 46 + nameLength + extra + comment
      if (path.posix.basename(entry) !== name) continue
      const header = Buffer.alloc(30)
      await fh.read(header, 0, 30, local)
      if (header.readUInt32LE(0) !== 0x04034b50) throw new Error(`${zip}: bad local header for ${entry}`)
      const start = local + 30 + header.readUInt16LE(26) + header.readUInt16LE(28)
      if (method !== 0 && method !== 8) throw new Error(`${zip}: ${entry} uses compression method ${method}`)
      return { start, end: start + compressed - 1, method }
    }
    throw new Error(`${zip} holds no ${name}`)
  } finally {
    await fh.close()
  }
}

async function unpack(item, ctx) {
  const final = path.join(ctx.cache, 'unpacked', item.file)
  if (await ctx.state.trusted(final, 'sha256')) return
  if (fs.existsSync(final)) {
    const why = await checkBytes(final, item)
    if (!why) { await ctx.state.mark(final, 'sha256'); return }
    ctx.log(`bad    unpacked/${item.file}: ${why}; deleted`)
    await fsp.rm(final, { force: true })
  }
  await fsp.mkdir(path.dirname(final), { recursive: true })
  const zip = path.join(ctx.cache, 'download', item.zip)
  const { start, end, method } = await zipEntry(zip, item.file)
  const partial = `${final}.partial`
  const stages = [fs.createReadStream(zip, { start, end })]
  if (method === 8) stages.push(zlib.createInflateRaw())
  await pipeline(...stages, fs.createWriteStream(partial))
  const why = await checkBytes(partial, item)
  if (why) {
    await fsp.rm(partial, { force: true })
    throw new Error(`unpacking ${item.zip}: ${item.file} ${why}`)
  }
  await fsp.rename(partial, final)
  await ctx.state.mark(final, 'sha256')
  ctx.log(`ok     unpacked/${item.file}  ${mb(item.size)}`)
}

// ---------------------------------------------------------------------------------------------------------------
// ffmpeg: generated clips and rebuilt Pioneer One clips, both checked with ffprobe

const found = new Set()
function tool(name) {
  if (found.has(name)) return name
  const r = spawnSync(name, ['-version'], { encoding: 'utf8' })
  if (r.error || r.status !== 0) throw new Error(`${name} not found: generated and rebuilt media need ffmpeg and ffprobe`)
  found.add(name)
  return name
}

function run(cmd, args) {
  const r = spawnSync(cmd, args, { encoding: 'utf8', maxBuffer: 16 << 20 })
  if (r.error) throw r.error
  if (r.status !== 0) throw new Error(`${cmd} ${args.join(' ')} failed:\n${r.stderr.trim()}`)
  return r.stdout
}

// Why `file` does not have the duration and streams `want` ({seconds, tolerance, video, width, height, audio}), or
// null when it does.
export function checkStreams(file, want) {
  const ffprobe = tool('ffprobe')
  let info
  try {
    info = JSON.parse(run(ffprobe, ['-v', 'error', '-show_entries', 'format=duration:stream=codec_type,codec_name,width,height', '-of', 'json', file]))
  } catch (e) {
    return `ffprobe cannot read it (${e.message.split('\n').pop()})`
  }
  const duration = Number(info.format?.duration)
  if (!(Math.abs(duration - want.seconds) <= want.tolerance)) return `duration ${duration} s, expected ${want.seconds} s`
  const video = info.streams.filter((s) => s.codec_type === 'video')
  const audio = info.streams.filter((s) => s.codec_type === 'audio')
  if (video.length !== 1 || video[0].codec_name !== want.video || video[0].width !== want.width || video[0].height !== want.height) {
    return `video ${video.map((v) => `${v.codec_name} ${v.width}x${v.height}`).join(', ') || 'none'}, expected ${want.video} ${want.width}x${want.height}`
  }
  if (audio.length !== 1 || audio[0].codec_name !== want.audio) {
    return `audio ${audio.map((a) => a.codec_name).join(', ') || 'none'}, expected ${want.audio}`
  }
  return null
}

const formatOf = (file) => (path.extname(file.replace(/\.partial$/, '')) === '.mp4' ? 'mp4' : 'matroska')

async function generate(item, ctx) {
  const final = path.join(ctx.cache, 'generated', item.file)
  const want = { seconds: item.seconds, tolerance: 0.1, video: 'h264', width: item.width, height: item.height, audio: 'aac' }
  const check = `probe:${item.source}:${item.seconds}:${item.width}x${item.height}@${item.fps}:${item.tone}`
  if (await ctx.state.trusted(final, check)) return
  if (fs.existsSync(final)) {
    ctx.state.forget(final)
    if (!checkStreams(final, want)) { await ctx.state.mark(final, check); return }
  }
  await fsp.mkdir(path.dirname(final), { recursive: true })
  const partial = `${final}.partial`
  const seeded = ['life', 'cellauto'].includes(item.source) ? ':seed=1' : ''
  run(tool('ffmpeg'), [
    '-v', 'error', '-y',
    '-f', 'lavfi', '-i', `${item.source}=size=${item.width}x${item.height}:rate=${item.fps}${seeded}`,
    '-f', 'lavfi', '-i', `sine=frequency=${item.tone}:sample_rate=48000`,
    '-t', String(item.seconds), '-map', '0:v', '-map', '1:a',
    '-c:v', 'libx264', '-preset', 'veryfast', '-pix_fmt', 'yuv420p', '-c:a', 'aac', '-b:a', '48k',
    '-f', formatOf(partial), partial,
  ])
  const why = checkStreams(partial, want)
  if (why) { await fsp.rm(partial, { force: true }); throw new Error(`generated ${item.file}: ${why}`) }
  await fsp.rename(partial, final)
  await ctx.state.mark(final, check)
  ctx.log(`made   generated/${item.file}  ${item.seconds} s`)
}

// A Pioneer One clip that no mirror served: the source episode from archive.org, cut the same way as the original.
async function rebuildClip(item, ctx) {
  const dir = path.join(ctx.cache, 'download')
  const final = path.join(dir, item.file)
  const r = item.rebuild
  const want = { seconds: r.duration_s, tolerance: 0.5, video: r.streams.video, width: r.streams.width, height: r.streams.height, audio: r.streams.audio }
  if (await ctx.state.trusted(final, 'rebuilt')) return
  ctx.log(`rebuild ${item.file} from ${r.source.file}`)
  await download(r.source, dir, ctx)
  const source = path.join(dir, r.source.file)
  const partial = `${final}.partial`
  run(tool('ffmpeg'), ['-v', 'error', '-y', '-i', source, '-map', '0', '-c', 'copy', '-t', String(r.cut_s), '-movflags', '+faststart', '-f', 'mp4', partial])
  const why = checkStreams(partial, want)
  if (why) { await fsp.rm(partial, { force: true }); throw new Error(`rebuilt ${item.file}: ${why}`) }
  await fsp.rename(partial, final)
  await ctx.state.mark(final, 'rebuilt')
  ctx.state.forget(source)
  await fsp.rm(source, { force: true })
  ctx.log(`ok     ${item.file}  rebuilt from archive.org`)
}

// ---------------------------------------------------------------------------------------------------------------
// The library tree

export const sourcePath = (cache, from) => path.join(cache, from.kind, from.file)

// Hard-links `src` to `dst`, or copies it where links fail (another disk).
async function linkOrCopy(src, dst) {
  try {
    await fsp.link(src, dst)
    return 'linked'
  } catch (e) {
    if (!['EXDEV', 'EPERM', 'ENOTSUP', 'EMLINK', 'EACCES'].includes(e.code)) throw e
    await fsp.copyFile(src, `${dst}.partial`) // so a copy that was stopped is never taken for the file
    await fsp.rename(`${dst}.partial`, dst)
    return 'copied'
  }
}

const lstat = (file) => fsp.lstat(file).catch((e) => { if (['ENOENT', 'ENOTDIR'].includes(e.code)) return null; throw e })
const sameFile = (a, b) => !!a && !!b && a.dev === b.dev && a.ino === b.ino
const nfc = (rel) => rel.normalize('NFC') // some disks give a name back in another normal form

// <cache>/library, which --dest can put in a folder that holds other files. <cache>/library.json records each file this
// tool put there, and only those are ever removed or replaced: a file is one of them while it is the same inode, and a
// copy (where a hard link fails) also while nobody changed it.
class Library {
  constructor(cache, log) {
    this.cache = cache
    this.root = path.join(cache, 'library')
    this.file = path.join(cache, 'library.json')
    this.log = log
  }

  path(rel) { return path.join(this.root, ...rel.split('/')) }

  // The library, after checking that `links` can go in; nothing is changed when they cannot. `known` are the links of
  // every set: a library from before library.json is taken over by them.
  static async open(cache, links, known, log) {
    const lib = new Library(cache, log)
    let others = []
    if (fs.existsSync(lib.file)) lib.entries = JSON.parse(fs.readFileSync(lib.file, 'utf8'))
    else others = await lib.adopt(known)
    const taken = new Set()
    for (const l of links) {
      const at = await lib.inTheWay(l)
      if (at) taken.add(at)
    }
    if (taken.size) throw new Error(`the library needs these paths, and what is there was not put there by seed-media; move it away. Nothing in the library was changed:\n${[...taken].map((f) => `  ${f}`).join('\n')}`)
    await lib.save()
    if (others.length) log(`left alone in ${lib.root}, not from seed-media (said only once):\n${others.map((rel) => `  ${rel}`).join('\n')}`)
    return lib
  }

  async save() {
    await fsp.writeFile(`${this.file}.tmp`, JSON.stringify(this.entries, null, 1))
    await fsp.rename(`${this.file}.tmp`, this.file)
  }

  record(rel, st, copied) {
    this.entries[rel] = { copied, ino: st.ino, birthtimeMs: st.birthtimeMs, size: st.size, mtimeMs: st.mtimeMs }
  }

  matches(st, e) {
    return st.isFile() && st.ino === e.ino && st.birthtimeMs === e.birthtimeMs && (!e.copied || (st.size === e.size && st.mtimeMs === e.mtimeMs))
  }

  // By inode and not by path, so a title that only changed its case is found on a disk that ignores case.
  isOurs(st) { return Object.values(this.entries).some((e) => this.matches(st, e)) }

  // Records what is provably from this tool in a library that has no library.json: a hard link of a file in the cache,
  // or, where links fail, an unlinked file of a known path with the size of its source and not older. Returns the rest.
  async adopt(known) {
    this.entries = {}
    const cached = new Set()
    for (const kind of ['download', 'unpacked', 'generated']) {
      for await (const file of filesUnder(path.join(this.cache, kind))) { const st = await fsp.lstat(file); cached.add(`${st.dev}:${st.ino}`) }
    }
    const sources = new Map(known.map((l) => [nfc(l.rel), sourcePath(this.cache, l.from)]))
    const others = []
    for await (const file of filesUnder(this.root)) {
      const rel = path.relative(this.root, file).split(path.sep).join('/')
      const st = await fsp.lstat(file)
      const source = sources.has(nfc(rel)) ? await lstat(sources.get(nfc(rel))) : null
      if (st.isFile() && cached.has(`${st.dev}:${st.ino}`)) this.record(rel, st, false)
      else if (st.isFile() && source && st.nlink === 1 && st.size === source.size && st.mtimeMs >= source.mtimeMs) this.record(rel, st, true)
      else others.push(rel)
    }
    return others
  }

  // The path that keeps `link` out of the library because something else is there, or null.
  async inTheWay(link) {
    const dst = this.path(link.rel)
    const st = await lstat(dst)
    if (st) return this.isOurs(st) || sameFile(st, await lstat(sourcePath(this.cache, link.from))) ? null : dst
    for (let dir = path.dirname(dst); dir !== this.cache; dir = path.dirname(dir)) {
      if (await lstat(dir)) return (await fsp.stat(dir).catch(() => null))?.isDirectory() ? null : dir
    }
    return null
  }

  // Makes the files this tool has in the library exactly `links`.
  async sync(links) {
    const wanted = new Set(links.map((l) => nfc(l.rel)))
    for (const [rel, e] of Object.entries(this.entries)) {
      if (wanted.has(nfc(rel))) continue
      const file = this.path(rel)
      const st = await lstat(file)
      if (st && this.matches(st, e)) {
        await fsp.rm(file)
        for (let dir = path.dirname(file); dir !== this.root; dir = path.dirname(dir)) {
          try { await fsp.rmdir(dir) } catch { break } // something else is in it
        }
      } else if (st) this.log(`left alone: ${file} is not the file seed-media put there`)
      delete this.entries[rel]
      await this.save()
    }
    let copies = 0
    for (const l of links) {
      const [dst, src] = [this.path(l.rel), sourcePath(this.cache, l.from)]
      const [source, st] = await Promise.all([fsp.stat(src), lstat(dst)])
      const linked = sameFile(source, st)
      const e = this.entries[l.rel]
      if (e && st && this.matches(st, e) && (linked || (e.copied && st.size === source.size && st.mtimeMs >= source.mtimeMs))) continue
      if (!linked) {
        const at = await this.inTheWay(l)
        if (at) throw new Error(`${at} was put there while seed-media ran; move it away`)
        if (st) await fsp.rm(dst)
        await fsp.mkdir(path.dirname(dst), { recursive: true })
        if ((await linkOrCopy(src, dst)) === 'copied') copies++
      }
      const now = await fsp.lstat(dst)
      this.record(l.rel, now, !sameFile(source, now))
      await this.save()
    }
    const movies = links.filter((l) => l.rel.startsWith('Movies/')).length
    this.log(`library ${this.root}  (${movies} movie files, ${links.length - movies} show files${copies ? `, ${copies} copied: hard links failed` : ''})`)
    return this.root
  }
}

// Every path under `dir` that is not a folder; symlinks are not followed.
async function* filesUnder(dir) {
  for (const d of await fsp.readdir(dir, { withFileTypes: true }).catch((e) => { if (['ENOENT', 'ENOTDIR'].includes(e.code)) return []; throw e })) {
    const file = path.join(dir, d.name)
    if (d.isDirectory()) yield* filesUnder(file)
    else yield file
  }
}

// Links the set's library tree into `dest`, a tree of one dev instance: moss imports, renames and deletes there, and
// <cache>/library follows the set of the last fetch and is shared by every worktree. `have` lists what an earlier call linked; it
// is not linked again, so a file the instance renamed or deleted stays so. Returns the paths it added. Stopped by an
// aborted `signal`, it can run again: a file that is there is not linked twice.
export async function linkInstance({ manifest = loadManifest(), catalogue = loadCatalogue(), set = 'lite', cache, dest, have = [], signal }) {
  const had = new Set(have)
  const added = []
  for (const l of plan(manifest, catalogue, set).links) {
    if (had.has(l.rel)) continue
    signal?.throwIfAborted()
    const dst = path.join(dest, ...l.rel.split('/'))
    await fsp.mkdir(path.dirname(dst), { recursive: true })
    if (!fs.existsSync(dst)) await linkOrCopy(sourcePath(cache, l.from), dst)
    added.push(l.rel)
  }
  return added
}

// ---------------------------------------------------------------------------------------------------------------
// Commands

function progressFor(stream) {
  return (file, size, host) => {
    let last = 0
    const fn = (got) => {
      if (!stream.isTTY) return
      const now = Date.now()
      if (now - last < 250) return
      last = now
      stream.write(`\rget    ${file}  ${Math.floor((100 * got) / size)}% of ${mb(size)}  from ${host}\x1b[K`)
    }
    fn.end = () => { if (stream.isTTY) stream.write('\r\x1b[K') }
    return fn
  }
}

function context(cache, opts) {
  fs.mkdirSync(cache, { recursive: true })
  return {
    cache,
    state: new State(cache),
    fetch: opts.fetch ?? globalThis.fetch,
    log: opts.log ?? ((line) => console.log(line)),
    progress: opts.progress ?? progressFor(process.stderr),
    signal: opts.signal,
  }
}

// Downloads, checks, unpacks and generates what `set` needs, then builds the library tree. With a complete cache it
// makes no request. An aborted `signal` ends it, between two files or in a download. Returns the library folder.
export async function fetchSet({ manifest = loadManifest(), catalogue = loadCatalogue(), set = 'lite', cache, ...opts }) {
  const p = plan(manifest, catalogue, set)
  const ctx = context(cache, opts)
  const unlock = lock(cache)
  try {
    // Before the downloads: a file in the way is known now, and a bad cache file still has its link in the library.
    const library = await Library.open(cache, p.links, plan(manifest, catalogue, 'full').links, ctx.log)
    const dir = path.join(cache, 'download')
    await fsp.mkdir(dir, { recursive: true })
    for (const item of p.downloads) {
      ctx.signal?.throwIfAborted()
      if (item.rebuild && (await ctx.state.trusted(path.join(dir, item.file), 'rebuilt'))) continue
      try {
        await download(item, dir, ctx)
      } catch (e) {
        if (!(e instanceof MirrorsFailed) || !item.rebuild) throw e
        ctx.log(e.message)
        await rebuildClip(item, ctx)
      }
    }
    for (const [items, make] of [[p.unpacks, unpack], [p.generated, generate]]) {
      for (const item of items) {
        ctx.signal?.throwIfAborted()
        await make(item, ctx)
      }
    }
    return await library.sync(p.links)
  } finally {
    unlock()
  }
}

// Re-checks every file of `set` that is in the cache (hash, or ffprobe for generated and rebuilt files). It deletes and
// changes nothing, but forgets that a file which fails had passed, so the next fetch replaces it. No network. Returns
// the problems found.
export async function verifySet({ manifest = loadManifest(), catalogue = loadCatalogue(), set = 'lite', cache, ...opts }) {
  const p = plan(manifest, catalogue, set)
  const ctx = context(cache, opts)
  const unlock = lock(cache)
  const problems = []
  const bad = async (file, why) => {
    problems.push(`${path.relative(cache, file)}: ${why}`)
    ctx.state.forget(file)
    await ctx.state.save()
  }
  try {
    for (const item of p.downloads) {
      const file = path.join(cache, 'download', item.file)
      if (!fs.existsSync(file)) { problems.push(`download/${item.file}: missing`); continue }
      if (item.rebuild && ctx.state.entries[ctx.state.key(file)]?.check === 'rebuilt') {
        const r = item.rebuild
        const why = checkStreams(file, { seconds: r.duration_s, tolerance: 0.5, video: r.streams.video, width: r.streams.width, height: r.streams.height, audio: r.streams.audio })
        if (why) await bad(file, why); else await ctx.state.mark(file, 'rebuilt')
        continue
      }
      const why = await checkBytes(file, item)
      if (why) await bad(file, why); else await ctx.state.mark(file, 'sha256')
    }
    for (const item of p.unpacks) {
      const file = path.join(cache, 'unpacked', item.file)
      if (!fs.existsSync(file)) { problems.push(`unpacked/${item.file}: missing`); continue }
      const why = await checkBytes(file, item)
      if (why) await bad(file, why); else await ctx.state.mark(file, 'sha256')
    }
    for (const item of p.generated) {
      const file = path.join(cache, 'generated', item.file)
      if (!fs.existsSync(file)) { problems.push(`generated/${item.file}: missing`); continue }
      const why = checkStreams(file, { seconds: item.seconds, tolerance: 0.1, video: 'h264', width: item.width, height: item.height, audio: 'aac' })
      if (why) await bad(file, why)
    }
    return problems
  } finally {
    unlock()
  }
}

// Rebuilds the library tree from the cache; fails, naming them, when files of the set are not in the cache.
export async function buildTree({ manifest = loadManifest(), catalogue = loadCatalogue(), set = 'lite', cache, ...opts }) {
  const p = plan(manifest, catalogue, set)
  const missing = p.links.filter((l) => !fs.existsSync(sourcePath(cache, l.from))).map((l) => `${l.from.kind}/${l.from.file}`)
  if (missing.length) throw new Error(`not in the cache (run fetch first):\n${missing.map((m) => `  ${m}`).join('\n')}`)
  const ctx = context(cache, opts)
  const unlock = lock(cache)
  try {
    return await (await Library.open(cache, p.links, plan(manifest, catalogue, 'full').links, ctx.log)).sync(p.links)
  } finally {
    unlock()
  }
}

function parseArgs(argv) {
  const [command, ...rest] = argv
  const opts = { command, set: 'lite' }
  for (let i = 0; i < rest.length; i++) {
    const a = rest[i]
    const value = () => {
      if (rest[i + 1] === undefined) throw new Error(`${a} needs a value`)
      return rest[++i]
    }
    if (a === '--set') opts.set = value()
    else if (a.startsWith('--set=')) opts.set = a.slice(6)
    else if (a === '--dest') opts.dest = value()
    else if (a.startsWith('--dest=')) opts.dest = a.slice(7)
    else throw new Error(`unknown argument ${a}`)
  }
  return opts
}

const USAGE = 'usage: seed-media.mjs fetch|verify|tree [--set lite|full] [--dest DIR] | path [--dest DIR]'

async function main() {
  const opts = parseArgs(process.argv.slice(2))
  const cache = resolveCache({ dest: opts.dest })
  switch (opts.command) {
    case 'fetch':
      await fetchSet({ set: opts.set, cache })
      break
    case 'verify': {
      const problems = await verifySet({ set: opts.set, cache })
      if (problems.length) {
        console.error(`${problems.length} problem(s); nothing was changed, run fetch to get these again:\n${problems.map((p) => `  ${p}`).join('\n')}`)
        process.exitCode = 1
      } else console.log('verify: every file of the set passed')
      break
    }
    case 'tree':
      await buildTree({ set: opts.set, cache })
      break
    case 'path':
      console.log(path.join(cache, 'library'))
      break
    default:
      console.error(USAGE)
      process.exitCode = 2
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((e) => {
    console.error(`seed-media: ${e.message}`)
    process.exitCode = 1
  })
}
