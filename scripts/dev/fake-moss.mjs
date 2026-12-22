#!/usr/bin/env node
// A fake of the parts of moss that `./dev` and its seed use, for their tests: the routes seed-apply.mjs calls, with
// moss's rules for secrets, sessions and names, and a real moss.db, which the seed reads for the password hashes.
//
// Run as a program it stands for the moss binary: it takes the folder and the address from the same variables, keeps
// moss.db open, remembers its rows in <data>/fake-moss.json and stops on SIGTERM as moss does. The tests steer it with:
//   FAKE_MOSS_STOP_MS   how long it takes to stop; it writes <data>/fake-moss.stopped when it is done
//   FAKE_MOSS_SLOW_MS   how long it takes over each call
//   FAKE_MOSS_FAIL      a call that answers 500, such as "POST /libraries"

import { randomUUID } from 'node:crypto'
import fs from 'node:fs'
import http from 'node:http'
import path from 'node:path'
import { DatabaseSync } from 'node:sqlite'
import { fileURLToPath } from 'node:url'

const SCHEMA = `CREATE TABLE IF NOT EXISTS users (id TEXT PRIMARY KEY, username TEXT, display_name TEXT, is_admin INTEGER, disabled INTEGER DEFAULT 0, created_at INTEGER);
  CREATE TABLE IF NOT EXISTS credentials (user_id TEXT, password_hash TEXT);
  CREATE TABLE IF NOT EXISTS user_permissions (user_id TEXT, permission TEXT);
  CREATE TABLE IF NOT EXISTS access_grants (principal_id TEXT, scope_id TEXT);
  CREATE TABLE IF NOT EXISTS download_clients (id TEXT, name_key TEXT, body TEXT, secret TEXT);
  CREATE TABLE IF NOT EXISTS indexers (id TEXT, name_key TEXT, body TEXT, secret TEXT);
  CREATE TABLE IF NOT EXISTS custom_formats (id TEXT PRIMARY KEY, name TEXT);
  CREATE TABLE IF NOT EXISTS quality_profiles (id TEXT PRIMARY KEY, name_key TEXT);
  CREATE TABLE IF NOT EXISTS quality_sizes (quality TEXT PRIMARY KEY);
  CREATE TABLE IF NOT EXISTS libraries (id TEXT, name TEXT, kind TEXT, root_path TEXT, scan_schedule TEXT, scan_interval_s INTEGER, auto_metadata INTEGER, watch_party_sharing INTEGER);`

// `writes` records every call that changes something. `server` does not listen yet. `rows`: what an earlier one had.
export function makeFakeMoss({ dataDir, acquisition = true, rows = {} }) {
  const db = new DatabaseSync(path.join(dataDir, 'moss.db'))
  db.exec(SCHEMA)
  const moss = { dataDir, db, acquisition, writes: [], indexers: [], clients: [], profiles: [], libraries: [], users: [], fail: null, ...rows }
  const passwords = new Map(rows.passwords)
  moss.rows = () => ({ indexers: moss.indexers, clients: moss.clients, profiles: moss.profiles, libraries: moss.libraries, users: moss.users, passwords: [...passwords] })
  const sessions = new Map()
  let clock = 0
  const setPassword = (id, password) => {
    passwords.set(id, password)
    db.prepare('DELETE FROM credentials WHERE user_id = ?').run(id)
    db.prepare('INSERT INTO credentials VALUES (?, ?)').run(id, randomUUID()) // a hash is new each time
  }
  moss.setPassword = setPassword
  moss.user = (name) => moss.users.find((u) => u.username === name)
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
      const found = moss.user(body.username)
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
      if (method === 'GET') return { items: moss.users.slice(0, 1), next_cursor: 'more' }
      if (method === 'POST') return addUser(body, body.is_admin)
      const target = moss.users.find((u) => u.id === id)
      if (sub === 'libraries') { target.library_ids = body.library_ids; return {} }
      const { password, ...rest } = body
      if (password) setPassword(id, password)
      return Object.assign(target, rest)
    }
    throw bad(404, 'not_found')
  }

  moss.server = http.createServer(async (req, res) => {
    const chunks = []
    for await (const c of req) chunks.push(c)
    const url = new URL(req.url, 'http://x')
    if (url.pathname === '/healthz') { res.end('ok'); return }
    const route = url.pathname.replace('/api/v1', '')
    const body = chunks.length ? JSON.parse(Buffer.concat(chunks)) : undefined
    if (moss.slowMs) await new Promise((r) => setTimeout(r, moss.slowMs))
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
    moss.changed?.()
    res.writeHead(status, { 'content-type': 'application/json' })
    res.end(JSON.stringify(json))
  })
  return moss
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const { KOWNIP_SERVER_DATA_DIR: dataDir, KOWNIP_SERVER_HTTP_ADDR: addr, FAKE_MOSS_STOP_MS: stopMs, FAKE_MOSS_SLOW_MS: slowMs, FAKE_MOSS_FAIL: fail } = process.env
  const file = path.join(dataDir, 'fake-moss.json')
  const moss = makeFakeMoss({ dataDir, rows: fs.existsSync(file) ? JSON.parse(fs.readFileSync(file, 'utf8')) : {} })
  moss.fail = (method, route) => `${method} ${route}` === fail
  moss.slowMs = Number(slowMs ?? 0)
  moss.changed = () => fs.writeFileSync(file, JSON.stringify(moss.rows()))
  let stopping = false
  process.on('SIGTERM', () => {
    if (stopping) return
    stopping = true
    console.log('shutting down')
    moss.server.close()
    setTimeout(() => { fs.writeFileSync(path.join(dataDir, 'fake-moss.stopped'), ''); process.exit(0) }, Number(stopMs ?? 0))
  })
  const [host, port] = addr.split(':')
  moss.server.listen(Number(port), host, () => console.log(`server listening addr=${addr}`))
}
