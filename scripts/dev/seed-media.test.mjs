// Tests for seed-media.mjs and the base seed's data: `node --test scripts/dev/`. No network: downloads go to a
// local server on 127.0.0.1.

import { spawnSync } from 'node:child_process'
import { createHash, randomBytes } from 'node:crypto'
import fs from 'node:fs'
import http from 'node:http'
import os from 'node:os'
import path from 'node:path'
import { after, before, describe, test } from 'node:test'
import assert from 'node:assert/strict'

import {
  BASE, MirrorsFailed, buildTree, cleanFileName, episodeName, fetchSet, loadCatalogue, loadManifest, movieName, plan, resolveCache, verifySet,
} from './seed-media.mjs'
import { parseToml } from './seed-media-toml.mjs'

const sha256 = (b) => createHash('sha256').update(b).digest('hex')
const tmp = (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'seed-media-test-'))
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }))
  return dir
}
const quiet = { log: () => {}, progress: () => Object.assign(() => {}, { end() {} }) }

// ---------------------------------------------------------------------------------------------------------------
// A local mirror server: /good/<file> serves the real bytes (with Range), /bad/<file> the same size of wrong bytes,
// /fail/<file> 500, /stuck/<file> half of it, anything else 404. Every request is recorded.

const FILE = 'film.bin'
const BYTES = randomBytes(256 * 1024)
const server = { requests: [], files: new Map() } // files: extra bytes served at /src/<name>

before(async () => {
  server.http = http.createServer((req, res) => {
    server.requests.push({ url: req.url, range: req.headers.range })
    const [, kind, file] = req.url.split('/')
    if (kind === 'src' && server.files.has(file)) {
      const body = server.files.get(file)
      res.writeHead(200, { 'content-length': body.length })
      res.end(body)
      return
    }
    if (kind === 'stuck') { // half of it, and then nothing
      res.writeHead(200, { 'content-length': BYTES.length })
      res.write(BYTES.subarray(0, BYTES.length / 2))
      return
    }
    if (file !== FILE || !['good', 'bad', 'fail'].includes(kind)) { res.writeHead(404); res.end(); return }
    if (kind === 'fail') { res.writeHead(500); res.end(); return }
    const body = kind === 'good' ? BYTES : Buffer.alloc(BYTES.length, 0x58)
    const m = /^bytes=(\d+)-$/.exec(req.headers.range ?? '')
    if (m) {
      const start = Number(m[1])
      if (start >= body.length) { res.writeHead(416); res.end(); return }
      res.writeHead(206, { 'content-length': body.length - start, 'content-range': `bytes ${start}-${body.length - 1}/${body.length}` })
      res.end(body.subarray(start))
      return
    }
    res.writeHead(200, { 'content-length': body.length })
    res.end(body)
  })
  await new Promise((resolve) => server.http.listen(0, '127.0.0.1', resolve))
  server.base = `http://127.0.0.1:${server.http.address().port}`
})
after(() => { server.http.close(); server.http.closeAllConnections() })

const manifest = (...mirrors) => ({
  mirrors: mirrors.map((m) => `${server.base}/${m}/{file}`),
  film: [{ id: 'f', set: 'lite', title: 'Fake Film', year: 2001, path: `x/${FILE}`, size: BYTES.length, sha256: sha256(BYTES) }],
})
const noCatalogue = { titles: [] }
const run = (cache, m, extra = {}) => fetchSet({ manifest: m, catalogue: noCatalogue, set: 'lite', cache, ...quiet, ...extra })

describe('downloads', () => {
  test('a mirror that serves bad bytes is skipped and its bytes are never kept', async (t) => {
    const cache = tmp(t)
    server.requests = []
    const library = await run(cache, manifest('bad', 'good'))
    assert.deepEqual(server.requests.map((r) => r.url), [`/bad/${FILE}`, `/good/${FILE}`])
    assert.deepEqual(fs.readdirSync(path.join(cache, 'download')), [FILE]) // no .partial left
    assert.ok(fs.readFileSync(path.join(cache, 'download', FILE)).equals(BYTES))
    const linked = path.join(library, 'Movies', 'Fake Film (2001)', 'Fake Film (2001).bin')
    assert.equal(fs.statSync(linked).ino, fs.statSync(path.join(cache, 'download', FILE)).ino)
  })

  test('a partial download resumes with Range', async (t) => {
    const cache = tmp(t)
    fs.mkdirSync(path.join(cache, 'download'))
    const half = 100_000
    fs.writeFileSync(path.join(cache, 'download', `${FILE}.partial`), BYTES.subarray(0, half))
    server.requests = []
    await run(cache, manifest('good'))
    assert.deepEqual(server.requests, [{ url: `/good/${FILE}`, range: `bytes=${half}-` }])
    assert.ok(fs.readFileSync(path.join(cache, 'download', FILE)).equals(BYTES))
  })

  test('a resumed download that fails its hash starts again from the first byte on the same mirror', async (t) => {
    const cache = tmp(t)
    fs.mkdirSync(path.join(cache, 'download'))
    fs.writeFileSync(path.join(cache, 'download', `${FILE}.partial`), Buffer.alloc(1000, 0x58)) // bad bytes kept from an earlier run
    server.requests = []
    await run(cache, manifest('good'))
    assert.deepEqual(server.requests, [{ url: `/good/${FILE}`, range: 'bytes=1000-' }, { url: `/good/${FILE}`, range: undefined }])
    assert.ok(fs.readFileSync(path.join(cache, 'download', FILE)).equals(BYTES))
  })

  test('a complete cache makes no request at all', async (t) => {
    const cache = tmp(t)
    await run(cache, manifest('good'))
    server.requests = []
    let calls = 0
    const counting = (...a) => { calls++; return fetch(...a) }
    await run(cache, manifest('good'), { fetch: counting })
    assert.equal(calls, 0)
    assert.deepEqual(server.requests, [])
    // Also when the record of checked files is gone: the file is hashed again, still without the network.
    fs.rmSync(path.join(cache, 'state.json'))
    await run(cache, manifest('good'), { fetch: counting })
    assert.equal(calls, 0)
  })

  test('when every mirror fails the error names each URL and why, and nothing is kept', async (t) => {
    const cache = tmp(t)
    const m = manifest('fail', 'nowhere', 'bad')
    const closed = http.createServer() // a port that nothing listens on any more
    await new Promise((resolve) => closed.listen(0, '127.0.0.1', resolve))
    const port = closed.address().port
    await new Promise((resolve) => closed.close(resolve))
    m.mirrors.push(`http://127.0.0.1:${port}/{file}`)
    await assert.rejects(run(cache, m), (e) => {
      assert.ok(e instanceof MirrorsFailed)
      assert.match(e.message, new RegExp(`${server.base}/fail/${FILE}: HTTP 500`))
      assert.match(e.message, new RegExp(`${server.base}/nowhere/${FILE}: HTTP 404`))
      assert.match(e.message, new RegExp(`${server.base}/bad/${FILE}: sha256 does not match`))
      assert.match(e.message, new RegExp(`http://127.0.0.1:${port}/${FILE}: ECONNREFUSED`))
      return true
    })
    assert.deepEqual(fs.readdirSync(path.join(cache, 'download')), [])
  })

  test('an aborted download ends at once, tries no other mirror, and the next run goes on from what it has', async (t) => {
    const cache = tmp(t)
    const stop = new AbortController()
    server.requests = []
    const partial = path.join(cache, 'download', `${FILE}.partial`)
    const running = run(cache, manifest('stuck', 'good'), { signal: stop.signal })
    while (!fs.existsSync(partial) || fs.statSync(partial).size === 0) await new Promise((r) => setTimeout(r, 5))
    stop.abort(new Error('stopped'))
    await assert.rejects(running, /^Error: stopped$/)
    assert.deepEqual(server.requests.map((r) => r.url), [`/stuck/${FILE}`])
    assert.ok(!fs.existsSync(path.join(cache, '.lock')))
    await run(cache, manifest('good'))
    assert.match(server.requests.at(-1).range, /^bytes=[1-9]\d*-$/)
  })

  test('a server that sends the wrong size is refused before the body is read', async (t) => {
    const cache = tmp(t)
    const m = manifest('good')
    m.film[0].size = BYTES.length + 1
    await assert.rejects(run(cache, m), /size 262144, expected 262145/)
  })
})

describe('the library tree', () => {
  const LINK = path.join('Movies', 'Fake Film (2001)', 'Fake Film (2001).bin')
  // The set as above, and in the full one a second film that is the same file.
  const two = () => { const m = manifest('good'); m.film.push({ ...m.film[0], id: 'g', set: 'full', title: 'Other Film' }); return m }
  const OTHER = path.join('Movies', 'Other Film (2001)', 'Other Film (2001).bin')
  const tree = (cache) => fs.readdirSync(path.join(cache, 'library'), { recursive: true, withFileTypes: true }).filter((e) => !e.isDirectory())
    .map((e) => path.relative(path.join(cache, 'library'), path.join(e.parentPath, e.name))).sort()
  const put = (file, text = 'precious') => { fs.mkdirSync(path.dirname(file), { recursive: true }); fs.writeFileSync(file, text) }
  const all = (cache, m, more = {}) => ({ manifest: m, catalogue: noCatalogue, set: 'lite', cache, ...quiet, ...more })

  test("somebody else's files in it are never removed, by any command", async (t) => {
    const cache = tmp(t)
    const mine = [path.join('Movies', 'Mine', 'mine.mkv'), path.join('Movies', 'Other Film (2001)', 'note.txt'), 'top.txt']
    for (const f of mine) put(path.join(cache, 'library', f))
    fs.mkdirSync(path.join(cache, 'library', 'empty'))
    fs.symlinkSync('/nowhere', path.join(cache, 'library', 'link'))
    await verifySet(all(cache, two()))
    assert.deepEqual(tree(cache), [...mine, 'link'].sort())
    await fetchSet(all(cache, two(), { set: 'full' }))
    assert.deepEqual(tree(cache), [...mine, 'link', LINK, OTHER].sort())
    await buildTree(all(cache, two())) // the smaller set: its own file goes
    assert.deepEqual(tree(cache), [...mine, 'link', LINK].sort())
    assert.ok(fs.existsSync(path.join(cache, 'library', 'empty')))
    for (const f of mine) assert.equal(fs.readFileSync(path.join(cache, 'library', f), 'utf8'), 'precious')
  })

  test("somebody else's file at a path it needs is an error that names it, and nothing is changed or fetched", async (t) => {
    for (const at of [LINK, 'Movies', path.dirname(LINK)]) {
      const cache = tmp(t)
      const file = path.join(cache, 'library', at)
      put(file)
      server.requests = []
      await assert.rejects(run(cache, manifest('good')), (e) => e.message.includes(`\n  ${file}`) && /was not put there by seed-media/.test(e.message))
      assert.equal(fs.readFileSync(file, 'utf8'), 'precious')
      assert.deepEqual([tree(cache), server.requests], [[at], []])
    }
  })

  test('a file that took the place of a linked one is left alone', async (t) => {
    const cache = tmp(t)
    await fetchSet(all(cache, two(), { set: 'full' }))
    for (const f of [LINK, OTHER]) { fs.rmSync(path.join(cache, 'library', f)); put(path.join(cache, 'library', f)) }
    await assert.rejects(buildTree(all(cache, two())), (e) => e.message.includes(LINK) && !e.message.includes(OTHER))
    fs.rmSync(path.join(cache, 'library', LINK))
    await buildTree(all(cache, two())) // Other Film is not in this set, and is not the file that was linked
    assert.equal(fs.readFileSync(path.join(cache, 'library', OTHER), 'utf8'), 'precious')
  })

  test('a library from before library.json: links and copies are taken over, the rest is named once and stays', async (t) => {
    const cache = tmp(t)
    await fetchSet(all(cache, two(), { set: 'full' }))
    const film = path.join(cache, 'download', FILE)
    const at = (f) => path.join(cache, 'library', f)
    fs.rmSync(at(OTHER))
    fs.copyFileSync(film, at(OTHER)) // where hard links fail
    const old = path.join('Movies', 'An Old Name.bin')
    fs.linkSync(film, at(old))
    const mine = path.join('Movies', 'Mine', 'mine.mkv')
    put(at(mine))
    fs.rmSync(path.join(cache, 'library.json'))
    const lines = []
    await buildTree(all(cache, two(), { log: (l) => lines.push(l) }))
    assert.deepEqual(tree(cache), [LINK, mine].sort())
    assert.equal(lines.filter((l) => l.includes(mine)).length, 1)
    await buildTree(all(cache, two(), { log: (l) => lines.push(l) }))
    assert.equal(lines.filter((l) => l.includes(mine)).length, 1)
  })

  test('verify deletes nothing, and the next fetch replaces the file it named, in the library too', async (t) => {
    const cache = tmp(t)
    await run(cache, manifest('good'))
    const film = path.join(cache, 'download', FILE)
    const { atime, mtime } = fs.statSync(film)
    fs.writeFileSync(film, Buffer.alloc(BYTES.length, 0x58)) // in place, so the link has the bad bytes too
    fs.utimesSync(film, atime, mtime) // as a bad disk would: nothing shows it but the hash
    assert.deepEqual(await verifySet(all(cache, manifest('good'))), [`download/${FILE}: sha256 does not match`])
    assert.ok(fs.existsSync(film) && fs.existsSync(path.join(cache, 'library', LINK)))
    await run(cache, manifest('good'))
    for (const f of [film, path.join(cache, 'library', LINK)]) assert.ok(fs.readFileSync(f).equals(BYTES), f)
  })
})

describe('Pioneer One clips', () => {
  test('a clip no mirror serves is rebuilt from its source and checked by duration and streams', async (t) => {
    const dir = tmp(t)
    const source = path.join(dir, 'episode.mp4')
    const ff = spawnSync('ffmpeg', ['-v', 'error', '-f', 'lavfi', '-i', 'testsrc2=size=160x90:rate=24', '-f', 'lavfi', '-i', 'sine', '-t', '10',
      '-c:v', 'libx264', '-g', '24', '-pix_fmt', 'yuv420p', '-c:a', 'aac', source], { encoding: 'utf8' })
    assert.equal(ff.status, 0, ff.stderr)
    const bytes = fs.readFileSync(source)
    server.files.set('episode.mp4', bytes)
    const cache = path.join(dir, 'cache')
    const show = {
      mirrors: [`${server.base}/fail/{file}`],
      show: [{
        id: 'p', set: 'full', tmdb: 1, title: 'Pioneer', year: 2010, mirrors: [`${server.base}/fail/{file}`],
        rebuild_from: `${server.base}/src/{source}`, streams: { video: 'h264', width: 160, height: 90, audio: 'aac' },
        episode: [{
          season: 1, episode: 1, file: 'clip.mp4', size: 1, sha256: '0'.repeat(64), cut_s: 4, duration_s: 4,
          source: 'episode.mp4', source_size: bytes.length, source_sha1: createHash('sha1').update(bytes).digest('hex'),
        }],
      }],
    }
    const catalogue = { titles: [{ id: 1, kind: 'tv', title: 'Pioneer', date: '2010-01-01', seasons: { 1: [{ number: 1, name: 'Pilot' }] } }] }
    const library = await fetchSet({ manifest: show, catalogue, set: 'full', cache, ...quiet })
    assert.deepEqual(fs.readdirSync(path.join(cache, 'download')), ['clip.mp4']) // the source is gone
    assert.ok(fs.existsSync(path.join(library, 'Shows', 'Pioneer', 'Season 1', 'Pioneer - S01E01 - Pilot.mp4')))
    server.requests = []
    await fetchSet({ manifest: show, catalogue, set: 'full', cache, ...quiet })
    assert.deepEqual(server.requests, []) // a rebuilt clip is trusted on the next run
  })
})

describe('cache folder', () => {
  const git = (cwd, ...args) => {
    const r = spawnSync('git', args, { cwd, encoding: 'utf8' })
    assert.equal(r.status, 0, r.stderr)
  }

  test('a worktree resolves to the main checkout, and the overrides win', (t) => {
    const dir = fs.realpathSync(tmp(t))
    const main = path.join(dir, 'main')
    fs.mkdirSync(main)
    git(main, 'init', '-q')
    git(main, '-c', 'user.name=t', '-c', 'user.email=t@t', 'commit', '-q', '--allow-empty', '-m', 'x')
    git(main, 'worktree', 'add', '-q', path.join(dir, 'wt'))
    fs.mkdirSync(path.join(dir, 'wt', 'sub'))
    const expected = path.join(main, '.seed-cache')
    assert.equal(resolveCache({ cwd: main, env: {} }), expected)
    assert.equal(resolveCache({ cwd: path.join(dir, 'wt', 'sub'), env: {} }), expected)
    assert.equal(resolveCache({ cwd: path.join(dir, 'wt'), env: { KOWNIP_SEED_MEDIA_CACHE: '/x/cache' } }), '/x/cache')
    assert.equal(resolveCache({ cwd: path.join(dir, 'wt'), env: { KOWNIP_SEED_MEDIA_CACHE: '/x/cache' }, dest: '/y' }), '/y')
    assert.throws(() => resolveCache({ cwd: dir, env: {} }), /use --dest DIR or KOWNIP_SEED_MEDIA_CACHE/)
  })
})

// ---------------------------------------------------------------------------------------------------------------
// The base seed's data

describe('naming', () => {
  test('follows moss defaults', () => {
    assert.equal(cleanFileName('Cut/Paste: The "Final" Cut & Run'), 'Cut+Paste - The Final Cut & Run')
    assert.deepEqual(movieName('Who? Me*', 2001), { folder: 'Who! Me- (2001)', file: 'Who! Me- (2001)' })
    assert.deepEqual(movieName('Undated', 0), { folder: 'Undated', file: 'Undated' })
    const eps = [{ season: 1, number: 1, name: 'Two Halves (1)' }, { season: 1, number: 2, name: 'Two Halves (2)' }]
    assert.equal(episodeName('Two Halves', eps), 'Two Halves - S01E01-E02 - Two Halves')
    assert.equal(episodeName('Show', [{ season: 0, number: 3, name: '' }]), 'Show - S00E03')
    assert.equal(episodeName('Rin', [{ season: 2, number: 1, name: 'Fragile', absolute: 6 }], { absolute: true }), 'Rin - 006 - Fragile')
  })
})

describe('toml reader', () => {
  test('reads the subset and refuses what it does not know', () => {
    const doc = parseToml([
      'a = 1 # comment', 'b = "x\\u00e9"', "c = 'lit'", 'd = [1, 2.5,', '  true, ] ', 'e = { f = "g", h = [] }',
      '[t]', 'k.l = -3', '[[arr]]', 'n = 1', '[[arr.sub]]', 'm = 2', '[[arr]]', 'n = 2',
    ].join('\n'))
    assert.deepEqual(doc, { a: 1, b: 'xé', c: 'lit', d: [1, 2.5, true], e: { f: 'g', h: [] }, t: { k: { l: -3 } }, arr: [{ n: 1, sub: [{ m: 2 }] }, { n: 2 }] })
    assert.throws(() => parseToml('a = 1\na = 2'), /line 2: a is defined twice/)
    assert.throws(() => parseToml('a = 2026-01-01'), /dates are not supported/)
    assert.throws(() => parseToml('a = 1 b'), /line 1: unexpected/)
  })
})

describe('base seed data', () => {
  const media = loadManifest()
  const { titles } = loadCatalogue()
  const unmatched = JSON.parse(fs.readFileSync(path.join(BASE, 'catalogue', 'unmatched.json'), 'utf8'))
  const images = path.join(BASE, 'catalogue', 'images')
  const MADE_UP = (id) => id >= 990_000_000 && id <= 990_999_999

  test('every film and show names its catalogue record, with the same title and year', () => {
    for (const f of media.film) {
      const t = titles.find((x) => x.kind === 'movie' && x.id === f.tmdb)
      assert.ok(t, f.id)
      assert.equal(t.title, f.title)
      assert.equal(t.date.slice(0, 4), String(f.year))
    }
    for (const s of media.show) {
      const t = titles.find((x) => x.kind === 'tv' && x.id === s.tmdb)
      assert.equal(t?.title, s.title)
      for (const e of s.episode) assert.ok(t.seasons[e.season].some((x) => x.number === e.episode))
    }
  })

  test('both sets plan without clashes, and the lite set is Big Buck Bunny 320x180 alone', () => {
    const lite = plan(media, { titles }, 'lite')
    assert.deepEqual(lite.downloads.map((d) => d.file), ['BigBuckBunny_320x180.mp4.zip'])
    const full = plan(media, { titles }, 'full')
    for (const l of full.links) {
      for (const part of l.rel.split('/')) assert.ok(Buffer.byteLength(part) <= 255, part)
    }
    assert.equal(full.generated.length, lite.generated.length)
  })

  test('made-up records carry a case and an id in the reserved range; real ones neither', () => {
    for (const t of titles) {
      assert.equal(MADE_UP(t.id), !!t.case, t.title)
      assert.equal(MADE_UP(t.id), MADE_UP(t.tvdb_id), t.title)
      if (!MADE_UP(t.id)) assert.match(t.imdb_id, /^tt\d+$/)
    }
    const ids = titles.map((t) => `${t.kind}/${t.id}`)
    assert.equal(new Set(ids).size, ids.length)
  })

  test("the owner's edge cases are all there", () => {
    const cases = new Set(titles.flatMap((t) => [t.case, ...Object.values(t.seasons ?? {}).flat().map((e) => e.case)]))
    for (const c of unmatched.files) cases.add(c.case)
    for (const c of [
      'plain-show', 'many-seasons', 'season-0-specials', 'missing-season', 'episode-no-still', 'double-episode',
      'absolute-numbering', 'no-poster', 'poster-404', 'huge-poster', 'unmatched', 'same-name', 'long-title',
      'one-character-title', 'right-to-left-title', 'cjk-title', 'emoji-combining-title', 'punctuation-title',
      'long-overview', 'runtime-zero', 'future-year', 'missing-release-date', 'metadata-changes', 'runtime-mismatch',
    ]) assert.ok(cases.has(c), c)
    const byCase = (c) => titles.filter((t) => t.case === c)
    assert.ok(byCase('long-title')[0].title.length > 200)
    assert.ok(byCase('long-title')[0].title.split(' ').some((w) => w.length >= 50))
    assert.equal([...byCase('one-character-title')[0].title].length, 1)
    assert.ok(byCase('long-overview')[0].overview.length > 2000)
    assert.equal(byCase('runtime-zero')[0].runtime, 0)
    assert.equal(byCase('missing-release-date')[0].date, '')
    assert.ok(Number(byCase('future-year')[0].date.slice(0, 4)) > new Date().getFullYear())
    assert.deepEqual(byCase('no-poster')[0].images, {})
    assert.equal(byCase('no-poster')[0].overview, '')
    assert.deepEqual(byCase('poster-404')[0].images.poster, { status: 404 })
    assert.equal(byCase('huge-poster')[0].images.poster.generate, 'huge')
    assert.ok(byCase('metadata-changes')[0].changes_to.title)
    const echo = byCase('same-name')
    assert.equal(echo.length, 2)
    assert.equal(echo[0].title, echo[1].title)
    assert.notEqual(echo[0].date.slice(0, 4), echo[1].date.slice(0, 4))
    assert.equal(byCase('many-seasons')[0].seasons['20'].length, 1)
    assert.ok(byCase('season-0-specials')[0].seasons['0'].length > 0)
  })

  test('the unmatched file is in the library and matches no record', () => {
    const links = plan(media, { titles }, 'lite').links.map((l) => l.rel)
    for (const f of unmatched.files) {
      assert.ok(links.includes(f.library_path), f.library_path)
      assert.ok(!titles.some((t) => t.title === f.title), f.title)
    }
  })

  test('every image a record names is in images/, small, and every image there is named', () => {
    const named = new Set()
    const slot = (v) => {
      if (v === null) return
      assert.equal(Object.keys(v).length >= 1, true)
      if (v.file) named.add(v.file)
      else if (v.status) assert.equal(v.status, 404)
      else assert.ok(['plain', 'huge'].includes(v.generate) && v.width > 0 && v.height > 0, JSON.stringify(v))
    }
    for (const t of titles) {
      for (const v of Object.values(t.images ?? {})) slot(v)
      for (const v of Object.values(t.changes_to?.images ?? {})) slot(v)
      for (const e of Object.values(t.seasons ?? {}).flat()) slot(e.still)
    }
    const present = fs.readdirSync(images)
    assert.deepEqual([...named].sort(), present.sort())
    for (const f of present) assert.ok(fs.statSync(path.join(images, f)).size <= 300 * 1024, f)
  })
})
