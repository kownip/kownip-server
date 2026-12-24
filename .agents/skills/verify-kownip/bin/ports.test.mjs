// Run: node --test .agents/skills/verify-kownip/bin/ports.test.mjs
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { test } from 'node:test'
import { RESERVED, assertOwnPort, freePorts, waitOwn } from './ports.mjs'

/** A server in a process group of its own, as the skill starts one. It exits with code 3 when its port is in use. */
async function serve(t, port) {
  const code = `require('http').createServer((q, r) => r.end('ok')).on('error', () => process.exit(3)).listen(${port}, '127.0.0.1')`
  const child = spawn(process.execPath, ['-e', code], { detached: true, stdio: 'ignore' })
  await once(child, 'spawn')
  t.after(() => child.kill('SIGKILL'))
  return child
}
const url = (port) => `http://127.0.0.1:${port}/`

test('two runs that ask together get ports of their own, and none of the developer', async () => {
  const runs = await Promise.all([freePorts(3), freePorts(3)])
  const ports = runs.flat()
  assert.equal(new Set(ports).size, 6)
  for (const port of ports) assert.ok(!RESERVED.has(port))
})

test('a server that answers on its own port is ready', async (t) => {
  const [port] = await freePorts(1)
  const child = await serve(t, port)
  await waitOwn(url(port), 'moss', 10_000, child)
  assertOwnPort(port, child.pid)
})

test('a port that another process has is refused, and that process goes on', async (t) => {
  const [port] = await freePorts(1)
  const other = await serve(t, port)
  await waitOwn(url(port), 'the other', 10_000, other)
  const mine = await serve(t, port)
  await assert.rejects(waitOwn(url(port), 'moss', 10_000, mine), new RegExp(`moss: port ${port} is in use by process ${other.pid}, which is not of this run`))
  assert.equal(other.exitCode, null)
  assert.equal(await (await fetch(url(port))).text(), 'ok')
})

test('a server that ends before it answers is reported', async (t) => {
  const [port] = await freePorts(1)
  const child = spawn(process.execPath, ['-e', 'process.exit(3)'], { detached: true, stdio: 'ignore' })
  await assert.rejects(waitOwn(url(port), 'moss', 10_000, child), /moss exited with code 3/)
  assert.throws(() => assertOwnPort(port, child.pid), /nothing listens on port/)
})
