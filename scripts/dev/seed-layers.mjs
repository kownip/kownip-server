// Reads the seed layers `./dev` applies (seed/README.md): the base layer in seed/base, then this machine's extra
// layer, merged by name. Everything is read and checked here, before anything is changed; seed-apply.mjs applies it.
//
// Errors name the file and the row, never a value.

import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

import { expandVars, onlyKeys, readProvision, readSecret, rowsOf, secretRef } from './provision.mjs'
import { parseToml } from './seed-media-toml.mjs'

const here = path.dirname(fileURLToPath(import.meta.url))
export const BASE_DIR = path.resolve(here, '../../seed/base')
export const MOCKS_KEY_FILE = path.join(BASE_DIR, 'mocks-api-key')

// What a user's `kind` means to moss.
export const USER_KINDS = {
  admin: { is_admin: true, permissions: [] },
  power: { is_admin: false, permissions: ['request_advanced'] },
  family: { is_admin: false, permissions: [] },
  kids: { is_admin: false, permissions: [] },
  guest: { is_admin: false, permissions: [] },
}

// The tables a TOML layer's seed.sql holds: what the TOML files do not cover. They hold no secret. It may also set the
// default profile (acquisition_defaults).
export const LAYER_SQL_TABLES = ['custom_formats', 'quality_profiles', 'quality_sizes']

// ---------------------------------------------------------------------------------------------------------------
// The extra layer's folder

// Where this machine's extra layer is: KOWNIP_SEED_DIR (or DEV_SEED_DIR, its old name), else .secrets/moss-seed in
// the workspace folder. `named`: a variable names it.
export function extraDir({ env, root }) {
  const variable = ['KOWNIP_SEED_DIR', 'DEV_SEED_DIR'].find((v) => env[v])
  return variable
    ? { dir: path.resolve(env[variable]), named: variable }
    : { dir: path.join(root, '.secrets', 'moss-seed'), named: null }
}

// 'none', 'toml', or 'legacy': a folder from before the layers (seed.sql, secret.key, users.json and no seed.toml).
// A legacy folder is applied alone, as it always was, without the base layer.
export function extraKind({ dir, named }) {
  if (!fs.existsSync(dir)) {
    if (named) throw new Error(`${named} names ${dir}, which does not exist`)
    return 'none'
  }
  return fs.existsSync(path.join(dir, 'seed.toml')) ? 'toml' : 'legacy'
}

// ---------------------------------------------------------------------------------------------------------------
// One layer

function readToml(file, { optional = true } = {}) {
  let text
  try { text = fs.readFileSync(file, 'utf8') } catch (e) {
    if (optional && e.code === 'ENOENT') return {}
    throw new Error(`cannot read ${file} (${e.code})`)
  }
  try { return parseToml(text) } catch (e) { throw new Error(`${file}: ${e.message}`) }
}

const isStrings = (v) => Array.isArray(v) && v.every((x) => typeof x === 'string' && x)

// `LittleLaptop` in a seed.toml also means `LittleLaptop.local`: macOS adds the domain of the network it is on.
export function hostMatches(allowed, hostname) {
  const [a, h] = [allowed.toLowerCase(), hostname.toLowerCase()]
  return a === h || (!a.includes('.') && a === h.split('.')[0])
}

const DROP = /^(indexer|client|profile|user|library):(.+)$/

function readSeedToml(dir, { base, hostname }) {
  const file = path.join(dir, 'seed.toml')
  const doc = readToml(file, { optional: false })
  onlyKeys(doc, ['name', 'hosts', 'drop'], file)
  if (typeof doc.name !== 'string' || !doc.name) throw new Error(`${file}: name is missing`)
  if (doc.drop !== undefined && !isStrings(doc.drop)) throw new Error(`${file}: drop must be a list of names such as "user:guest"`)
  if (!base) {
    if (!isStrings(doc.hosts) || doc.hosts.length === 0) throw new Error(`${file}: hosts must list the machines this layer may run on (this one is "${hostname.split('.')[0]}")`)
    if (!doc.hosts.some((h) => hostMatches(h, hostname))) {
      throw new Error(`the seed layer in ${dir} is not for this machine: its seed.toml allows ${doc.hosts.join(', ')} and this is ${hostname}. Nothing was changed`)
    }
  }
  const drop = (doc.drop ?? []).map((text) => {
    const m = DROP.exec(text)
    if (!m) throw new Error(`${file}: drop "${text}" must start with indexer:, client:, profile:, user: or library:`)
    return { table: m[1], name: m[2].trim(), where: `${file}: drop "${text}"` }
  })
  return { name: doc.name, drop }
}

function readUsers(dir, { base }) {
  const file = path.join(dir, 'users.toml')
  const doc = readToml(file)
  onlyKeys(doc, ['user'], file)
  return rowsOf(doc, 'user', 'username', file).map((row) => {
    const where = `${file}: user "${row.username}"`
    onlyKeys(row, ['username', 'display_name', 'kind', 'password', 'password_file', 'password_env', 'libraries'], where)
    if (!/^[a-z0-9._-]{3,32}$/.test(row.username)) throw new Error(`${where}: a username is 3 to 32 characters of a-z, 0-9, dot, underscore and dash`)
    if (!Object.hasOwn(USER_KINDS, row.kind ?? '')) throw new Error(`${where}: kind must be one of ${Object.keys(USER_KINDS).join(', ')}`)
    const libraries = row.libraries ?? (row.kind === 'admin' ? 'all' : [])
    if (libraries !== 'all' && !isStrings(libraries)) throw new Error(`${where}: libraries must be "all" or a list of library names`)
    let password
    if (base && typeof row.password === 'string' && row.password) password = { value: row.password }
    else password = secretRef(row, 'password', { dir, where })
    if (!password) throw new Error(`${where}: password_file or password_env is missing`)
    return { name: row.username, display_name: row.display_name ?? row.username, kind: row.kind, libraries, password, base, where }
  })
}

const LIBRARY_OPTIONS = ['scan_schedule', 'auto_metadata', 'watch_party_sharing']

function readLibraries(dir, { vars }) {
  const file = path.join(dir, 'libraries.toml')
  const doc = readToml(file)
  onlyKeys(doc, ['library'], file)
  return rowsOf(doc, 'library', 'name', file).map((raw) => {
    const where = `${file}: library "${raw.name}"`
    onlyKeys(raw, ['name', 'kind', 'root', ...LIBRARY_OPTIONS], where)
    const row = expandVars(raw, vars, where)
    if (!['movies', 'shows'].includes(row.kind)) throw new Error(`${where}: kind must be movies or shows`)
    if (typeof row.root !== 'string' || !path.isAbsolute(row.root)) throw new Error(`${where}: root must be an absolute path`)
    return {
      name: row.name.trim(), kind: row.kind, root: path.normalize(row.root).replace(/(.)\/+$/, '$1'),
      options: Object.fromEntries(LIBRARY_OPTIONS.filter((o) => row[o] !== undefined).map((o) => [o, row[o]])),
      where,
    }
  })
}

// Quality profiles in short: `qualities` worst first, each one allowed, and the `cutoff` one of them. moss has none of
// its own, and judges no release without one.
function readProfiles(dir) {
  const file = path.join(dir, 'profiles.toml')
  const doc = readToml(file)
  onlyKeys(doc, ['quality_profile'], file)
  return rowsOf(doc, 'quality_profile', 'name', file).map((row) => {
    const where = `${file}: quality_profile "${row.name}"`
    onlyKeys(row, ['name', 'qualities', 'cutoff', 'upgrade_allowed'], where)
    if (!isStrings(row.qualities) || row.qualities.length === 0) throw new Error(`${where}: qualities must be a list of quality keys, worst first`)
    const cutoff = row.qualities.indexOf(row.cutoff)
    if (cutoff < 0) throw new Error(`${where}: cutoff must be one of its qualities`)
    const items = row.qualities.map((q) => ({ qualities: [q], allowed: true }))
    return { name: row.name.trim(), input: { name: row.name.trim(), items, cutoff, upgrade_allowed: row.upgrade_allowed ?? true }, where }
  })
}

// SQL as SQLite reads it: its statements, each a list of tokens { word } (a bare word, in upper case), { quoted } (the
// text in any of the four quotes) or { other } (one character). Null when a quote does not end.
function sqlStatements(sql) {
  const token = /[ \t\n\f\r]+|--[^\n]*|\/\*[\s\S]*?(?:\*\/|$)|'((?:[^']|'')*)'|"((?:[^"]|"")*)"|`((?:[^`]|``)*)`|\[([^\]]*)\]|([A-Za-z_\u0080-\uffff][\w$\u0080-\uffff]*)|([\s\S])/g
  const statements = [[]]
  for (const [, single, double, tick, bracket, word, other] of sql.matchAll(token)) {
    const quoted = single ?? double ?? tick ?? bracket
    if (quoted !== undefined) statements.at(-1).push({ quoted })
    else if (word !== undefined) statements.at(-1).push({ word: word.toUpperCase() })
    else if (other === ';') statements.push([])
    else if (["'", '"', '`', '['].includes(other)) return null
    else if (other !== undefined) statements.at(-1).push({ other })
  }
  return statements.filter((s) => s.length > 0)
}

// The table that a statement writes (lower case) when it is a plain INSERT, REPLACE, UPDATE or DELETE, else null.
function writtenTable(tokens) {
  const words = tokens.map((t) => t.word)
  const or = (i) => (words[i] === 'OR' && ['ROLLBACK', 'ABORT', 'FAIL', 'IGNORE', 'REPLACE'].includes(words[i + 1]) ? i + 2 : i)
  let i
  if (words[0] === 'INSERT') i = or(1)
  else if (words[0] === 'UPDATE') i = or(1) - 1
  else if (words[0] === 'REPLACE' || words[0] === 'DELETE') i = 1
  else return null
  if (words[0] !== 'UPDATE' && words[i] !== (words[0] === 'DELETE' ? 'FROM' : 'INTO')) return null
  const name = tokens[i + 1]
  if (tokens[i + 2]?.other === '.') return null // a table of another schema
  return (name?.word ?? name?.quoted)?.toLowerCase() ?? null
}

// A TOML layer's seed.sql: the custom formats, quality profiles and quality sizes, which no TOML file covers yet
// (`./dev seed-export --sql` writes it). The rows the TOML files do cover may not be in it: they would fight. So it is one
// transaction of writes to those tables, and a statement that is not recognised as one is refused.
function readLayerSql(dir) {
  const file = path.join(dir, 'seed.sql')
  if (!fs.existsSync(file)) return null
  const sql = fs.readFileSync(file, 'utf8')
  const allowed = [...LAYER_SQL_TABLES, 'acquisition_defaults']
  const hint = `beside a seed.toml it may hold only writes to ${LAYER_SQL_TABLES.join(', ')} (./dev seed-export --sql writes that)`
  const statements = sqlStatements(sql)
  if (!statements) throw new Error(`${file}: a quote in it does not end`)
  const isOnly = (tokens, first, more) => first.includes(tokens?.[0].word) && tokens.slice(1).every((t) => more.includes(t.word))
  if (statements.length < 2 || !isOnly(statements[0], ['BEGIN'], ['DEFERRED', 'IMMEDIATE', 'EXCLUSIVE', 'TRANSACTION']) || !isOnly(statements.at(-1), ['COMMIT', 'END'], ['TRANSACTION'])) {
    throw new Error(`${file}: it must start with BEGIN; and end with COMMIT; so that it applies whole or not at all`)
  }
  for (const [i, tokens] of statements.slice(1, -1).entries()) {
    const table = writtenTable(tokens)
    if (table === null) throw new Error(`${file}: statement ${i + 2} (${tokens[0].word ?? '?'}) is not a plain INSERT, REPLACE, UPDATE or DELETE; ${hint}`)
    if (!allowed.includes(table)) throw new Error(`${file}: it writes the table ${table}; ${hint}`)
  }
  return { file, sql }
}

export function readLayer(dir, { base = false, hostname, vars }) {
  const { name, drop } = readSeedToml(dir, { base, hostname }) // the host lock, before the rest is read
  if (!base && fs.existsSync(path.join(dir, 'media.toml'))) throw new Error(`${path.join(dir, 'media.toml')}: only the base layer fetches media; point a library's root at the folder instead`)
  const file = path.join(dir, 'provision.toml')
  const catalogue = path.join(dir, 'catalogue')
  return {
    name, dir, base, drop,
    ...readProvision(readToml(file), { dir, file, vars }),
    profiles: readProfiles(dir),
    users: readUsers(dir, { base }),
    libraries: readLibraries(dir, { vars }),
    sql: base ? null : readLayerSql(dir),
    catalogue: fs.existsSync(path.join(catalogue, 'titles.json')) ? catalogue : null,
  }
}

// ---------------------------------------------------------------------------------------------------------------
// The layers together

const TABLES = { indexer: 'indexers', client: 'clients', profile: 'profiles', user: 'users', library: 'libraries' }

// The layers in order; a later one drops rows of the ones below it, then adds its own, replacing a row that has the
// same name (ignoring case).
export function mergeLayers(layers) {
  const seed = { layers, sql: layers.map((l) => l.sql).filter(Boolean), catalogues: layers.map((l) => l.catalogue).filter(Boolean) }
  const maps = Object.fromEntries(Object.values(TABLES).map((t) => [t, new Map()]))
  for (const [index, layer] of layers.entries()) {
    for (const { table, name, where } of layer.drop) {
      if (!maps[TABLES[table]].delete(name.toLowerCase())) throw new Error(`${where}: no layer below has it`)
    }
    for (const table of Object.values(TABLES)) {
      for (const row of layer[table]) {
        const key = row.name.toLowerCase()
        const below = maps[table].get(key)
        // A database seeded before this layer was added still has the lower layer's password.
        maps[table].set(key, { ...row, layer: index, ...(table === 'users' && below ? { below: [below.password, ...(below.below ?? [])] } : {}) })
      }
    }
  }
  for (const [table, map] of Object.entries(maps)) seed[table] = [...map.values()]
  const libraries = new Set(maps.libraries.keys())
  for (const u of seed.users) {
    if (u.libraries === 'all') continue
    for (const l of u.libraries) if (!libraries.has(l.toLowerCase())) throw new Error(`${u.where}: no layer has a library "${l}"`)
  }
  const roots = new Map()
  for (const l of seed.libraries) {
    if (roots.has(l.root)) throw new Error(`${l.where}: the library "${roots.get(l.root)}" already uses ${l.root}`)
    roots.set(l.root, l.name)
  }
  // The user who makes the rest: an admin of the last layer that has one.
  const admins = seed.users.filter((u) => u.kind === 'admin').sort((a, b) => b.layer - a.layer)
  if (admins.length === 0) throw new Error(`no seed layer has an admin user (${layers.map((l) => path.join(l.dir, 'users.toml')).join(', ')})`)
  seed.admin = admins[0]
  return seed
}

// Without the rows that need the mocks, when they do not run. { seed, skipped: names }.
export function forMocks(seed, mocks) {
  if (mocks) return { seed, skipped: [] }
  const skipped = [...seed.clients, ...seed.indexers].filter((r) => r.requires === 'mocks').map((r) => r.name)
  const keep = (rows) => rows.filter((r) => r.requires !== 'mocks')
  return { seed: { ...seed, clients: keep(seed.clients), indexers: keep(seed.indexers) }, skipped }
}

// Reads every secret the rows name, so a missing file stops the seed before anything changes.
export function readSecrets(seed, env) {
  const read = (ref) => (ref ? readSecret(ref, env) : null)
  const users = seed.users.map((u) => {
    const password = read(u.password)
    if ([...password].length < 12) throw new Error(`${u.where}: moss needs a password of at least 12 characters`)
    return { ...u, password, below: (u.below ?? []).map(read) }
  })
  return {
    ...seed,
    users,
    admin: users.find((u) => u.name === seed.admin.name),
    indexers: seed.indexers.map((r) => ({ ...r, secret: read(r.secret) })),
    clients: seed.clients.map((r) => ({ ...r, secret: read(r.secret), passwords: (r.accounts ?? []).map((a) => read(a.secret)) })),
  }
}
