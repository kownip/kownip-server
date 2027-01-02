#!/usr/bin/env node
// The weekly sweep: says which changes were not swept yet, and marks the end of a sweep with an empty commit.
// That commit lands after other work was merged, so it names the commit that was tested (Swept-To). The next sweep starts there.
import { execFileSync } from 'node:child_process'
import { pathToFileURL } from 'node:url'

const USAGE = `sweep.mjs status|range|commit|start [--ref origin/main]
  status   when the last sweep was, and how much was merged since
  range    the merged changes since then, with the areas that each one touches   [--to <commit>]
  commit   the last commit of a sweep, on the branch of its pull request
           --to <the commit that was tested> --result "<one line>" [--date 2027-01-08]
  start    the starting point, once in a repo, before its first sweep            --to <commit>`

const git = (cwd, ...args) => execFileSync('git', args, { cwd, encoding: 'utf8', maxBuffer: 1 << 28 }).trim()
const isAncestor = (cwd, a, b) => {
  try { git(cwd, 'merge-base', '--is-ancestor', a, b); return true } catch { return false }
}

/** The day here, as 2027-01-08. */
const today = () => new Date().toLocaleDateString('sv-SE')

/** The folders that say what a change is about: a crate or a Swift package, a part of the web app, or the first folder. */
export function areas(files) {
  const names = files.map((file) => {
    const part = file.split('/')
    if (['crates', 'Packages'].includes(part[0]) && part.length > 2) return part[1]
    if (part[0] === 'kow') return part[1] === 'apps' && part.length > 5 ? `kow/${part[4]}` : 'kow'
    return part.length > 1 ? part[0] : 'root'
  })
  return [...new Set(names)].sort()
}

/** The newest sweep that `ref` holds, or undefined. */
export function lastSweep(cwd, ref) {
  const format = '%H%x09%cs%x09%s%x09%(trailers:key=Swept-To,valueonly,separator=%x2C)'
  const line = git(cwd, 'log', '-1', '--extended-regexp', '--grep=^Swept-To: [0-9a-f]{40}$', `--format=${format}`, ref)
  if (!line) return undefined
  const [commit, date, subject, to] = line.split('\t')
  return { commit, date, subject, to }
}

/** What was merged after `from`, up to `to`: pull requests, and commits that went straight to main. */
export function changes(cwd, from, to) {
  const log = git(cwd, 'log', '--first-parent', '--reverse', '--format=%H%x09%s%x09%b%x00', `${from}..${to}`)
  return log.split('\0').map((entry) => entry.trim()).filter(Boolean).map((entry) => {
    const [commit, subject, body = ''] = entry.split('\t')
    const number = /^Merge pull request #(\d+)/.exec(subject)?.[1]
    const files = git(cwd, 'diff', '--name-only', `${commit}^1`, commit).split('\n').filter(Boolean)
    return { commit, number, title: number ? body.split('\n')[0] : subject, areas: areas(files) }
  })
}

/** Writes the mark on the branch that is checked out. With `first` it is only the starting point, and says so. */
export function mark(cwd, { ref, to, result, date, first = false }) {
  if (git(cwd, 'branch', '--show-current') === 'main') throw new Error('Make the mark on the branch of the sweep, not on main.')
  if (git(cwd, 'diff', '--cached', '--name-only')) throw new Error('Files are staged: commit the fixes first. The mark holds no files.')
  if (!first && !result) throw new Error('Say the result in one line: --result "...".')
  if (result?.includes('\n')) throw new Error('Say the result in one line: --result "...".')
  const last = lastSweep(cwd, ref)
  if (last && first) throw new Error(`There is a sweep already, up to ${last.to}.`)
  if (!last && !first) throw new Error('No sweep yet: make the starting point with `start`.')
  const end = git(cwd, 'rev-parse', '--verify', `${to}^{commit}`)
  const start = git(cwd, 'rev-parse', '--verify', `${last?.to ?? to}^{commit}`)
  if (!isAncestor(cwd, start, end)) throw new Error(`${end} does not come after ${start}, where the last sweep ended.`)
  if (!isAncestor(cwd, end, ref)) throw new Error(`${end} is not on ${ref}: name the commit of main that was tested.`)
  if (!isAncestor(cwd, end, 'HEAD')) throw new Error(`This branch does not hold ${end}.`)
  const text = first
    ? `test(sweep): starting point\n\nNo tests were run. The first sweep looks at what was merged after this commit.\n\nSwept-To: ${end}\n`
    : `test(sweep): full sweep ${date}\n\nSwept-From: ${start}\nSwept-To: ${end}\nResult: ${result}\n`
  git(cwd, 'commit', '--quiet', '--allow-empty', '-m', text)
  return git(cwd, 'rev-parse', 'HEAD')
}

function main([verb, ...rest]) {
  const option = (name) => { const at = rest.indexOf(name); return at < 0 ? undefined : rest[at + 1] }
  if (!['status', 'range', 'commit', 'start'].includes(verb)) { console.error(USAGE); return 2 }
  const cwd = process.cwd()
  const ref = option('--ref') ?? 'origin/main'
  if (ref.startsWith('origin/')) git(cwd, 'fetch', '--quiet', 'origin')

  if (verb === 'commit' || verb === 'start') {
    if (!option('--to')) { console.error(USAGE); return 2 }
    const date = option('--date') ?? today()
    const commit = mark(cwd, { ref, to: option('--to'), result: option('--result'), date, first: verb === 'start' })
    console.log(git(cwd, 'log', '-1', '--format=%h %B', commit))
    return 0
  }
  const last = lastSweep(cwd, ref)
  if (!last) { console.error(`No sweep on ${ref} yet.`); return 1 }
  const to = git(cwd, 'rev-parse', '--verify', `${option('--to') ?? ref}^{commit}`)
  const list = changes(cwd, last.to, to)
  const pulls = list.filter((change) => change.number).length
  const days = (Date.parse(today()) - Date.parse(last.date)) / 86_400_000
  console.log(`Last: ${last.subject} (${days} ${days === 1 ? 'day' : 'days'} ago), up to ${last.to.slice(0, 9)}.`)
  console.log(`Not swept: ${pulls} pull requests and ${list.length - pulls} other changes on main, up to ${to.slice(0, 9)}.`)
  if (verb === 'range') {
    for (const { commit, number, title, areas: where } of list) {
      console.log(`${number ? `#${number}` : commit.slice(0, 9)}\t${title}\t[${where.join(', ')}]`)
    }
  }
  return 0
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  try { process.exitCode = main(process.argv.slice(2)) } catch (error) { console.error(error.message); process.exitCode = 1 }
}
