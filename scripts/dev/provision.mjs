// Reads a seed layer's provision.toml: indexers and download clients, each secret by reference. The format is
// provisional until moss reads such a file itself (KOWNIP_PROVISION_FILE); until then seed-apply.mjs sends the rows
// through moss's API. See seed/README.md for the fields.
//
// Every error names the file, the row and the field, never a value.

import fs from 'node:fs'
import path from 'node:path'

// The fields of moss's IndexerInput and DownloadClientInput (api/openapi.yaml) a row may set, without the ones a
// layer writes in another way: the secrets, and `download_client_id` (a layer names the client: `download_client`).
const INDEXER_FIELDS = [
  'name', 'kind', 'base_url', 'api_path', 'categories', 'extra_query', 'priority', 'enable_automatic_search',
  'enable_interactive_search', 'rss', 'minimum_seeders', 'query_limit', 'grab_limit', 'limit_period', 'search_pages',
  'cache_minutes', 'tags', 'multi_languages',
]
const CLIENT_FIELDS = [
  'name', 'kind', 'host', 'port', 'use_tls', 'url_base', 'username', 'category', 'priority', 'enabled',
  'remove_completed', 'remove_failed', 'watch_folder', 'completed_folder', 'mode', 'seed_ratio', 'seed_minutes',
  'speed_limit_bytes_per_second', 'verify', 'active_jobs', 'repair', 'on_unhealthy', 'on_import_failure',
  'redownload_failed', 'tags', 'path_mappings',
]
const ACCOUNT_FIELDS = [
  'name', 'host', 'port', 'use_tls', 'username', 'connections', 'idle_connections', 'priority', 'enabled',
]
const REQUIRES = ['mocks']

// ---------------------------------------------------------------------------------------------------------------
// Shared by every file of a layer

// `${NAME}` in every string of `value`, replaced from `vars`. `where` is for the error.
export function expandVars(value, vars, where) {
  if (typeof value === 'string') {
    return value.replace(/\$\{(\w+)\}/g, (_, name) => {
      if (vars[name] === undefined) throw new Error(`${where}: \${${name}} is not known here (${Object.keys(vars).map((v) => `\${${v}}`).join(', ')})`)
      return String(vars[name])
    })
  }
  if (Array.isArray(value)) return value.map((v) => expandVars(v, vars, where))
  if (value && typeof value === 'object') {
    return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, expandVars(v, vars, `${where} ${k}`)]))
  }
  return value
}

// The rows of one [[table]]: an array of tables, each with a unique non-empty name under `nameField`.
export function rowsOf(doc, table, nameField, file) {
  const rows = doc[table] ?? []
  if (!Array.isArray(rows) || rows.some((r) => typeof r !== 'object' || r === null || Array.isArray(r))) {
    throw new Error(`${file}: ${table} must be written as [[${table}]]`)
  }
  const seen = new Set()
  return rows.map((row, i) => {
    const name = row[nameField]
    if (typeof name !== 'string' || !name.trim()) throw new Error(`${file}: [[${table}]] number ${i + 1} has no ${nameField}`)
    const key = name.trim().toLowerCase()
    if (seen.has(key)) throw new Error(`${file}: ${table} "${name}" is there twice`)
    seen.add(key)
    return row
  })
}

export function onlyKeys(object, allowed, where) {
  for (const key of Object.keys(object)) {
    if (!allowed.includes(key)) throw new Error(`${where}: unknown field ${key}`)
  }
}

// Where the secret `field` of a row comes from: `<field>_file` (relative to the layer's folder) or `<field>_env`.
// null when the row names neither. A secret written into the file itself is refused.
export function secretRef(row, field, { dir, where }) {
  if (Object.hasOwn(row, field)) throw new Error(`${where}: ${field} may not be in this file; use ${field}_file or ${field}_env`)
  const [file, env] = [row[`${field}_file`], row[`${field}_env`]]
  if (file === undefined && env === undefined) return null
  if (file !== undefined && env !== undefined) throw new Error(`${where}: ${field}_file and ${field}_env are both set`)
  if (typeof (file ?? env) !== 'string' || !(file ?? env)) throw new Error(`${where}: ${field}_${file !== undefined ? 'file' : 'env'} must be a name`)
  return file !== undefined ? { file: path.resolve(dir, file), where: `${where} ${field}_file` } : { env, where: `${where} ${field}_env` }
}

// The secret `ref` points at. One trailing newline of a file is not part of it.
export function readSecret(ref, env) {
  if (ref.value !== undefined) return ref.value
  if (ref.env !== undefined) {
    if (!env[ref.env]) throw new Error(`${ref.where}: the environment variable ${ref.env} is not set`)
    return env[ref.env]
  }
  let text
  try { text = fs.readFileSync(ref.file, 'utf8') } catch (e) { throw new Error(`${ref.where}: cannot read ${ref.file} (${e.code})`) }
  const value = text.replace(/\r?\n$/, '')
  if (!value) throw new Error(`${ref.where}: ${ref.file} is empty`)
  if (/[\r\n]/.test(value)) throw new Error(`${ref.where}: ${ref.file} has more than one line`)
  return value
}

// ---------------------------------------------------------------------------------------------------------------
// provision.toml

const pick = (row, fields) => Object.fromEntries(fields.filter((f) => row[f] !== undefined).map((f) => [f, row[f]]))
const secretKeys = (field) => [field, `${field}_file`, `${field}_env`]

// A port may come from a variable, which is text in TOML.
function withPort(fields, where) {
  if (typeof fields.port !== 'string') return fields
  if (!/^\d+$/.test(fields.port)) throw new Error(`${where}: port must be a number`)
  return { ...fields, port: Number(fields.port) }
}

function requires(row, where) {
  if (row.requires !== undefined && !REQUIRES.includes(row.requires)) throw new Error(`${where}: requires may only be "${REQUIRES.join('" or "')}"`)
  return row.requires ?? null
}

// The rows of a parsed provision.toml: { indexers, clients }, each { name, requires, fields, secret, where }; an
// indexer also has `client` (the name of its download client), a built-in Usenet client `accounts`.
export function readProvision(doc, { dir, file, vars }) {
  onlyKeys(doc, ['indexer', 'download_client'], file)
  const indexers = rowsOf(doc, 'indexer', 'name', file).map((raw) => {
    const where = `${file}: indexer "${raw.name}"`
    onlyKeys(raw, [...INDEXER_FIELDS, ...secretKeys('api_key'), 'requires', 'download_client'], where)
    const secret = secretRef(raw, 'api_key', { dir, where })
    const row = expandVars(raw, vars, where)
    for (const f of ['kind', 'base_url']) if (!row[f]) throw new Error(`${where}: ${f} is missing`)
    if (!URL.canParse(row.base_url)) throw new Error(`${where}: base_url is not a URL`)
    return { name: row.name.trim(), requires: requires(row, where), fields: pick(row, INDEXER_FIELDS), secret, client: row.download_client ?? null, where }
  })
  const clients = rowsOf(doc, 'download_client', 'name', file).map((raw) => {
    const where = `${file}: download_client "${raw.name}"`
    onlyKeys(raw, [...CLIENT_FIELDS, ...secretKeys('secret'), 'requires', 'account'], where)
    const secret = secretRef(raw, 'secret', { dir, where })
    const row = expandVars(raw, vars, where)
    if (!row.kind) throw new Error(`${where}: kind is missing`)
    const accounts = raw.account === undefined ? null : rowsOf(raw, 'account', 'name', where).map((account) => {
      const at = `${where} account "${account.name}"`
      onlyKeys(account, [...ACCOUNT_FIELDS, ...secretKeys('password')], at)
      return { name: account.name.trim(), fields: withPort(pick(expandVars(account, vars, at), ACCOUNT_FIELDS), at), secret: secretRef(account, 'password', { dir, where: at }), where: at }
    })
    return { name: row.name.trim(), requires: requires(row, where), fields: withPort(pick(row, CLIENT_FIELDS), where), secret, accounts, where }
  })
  return { indexers, clients }
}

// ---------------------------------------------------------------------------------------------------------------
// Rows as moss's API takes them. A replace (PUT) writes the whole row, so what a layer does not set is sent as moss
// has it now.

const BUILT_IN = ['usenet', 'torrent']

// What of a stored row goes back into a replace: null is "not set", which the API wants left out, and so is the port 0
// of a kind that has no host.
const kept = (current, fields) => Object.fromEntries(Object.entries(pick(current, fields)).filter(([k, v]) => v !== null && !(k === 'port' && v === 0)))

// moss keeps a stored secret only for the address it was saved with (`secret_required`): a row that moves needs a
// layer that names the secret, so say it before anything is changed.
const moved = (where, field) => new Error(`${where}: its address changes and moss holds a secret for the old one; name it with ${field}_file or ${field}_env`)

const urlDestination = (url) => { const u = new URL(url); return `${u.protocol}//${u.host}`.toLowerCase() }
const hostDestination = (r) => `${!!r.use_tls} ${String(r.host ?? '').toLowerCase()} ${r.port}`

// The body for an indexer. `secret` is the read key or null, `clientId` the id of its download client or null (the
// row names none).
export function indexerInput(row, { current, secret, clientId }) {
  if (current?.api_key_set && secret === null && urlDestination(current.base_url) !== urlDestination(row.fields.base_url)) throw moved(row.where, 'api_key')
  const pinned = clientId ?? current?.download_client_id
  return {
    ...(current ? kept(current, INDEXER_FIELDS) : {}), ...row.fields,
    ...(pinned ? { download_client_id: pinned } : {}),
    ...(secret === null ? {} : { api_key: secret }),
  }
}

// The body for a download client. `passwords` holds the read password (or null) of each account, in order.
export function clientInput(row, { current, secret, passwords = [] }) {
  if (current && (BUILT_IN.includes(row.fields.kind) || BUILT_IN.includes(current.kind))) {
    const mode = row.fields.mode ?? current.mode
    if (row.fields.kind !== current.kind || mode !== current.mode) throw new Error(`${row.where}: moss does not change the kind or mode of a built-in client; delete it in the app first`)
  }
  const body = { ...(current ? kept(current, CLIENT_FIELDS) : {}), ...row.fields }
  if (current?.secret_set && secret === null && hostDestination(current) !== hostDestination({ ...current, ...row.fields })) throw moved(row.where, 'secret')
  if (secret !== null) body.secret = secret
  const old = current?.accounts ?? []
  const accounts = row.accounts?.map((account, i) => {
    const was = old.find((a) => a.name.toLowerCase() === account.name.toLowerCase())
    if (was?.password_set && passwords[i] === null && hostDestination(was) !== hostDestination({ ...was, ...account.fields })) throw moved(account.where, 'password')
    return {
      ...(was ? { id: was.id, ...kept(was, ACCOUNT_FIELDS) } : {}), ...account.fields,
      ...(passwords[i] === null ? {} : { password: passwords[i] }),
    }
  }) ?? (old.length ? old.map((a) => ({ id: a.id, ...kept(a, ACCOUNT_FIELDS) })) : null)
  if (accounts) body.accounts = accounts
  return body
}

// The fields of `body` that differ from what moss shows for `current` (names only; a secret cannot be compared).
export function changedFields(body, current) {
  const same = (a, b) => {
    if (Array.isArray(a) && Array.isArray(b)) return a.length === b.length && a.every((v, i) => same(v, b[i]))
    if (a && b && typeof a === 'object' && typeof b === 'object') return Object.keys(a).every((k) => same(a[k], b[k]))
    return a === b
  }
  return Object.keys(body).filter((k) => !['api_key', 'secret'].includes(k)).filter((k) => {
    if (k !== 'accounts') return !same(body[k], current[k])
    const bare = body.accounts.map(({ password, ...rest }) => rest)
    return bare.length !== (current.accounts ?? []).length || !bare.every((a) => same(a, current.accounts.find((c) => c.id === a.id)))
  })
}

export const PROVISION_FIELDS = { indexer: INDEXER_FIELDS, client: CLIENT_FIELDS, account: ACCOUNT_FIELDS }
