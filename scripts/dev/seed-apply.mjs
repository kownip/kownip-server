// Applies merged seed layers (seed-layers.mjs) to a running moss through its HTTP API: download clients, indexers,
// libraries, users and what they may see. moss seals the secrets and hashes the passwords itself, so a schema change
// does not break a seed.
//
// First everything is read and compared; a conflict stops the seed before anything is changed (checkSeed does only
// that part). Rows are found by name and rows no layer names are left alone. A second run changes nothing:
// <data>/dev-seed-state.json remembers what was sent (seed-state.mjs).
//
// An error names the call and moss's error code, never a value that was sent.

import fs from 'node:fs'
import path from 'node:path'

import { changedFields, clientInput, indexerInput } from './provision.mjs'
import { USER_KINDS } from './seed-layers.mjs'
import { mac, passwordHashes, readState, writeState } from './seed-state.mjs'

class ApiError extends Error {
  constructor(method, route, status, code, field) {
    super(`${method} /api/v1${route} answered ${[status, code, field && `(${field})`].filter(Boolean).join(' ')}`)
    this.status = status
    this.code = code
  }
}

// A client of moss at `origin`. Bearer requests need no Origin check. An aborted `signal` ends a read; a call that
// changes something is let through, so that what it made is remembered.
export function api(origin, signal) {
  let token = ''
  const call = async (method, route, body) => {
    const res = await fetch(`${origin}/api/v1${route}`, {
      method,
      headers: { ...(body === undefined ? {} : { 'content-type': 'application/json' }), ...(token ? { authorization: `Bearer ${token}` } : {}) },
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: method === 'GET' ? signal : undefined,
    })
    const json = await res.json().catch(() => ({}))
    if (!res.ok) {
      const e = json.error ?? json
      throw new ApiError(method, route, res.status, e.code, e.details?.field)
    }
    return json
  }
  return {
    call,
    get: (route) => call('GET', route),
    // Every item of a listing, page by page.
    async list(route) {
      const items = []
      for (let cursor = ''; ;) {
        const page = await call('GET', cursor ? `${route}${route.includes('?') ? '&' : '?'}cursor=${encodeURIComponent(cursor)}` : route)
        items.push(...page.items)
        if (!page.next_cursor) return items
        cursor = page.next_cursor
      }
    },
    async needsSetup() { return (await call('GET', '/auth/setup')).needs_setup },
    // Makes the first administrator and signs in as them; their id.
    async setup(admin) {
      const made = await call('POST', '/auth/setup', { username: admin.name, display_name: admin.display_name, password: admin.password })
      token = made.token
      return made.user.id
    },
    // Signs in with the first password that works; { id, password }.
    async signIn(admin) {
      for (const password of [admin.password, ...admin.below]) {
        try {
          const made = await call('POST', '/auth/login', { username: admin.name, password })
          token = made.token
          return { id: made.user.id, password }
        } catch (e) {
          if (e.status !== 401) throw e
        }
      }
      throw new Error(`cannot sign in as ${admin.name} with the password of ${admin.where}: this data folder has other users, or the password was changed in the app`)
    },
  }
}

// What a step returns when there was nothing to do after all.
const SAME = Symbol('same')

const byName = (rows, field = 'name') => new Map(rows.map((r) => [r[field].toLowerCase(), r]))

const isDirectory = (dir) => !!fs.statSync(dir, { throwIfNoEntry: false })?.isDirectory()
const notAFolder = (lib) => new Error(`${lib.where}: ${lib.root} is not a folder`)
const noClient = (row) => new Error(`${row.where}: there is no download client "${row.client}"`)

// The conflicts of `seed` with a data folder that has no database yet, which can be seen without moss: there every
// library, client and indexer is new. `isFolder(root)`: whether it will be one when the libraries are made.
export function checkNewFolder(seed, isFolder) {
  for (const lib of seed.libraries) if (!isFolder(lib.root)) throw notAFolder(lib)
  const clients = new Set(seed.clients.map((c) => c.name.toLowerCase()))
  for (const row of seed.indexers) if (row.client && !clients.has(row.client.toLowerCase())) throw noClient(row)
}

// Whether applySeed would go through as far as can be told without changing anything: it signs in, reads what moss has
// and compares. Throws the first conflict. `isFolder` as in checkNewFolder.
export async function checkSeed(options) {
  await planSeed(options)
}

// Applies `seed` (its secrets read, readSecrets) to the moss at `origin` that runs on `dataDir`.
// `wait`: return after the first scans of the new libraries. An aborted `signal` ends it before the next step.
// Returns { made, changed, same, notes }.
export async function applySeed({ wait = false, ...options }) {
  const { moss, steps, scans, result } = await planSeed(options)
  const { signal } = options
  for (const s of steps) {
    signal?.throwIfAborted()
    let done
    try { done = await s.run() } catch (e) { throw new Error(`${s.label}: ${e.message}${result.made.length + result.changed.length ? ' (what came before it is seeded)' : ''}`) }
    if (done === SAME) result.same++
    else result[s.kind].push(s.label)
  }
  for (const { name, id } of wait ? scans : []) {
    for (;;) {
      const { state: now } = await moss.get(`/libraries/${id}/scan`)
      if (!['queued', 'running'].includes(now)) { result.notes.push(`scan of ${name}: ${now}`); break }
      await new Promise((r) => setTimeout(r, 300))
    }
  }
  return result
}

// Reads what moss has, throws on a conflict, and returns the steps that change it, in order. It changes nothing itself.
// The steps add the scans they start to `scans`.
async function planSeed({ origin, dataDir, seed, signal, isFolder = isDirectory }) {
  const moss = api(origin, signal)
  const state = readState(dataDir)
  const rows = [...seed.clients, ...seed.indexers]
  // moss answers 404 on all of these while acquisition is off. The rows need it; the profiles only matter with it.
  let { profiles } = seed
  const { acquisition } = rows.length + profiles.length > 0 ? await moss.get('/server') : { acquisition: true }
  if (!acquisition && rows.length > 0) {
    throw new Error(`moss has acquisition turned off in ${dataDir} (Settings, "Find and download media"), so it takes no indexers or download clients; turn it on or drop ${rows.map((r) => r.name).join(', ')}`)
  }

  const fresh = await moss.needsSetup()
  const me = fresh ? null : await moss.signIn(seed.admin)
  const result = { made: [], changed: [], same: 0, notes: [] }
  const scans = []
  if (!acquisition && profiles.length > 0) {
    result.notes.push(`left out quality profile ${profiles.map((p) => p.name).join(', ')}: acquisition is turned off in this data folder (Settings, "Find and download media")`)
    profiles = []
  }
  // Written after every step, so a seed that fails half way is still known (the --lan guard depends on it).
  const remember = (change) => { change(state); writeState(dataDir, state) }
  const rememberUser = (user, id) => {
    const hash = passwordHashes(dataDir).get(id)?.hash
    if (!hash) throw new Error(`${path.join(dataDir, 'moss.db')} has no password for ${user.name}: is this the data folder of the moss at ${origin}?`)
    remember((s) => { s.users[id] = { mac: mac(s, user.password), hash, base: user.base || user.below.includes(user.password), profile: mac(s, [user.display_name, user.kind]) } })
  }
  const steps = []
  const step = (kind, label, run) => steps.push({ kind, label, run })

  // The first user of an empty moss: the rest needs their session.
  if (fresh) step('made', `user ${seed.admin.name}`, async () => rememberUser(seed.admin, await moss.setup(seed.admin)))

  // ---- what moss has now
  const listed = async (wanted, route, field) => byName(wanted && !fresh ? await moss.list(route) : [], field)
  const listProfiles = async () => byName(await moss.list('/admin/quality-profiles'))
  const current = {
    clients: await listed(rows.length > 0, '/admin/download-clients'),
    indexers: await listed(rows.length > 0, '/admin/indexers'),
    profiles: await listed(profiles.length > 0, '/admin/quality-profiles'),
    libraries: await listed(true, '/libraries'),
    users: await listed(true, '/admin/users', 'username'),
  }

  // ---- download clients, then the indexers that name one
  const clientIds = new Map([...current.clients].map(([k, c]) => [k, c.id]))
  const provision = (table, route, row, cur, sent, body) => {
    const key = `${table}:${row.name.toLowerCase()}`
    const label = `${table === 'client' ? 'download client' : table} ${row.name}`
    const seen = state.rows[key]
    if (cur && seen && seen.id === cur.id && seen.updated_at === cur.updated_at && seen.mac === mac(state, sent) && !cur.secret_problem) {
      result.same++
      return
    }
    const store = (saved) => remember((s) => { s.rows[key] = { id: saved.id, updated_at: saved.updated_at, mac: mac(s, sent) } })
    const save = async () => {
      const saved = cur ? await moss.call('PUT', `${route}/${cur.id}`, body()) : await moss.call('POST', route, body())
      if (table === 'client') clientIds.set(row.name.toLowerCase(), saved.id)
      store(saved)
    }
    if (!cur) return step('made', label, save)
    const fields = changedFields(body(), cur)
    const hasSecret = row.secret !== null || (row.passwords ?? []).some((p) => p !== null)
    if (fields.length === 0 && !hasSecret) { result.same++; return }
    // moss does not show a secret, so one the seed has not sent before is sent again.
    step('changed', `${label} (${[...fields, ...(hasSecret ? ['secret'] : [])].join(', ')})`, save)
  }
  for (const row of seed.clients) {
    const cur = current.clients.get(row.name.toLowerCase())
    const body = clientInput(row, { current: cur, secret: row.secret, passwords: row.passwords })
    provision('client', '/admin/download-clients', row, cur, [row.fields, row.secret, (row.accounts ?? []).map((a) => a.fields), row.passwords], () => body)
  }
  const layerClients = new Set(seed.clients.map((c) => c.name.toLowerCase()))
  for (const row of seed.indexers) {
    const cur = current.indexers.get(row.name.toLowerCase())
    const pin = row.client?.toLowerCase()
    if (pin && !layerClients.has(pin) && !clientIds.has(pin)) throw noClient(row)
    // The client's id is known once the client is made, so the body is built when it is sent.
    const body = () => indexerInput(row, { current: cur, secret: row.secret, clientId: pin ? clientIds.get(pin) ?? null : null })
    body()
    provision('indexer', '/admin/indexers', row, cur, [row.fields, row.secret, pin ?? null], body)
  }

  // ---- quality profiles: one that is there stays as it is, so a change made in the app is kept
  for (const profile of profiles) {
    if (current.profiles.has(profile.name.toLowerCase())) result.same++
    else step('made', `quality profile ${profile.name}`, async () => {
      // An empty moss could not be asked before its first user was made, and a layer's seed.sql may have brought it.
      if (fresh && (await listProfiles()).has(profile.name.toLowerCase())) return SAME
      await moss.call('POST', '/admin/quality-profiles', profile.input)
    })
  }

  // ---- libraries
  const libraryIds = new Map([...current.libraries].map(([k, l]) => [k, l.id]))
  for (const lib of seed.libraries) {
    const key = `library:${lib.name.toLowerCase()}`
    const cur = current.libraries.get(lib.name.toLowerCase())
    const save = (id) => remember((s) => { s.rows[key] = { id, mac: mac(s, lib.options) } })
    if (!cur) {
      const taken = [...current.libraries.values()].find((l) => l.root_path === lib.root)
      if (taken) throw new Error(`${lib.where}: the library "${taken.name}" already uses ${lib.root}`)
      if (!isFolder(lib.root)) throw notAFolder(lib)
      step('made', `library ${lib.name}`, async () => {
        const { scan_schedule: schedule, ...rest } = lib.options
        const made = await moss.call('POST', '/libraries', { name: lib.name, kind: lib.kind, root_path: lib.root, ...(schedule === undefined ? {} : { scan_schedule: schedule }) })
        libraryIds.set(lib.name.toLowerCase(), made.id)
        if (Object.keys(rest).length) await moss.call('PATCH', `/libraries/${made.id}`, rest)
        save(made.id)
        await moss.call('POST', `/libraries/${made.id}/scan`)
        scans.push({ name: lib.name, id: made.id })
      })
      continue
    }
    if (cur.kind !== lib.kind || cur.root_path !== lib.root) {
      throw new Error(`${lib.where}: moss has a library with that name for ${cur.kind} at ${cur.root_path}, and does not change either; delete it in the app or rename one`)
    }
    const seen = state.rows[key]
    if (Object.keys(lib.options).length === 0 || (seen?.id === cur.id && seen.mac === mac(state, lib.options))) { result.same++; continue }
    step('changed', `library ${lib.name} (${Object.keys(lib.options).join(', ')})`, async () => {
      await moss.call('PATCH', `/libraries/${cur.id}`, lib.options)
      save(cur.id)
    })
  }

  // ---- users. A user the seed did not make is left alone, and so is a password somebody changed in the app.
  const hashes = passwordHashes(dataDir)
  const layerLibraries = seed.libraries.map((l) => l.name.toLowerCase())
  const namesFor = (user) => (user.kind === 'admin' ? [] : user.libraries === 'all' ? layerLibraries : user.libraries.map((l) => l.toLowerCase())) // an admin sees every library
  const missingGrants = (user, granted) => namesFor(user).filter((n) => !libraryIds.has(n) || !granted.includes(libraryIds.get(n)))
  // Adds what is missing and takes nothing away. The ids of new libraries are known when it runs.
  const grant = (user, id, granted) => moss.call('PUT', `/admin/users/${id}/libraries`, { library_ids: [...new Set([...granted, ...namesFor(user).map((n) => libraryIds.get(n))])] })
  for (const user of seed.users) {
    if (fresh && user === seed.admin) continue
    const { is_admin, permissions } = USER_KINDS[user.kind]
    const cur = current.users.get(user.name)
    if (!cur) {
      step('made', `user ${user.name}`, async () => {
        const { id } = await moss.call('POST', '/admin/users', { username: user.name, display_name: user.display_name, password: user.password, is_admin, permissions })
        rememberUser(user, id)
        if (missingGrants(user, []).length) await grant(user, id, [])
      })
      continue
    }
    const seen = state.users[cur.id]
    if (!seen) {
      result.notes.push(`user ${user.name} exists and was not made by a seed: left alone`)
      continue
    }
    let same = true
    if (seen.profile !== mac(state, [user.display_name, user.kind])) {
      same = false
      step('changed', `user ${user.name} (name, kind)`, async () => {
        await moss.call('PATCH', `/admin/users/${cur.id}`, { display_name: user.display_name, is_admin, permissions })
        remember((s) => { s.users[cur.id].profile = mac(s, [user.display_name, user.kind]) })
      })
    }
    if (seen.mac !== mac(state, user.password)) {
      if (hashes.get(cur.id)?.hash !== seen.hash) result.notes.push(`user ${user.name} has a password set in the app: kept`)
      else {
        same = false
        step('changed', `user ${user.name} (password)`, async () => {
          // One's own password goes through the route that keeps the session that changes it.
          if (cur.id === me.id) await moss.call('POST', '/auth/password', { current_password: me.password, new_password: user.password })
          else await moss.call('PATCH', `/admin/users/${cur.id}`, { password: user.password })
          rememberUser(user, cur.id)
        })
      }
    }
    if (missingGrants(user, cur.library_ids).length) {
      same = false
      step('changed', `libraries of ${user.name}`, () => grant(user, cur.id, cur.library_ids))
    }
    if (same) result.same++
  }

  return { moss, steps, scans, result }
}
