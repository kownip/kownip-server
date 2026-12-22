// Tests of `./dev` itself, as a real process with real children: `node --test scripts/dev/`. cargo, npm, moss
// (fake-moss.mjs) and kownip-mocks are stand-ins on a PATH of the test, and every folder and port is the test's own.

import { spawn, spawnSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { describe, test } from 'node:test'
import assert from 'node:assert/strict'
import { fileURLToPath } from 'node:url'

const HERE = path.dirname(fileURLToPath(import.meta.url))
const DEV = path.resolve(HERE, '..', '..', 'dev')
const HOST = os.hostname().split('.')[0]
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

const PROGRAMS = {
  // `cargo build` takes BUILD_S seconds, in a grandchild as rustc is one.
  'bin/cargo': (dir) => `#!/bin/sh
case "$1" in
  metadata) echo '{"target_directory":"${dir}/target"}' ;;
  build) echo $$ > '${dir}/cargo.pid'; if [ -n "$BUILD_S" ]; then sleep "$BUILD_S" & echo $! > '${dir}/rustc.pid'; wait; fi ;;
esac
`,
  'bin/npm': (dir) => `#!${process.execPath}
const { writeFileSync } = require('node:fs')
const args = process.argv.slice(2)
const at = (flag) => args[args.indexOf(flag) + 1]
writeFileSync('${dir}/npm.json', JSON.stringify(args))
require('node:net').createServer().listen(Number(at('--port')), '127.0.0.1')
`,
  'target/debug/moss': () => `#!/bin/sh\nexec '${process.execPath}' '${path.join(HERE, 'fake-moss.mjs')}'\n`,
  'target/debug/kownip-mocks': (dir) => `#!${process.execPath}
const args = process.argv.slice(2)
require('node:fs').writeFileSync('${dir}/mocks.json', JSON.stringify(args))
for (const flag of ['--tmdb-addr', '--mocks-addr']) {
  if (!args.includes(flag)) continue
  const [host, port] = args[args.indexOf(flag) + 1].split(':')
  require('node:net').createServer().listen(Number(port), host)
}
`,
}

function write(file, text, mode = 0o600) {
  fs.mkdirSync(path.dirname(file), { recursive: true })
  fs.writeFileSync(file, text, { mode })
}

// A temp folder with the stand-ins, an extra seed layer without the sample media, and `run(args, env)`: ./dev there.
function sandbox(t) {
  const dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'dev-test-')))
  for (const [file, text] of Object.entries(PROGRAMS)) write(path.join(dir, file), text(dir), 0o755)
  for (const d of ['tmp', 'films', 'kow/node_modules']) fs.mkdirSync(path.join(dir, d), { recursive: true })
  const layer = path.join(dir, 'layer')
  write(path.join(layer, 'seed.toml'), `name = "test"\nhosts = ["${HOST}"]\ndrop = ["user:kids", "library:Sample films", "library:Sample shows"]\n`)
  write(path.join(layer, 'libraries.toml'), `[[library]]\nname = "Films"\nkind = "movies"\nroot = "${dir}/films"\n`)
  const offset = 20000 + Math.floor(Math.random() * 10000)
  const box = { dir, layer, data: path.join(dir, 'ws', 'data'), mossPort: 8080 + offset }
  const env = {
    ...process.env, PATH: `${dir}/bin:${process.env.PATH}`, TMPDIR: path.join(dir, 'tmp'), KOW_DIR: path.join(dir, 'kow'),
    DEV_DATA_DIR: box.data, KOWNIP_SEED_DIR: layer, KOWNIP_SEED_MEDIA_CACHE: path.join(dir, 'cache'), KOWNIP_DEV_PORT_OFFSET: String(offset),
  }
  const children = []
  box.run = (args, more = {}) => {
    const child = spawn(process.execPath, [DEV, ...args], { env: { ...env, ...more }, stdio: ['ignore', 'pipe', 'pipe'] })
    children.push(child)
    const run = { child, out: '', done: new Promise((r) => child.on('close', (code, signal) => r(code ?? signal))) }
    for (const s of [child.stdout, child.stderr]) s.on('data', (d) => { run.out += d })
    run.shows = async (text) => {
      for (let i = 0; i < 300; i++) {
        if (run.out.includes(text)) return
        if (child.exitCode !== null) break
        await sleep(50)
      }
      assert.fail(`no "${text}" in:\n${run.out}`)
    }
    return run
  }
  t.after(async () => {
    for (const c of children) if (c.exitCode === null && c.signalCode === null) { c.kill('SIGTERM'); await new Promise((r) => c.on('close', r)) }
    for (const pid of processesIn(dir)) process.kill(pid, 'SIGKILL')
    fs.rmSync(dir, { recursive: true, force: true })
  })
  return box
}

// The processes that were started from `dir` or have a file open under it (this one aside).
function processesIn(dir) {
  const started = spawnSync('pgrep', ['-f', dir], { encoding: 'utf8' }).stdout
  const open = spawnSync('lsof', ['-t', '+D', dir], { encoding: 'utf8' }).stdout
  return [...new Set(`${started}\n${open}`.split('\n').filter(Boolean).map(Number))].filter((pid) => pid !== process.pid)
}

describe('stopping a preset', () => {
  test('gives moss its grace: it is not killed while it still stops', async (t) => {
    const box = sandbox(t)
    const dev = box.run(['moss', '--no-watch'], { FAKE_MOSS_STOP_MS: '700' })
    await dev.shows('moss ready')
    dev.child.kill('SIGTERM')
    assert.equal(await dev.done, 0)
    assert.ok(fs.existsSync(path.join(box.data, 'fake-moss.stopped')))
  })
})

describe('./dev offline', () => {
  test('has the fake TMDB only: no indexer, no download client and no acquisition over the real library folders', async (t) => {
    const box = sandbox(t)
    assert.equal(await box.run(['seed']).done, 0)
    const seeded = fs.readFileSync(path.join(box.data, 'fake-moss.json'), 'utf8')
    const dev = box.run(['offline', '--no-watch'])
    await dev.shows('kow ready')
    const args = JSON.parse(fs.readFileSync(path.join(box.dir, 'mocks.json')))
    assert.ok(args.includes('--tmdb-only') && !args.includes('--mocks-addr'), args.join(' '))
    assert.doesNotMatch(dev.out, /seed: (made|changed)/)
    const [copy] = fs.readdirSync(path.join(box.dir, 'tmp')).filter((d) => d.startsWith('kownip-dev-'))
    assert.equal(fs.readFileSync(path.join(box.dir, 'tmp', copy, 'fake-moss.json'), 'utf8'), seeded)
    assert.deepEqual([JSON.parse(seeded).indexers, JSON.parse(seeded).clients], [[], []])
    dev.child.kill('SIGTERM')
    assert.equal(await dev.done, 0)
    assert.equal(await box.run(['offline', '--scenario', 'happy']).done, 1) // it is about the mock indexer and SABnzbd
  })
})
