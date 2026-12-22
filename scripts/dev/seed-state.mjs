#!/usr/bin/env node
// What `./dev seed` remembers about a data folder, in <data>/dev-seed-state.json (mode 600), and the check that keeps
// a server with public passwords off the network.
//
// The state holds no secret: a row is remembered as an HMAC of what was sent (with a random key per folder), so a
// second seed can tell that nothing changed; a user as the sha256 of the password hash that the seed's password got.
//
//   node scripts/dev/seed-state.mjs lan-check <port>    exit 1 unless the moss on <port> may be served to the network

import { spawnSync } from 'node:child_process'
import { createHash, createHmac, randomBytes } from 'node:crypto'
import fs from 'node:fs'
import path from 'node:path'
import { DatabaseSync } from 'node:sqlite'
import { fileURLToPath } from 'node:url'

const stateFile = (dataDir) => path.join(dataDir, 'dev-seed-state.json')
const VERSION = 1

// The state of `dataDir`: { salt, rows, users, media, sql }; empty when nothing was seeded there.
export function readState(dataDir) {
  let text
  try { text = fs.readFileSync(stateFile(dataDir), 'utf8') } catch (e) {
    if (e.code !== 'ENOENT') throw e
    return { version: VERSION, salt: randomBytes(32).toString('hex'), rows: {}, users: {}, media: [], sql: {} }
  }
  const state = JSON.parse(text)
  if (state.version !== VERSION) throw new Error(`${stateFile(dataDir)}: unknown version ${state.version}`)
  return state
}

export function writeState(dataDir, state) {
  const partial = `${stateFile(dataDir)}.partial`
  fs.writeFileSync(partial, `${JSON.stringify(state, null, 1)}\n`, { mode: 0o600 })
  fs.renameSync(partial, stateFile(dataDir))
}

export const mac = (state, value) => createHmac('sha256', state.salt).update(JSON.stringify(value)).digest('hex')
export const sha256 = (text) => createHash('sha256').update(text).digest('hex')

// The sha256 of each user's stored password hash, by user id, with the user's name and whether they are disabled.
export function passwordHashes(dataDir) {
  const file = path.join(dataDir, 'moss.db')
  if (!fs.existsSync(file)) return new Map()
  const db = new DatabaseSync(file, { readOnly: true })
  try {
    const rows = db.prepare('SELECT u.id, u.username, u.disabled, c.password_hash FROM users u JOIN credentials c ON c.user_id = u.id').all()
    return new Map(rows.map((r) => [r.id, { username: r.username, disabled: !!r.disabled, hash: sha256(r.password_hash) }]))
  } finally { db.close() }
}

// The users of `dataDir` who can sign in with a password that is public in seed/base/users.toml.
export function basePasswordUsers(dataDir) {
  if (!fs.existsSync(stateFile(dataDir))) return []
  const seeded = Object.entries(readState(dataDir).users).filter(([, u]) => u.base)
  if (seeded.length === 0) return []
  const now = passwordHashes(dataDir)
  return seeded.filter(([id, u]) => now.has(id) && !now.get(id).disabled && now.get(id).hash === u.hash).map(([id]) => now.get(id).username)
}

// Why `dataDir` may not be served to the network, or null.
export function lanRefusal(dataDir) {
  const users = basePasswordUsers(dataDir)
  if (users.length === 0) return null
  return `${dataDir} has users whose password is public (seed/base/users.toml): ${users.join(', ')}. Give them other passwords or disable them in the app, or set passwords in an extra seed layer (seed/README.md)`
}

function system(command, ...args) {
  const r = spawnSync(command, args, { encoding: 'utf8', maxBuffer: 16 << 20, env: { ...process.env, LC_ALL: 'en_US.UTF-8' } })
  if (r.error) throw new Error(`${command} does not run (${r.error.code})`)
  return r.stdout.split('\n')
}
const lsof = (...args) => system('lsof', '-nP', ...args)

// The processes that have the database of `dataDir` open.
export function mossPids(dataDir) {
  const file = path.join(dataDir, 'moss.db')
  if (!fs.existsSync(file)) return []
  return lsof('-t', file).filter(Boolean).map(Number).filter((pid) => pid !== process.pid)
}

// The ports that process `pid` forwards the API to, from the KOW_API_TARGET it was started with: kow's dev server and
// `vite preview` have no other setting for it. Null when it cannot be read or has none.
function forwardPorts(pid) {
  // The arguments and the environment. Only this one variable of it is kept.
  const targets = [...system('ps', 'eww', '-o', 'command=', '-p', String(pid)).join(' ').matchAll(/(?:^|\s)KOW_API_TARGET=(\S+)/g)].map((m) => m[1])
  if (targets.length === 0 || !targets.every((t) => URL.canParse(t))) return null
  return targets.map((t) => new URL(t)).map((u) => Number(u.port || (u.protocol === 'https:' ? 443 : 80)))
}

// What listens on one of `ports` beyond loopback and forwards to one of `targets`, or to where cannot be told:
// [{ port, pid, unknown }].
export function lanForwarders(ports, targets) {
  const found = []
  for (const port of new Set(ports)) {
    let pid = null
    const seen = new Set()
    for (const line of lsof(`-iTCP:${port}`, '-sTCP:LISTEN', '-Fpn')) {
      if (line.startsWith('p')) pid = Number(line.slice(1))
      if (!line.startsWith('n') || /^n(127\.[\d.]+|\[::1\]):/.test(line) || seen.has(pid)) continue
      seen.add(pid)
      const to = forwardPorts(pid)
      if (to === null || to.some((p) => targets.includes(p))) found.push({ port, pid, unknown: to === null })
    }
  }
  return found
}

// The data folder of each process that listens on `port`: where the moss.db is that it holds open. Asks the system, not
// the settings of this shell: any ./dev preset may run there, on any folder. Throws when it cannot tell.
export function mossDataDirs(port) {
  const pids = lsof(`-iTCP:${port}`, '-sTCP:LISTEN', '-Fp').filter((l) => l.startsWith('p')).map((l) => l.slice(1))
  if (pids.length === 0) throw new Error('nothing listens there')
  return [...new Set(pids.flatMap((pid) => {
    const files = lsof('-a', '-p', pid, '-Fn').filter((l) => l.startsWith('n') && path.basename(l) === 'moss.db').map((l) => l.slice(1))
    if (files.length === 0) throw new Error(`process ${pid} listens there and has no moss.db open`)
    for (const file of files) if (!fs.existsSync(file)) throw new Error(`process ${pid} listens there, and its ${file} cannot be found`)
    return files.map((file) => path.dirname(file))
  }))]
}

// Why the moss that listens on `port` may not be served to the network, or null. What cannot be told is a reason.
export function portRefusal(port) {
  try {
    return mossDataDirs(port).map(lanRefusal).find((why) => why !== null) ?? null
  } catch (e) {
    return `cannot tell which data folder the moss on :${port} uses, so its users may have public passwords (seed/base/users.toml): ${e.message}`
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [command, port] = process.argv.slice(2)
  if (command !== 'lan-check' || !/^\d+$/.test(port ?? '')) { console.error('usage: seed-state.mjs lan-check <port>'); process.exit(2) }
  const why = portRefusal(Number(port))
  if (why) { console.error(`refused: ${why}`); process.exit(1) }
}
