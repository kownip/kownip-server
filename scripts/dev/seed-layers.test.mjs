// Tests for the seed layers (seed-layers.mjs, provision.mjs), what applies them (seed-apply.mjs, against a small fake
// of moss's API on 127.0.0.1), the state and the --lan guard (seed-state.mjs) and seed-export.mjs:
// `node --test scripts/dev/`. No network, no moss build, and nothing outside temp folders.

import { randomUUID } from 'node:crypto'
import { spawnSync } from 'node:child_process'
import fs from 'node:fs'
import http from 'node:http'
import os from 'node:os'
import path from 'node:path'
import { DatabaseSync } from 'node:sqlite'
import { describe, test } from 'node:test'
import assert from 'node:assert/strict'
import { fileURLToPath } from 'node:url'

import { applySeed } from './seed-apply.mjs'
import { exportLayer } from './seed-export.mjs'
import { BASE_DIR, MOCKS_KEY_FILE, extraDir, extraKind, forMocks, mergeLayers, readLayer, readSecrets } from './seed-layers.mjs'
import { linkInstance, loadCatalogue, loadManifest, plan } from './seed-media.mjs'
import { basePasswordUsers, lanRefusal, readState } from './seed-state.mjs'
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

// ---------------------------------------------------------------------------------------------------------------
// A fake of the routes seed-apply.mjs uses, with moss's rules for secrets, sessions and names. Its users are in a real
// moss.db, which the seed reads for the password hashes. `writes` records every call that changes something.

async function fakeMoss(t, { acquisition = true } = {}) {
  const dataDir = tmp(t)
  const db = new DatabaseSync(path.join(dataDir, 'moss.db'))
  db.exec(`CREATE TABLE users (id TEXT PRIMARY KEY, username TEXT, display_name TEXT, is_admin INTEGER, disabled INTEGER DEFAULT 0, created_at INTEGER);
    CREATE TABLE credentials (user_id TEXT, password_hash TEXT);
    CREATE TABLE user_permissions (user_id TEXT, permission TEXT);
    CREATE TABLE access_grants (principal_id TEXT, scope_id TEXT);
    CREATE TABLE download_clients (id TEXT, name_key TEXT, body TEXT, secret TEXT);
    CREATE TABLE indexers (id TEXT, name_key TEXT, body TEXT, secret TEXT);
    CREATE TABLE quality_profiles (id TEXT, name_key TEXT);
    CREATE TABLE libraries (id TEXT, name TEXT, kind TEXT, root_path TEXT, scan_schedule TEXT, scan_interval_s INTEGER, auto_metadata INTEGER, watch_party_sharing INTEGER);`)
  const moss = { dataDir, db, acquisition, writes: [], indexers: [], clients: [], profiles: [], libraries: [], users: [], fail: null }
  const sessions = new Map()
  let clock = 0
  const passwords = new Map()
  const setPassword = (id, password) => {
    passwords.set(id, password)
    db.prepare('DELETE FROM credentials WHERE user_id = ?').run(id)
    db.prepare('INSERT INTO credentials VALUES (?, ?)').run(id, `salt-${++clock}`) // a hash is new each time
  }
  moss.setPassword = setPassword
  const addUser = (b, is_admin) => {
    const user = { id: randomUUID(), username: b.username, display_name: b.display_name, is_admin, permissions: b.permissions ?? [], library_ids: [] }
    moss.users.push(user)
    db.prepare('INSERT INTO users VALUES (?, ?, ?, ?, 0, ?)').run(user.id, user.username, user.display_name, is_admin ? 1 : 0, ++clock)
    setPassword(user.id, b.password)
    return user
  }
  const session = (user) => { const token = randomUUID(); sessions.set(token, user); return { token, user } }
  const bad = (status, code, field) => Object.assign(new Error(code), { answer: { status, body: { error: { code, message: 'no', details: { field } } } } })
  const address = (r) => (r.base_url ? new URL(r.base_url).host : `${r.host}:${r.port}`)
  const shown = ({ secret, ...row }, key) => ({ ...row, [key]: !!secret })
  // The rows with a secret: a PUT replaces the row, and one without the secret keeps it only for the same address.
  const secretTable = (list, secretField, setField) => ({
    GET: () => ({ items: list.map((r) => shown(r, setField)) }),
    POST: (b) => { const { [secretField]: secret, ...rest } = b; const row = { ...rest, id: randomUUID(), secret, updated_at: ++clock }; list.push(row); return shown(row, setField) },
    PUT: (b, id) => {
      const row = list.find((r) => r.id === id)
      const { [secretField]: secret, ...rest } = b
      if (row.secret && secret === undefined && address(rest) !== address(row)) throw bad(400, 'secret_required', secretField)
      Object.assign(row, rest, { secret: secret ?? row.secret, updated_at: ++clock })
      return shown(row, setField)
    },
  })
  const tables = { '/admin/indexers': secretTable(moss.indexers, 'api_key', 'api_key_set'), '/admin/download-clients': secretTable(moss.clients, 'secret', 'secret_set') }

  const answer = (method, route, body, user) => {
    if (route === '/auth/setup') {
      if (method === 'GET') return { needs_setup: moss.users.length === 0 }
      return session(addUser(body, true))
    }
    if (route === '/auth/login') {
      const found = moss.users.find((u) => u.username === body.username)
      if (!found || passwords.get(found.id) !== body.password) throw bad(401, 'invalid_credentials')
      return session(found)
    }
    if (route === '/server') return { acquisition: moss.acquisition }
    if (!user) throw bad(401, 'unauthenticated')
    if (route === '/auth/password') { setPassword(user.id, body.new_password); return {} }
    const [, base, id, sub] = /^(\/admin\/[a-z-]+|\/libraries)(?:\/([^/]+))?(?:\/([a-z]+))?$/.exec(route) ?? []
    if (['/admin/indexers', '/admin/download-clients', '/admin/quality-profiles'].includes(base) && !moss.acquisition) throw bad(404, 'not_found')
    if (tables[base]) return tables[base][method](body, id)
    if (base === '/admin/quality-profiles') {
      if (method === 'GET') return { items: moss.profiles }
      if (moss.profiles.some((p) => p.name.toLowerCase() === body.name.toLowerCase())) throw bad(409, 'profile_name_taken', 'name')
      moss.profiles.push({ id: randomUUID(), ...body })
      return moss.profiles.at(-1)
    }
    if (base === '/libraries') {
      if (sub === 'scan') return { state: 'completed' }
      if (method === 'GET') return { items: moss.libraries }
      if (method === 'POST') {
        moss.libraries.push({ id: randomUUID(), ...body })
        const l = moss.libraries.at(-1)
        db.prepare("INSERT INTO libraries VALUES (?, ?, ?, ?, 'manual', 0, 1, 1)").run(l.id, l.name, l.kind, l.root_path)
        return l
      }
      return Object.assign(moss.libraries.find((l) => l.id === id), body)
    }
    if (base === '/admin/users') {
      // Two pages, so a listing that reads only the first one is caught.
      if (method === 'GET') return route.includes('?') ? { items: moss.users.slice(1) } : { items: moss.users.slice(0, 1), next_cursor: 'more' }
      if (method === 'POST') return addUser(body, body.is_admin)
      const target = moss.users.find((u) => u.id === id)
      if (sub === 'libraries') { target.library_ids = body.library_ids; return {} }
      const { password, ...rest } = body
      if (password) setPassword(id, password)
      return Object.assign(target, rest)
    }
    throw bad(404, 'not_found')
  }

  const server = http.createServer(async (req, res) => {
    const chunks = []
    for await (const c of req) chunks.push(c)
    const url = new URL(req.url, 'http://x')
    const route = url.pathname.replace('/api/v1', '')
    const body = chunks.length ? JSON.parse(Buffer.concat(chunks)) : undefined
    let status = 200
    let json
    try {
      if (req.method !== 'GET' && route !== '/auth/login') moss.writes.push(`${req.method} ${route}`)
      if (moss.fail?.(req.method, route)) throw bad(500, 'internal')
      json = url.search && route === '/admin/users'
        ? { items: moss.users.slice(1) }
        : answer(req.method, route, body, sessions.get(req.headers.authorization?.slice(7)))
    } catch (e) {
      if (!e.answer) throw e
      status = e.answer.status
      json = e.answer.body
    }
    res.writeHead(status, { 'content-type': 'application/json' })
    res.end(JSON.stringify(json))
  })
  await new Promise((r) => server.listen(0, '127.0.0.1', r))
  t.after(() => { server.close(); server.closeAllConnections(); db.close() })
  moss.origin = `http://127.0.0.1:${server.address().port}`
  moss.apply = (seed, options = {}) => { moss.writes.length = 0; return applySeed({ origin: moss.origin, dataDir, seed, ...options }) }
  moss.user = (name) => moss.users.find((u) => u.username === name)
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
    const ok = layerDir(t, { 'seed.toml': SEED, 'seed.sql': "BEGIN;\nINSERT INTO quality_profiles (id) VALUES ('a');\nCOMMIT;\n" })
    assert.equal(seedOf(t, [ok]).seed.sql.length, 1)
    const bad = layerDir(t, { 'seed.toml': SEED, 'seed.sql': "INSERT INTO indexers (id) VALUES ('a');\n" })
    assert.throws(() => seedOf(t, [bad]), /it writes the table indexers/)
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

  test('provisionOnly touches only indexers and clients, and needs a user', async (t) => {
    const moss = await fakeMoss(t)
    const { seed } = seedOf(t)
    await assert.rejects(moss.apply(seed, { provisionOnly: true }), /has no users yet/)
    await moss.apply(seedOf(t, [], { mocks: false }).seed)
    const out = await moss.apply(seed, { provisionOnly: true })
    assert.deepEqual(out.made, ['download client Mock SABnzbd', 'indexer Mock Newznab'])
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
  const check = (dir) => spawnSync(process.execPath, [path.join(REPO, 'scripts/dev/seed-state.mjs'), 'lan-check', dir], { encoding: 'utf8' })

  test('refuses while a base user has the public password, and not once each is changed or disabled', async (t) => {
    const moss = await fakeMoss(t)
    assert.equal(lanRefusal(moss.dataDir), null)
    await moss.apply(seedOf(t).seed)
    assert.match(lanRefusal(moss.dataDir), /password is public .*: admin, power, family, kids, guest/)
    assert.equal(check(moss.dataDir).status, 1)
    for (const u of moss.users.slice(1)) moss.setPassword(u.id, 'their own password')
    assert.deepEqual(basePasswordUsers(moss.dataDir), ['admin'])
    moss.db.prepare('UPDATE users SET disabled = 1 WHERE id = ?').run(moss.user('admin').id)
    assert.equal(lanRefusal(moss.dataDir), null)
    assert.equal(check(moss.dataDir).status, 0)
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
