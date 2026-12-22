// Writes this machine's extra seed layer (seed/README.md) from a data folder: seed.toml, provision.toml, users.toml
// and libraries.toml. Names and settings only: a secret is written as a reference to a file, never as a value, and
// the owner puts the value there. References the layer already has are kept.

import fs from 'node:fs'
import path from 'node:path'
import { DatabaseSync } from 'node:sqlite'

import { PROVISION_FIELDS } from './provision.mjs'
import { parseToml } from './seed-media-toml.mjs'
import { readState } from './seed-state.mjs'

const lower = (s) => s.toLowerCase()
const slug = (name) => lower(name).normalize('NFKD').replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '') || 'unnamed'

function tomlValue(v) {
  if (typeof v === 'string') return `"${v.replace(/[\\"]/g, '\\$&').replace(/[\u0000-\u001f\u007f]/g, (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, '0')}`)}"`
  if (Array.isArray(v)) return `[${v.map(tomlValue).join(', ')}]`
  if (typeof v === 'object') return `{ ${Object.entries(v).map(([k, x]) => `${k} = ${tomlValue(x)}`).join(', ')} }`
  return String(v)
}
const isSet = (v) => v !== null && v !== undefined && v !== '' && !(Array.isArray(v) && v.length === 0)
const table = (header, fields) => [`[[${header}]]`, ...Object.entries(fields).filter(([, v]) => isSet(v)).map(([k, v]) => `${k} = ${tomlValue(v)}`)].join('\n')
const pick = (row, fields) => Object.fromEntries(fields.map((f) => [f, row[f]]))

// Through a .partial file and a rename; a file with other content is kept beside it as <name>.previous.
function writeFile(file, text) {
  const old = fs.existsSync(file) ? fs.readFileSync(file, 'utf8') : null
  if (old === text) return
  if (old !== null) fs.writeFileSync(`${file}.previous`, old, { mode: 0o600 })
  fs.writeFileSync(`${file}.partial`, text, { mode: 0o600 })
  fs.renameSync(`${file}.partial`, file)
}

// What `dir` holds now, for the references: a row by name of `table` in `file`.
function reader(dir) {
  const docs = new Map()
  return (file, name, table) => {
    const at = path.join(dir, file)
    if (!docs.has(file)) {
      try { docs.set(file, fs.existsSync(at) ? parseToml(fs.readFileSync(at, 'utf8')) : {}) } catch (e) { throw new Error(`${at}: ${e.message}`) }
    }
    return (docs.get(file)[table] ?? []).find((r) => lower(r.name ?? r.username ?? '') === lower(name))
  }
}

// Exports the rows of `dataDir`/moss.db to `dir`. `base` is the base layer (readLayer): its rows come from the repo,
// so they are not repeated, and a new seed.toml drops the base users, libraries and profiles this data folder does not have.
// Returns { counts, missing }: `missing` are the secret files the owner still has to write.
export function exportLayer({ dataDir, dir, base, hostname }) {
  const file = path.join(dataDir, 'moss.db')
  if (!fs.existsSync(file)) throw new Error(`${file} does not exist`)
  const db = new DatabaseSync(file, { readOnly: true })
  let rows
  try {
    db.exec('BEGIN') // one snapshot for every table
    rows = {
      clients: db.prepare("SELECT id, body, secret <> '' AS has_secret FROM download_clients ORDER BY name_key").all(),
      indexers: db.prepare("SELECT id, body, secret <> '' AS has_secret FROM indexers ORDER BY name_key").all(),
      libraries: db.prepare('SELECT id, name, kind, root_path, scan_schedule, scan_interval_s, auto_metadata, watch_party_sharing FROM libraries ORDER BY lower(name)').all(),
      users: db.prepare('SELECT id, username, display_name, is_admin, disabled FROM users ORDER BY created_at, username').all(),
      profiles: db.prepare('SELECT name_key FROM quality_profiles').all(),
      permissions: db.prepare('SELECT user_id, permission FROM user_permissions').all(),
      grants: db.prepare('SELECT principal_id, scope_id FROM access_grants').all(),
    }
    db.exec('COMMIT')
  } finally { db.close() }

  const now = reader(dir)
  // Made by the base layer: the seed remembers it by id, so an own row that only has the name of a base row is exported.
  const state = readState(dataDir)
  const fromBase = (kind, list, id, name) => list.some((r) => lower(r.name) === lower(name)) && (kind === 'user' ? !!state.users[id]?.base : state.rows[`${kind}:${lower(name)}`]?.id === id)
  const missing = []
  const counts = {}
  // The reference `held` has for `field`, else a new one to `file`.
  const reference = (held, field, name) => {
    if (held?.[`${field}_env`]) return { [`${field}_env`]: held[`${field}_env`] }
    const ref = held?.[`${field}_file`] ?? name
    if (!fs.existsSync(path.resolve(dir, ref))) missing.push(path.resolve(dir, ref))
    return { [`${field}_file`]: ref }
  }
  const head = '# Written by ./dev seed-export. Secrets are references only (seed/README.md).\n'
  const write = (name, tables) => writeFile(path.join(dir, name), `${head}\n${tables.join('\n\n')}\n`)

  const provision = []
  const clientNames = new Map()
  counts.clients = counts.indexers = 0
  for (const row of rows.clients) {
    const body = JSON.parse(row.body)
    clientNames.set(row.id, body.name)
    const held = now('provision.toml', body.name, 'download_client')
    if (!held && fromBase('client', base.clients, row.id, body.name)) continue
    counts.clients++
    const builtIn = ['usenet', 'torrent'].includes(body.kind)
    const settings = pick(body, PROVISION_FIELDS.client)
    if (builtIn) for (const f of ['host', 'port', 'use_tls', 'url_base', 'username']) delete settings[f]
    else if (!settings.port) delete settings.port
    provision.push(table('download_client', { ...settings, ...(!builtIn && row.has_secret ? reference(held, 'secret', `secrets/client-${slug(body.name)}`) : {}) }))
    for (const account of body.accounts ?? []) {
      const heldAccount = held?.account?.find((a) => lower(a.name) === lower(account.name))
      provision.push(table('download_client.account', { ...pick(account, PROVISION_FIELDS.account), ...(account.username || heldAccount ? reference(heldAccount, 'password', `secrets/client-${slug(body.name)}-${slug(account.name)}`) : {}) }))
    }
  }
  for (const row of rows.indexers) {
    const body = JSON.parse(row.body)
    const held = now('provision.toml', body.name, 'indexer')
    if (!held && fromBase('indexer', base.indexers, row.id, body.name)) continue
    counts.indexers++
    provision.push(table('indexer', {
      ...pick(body, PROVISION_FIELDS.indexer),
      download_client: body.download_client_id ? clientNames.get(body.download_client_id) : undefined,
      ...(row.has_secret ? reference(held, 'api_key', `secrets/indexer-${slug(body.name)}`) : {}),
    }))
  }

  const libraries = rows.libraries.filter((l) => now('libraries.toml', l.name, 'library') || !fromBase('library', base.libraries, l.id, l.name))
  counts.libraries = libraries.length
  const libraryTables = libraries.map((l) => table('library', {
    name: l.name, kind: l.kind, root: l.root_path,
    scan_schedule: l.scan_schedule || (l.scan_interval_s ? `${l.scan_interval_s}s` : 'manual'),
    auto_metadata: !!l.auto_metadata, watch_party_sharing: !!l.watch_party_sharing,
  }))

  const users = rows.users.filter((u) => !u.disabled && (now('users.toml', u.username, 'user') || !fromBase('user', base.users, u.id, u.username)))
  counts.users = users.length
  const userTables = users.map((u) => {
    const held = now('users.toml', u.username, 'user')
    const granted = rows.grants.filter((g) => g.principal_id === u.id).map((g) => rows.libraries.find((l) => l.id === g.scope_id)?.name).filter(Boolean)
    const power = rows.permissions.some((p) => p.user_id === u.id && p.permission === 'request_advanced')
    // moss stores no kind: family, kids and guest are the same to it, so a kind the layer has is kept.
    const kind = u.is_admin ? 'admin' : power ? 'power' : ['family', 'kids', 'guest'].includes(held?.kind) ? held.kind : 'family'
    const fields = { username: u.username, display_name: u.display_name, kind, ...reference(held, 'password', `secrets/user-${slug(u.username)}`) }
    return `${table('user', fields)}${u.is_admin ? '' : `\nlibraries = ${tomlValue(granted)}`}`
  })

  fs.mkdirSync(path.join(dir, 'secrets'), { recursive: true, mode: 0o700 })
  write('provision.toml', provision)
  write('users.toml', userTables)
  write('libraries.toml', libraryTables)
  const seedToml = path.join(dir, 'seed.toml')
  if (!fs.existsSync(seedToml)) {
    const gone = (kind, list, have) => list.filter((r) => !have.some((name) => lower(name) === lower(r.name))).map((r) => `${kind}:${r.name}`)
    const drop = [...gone('user', base.users, rows.users.map((u) => u.username)), ...gone('library', base.libraries, rows.libraries.map((l) => l.name)), ...gone('profile', base.profiles, rows.profiles.map((p) => p.name_key))]
    writeFile(seedToml, `# This machine's seed layer: see seed/README.md in the repo.\nname = "extra"\n# The machines it may run on.\nhosts = ${tomlValue([hostname.split('.')[0]])}\n${drop.length ? `# Rows of the base layer this machine does not have.\ndrop = ${tomlValue(drop)}\n` : ''}`)
  }
  return { counts, missing }
}
