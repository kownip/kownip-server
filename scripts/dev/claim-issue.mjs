#!/usr/bin/env node
// Claims a GitHub issue for a branch, so that two sessions never do the same work. All sessions use one GitHub account,
// so the branch says who has it. The claim is a comment; of two at the same moment the first one counts.
import { execFileSync } from 'node:child_process'
import { pathToFileURL } from 'node:url'

const LABEL = 'in progress'
const TEAM = new Set(['OWNER', 'MEMBER', 'COLLABORATOR'])
const USAGE = `claim-issue.mjs take|release|show <issue> [--repo kownip/kownip-server] [--branch <name>]
  take     claim it for the branch (default: the branch of this folder) and label it "${LABEL}"
  release  give it back, when the work stops before the merge
  show     say which branch has it`

/** The branch that has the issue, from its comments in order. */
export function holder(comments) {
  const waiting = []
  for (const { body, author_association } of comments) {
    if (!TEAM.has(author_association)) continue
    const [, verb, branch] = /^(Claimed|Released)\. Branch: `([^`]+)`/.exec(body) ?? []
    if (verb === 'Claimed' && !waiting.includes(branch)) waiting.push(branch)
    if (verb === 'Released' && waiting.includes(branch)) waiting.splice(waiting.indexOf(branch), 1)
  }
  return waiting[0]
}

const run = (cmd, args) => execFileSync(cmd, args, { encoding: 'utf8' }).trim()

function main([verb, issue, ...rest]) {
  const option = (name, other) => { const at = rest.indexOf(name); return at < 0 ? other() : rest[at + 1] }
  if (!['take', 'release', 'show'].includes(verb) || !/^\d+$/.test(issue ?? '')) { console.error(USAGE); return 2 }
  const repo = option('--repo', () => 'kownip/kownip-server')
  const path = `repos/${repo}/issues/${issue}`
  const read = () => holder(JSON.parse(run('gh', ['api', '--paginate', '--slurp', `${path}/comments?per_page=100`])).flat())
  const say = (text) => run('gh', ['issue', 'comment', issue, '-R', repo, '-b', text])
  const edit = (...args) => run('gh', ['issue', 'edit', issue, '-R', repo, ...args])

  const has = read()
  if (verb === 'show') { console.log(has ? `${repo}#${issue} belongs to the branch ${has}.` : `${repo}#${issue} is free.`); return 0 }

  const branch = option('--branch', () => run('git', ['branch', '--show-current']))
  if (!branch || branch === 'main') { console.error('Claim for a branch of its own, not for main: pass --branch.'); return 2 }
  if (verb === 'release') {
    if (has !== branch) { console.error(`${branch} does not have ${repo}#${issue}${has ? `: ${has} has it` : ''}.`); return 1 }
    say(`Released. Branch: \`${branch}\`.`)
    edit('--remove-label', LABEL, '--remove-assignee', '@me')
    console.log(`${repo}#${issue} is free again.`)
    return 0
  }
  if (has && has !== branch) { console.error(`Taken: ${repo}#${issue} belongs to the branch ${has}. Choose other work, or ask the owner.`); return 1 }
  if (JSON.parse(run('gh', ['api', path])).state !== 'open') { console.error(`${repo}#${issue} is closed.`); return 1 }
  if (!has) {
    say(`Claimed. Branch: \`${branch}\`.`)
    const first = read()
    if (first !== branch) {
      say(`Released. Branch: \`${branch}\`.`)
      console.error(`Taken: ${first} claimed ${repo}#${issue} a moment earlier.`)
      return 1
    }
  }
  edit('--add-label', LABEL, '--add-assignee', '@me')
  console.log(`${repo}#${issue} belongs to the branch ${branch} now.`)
  return 0
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) process.exitCode = main(process.argv.slice(2))
