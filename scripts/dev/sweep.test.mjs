import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { areas, changes, lastSweep, mark } from './sweep.mjs'

/** A repo of its own that is gone after the test, also when it fails. */
function inRepo(run) {
  const cwd = mkdtempSync(join(tmpdir(), 'sweep-'))
  const git = (...args) => execFileSync('git', args, { cwd, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim()
  const commit = (subject) => { git('commit', '-q', '--allow-empty', '-m', subject); return git('rev-parse', 'HEAD') }
  try {
    git('init', '-q', '-b', 'main')
    for (const [key, value] of [['user.name', 't'], ['user.email', 't@example.com'], ['commit.gpgsign', 'false'], ['core.hooksPath', '/dev/null']]) git('config', key, value)
    run({ cwd, git, commit })
  } finally { rmSync(cwd, { recursive: true, force: true }) }
}
const merge = (git, branch, number) => git('merge', '-q', '--no-ff', branch, '-m', `Merge pull request #${number} from kownip/${branch}`, '-m', `title of ${number}`)
const sweep = { ref: 'main', result: 'passed', date: '2027-01-08' }

test('what is merged during a sweep, its fixes included, belongs to the next one', () => inRepo(({ cwd, git, commit }) => {
  git('switch', '-q', '-c', 'sweep')
  mark(cwd, { ...sweep, to: commit('feat: start'), ref: 'HEAD', first: true })
  const tested = commit('feat: tested')
  git('branch', '-f', 'main')
  commit('fix: a bug of the sweep')
  mark(cwd, { ...sweep, to: tested })
  git('switch', '-q', 'main')
  commit('feat: merged during the sweep')
  merge(git, 'sweep', 7)

  assert.equal(lastSweep(cwd, 'main').to, tested)
  assert.deepEqual(changes(cwd, tested, 'main').map(({ number, title }) => [number, title]),
    [[undefined, 'feat: merged during the sweep'], ['7', 'title of 7']])
}))

test('a sweep starts where the last one ended, and a wrong range is refused', () => inRepo(({ cwd, git, commit }) => {
  const start = commit('feat: start')
  const first = commit('feat: first')
  git('switch', '-q', '-c', 'sweep')
  assert.throws(() => mark(cwd, { ...sweep, to: first }), /No sweep yet/)
  mark(cwd, { ...sweep, to: first, first: true })
  assert.match(git('log', '-1', '--format=%B'), /starting point\n\nNo tests were run/)
  git('switch', '-q', 'main')
  merge(git, 'sweep', 1)
  const second = commit('feat: second')
  assert.throws(() => mark(cwd, { ...sweep, to: second }), /not on main/)

  git('switch', '-q', '-c', 'next')
  assert.throws(() => mark(cwd, { ...sweep, to: start }), /does not come after/)
  assert.throws(() => mark(cwd, { ...sweep, to: second, first: true }), /a sweep already/)
  const onBranch = commit('fix: only on the branch')
  assert.throws(() => mark(cwd, { ...sweep, to: onBranch }), /is not on main/)
  mark(cwd, { ...sweep, to: second })
  assert.match(git('log', '-1', '--format=%B'), new RegExp(`Swept-From: ${first}\nSwept-To: ${second}`))
}))

test('a commit that only talks about sweeps is no mark', () => inRepo(({ cwd, commit }) => {
  commit('docs: explain the sweep\n\nIts commit has a line Swept-To: with the tested commit.')
  assert.equal(lastSweep(cwd, 'main'), undefined)
}))

test('a change is filed under its crates and the parts of the web app', () => {
  assert.deepEqual(areas(['crates/scan/src/a.rs', 'crates/scan/src/b.rs', 'kow/apps/app/src/player/x.ts', 'kow/package.json', 'migrations/1.sql', 'Makefile']),
    ['kow', 'kow/player', 'migrations', 'root', 'scan'])
})
