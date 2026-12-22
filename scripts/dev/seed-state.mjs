#!/usr/bin/env node
// What `./dev seed` remembers about a data folder, in <data>/dev-seed-state.json (mode 600), and the check that keeps
// a server with public passwords off the network.
//
// The state holds no secret: a row is remembered as an HMAC of what was sent (with a random key per folder), so a
// second seed can tell that nothing changed; a user as the sha256 of the password hash that the seed's password got.
//
//   node scripts/dev/seed-state.mjs lan-check <data folder>    exit 1 when a base user still has its public password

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

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [command, dataDir] = process.argv.slice(2)
  if (command !== 'lan-check' || !dataDir) { console.error('usage: seed-state.mjs lan-check <data folder>'); process.exit(2) }
  const why = lanRefusal(path.resolve(dataDir))
  if (why) { console.error(`refused: ${why}`); process.exit(1) }
}
