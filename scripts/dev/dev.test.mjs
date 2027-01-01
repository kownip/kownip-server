// Tests of `./dev` itself, as a real process with real children: `node --test scripts/dev/`. cargo, npm, moss
// (fake-moss.mjs) and kownip-mocks are stand-ins on a PATH of the test, and every folder and port is the test's own.

import { spawn, spawnSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { DatabaseSync } from 'node:sqlite'
import { setTimeout as sleep } from 'node:timers/promises'
import { describe, test } from 'node:test'
import assert from 'node:assert/strict'
import { fileURLToPath } from 'node:url'

const HERE = path.dirname(fileURLToPath(import.meta.url))
const DEV = path.resolve(HERE, '..', '..', 'dev')
const HOST = os.hostname().split('.')[0]

// An extra layer without any user of the base one.
const OWN = { 'seed.toml': `name = "test"\nhosts = ["${HOST}"]\ndrop = ["user:admin", "user:power", "user:family", "user:kids", "user:guest", "library:Sample films", "library:Sample shows"]\n`, 'users.toml': '[[user]]\nusername = "owner"\nkind = "admin"\npassword_file = "p"\n', p: 'a-scratch-password' }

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
  const box = { dir, layer, data: path.join(dir, 'ws', 'data'), offset, mossPort: 8080 + offset, previewPort: 4174 + offset, kowPort: 5174 + offset }
  const env = {
    ...process.env, PATH: `${dir}/bin:${process.env.PATH}`, TMPDIR: path.join(dir, 'tmp'), KOW_DIR: path.join(dir, 'kow'),
    DEV_DATA_DIR: box.data, KOWNIP_SEED_DIR: layer, KOWNIP_SEED_MEDIA_CACHE: path.join(dir, 'cache'), KOWNIP_DEV_PORT_OFFSET: String(offset),
  }
  const children = []
  box.run = (args, more = {}, script = DEV) => {
    const child = spawn(process.execPath, [script, ...args], { env: { ...env, ...more }, stdio: ['ignore', 'pipe', 'pipe'] })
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
  // A stand-in for a preview or a kow of another checkout: listens on `host`:`port` and forwards to `target`.
  box.forwarder = async (port, host, target) => {
    const { KOW_API_TARGET: _, ...rest } = process.env
    const child = spawn(process.execPath, ['-e', `require('node:net').createServer().listen(${port}, '${host}', () => console.log('up'))`],
      { env: { ...rest, ...(target ? { KOW_API_TARGET: `http://127.0.0.1:${target}` } : {}) }, stdio: ['ignore', 'pipe', 'inherit'] })
    children.push(child)
    await new Promise((r) => child.stdout.once('data', r))
    return child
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

describe('./dev seed ended by a signal', () => {
  const EXITS = { SIGINT: 130, SIGTERM: 143, SIGHUP: 129 }

  for (const [signal, code] of Object.entries(EXITS)) {
    test(`${signal}: moss is stopped in its own time, also after a second one, and the next seed goes on`, async (t) => {
      const box = sandbox(t)
      const seed = box.run(['seed'], { FAKE_MOSS_STOP_MS: '700', FAKE_MOSS_SLOW_MS: '60' })
      await seed.shows('server listening')
      await sleep(300)
      seed.child.kill(signal)
      await sleep(200)
      seed.child.kill(signal)
      assert.equal(await seed.done, code, seed.out)
      assert.ok(fs.existsSync(path.join(box.data, 'fake-moss.stopped')), 'moss was killed')
      assert.deepEqual(processesIn(box.dir), [])
      assert.match(seed.out, /keeps what was seeded before this; .\/dev seed goes on from there/)

      const next = box.run(['seed'])
      assert.equal(await next.done, 0, next.out)
      const { users, libraries } = JSON.parse(fs.readFileSync(path.join(box.data, 'fake-moss.json')))
      assert.deepEqual([users.map((u) => u.username), libraries.map((l) => l.name)], [['admin', 'power', 'family', 'guest'], ['Films']])
      assert.doesNotMatch(next.out, /was not made by a seed/) // each user it made is remembered, for the --lan guard
    })
  }

  test('a build is stopped with its own children, and nothing is changed', async (t) => {
    const box = sandbox(t)
    const seed = box.run(['seed'], { BUILD_S: '60' })
    const rustc = path.join(box.dir, 'rustc.pid')
    while (!fs.existsSync(rustc)) await sleep(20)
    const pids = ['cargo.pid', 'rustc.pid'].map((f) => Number(fs.readFileSync(path.join(box.dir, f))))
    seed.child.kill('SIGTERM')
    assert.equal(await seed.done, 143, seed.out)
    for (const pid of pids) assert.throws(() => process.kill(pid, 0), /ESRCH/)
    assert.match(seed.out, /nothing was changed/)
    assert.ok(!fs.existsSync(box.data))
  })

  test('a terminal that is gone does not end it before moss', async (t) => {
    const box = sandbox(t)
    const seed = box.run(['seed'], { FAKE_MOSS_STOP_MS: '300', FAKE_MOSS_SLOW_MS: '60' })
    await seed.shows('server listening')
    seed.child.stdout.destroy()
    seed.child.stderr.destroy()
    seed.child.kill('SIGHUP')
    assert.equal(await seed.done, 129)
    assert.ok(fs.existsSync(path.join(box.data, 'fake-moss.stopped')))
    assert.deepEqual(processesIn(box.dir), [])
  })
})

// Every file under `dir` with its content, to compare two moments.
const contents = (dir) => Object.fromEntries(fs.readdirSync(dir, { recursive: true, withFileTypes: true }).filter((e) => e.isFile())
  .map((e) => path.join(e.parentPath, e.name)).sort().map((f) => [path.relative(dir, f), fs.readFileSync(f).toString('base64')]))

describe('a seed that cannot go through', () => {
  test('./dev seed on a folder with another admin writes nothing there', async (t) => {
    const box = sandbox(t)
    assert.equal(await box.run(['seed']).done, 0)
    const rows = path.join(box.data, 'fake-moss.json')
    fs.writeFileSync(rows, fs.readFileSync(rows, 'utf8').replaceAll('"admin"', '"somebody"'))
    fs.rmSync(path.join(box.data, 'dev-seed-state.json'))
    fs.rmSync(path.join(box.data, 'fake-moss.stopped'))
    write(path.join(box.layer, 'usenet-layouts', 'a.layout'), 'x')
    write(path.join(box.layer, 'seed.sql'), "BEGIN;\nINSERT INTO custom_formats (id) VALUES ('from-the-seed');\nCOMMIT;\n")
    const before = Object.keys(contents(box.data))
    const seed = box.run(['seed'])
    assert.equal(await seed.done, 1)
    assert.match(seed.out, /cannot sign in as admin/)
    assert.match(seed.out, /nothing of the seed was written/)
    assert.deepEqual(Object.keys(contents(box.data)).filter((f) => f !== 'fake-moss.stopped'), before)
    const db = new DatabaseSync(path.join(box.data, 'moss.db'), { readOnly: true })
    assert.deepEqual(db.prepare('SELECT id FROM custom_formats').all(), [])
    db.close()
  })

  test('./dev reset with a missing library root moves nothing', async (t) => {
    const box = sandbox(t)
    write(path.join(box.data, 'mine'), 'old')
    fs.rmdirSync(path.join(box.dir, 'films'))
    const reset = box.run(['reset'])
    assert.equal(await reset.done, 1)
    assert.match(reset.out, /films is not a folder/)
    assert.match(reset.out, /nothing was changed/)
    assert.deepEqual(contents(path.dirname(box.data)), { 'data/mine': Buffer.from('old').toString('base64') })
  })

  // moss refuses a row after the old folder was moved away; a signal ends it at the same point; and a legacy layer.
  const LEGACY = { 'users.json': JSON.stringify({ users: [{ username: 'boss', display_name: 'Boss', password: 'a-scratch-password', is_admin: true }] }), 'seed.sql': 'BEGIN;\nINSERT INTO no_such_table VALUES (1);\nCOMMIT;\n' }
  for (const [name, { env = {}, signal, legacy, code }] of Object.entries({
    'that moss refuses half way': { env: { FAKE_MOSS_FAIL: 'POST /libraries' }, code: 1 },
    'that is interrupted': { env: { FAKE_MOSS_SLOW_MS: '80', FAKE_MOSS_STOP_MS: '300' }, signal: 'SIGINT', code: 130 },
    'of a legacy layer whose seed.sql does not apply': { legacy: true, code: 1 },
  })) {
    for (const had of [true, false]) {
      test(`./dev reset ${name} ${had ? 'puts the old folder back' : 'leaves no folder where there was none'}`, async (t) => {
        const box = sandbox(t)
        if (legacy) {
          fs.rmSync(box.layer, { recursive: true })
          for (const [f, text] of Object.entries(LEGACY)) write(path.join(box.layer, f), text)
        }
        const around = path.dirname(box.data)
        fs.mkdirSync(around, { recursive: true })
        if (had) {
          write(path.join(box.data, 'moss.db'), 'old rows')
          write(path.join(box.data, 'usenet', 'layouts', 'a'), 'old layout')
        }
        const before = contents(around)
        const reset = box.run(['reset'], env)
        if (signal) {
          await reset.shows('server listening')
          await sleep(200)
          reset.child.kill(signal)
        }
        assert.equal(await reset.done, code, reset.out)
        assert.deepEqual(contents(around), before)
        assert.deepEqual(fs.readdirSync(around), had ? ['data'] : [])
        assert.match(reset.out, had ? /the old data is back in .*, as it was; nothing of the new one was kept/ : /there was no .* before; nothing of the new one was kept/)
        assert.deepEqual(processesIn(box.dir), [])
      })
    }
  }

  test('./dev reset that goes through keeps the old folder in .data-old', async (t) => {
    const box = sandbox(t)
    write(path.join(box.data, 'mine'), 'old')
    const reset = box.run(['reset'])
    assert.equal(await reset.done, 0, reset.out)
    const [stamp] = fs.readdirSync(path.join(box.data, '..', '.data-old'))
    assert.equal(fs.readFileSync(path.join(box.data, '..', '.data-old', stamp, 'mine'), 'utf8'), 'old')
    assert.ok(!fs.existsSync(path.join(box.data, 'mine')) && fs.existsSync(path.join(box.data, 'dev-seed-state.json')))
  })
})

describe('./dev kow', () => {
  // Another folder than the one of the moss: what DEV_DATA_DIR says here is not what runs there.
  for (const [name, layer, lan, why] of [
    ['a moss with public passwords', {}, false, /127\.0\.0\.1 only: .*password is public/],
    ['a moss without them', OWN, true, null],
    ['no moss', null, false, /127\.0\.0\.1 only: cannot tell which data folder .*nothing listens there/],
  ]) {
    test(`beside ${name} listens on ${lan ? 'the LAN' : '127.0.0.1 only'}`, async (t) => {
      const box = sandbox(t)
      if (layer) {
        for (const [f, text] of Object.entries(layer)) write(path.join(box.layer, f), text)
        const seed = box.run(['seed'])
        assert.equal(await seed.done, 0, seed.out)
        await box.run(['moss', '--no-watch']).shows('moss ready')
      }
      const kow = box.run(['kow'], { DEV_DATA_DIR: path.join(box.dir, 'another') })
      await kow.shows('kow ready')
      const args = JSON.parse(fs.readFileSync(path.join(box.dir, 'npm.json')))
      assert.equal(args.includes('--host'), !lan, args.join(' ')) // vite's own setting is every address
      if (why) assert.match(kow.out, why)
      else assert.doesNotMatch(kow.out, /127\.0\.0\.1 only/)
    })
  }
})

describe('a moss with public passwords, and something that forwards the network to its port', () => {
  // A preset that is not refused runs on: that must fail the test, not hang it.
  const ends = (run) => Promise.race([run.done, sleep(15000, 'still runs', { ref: false })])
  const refused = async (box, run, ...texts) => {
    assert.equal(await ends(run), 1, run.out)
    for (const text of texts) assert.ok(run.out.includes(text), `no "${text}" in:\n${run.out}`)
    assert.ok(!fs.existsSync(path.join(box.dir, 'cargo.pid')), 'built something')
    assert.deepEqual(fs.readdirSync(path.join(box.dir, 'tmp')), [])
  }
  const seeded = async (t, layer = {}) => {
    const box = sandbox(t)
    for (const [f, text] of Object.entries(layer)) write(path.join(box.layer, f), text)
    const seed = box.run(['seed'])
    assert.equal(await seed.done, 0, seed.out)
    fs.rmSync(path.join(box.dir, 'cargo.pid'))
    return box
  }

  test('./dev mock is refused while a preview or a kow on the LAN forwards to it', async (t) => {
    const box = sandbox(t)
    for (const port of [box.previewPort, box.kowPort]) {
      const other = await box.forwarder(port, '0.0.0.0', box.mossPort)
      await refused(box, box.run(['mock', '--no-watch']), `process ${other.pid} listens on :${port} for the network and forwards to :${box.mossPort}`, `KOWNIP_DEV_PORT_OFFSET=${box.offset + 1000}`, 'public passwords')
      other.kill()
      await new Promise((r) => other.once('close', r))
    }
    const unknown = await box.forwarder(box.previewPort, '0.0.0.0', null)
    await refused(box, box.run(['mock', '--no-watch']), `process ${unknown.pid} listens on :${box.previewPort} for the network and it cannot be told`)
  })

  test('so is every preset on a folder with such users, or on a copy of it', async (t) => {
    const box = await seeded(t)
    await box.forwarder(box.previewPort, '0.0.0.0', box.mossPort)
    for (const preset of ['default', 'moss', 'slow', 'clean', 'offline']) await refused(box, box.run([preset, '--no-watch']), `forwards to :${box.mossPort}`, 'password is public')
  })

  for (const [name, args, layer, host, target] of [
    ['on 127.0.0.1 only', ['moss'], {}, '127.0.0.1', (box) => box.mossPort],
    ['to the moss of another offset', ['moss'], {}, '0.0.0.0', () => 8080],
    ['but the folder has no public passwords', ['moss'], OWN, '0.0.0.0', (box) => box.mossPort],
    ['but the folder is empty', ['ephemeral'], {}, '0.0.0.0', (box) => box.mossPort],
  ]) {
    test(`moss starts when it forwards ${name}`, async (t) => {
      const box = await seeded(t, layer)
      await box.forwarder(box.previewPort, host, target(box))
      await box.run([...args, '--no-watch']).shows('moss ready')
    })
  }

  test('a preview that came during the build is seen before moss starts', async (t) => {
    const box = await seeded(t)
    const dev = box.run(['moss', '--no-watch'], { BUILD_S: '2' })
    await dev.shows('building moss')
    await box.forwarder(box.previewPort, '0.0.0.0', box.mossPort)
    assert.equal(await ends(dev), 1, dev.out)
    assert.match(dev.out, /moss is not started: .*forwards to/)
    assert.doesNotMatch(dev.out, /server listening/)
  })

  test('./dev seed and reset are refused on the folder of a moss that runs, on any port, and so is a second moss', async (t) => {
    const box = await seeded(t, OWN)
    const dev = box.run(['moss', '--no-watch'])
    await dev.shows('moss ready')
    fs.rmSync(path.join(box.dir, 'cargo.pid'))
    const before = fs.readFileSync(path.join(box.data, 'dev-seed-state.json'), 'utf8')
    const offset = { KOWNIP_DEV_PORT_OFFSET: String(box.offset + 1) }
    for (const args of [['seed', '--layers', 'base'], ['reset', '--layers', 'base'], ['moss', '--no-watch']]) await refused(box, box.run(args, offset), 'moss.db open; stop that moss first')
    assert.equal(fs.readFileSync(path.join(box.data, 'dev-seed-state.json'), 'utf8'), before)
    assert.equal(dev.child.exitCode, null)
  })
})

describe('a worktree', () => {
  // A repo with this script, its worktree, and a .data beside them as the real workspace has it. No DEV_DATA_DIR.
  function workspace(t) {
    const box = sandbox(t)
    const main = path.join(box.dir, 'ws', 'main')
    const tree = path.join(box.dir, 'tree')
    for (const part of ['dev', 'scripts/dev', 'seed']) fs.cpSync(path.resolve(HERE, '..', '..', part), path.join(main, part), { recursive: true })
    const git = (...args) => assert.equal(spawnSync('git', ['-C', main, '-c', 'user.name=t', '-c', 'user.email=t@t', '-c', 'commit.gpgsign=false', ...args]).status, 0, args.join(' '))
    git('init', '-q')
    git('add', '.')
    git('commit', '-qm', 'x')
    git('worktree', 'add', '-q', tree)
    const data = path.join(box.dir, 'ws', '.data')
    fs.mkdirSync(path.join(data, 'backups'), { recursive: true })
    fs.writeFileSync(path.join(data, 'settings.toml'), '')
    const db = new DatabaseSync(path.join(data, 'moss.db')) // open and with a WAL, as a running moss has it
    t.after(() => db.close())
    db.exec("PRAGMA journal_mode = WAL; CREATE TABLE users (id TEXT PRIMARY KEY, username TEXT); CREATE TABLE download_clients (id TEXT); CREATE TABLE indexers (id TEXT); CREATE TABLE credentials (user_id TEXT, password_hash TEXT); INSERT INTO users VALUES ('1', 'owner'); INSERT INTO download_clients VALUES ('c'); INSERT INTO indexers VALUES ('i')")
    const run = (where, args) => box.run(args, { DEV_DATA_DIR: '', KOWNIP_DEV_PORT_OFFSET: String(box.offset) }, path.join(where, 'dev'))
    const copies = () => fs.readdirSync(path.join(box.dir, 'tmp')).filter((d) => d.startsWith('kownip-dev-')).map((d) => path.join(box.dir, 'tmp', d))
    return { ...box, main, tree, data, db, run, copies }
  }
  const count = (db, table) => db.prepare(`SELECT count(*) AS n FROM ${table}`).get().n

  test('runs on a throwaway copy, and .data stays as it was', async (t) => {
    const ws = workspace(t)
    const dev = ws.run(ws.tree, ['moss', '--no-watch'])
    await dev.shows('moss ready')
    assert.match(dev.out, /--real-data uses it/)
    const [copy] = ws.copies()
    const copied = new DatabaseSync(path.join(copy, 'moss.db'), { readOnly: true })
    assert.deepEqual(['users', 'download_clients', 'indexers'].map((table) => count(copied, table)), [1, 0, 0])
    copied.close()
    assert.ok(fs.existsSync(path.join(copy, 'settings.toml')) && !fs.existsSync(path.join(copy, 'backups')))
    dev.child.kill('SIGTERM')
    assert.equal(await dev.done, 0)
    assert.deepEqual(ws.copies(), [])
    assert.equal(fs.existsSync(path.join(ws.data, 'fake-moss.json')), false)
    assert.deepEqual(['users', 'download_clients', 'indexers'].map((table) => count(ws.db, table)), [1, 1, 1])
  })

  test('is refused a seed and a reset of .data', async (t) => {
    const ws = workspace(t)
    for (const args of [['seed'], ['reset']]) {
      const dev = ws.run(ws.tree, args)
      assert.equal(await dev.done, 1, dev.out)
      assert.match(dev.out, /is refused in a worktree/)
    }
    assert.equal(count(ws.db, 'users'), 1)
  })

  test('uses .data with --real-data, as the main checkout does without it', async (t) => {
    const ws = workspace(t)
    // With an offset ./dev names the folder that it would run on, and starts nothing.
    for (const [where, args] of [[ws.tree, ['moss', '--real-data']], [ws.main, ['moss']]]) {
      const dev = ws.run(where, args)
      assert.equal(await dev.done, 1, dev.out)
      assert.ok(dev.out.includes(`runs on ${ws.data}`), dev.out)
    }
    assert.equal(await ws.run(ws.tree, ['mock', '--real-data']).done, 1)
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
