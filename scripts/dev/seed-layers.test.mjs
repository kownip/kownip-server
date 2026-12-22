// Tests for the seed layers (seed-layers.mjs, provision.mjs), what applies them (seed-apply.mjs, against a small fake
// of moss's API on 127.0.0.1), the state and the --lan guard (seed-state.mjs) and seed-export.mjs:
// `node --test scripts/dev/`. No network, no moss build, and nothing outside temp folders.

import { execFile } from 'node:child_process'
import fs from 'node:fs'
import net from 'node:net'
import os from 'node:os'
import path from 'node:path'
import { describe, test } from 'node:test'
import assert from 'node:assert/strict'
import { fileURLToPath } from 'node:url'
import { promisify } from 'node:util'

import { makeFakeMoss } from './fake-moss.mjs'
import { applySeed, checkNewFolder, checkSeed } from './seed-apply.mjs'
import { exportLayer } from './seed-export.mjs'
import { BASE_DIR, MOCKS_KEY_FILE, extraDir, extraKind, forMocks, mergeLayers, readLayer, readSecrets } from './seed-layers.mjs'
import { linkInstance, loadCatalogue, loadManifest, plan } from './seed-media.mjs'
import { basePasswordUsers, lanRefusal, mossDataDirs, readState } from './seed-state.mjs'
import { parseToml } from './seed-media-toml.mjs'

const REPO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..')
const HOST = 'test-mac'

const tmp = (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'seed-layers-test-'))
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }))
  return dir
}

// Writes `files` (relative path to text) as a layer folder.
function layerDir(t, files) {
  const dir = tmp(t)
  for (const [name, text] of Object.entries(files)) {
    const file = path.join(dir, name)
    fs.mkdirSync(path.dirname(file), { recursive: true })
    fs.writeFileSync(file, text, { mode: 0o600 })
  }
  return dir
}
const SEED = `name = "mine"\nhosts = ["${HOST}"]\n`

// The base layer with its media tree in a temp folder, and extra layers over it.
function seedOf(t, extras = [], { mocks = true, env = {}, media } = {}) {
  const SEED_MEDIA = media ?? tmp(t)
  for (const d of ['Movies', 'Shows']) fs.mkdirSync(path.join(SEED_MEDIA, d), { recursive: true })
  const options = { hostname: `${HOST}.local`, vars: { SEED_MEDIA, MOCKS_PORT: 18091 } }
  const layers = [readLayer(BASE_DIR, { ...options, base: true }), ...extras.map((d) => readLayer(d, options))]
  const { seed, skipped } = forMocks(mergeLayers(layers), mocks)
  return { seed: readSecrets(seed, env), skipped }
}
const names = (rows) => rows.map((r) => r.name)

// The fake moss, listening, on a temp data folder; `apply` runs applySeed against it.
async function fakeMoss(t, options) {
  const moss = makeFakeMoss({ dataDir: tmp(t), ...options })
  await new Promise((r) => moss.server.listen(0, '127.0.0.1', r))
  t.after(() => { moss.server.close(); moss.server.closeAllConnections(); moss.db.close() })
  moss.origin = `http://127.0.0.1:${moss.server.address().port}`
  moss.apply = (seed, more = {}) => { moss.writes.length = 0; return applySeed({ origin: moss.origin, dataDir: moss.dataDir, seed, ...more }) }
  return moss
}

// ---------------------------------------------------------------------------------------------------------------

describe('the base layer', () => {
  test('reads, and has a user of every kind, the libraries, a profile and the mocks', (t) => {
    const { seed } = seedOf(t)
    assert.deepEqual([...new Set(seed.users.map((u) => u.kind))].sort(), ['admin', 'family', 'guest', 'kids', 'power'])
    assert.equal(seed.admin.name, 'admin')
    assert.deepEqual(names(seed.libraries), ['Sample films', 'Sample shows'])
    assert.equal(seed.profiles.length, 1)
    assert.equal(seed.indexers[0].fields.base_url, 'http://127.0.0.1:18091/newznab')
    assert.equal(seed.clients[0].fields.port, 18091)
  })

  test("its mock key is the one kownip-mocks has by default", () => {
    const rust = fs.readFileSync(path.join(REPO, 'mocks/src/sabnzbd/mod.rs'), 'utf8')
    assert.equal(/DEFAULT_API_KEY: &str = "([^"]+)"/.exec(rust)[1], fs.readFileSync(MOCKS_KEY_FILE, 'utf8').trim())
  })

  test('its profile names only qualities moss has, worst first', (t) => {
    const rust = fs.readFileSync(path.join(REPO, 'crates/release/src/quality.rs'), 'utf8')
    const known = [...rust.matchAll(/^ {4}\(\w+, "([^"]+)", /gm)].map((m) => m[1])
    const used = seedOf(t).seed.profiles[0].input.items.map((i) => i.qualities[0])
    assert.deepEqual(used, known.filter((k) => used.includes(k)))
  })

  test('without the mocks, the rows that need them are left out', (t) => {
    const { seed, skipped } = seedOf(t, [], { mocks: false })
    assert.deepEqual(skipped, ['Mock SABnzbd', 'Mock Newznab'])
    assert.deepEqual([seed.clients, seed.indexers], [[], []])
  })
})

describe('layers', () => {
  test('a later layer replaces a row by name, ignoring case, and drops rows', (t) => {
    const dir = layerDir(t, {
      'seed.toml': `${SEED}drop = ["user:kids", "library:sample shows", "profile:Anything up to 4K"]\n`,
      'provision.toml': '[[indexer]]\nname = "mock newznab"\nkind = "newznab"\nbase_url = "http://127.0.0.1:1/x"\n',
    })
    const { seed } = seedOf(t, [dir])
    assert.deepEqual(names(seed.indexers), ['mock newznab'])
    assert.equal(seed.indexers[0].secret, null)
    assert.ok(!names(seed.users).includes('kids'))
    assert.deepEqual(names(seed.libraries), ['Sample films'])
    assert.deepEqual(seed.profiles, [])
  })

  test('a drop of a row no layer below has is an error', (t) => {
    const dir = layerDir(t, { 'seed.toml': `${SEED}drop = ["indexer:Nobody"]\n` })
    assert.throws(() => seedOf(t, [dir]), /no layer below has it/)
  })

  test('a user who names a library no layer has is an error', (t) => {
    const dir = layerDir(t, { 'seed.toml': `${SEED}drop = ["library:Sample shows"]\n` })
    assert.throws(() => seedOf(t, [dir]), /user "kids": no layer has a library "Sample shows"/)
  })

  test('two libraries at one root are an error', (t) => {
    const dir = layerDir(t, { 'seed.toml': SEED, 'libraries.toml': '[[library]]\nname = "Same"\nkind = "movies"\nroot = "${SEED_MEDIA}/Movies/"\n' })
    assert.throws(() => seedOf(t, [dir]), /library "Same": the library "Sample films" already uses/)
  })

  test('for a new data folder, a missing root and a client no layer has are found without moss', (t) => {
    const indexer = '[[indexer]]\nname = "A"\nkind = "newznab"\nbase_url = "http://a.test/"\ndownload_client = "Mock SABnzbd"\n'
    const { seed } = seedOf(t, [layerDir(t, { 'seed.toml': SEED, 'provision.toml': indexer })], { mocks: false }) // which has no mock client
    assert.throws(() => checkNewFolder(seed, () => true), /indexer "A": there is no download client "Mock SABnzbd"/)
    assert.throws(() => checkNewFolder(seedOf(t).seed, () => false), /library "Sample films": .* is not a folder/)
    checkNewFolder(seedOf(t).seed, () => true)
  })

  test('an extra layer runs only on its hosts, and must name them', (t) => {
    const other = layerDir(t, { 'seed.toml': 'name = "x"\nhosts = ["another-mac"]\n', 'users.toml': 'this is not toml' })
    assert.throws(() => seedOf(t, [other]), /not for this machine: its seed.toml allows another-mac/)
    const none = layerDir(t, { 'seed.toml': 'name = "x"\n' })
    assert.throws(() => seedOf(t, [none]), /hosts/)
  })

  test('an unknown variable or key is an error', (t) => {
    const row = '[[indexer]]\nname = "A"\nkind = "newznab"\n'
    for (const [text, why] of [[`${row}base_url = "http://\${NOPE}/"\n`, /NOPE/], [`${row}base_url = "http://a/"\nbase_ulr = "x"\n`, /base_ulr/]]) {
      const dir = layerDir(t, { 'seed.toml': SEED, 'provision.toml': text })
      assert.throws(() => seedOf(t, [dir]), why)
    }
  })

  test("a layer's seed.sql may hold only the tables no TOML file covers", (t) => {
    const read = (sql) => seedOf(t, [layerDir(t, { 'seed.toml': SEED, 'seed.sql': sql })]).seed.sql.length
    const one = (statement) => read(`-- a comment; with a semicolon\nBEGIN;\n${statement};\nCOMMIT;\n`)
    for (const ok of [
      "INSERT INTO quality_profiles (id, name) VALUES ('a', 'it''s; DROP TABLE users; --') ON CONFLICT(id) DO UPDATE SET \"name\" = excluded.\"name\"",
      "insert or replace into \"custom_formats\" VALUES (1)", 'REPLACE INTO [quality_sizes] VALUES (-1.5)', 'UPDATE OR IGNORE quality_sizes SET min = 1',
      'UPDATE/* here */custom_formats SET a = 1', 'DELETE FROM `quality_profiles`', 'INSERT INTO acquisition_defaults (id) VALUES (1)',
    ]) assert.equal(one(ok), 1, ok)
    for (const table of ['INSERT INTO indexers VALUES (1)', 'INSERT OR REPLACE INTO indexers VALUES (1)', 'REPLACE INTO indexers VALUES (1)', "INSERT INTO 'indexers' VALUES (1)",
      'INSERT/**/INTO "indexers" VALUES (1)', 'UPDATE OR IGNORE indexers SET id = 1', 'UPDATE indexers SET id = 1', 'delete from indexers', 'DELETE FROM quality_sizes; DELETE FROM indexers',
      "INSERT INTO quality_sizes VALUES ('\\'); DELETE FROM indexers"]) assert.throws(() => one(table), /it writes the table indexers/, table)
    for (const other of ['DROP TABLE users', 'WITH a AS (SELECT 1) DELETE FROM custom_formats', 'PRAGMA foreign_keys = OFF', "ATTACH 'x' AS y", 'INSERT INTO y.custom_formats VALUES (1)',
      'CREATE TRIGGER t AFTER INSERT ON quality_sizes BEGIN DELETE FROM users; END', 'COMMIT', 'SELECT 1', '"INSERT" INTO custom_formats VALUES (1)']) assert.throws(() => one(other), /is not a plain INSERT/, other)
    for (const open of ['', 'DELETE FROM quality_sizes;', 'BEGIN; DELETE FROM quality_sizes;', 'DELETE FROM quality_sizes; COMMIT;']) assert.throws(() => read(open), /must start with BEGIN; and end with COMMIT;/, open)
    assert.throws(() => one("INSERT INTO custom_formats VALUES ('x)"), /a quote in it does not end/)
  })
})

describe('secrets in a layer', () => {
  const indexer = (line) => `[[indexer]]\nname = "A"\nkind = "newznab"\nbase_url = "http://a.test/"\n${line}\n`

  test('come from a file or the environment', (t) => {
    const file = layerDir(t, { 'seed.toml': SEED, 'provision.toml': indexer('api_key_file = "k"'), k: 'from-file\n' })
    assert.equal(seedOf(t, [file]).seed.indexers.at(-1).secret, 'from-file')
    const env = layerDir(t, { 'seed.toml': SEED, 'provision.toml': indexer('api_key_env = "SOME_KEY"') })
    assert.equal(seedOf(t, [env], { env: { SOME_KEY: 'from-env' } }).seed.indexers.at(-1).secret, 'from-env')
  })

  test('an inline one, a missing one and a broken file are refused, and no error shows a value', (t) => {
    const user = (line) => `[[user]]\nusername = "someone"\nkind = "admin"\n${line}\n`
    const cases = [
      { 'provision.toml': indexer('api_key = "HUSH"') },
      { 'provision.toml': indexer('api_key_file = "missing"') },
      { 'provision.toml': indexer('api_key_env = "UNSET_KEY"') },
      { 'provision.toml': indexer('api_key = HUSH') },
      { 'provision.toml': indexer('api_key_file = "k" HUSH'), k: 'x' },
      { 'users.toml': user('password = "HUSH-HUSH-HUSH"') },
      { 'users.toml': user('password_file = "k"'), k: 'HUSH' }, // too short for moss
    ]
    for (const files of cases) {
      const dir = layerDir(t, { 'seed.toml': SEED, ...files })
      assert.throws(() => seedOf(t, [dir]), (e) => {
        assert.ok(!e.message.includes('HUSH'), e.message)
        assert.ok(e.message.includes(dir), `names the file: ${e.message}`)
        return true
      })
    }
  })
})

describe('applySeed', () => {
  test('fills an empty moss, and a second run changes nothing', async (t) => {
    const moss = await fakeMoss(t)
    const { seed } = seedOf(t)
    const first = await moss.apply(seed, { wait: true })
    assert.equal(first.changed.length, 0)
    assert.deepEqual(moss.users.map((u) => u.username), ['admin', 'power', 'family', 'kids', 'guest'])
    const [films, shows] = moss.libraries.map((l) => l.id)
    assert.deepEqual(moss.user('family').library_ids, [films, shows])
    assert.deepEqual(moss.user('kids').library_ids, [shows])
    assert.deepEqual(moss.user('guest').library_ids, [])
    assert.equal(moss.indexers[0].download_client_id, moss.clients[0].id)
    assert.ok(moss.indexers[0].secret && moss.clients[0].secret)

    const second = await moss.apply(seed)
    assert.deepEqual([second.made, second.changed, moss.writes], [[], [], []])
    assert.ok(second.same > 0)
  })

  test('the state file holds no secret and is private', async (t) => {
    const moss = await fakeMoss(t)
    const { seed } = seedOf(t)
    await moss.apply(seed)
    const file = path.join(moss.dataDir, 'dev-seed-state.json')
    const text = fs.readFileSync(file, 'utf8')
    for (const secret of [...seed.users.map((u) => u.password), seed.indexers[0].secret]) assert.ok(!text.includes(secret))
    assert.equal(fs.statSync(file).mode & 0o777, 0o600)
  })

  test('a seed that failed half way goes on from there, and the guard knows its users', async (t) => {
    const moss = await fakeMoss(t)
    const { seed } = seedOf(t)
    moss.fail = (method, route) => method === 'POST' && route === '/libraries'
    await assert.rejects(moss.apply(seed), /library Sample films: POST .* answered 500 internal/)
    assert.deepEqual(basePasswordUsers(moss.dataDir), ['admin'])
    moss.fail = null
    await moss.apply(seed)
    assert.equal(moss.users.length, 5)
    assert.equal(moss.indexers.length, 1)
  })

  test('a changed row is sent with its secret, also to a new address', async (t) => {
    const moss = await fakeMoss(t)
    const files = (port, key = 'api_key_file = "k"') => ({ 'seed.toml': SEED, k: 'the-key', 'provision.toml': `[[indexer]]\nname = "A"\nkind = "newznab"\nbase_url = "http://127.0.0.1:${port}/"\n${key}\n` })
    const media = tmp(t)
    await moss.apply(seedOf(t, [layerDir(t, files(1))], { media }).seed)
    const moved = await moss.apply(seedOf(t, [layerDir(t, files(2))], { media }).seed)
    assert.deepEqual(moved.changed, ['indexer A (base_url, secret)'])
    assert.equal(moss.indexers.at(-1).secret, 'the-key')
    // Without the key moss would answer secret_required: the seed says so before it changes anything.
    await assert.rejects(moss.apply(seedOf(t, [layerDir(t, files(3, ''))], { media }).seed), /its address changes and moss holds a secret for the old one/)
    assert.deepEqual(moss.writes, [])
  })

  test('a row changed in the app goes back to what the layer says, and settings no layer names are kept', async (t) => {
    const moss = await fakeMoss(t)
    const { seed } = seedOf(t)
    await moss.apply(seed)
    Object.assign(moss.indexers[0], { base_url: 'http://127.0.0.1:18091/other', priority: 7, cache_minutes: 0, updated_at: 999 })
    const again = await moss.apply(seed)
    assert.deepEqual(again.changed, ['indexer Mock Newznab (base_url, secret)'])
    assert.equal(moss.indexers[0].base_url, 'http://127.0.0.1:18091/newznab')
    assert.deepEqual([moss.indexers[0].priority, moss.indexers[0].cache_minutes], [7, 0])
  })

  test("an extra layer's password replaces the public one, but not one set in the app", async (t) => {
    const moss = await fakeMoss(t)
    const media = tmp(t)
    await moss.apply(seedOf(t, [], { media }).seed)
    moss.setPassword(moss.user('power').id, 'changed in the app')
    const user = (name, kind) => `[[user]]\nusername = "${name}"\nkind = "${kind}"\npassword_file = "p"\nlibraries = "all"\n`
    const dir = layerDir(t, { 'seed.toml': `${SEED}drop = ["user:family", "user:kids", "user:guest"]\n`, 'users.toml': user('admin', 'admin') + user('power', 'power'), p: 'a-private-password' })
    const { seed } = seedOf(t, [dir], { media })
    const out = await moss.apply(seed)
    assert.ok(out.changed.includes('user admin (password)'))
    assert.ok(out.notes.includes('user power has a password set in the app: kept'))
    assert.deepEqual(basePasswordUsers(moss.dataDir), ['family', 'kids', 'guest'])
    await moss.apply(seed)
    assert.deepEqual(moss.writes, [])
  })

  test('a user the seed did not make is left alone, and a grant is never taken away', async (t) => {
    const moss = await fakeMoss(t)
    const { seed } = seedOf(t)
    await moss.apply(seed)
    const kids = moss.user('kids')
    kids.library_ids = moss.libraries.map((l) => l.id)
    const state = readState(moss.dataDir)
    delete state.users[moss.user('guest').id]
    fs.writeFileSync(path.join(moss.dataDir, 'dev-seed-state.json'), JSON.stringify(state))
    const out = await moss.apply(seed)
    assert.deepEqual(moss.writes, [])
    assert.equal(kids.library_ids.length, 2)
    assert.match(out.notes.join(), /user guest exists and was not made by a seed: left alone/)
  })

  test('conflicts stop the seed before it changes anything', async (t) => {
    const moss = await fakeMoss(t)
    await moss.apply(seedOf(t).seed)
    await assert.rejects(moss.apply(seedOf(t).seed), /does not change either; delete it in the app or rename one/) // another media folder
    assert.deepEqual(moss.writes, [])
  })

  test('checkSeed finds what applySeed would stop at, and changes nothing', async (t) => {
    const moss = await fakeMoss(t)
    const media = tmp(t)
    const { seed } = seedOf(t, [], { media })
    const check = (s, more = {}) => checkSeed({ origin: moss.origin, dataDir: moss.dataDir, seed: s, ...more })
    await check(seed)
    assert.deepEqual([moss.writes, moss.users, fs.existsSync(path.join(moss.dataDir, 'dev-seed-state.json'))], [[], [], false])

    // The folders of the sample media are not linked yet when it runs.
    const later = { ...seed, libraries: seed.libraries.map((l) => ({ ...l, root: `${l.root}/later` })) }
    await assert.rejects(check(later), /later is not a folder/)
    await check(later, { isFolder: () => true })

    await moss.apply(seed)
    moss.setPassword(moss.user('admin').id, 'another password')
    moss.writes.length = 0
    await assert.rejects(check(seed), /cannot sign in as admin/)
    assert.deepEqual(moss.writes, [])
  })

  test('acquisition off: rows are refused, a profile alone is left out', async (t) => {
    const moss = await fakeMoss(t, { acquisition: false })
    await assert.rejects(moss.apply(seedOf(t).seed), /acquisition turned off/)
    assert.deepEqual(moss.writes, [])
    const out = await moss.apply(seedOf(t, [], { mocks: false }).seed)
    assert.match(out.notes.join(), /left out quality profile Anything up to 4K/)
    assert.equal(moss.libraries.length, 2)
  })

  test("a profile that a layer's seed.sql brought to an empty moss is not made twice", async (t) => {
    const moss = await fakeMoss(t)
    moss.profiles.push({ id: 'x', name: 'Anything Up To 4K' })
    const out = await moss.apply(seedOf(t).seed)
    assert.ok(!out.made.some((m) => m.startsWith('quality profile')))
    assert.equal(moss.profiles.length, 1)
  })

  test('a data folder with other users is refused without a value', async (t) => {
    const moss = await fakeMoss(t)
    const { seed } = seedOf(t)
    await moss.apply(seed)
    moss.setPassword(moss.user('admin').id, 'changed in the app')
    await assert.rejects(moss.apply(seed), (e) => /cannot sign in as admin/.test(e.message) && !e.message.includes(seed.admin.password))
  })
})

describe('the --lan guard', () => {
  const run = promisify(execFile)
  const check = (port) => run(process.execPath, [path.join(REPO, 'scripts/dev/seed-state.mjs'), 'lan-check', String(port)]).then(() => null, (e) => { assert.equal(e.code, 1); return e.stderr })

  test('refuses while a base user has the public password, and not once each is changed or disabled', async (t) => {
    const moss = await fakeMoss(t)
    assert.equal(lanRefusal(moss.dataDir), null)
    await moss.apply(seedOf(t).seed)
    assert.match(lanRefusal(moss.dataDir), /password is public .*: admin, power, family, kids, guest/)
    const { port } = moss.server.address()
    assert.match(await check(port), /^refused: .*password is public .*: admin, power/)
    for (const u of moss.users.slice(1)) moss.setPassword(u.id, 'their own password')
    assert.deepEqual(basePasswordUsers(moss.dataDir), ['admin'])
    moss.db.prepare('UPDATE users SET disabled = 1 WHERE id = ?').run(moss.user('admin').id)
    assert.equal(lanRefusal(moss.dataDir), null)
    assert.equal(await check(port), null)
  })

  test('a port is refused when the data folder of what listens there cannot be told', async (t) => {
    const other = net.createServer()
    t.after(() => other.close()) // also when an assertion fails: an open server keeps the run from ending
    await new Promise((r) => other.listen(0, '127.0.0.1', r))
    const { port } = other.address()
    assert.match(await check(port), /cannot tell which data folder .*has no moss.db open/)
    await new Promise((r) => other.close(r))
    assert.match(await check(port), /cannot tell which data folder .*nothing listens there/)
    assert.deepEqual((await fakeMoss(t).then((m) => mossDataDirs(m.server.address().port).map((d) => [d, fs.realpathSync(m.dataDir)]))).map(([a, b]) => a === b), [true])
  })
})

describe('the extra folder', () => {
  test('is $KOWNIP_SEED_DIR, $DEV_SEED_DIR, or .secrets/moss-seed', () => {
    assert.deepEqual(extraDir({ env: { KOWNIP_SEED_DIR: '/a', DEV_SEED_DIR: '/b' }, root: '/r' }).dir, '/a')
    assert.deepEqual(extraDir({ env: { DEV_SEED_DIR: '/b' }, root: '/r' }).dir, '/b')
    assert.deepEqual(extraDir({ env: {}, root: '/r' }), { dir: '/r/.secrets/moss-seed', named: null })
  })

  test('with no seed.toml it is a legacy one; a named one must exist', (t) => {
    const dir = tmp(t)
    assert.equal(extraKind({ dir, named: null }), 'legacy')
    fs.writeFileSync(path.join(dir, 'seed.toml'), SEED)
    assert.equal(extraKind({ dir, named: null }), 'toml')
    assert.equal(extraKind({ dir: path.join(dir, 'nope'), named: null }), 'none')
    assert.throws(() => extraKind({ dir: path.join(dir, 'nope'), named: 'KOWNIP_SEED_DIR' }), /does not exist/)
  })
})

describe('exportLayer', () => {
  test('writes a layer that reads back, with no secret and without the base rows', async (t) => {
    const moss = await fakeMoss(t)
    const media = tmp(t)
    await moss.apply(seedOf(t, [], { media, mocks: false }).seed)
    const own = tmp(t)
    moss.db.prepare("INSERT INTO libraries VALUES ('own', 'Films', 'movies', ?, 'manual', 0, 1, 1)").run(own)
    moss.db.prepare("INSERT INTO indexers VALUES ('i', 'mine', ?, 'SEALED')").run(JSON.stringify({ name: 'Mine', kind: 'newznab', base_url: 'http://a.test/' }))
    moss.db.prepare("INSERT INTO quality_profiles VALUES ('p', 'anything up to 4k')").run()

    const base = readLayer(BASE_DIR, { base: true, hostname: HOST, vars: { SEED_MEDIA: media, MOCKS_PORT: 18091 } })
    const dir = path.join(tmp(t), 'layer')
    const { counts, missing } = exportLayer({ dataDir: moss.dataDir, dir, base, hostname: `${HOST}.local` })
    assert.deepEqual(counts, { clients: 0, indexers: 1, libraries: 1, users: 0 })
    assert.deepEqual(missing, [path.join(dir, 'secrets/indexer-mine')])
    for (const f of fs.readdirSync(dir).filter((f) => f.endsWith('.toml'))) assert.ok(!fs.readFileSync(path.join(dir, f), 'utf8').includes('SEALED'))
    assert.deepEqual(parseToml(fs.readFileSync(path.join(dir, 'seed.toml'), 'utf8')).hosts, [HOST])

    fs.writeFileSync(missing[0], 'the-key', { mode: 0o600 })
    const { seed } = seedOf(t, [dir], { media })
    assert.deepEqual(names(seed.libraries), ['Sample films', 'Sample shows', 'Films'])
    assert.equal(seed.indexers.at(-1).secret, 'the-key')
  })
})

describe('linkInstance', () => {
  test("links the set once: a file moss deleted does not come back, and the cache is not touched by moss's changes", async (t) => {
    const [cache, dest] = [tmp(t), path.join(tmp(t), 'seed-media')]
    const sources = [...new Set(plan(loadManifest(), loadCatalogue(), 'lite').links.map((l) => l.from))]
    // seed-media.test.mjs has the cache's layout; here any existing file stands for each source.
    const { sourcePath } = await import('./seed-media.mjs')
    for (const from of sources) {
      const file = sourcePath(cache, from)
      fs.mkdirSync(path.dirname(file), { recursive: true })
      fs.writeFileSync(file, 'x')
    }
    const added = await linkInstance({ set: 'lite', cache, dest })
    assert.ok(added.length > 0)
    const gone = path.join(dest, added[0])
    fs.rmSync(gone)
    assert.deepEqual(await linkInstance({ set: 'lite', cache, dest, have: added }), [])
    assert.ok(!fs.existsSync(gone))
    assert.ok(sources.every((from) => fs.existsSync(sourcePath(cache, from))))
  })
})
