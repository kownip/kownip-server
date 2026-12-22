// A TOML reader for the subset seed/base/*.toml uses, so the seed scripts need no npm package: comments, bare and
// quoted keys (dotted too), [table] and [[array of tables]] headers, basic and literal strings, integers, floats,
// booleans, arrays (over several lines, trailing comma allowed) and inline tables. Dates and multi-line strings are
// refused with an error, not guessed. Errors name the line, never a value: seed layers may hold a password.

export function parseToml(text) {
  const root = {}
  let table = root
  let pos = 0
  const defined = new Set() // tables created by a [header], which may not be opened twice

  const line = () => text.slice(0, pos).split('\n').length
  const fail = (what) => { throw new Error(`TOML line ${line()}: ${what}`) }
  const peek = () => text[pos]
  const skipSpace = () => { while (peek() === ' ' || peek() === '\t') pos++ }
  const skipComment = () => { if (peek() === '#') while (pos < text.length && peek() !== '\n') pos++ }
  // Spaces, comments and newlines, as allowed inside an array.
  const skipBlank = () => {
    for (;;) {
      skipSpace(); skipComment()
      if (peek() === '\n' || peek() === '\r') pos++
      else return
    }
  }
  const endOfLine = () => {
    skipSpace(); skipComment()
    if (peek() === '\r') pos++
    if (pos < text.length && peek() !== '\n') fail('unexpected text after the value')
    pos++
  }

  const key = () => {
    const parts = []
    for (;;) {
      skipSpace()
      if (peek() === '"') parts.push(basicString())
      else if (peek() === "'") parts.push(literalString())
      else {
        const m = /^[A-Za-z0-9_-]+/.exec(text.slice(pos))
        if (!m) fail('expected a key')
        parts.push(m[0]); pos += m[0].length
      }
      skipSpace()
      if (peek() !== '.') return parts
      pos++
    }
  }

  const basicString = () => {
    pos++
    if (text.startsWith('""', pos)) fail('multi-line strings are not supported')
    let out = ''
    for (;;) {
      const c = text[pos++]
      if (c === undefined || c === '\n') fail('unterminated string')
      if (c === '"') return out
      if (c !== '\\') { out += c; continue }
      const e = text[pos++]
      const simple = { b: '\b', t: '\t', n: '\n', f: '\f', r: '\r', '"': '"', '\\': '\\' }
      if (e in simple) out += simple[e]
      else if (e === 'u' || e === 'U') {
        const n = e === 'u' ? 4 : 8
        const hex = text.slice(pos, pos + n)
        if (!/^[0-9A-Fa-f]+$/.test(hex) || hex.length !== n) fail('bad unicode escape')
        out += String.fromCodePoint(parseInt(hex, 16)); pos += n
      } else fail('bad escape')
    }
  }

  const literalString = () => {
    pos++
    if (text.startsWith("''", pos)) fail('multi-line strings are not supported')
    const end = text.indexOf("'", pos)
    const nl = text.indexOf('\n', pos)
    if (end < 0 || (nl >= 0 && nl < end)) fail('unterminated string')
    const out = text.slice(pos, end)
    pos = end + 1
    return out
  }

  const value = () => {
    skipSpace()
    const c = peek()
    if (c === '"') return basicString()
    if (c === "'") return literalString()
    if (c === '[') {
      pos++
      const out = []
      for (;;) {
        skipBlank()
        if (peek() === ']') { pos++; return out }
        out.push(value())
        skipBlank()
        if (peek() === ',') { pos++; continue }
        if (peek() === ']') { pos++; return out }
        fail('expected , or ] in an array')
      }
    }
    if (c === '{') {
      pos++
      const out = {}
      skipSpace()
      if (peek() === '}') { pos++; return out }
      for (;;) {
        const k = key()
        if (peek() !== '=') fail('expected =')
        pos++
        assign(out, k, value())
        skipSpace()
        if (peek() === ',') { pos++; continue }
        if (peek() === '}') { pos++; return out }
        fail('expected , or } in an inline table')
      }
    }
    const m = /^[^\s,\]}#]+/.exec(text.slice(pos))
    if (!m) fail('expected a value')
    const word = m[0]
    pos += word.length
    if (word === 'true') return true
    if (word === 'false') return false
    if (/^\d{4}-\d{2}-\d{2}/.test(word)) fail('dates are not supported')
    if (/^[+-]?(0|[1-9](_?\d)*)$/.test(word)) {
      const n = Number(word.replace(/_/g, ''))
      if (!Number.isSafeInteger(n)) fail('integer is too large')
      return n
    }
    if (/^[+-]?(0|[1-9](_?\d)*)(\.\d(_?\d)*)?([eE][+-]?\d(_?\d)*)?$/.test(word)) return Number(word.replace(/_/g, ''))
    fail('unsupported value (a string needs quotes)')
  }

  // Sets a dotted key below `target`, refusing a key given twice.
  function assign(target, parts, v) {
    let t = target
    for (const p of parts.slice(0, -1)) {
      if (t[p] === undefined) t[p] = {}
      if (typeof t[p] !== 'object' || Array.isArray(t[p])) fail(`${p} is not a table`)
      t = t[p]
    }
    const last = parts[parts.length - 1]
    if (Object.hasOwn(t, last)) fail(`${parts.join('.')} is defined twice`)
    t[last] = v
  }

  // The table a header path names; the last element of an array of tables along the way.
  const walk = (parts) => {
    let t = root
    for (const p of parts) {
      if (t[p] === undefined) t[p] = {}
      t = t[p]
      if (Array.isArray(t)) t = t[t.length - 1]
      if (typeof t !== 'object' || t === null) fail(`${parts.join('.')} is not a table`)
    }
    return t
  }

  while (pos < text.length) {
    skipBlank()
    if (pos >= text.length) break
    if (peek() === '[') {
      const many = text[pos + 1] === '['
      pos += many ? 2 : 1
      const parts = key()
      if (!text.startsWith(many ? ']]' : ']', pos)) fail('unterminated table header')
      pos += many ? 2 : 1
      endOfLine()
      if (many) {
        const parent = walk(parts.slice(0, -1))
        const last = parts[parts.length - 1]
        if (parent[last] === undefined) parent[last] = []
        if (!Array.isArray(parent[last])) fail(`${parts.join('.')} is not an array of tables`)
        table = {}
        parent[last].push(table)
      } else {
        const name = parts.join('.')
        if (defined.has(name)) fail(`[${name}] is defined twice`)
        defined.add(name)
        table = walk(parts)
      }
      continue
    }
    const k = key()
    if (peek() !== '=') fail('expected =')
    pos++
    assign(table, k, value())
    endOfLine()
  }
  return root
}
