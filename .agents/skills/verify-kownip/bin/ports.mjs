// The ports of a run: every server it starts gets a free one of its own, and must be the one that listens on it.
import { execFileSync } from 'node:child_process'
import { once } from 'node:events'
import { createServer } from 'node:net'

// The ports of the developer's own servers (./dev, kownip-mocks, the e2e suite). Never take them.
export const RESERVED = new Set([8080, 5174, 4174, 5175, 18080, 18090, 18091, 23976])

/** `count` different free ports. All of them are held until the last one is found, so no port is given twice. */
export async function freePorts(count) {
  const held = []
  const ports = []
  try {
    while (ports.length < count) {
      if (held.length > count + 50) throw new Error('no free port')
      const server = createServer().listen(0, '127.0.0.1')
      await once(server, 'listening') // throws on `error`
      held.push(server)
      const { port } = server.address()
      if (!RESERVED.has(port)) ports.push(port)
    }
  } finally {
    await Promise.all(held.map((server) => new Promise((done) => server.close(done))))
  }
  return ports
}

const read = (cmd, args) => { try { return execFileSync(cmd, args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim() } catch { return '' } }

/** Throws unless the process group `group` listens on `port`. */
export function assertOwnPort(port, group) {
  const pids = read('lsof', ['-tnP', `-iTCP:${port}`, '-sTCP:LISTEN']).split('\n').filter(Boolean)
  if (!pids.length) throw new Error(`nothing listens on port ${port}`)
  const groups = pids.map((pid) => read('ps', ['-o', 'pgid=', '-p', pid]))
  if (!groups.includes(String(group))) throw new Error(`port ${port} is in use by process ${pids.join(', ')}, which is not of this run`)
}

/** Waits until `child` (the leader of its own process group) answers at `url`. Throws when it ends first, and when
    another process has its port: an answer from that one must not count as ours. That process is left alone. */
export async function waitOwn(url, what, ms, child) {
  const end = Date.now() + ms
  while (Date.now() < end) {
    let up = false
    try { up = (await fetch(url, { signal: AbortSignal.timeout(5_000) })).ok } catch { /* not up yet */ }
    if (up) {
      try { assertOwnPort(Number(new URL(url).port), child.pid) } catch (err) { throw new Error(`${what}: ${err.message}`) }
      return
    }
    if (child.exitCode !== null) throw new Error(`${what} exited with code ${child.exitCode}; see its log`)
    await new Promise((done) => setTimeout(done, 300))
  }
  throw new Error(`${what} not ready at ${url} after ${ms / 1000} s`)
}
