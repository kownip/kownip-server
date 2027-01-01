import { expect, test } from 'vitest'
import { reportParts } from './issueReport'

test('a report is split at its headings, with the remark apart from the text', () => {
  const report = '# kownip troubleshooting report\n\nGenerated: now\n\n## Sent by\n\n```text\nuser: Ann\n```\n\n## End of moss.log\n\n12 earlier lines were cut.\n\n```text\none\n\ntwo\n```\n'
  expect(reportParts(report)).toEqual([
    { title: 'Sent by', note: '', body: 'user: Ann' },
    { title: 'End of moss.log', note: '12 earlier lines were cut.', body: 'one\n\ntwo' },
  ])
})

test('a heading or a fence that a user wrote stays in the text', () => {
  expect(reportParts('## Sent by\n\n````text\nnote:\n## Not a part\n```text\nx\n```\n````\n')).toEqual([
    { title: 'Sent by', note: '', body: 'note:\n## Not a part\n```text\nx\n```' },
  ])
})

test('a report that was cut keeps its last part, and a text without parts is shown whole', () => {
  expect(reportParts('## System\n\n```text\nos: mac')).toEqual([{ title: 'System', note: '', body: 'os: mac' }])
  expect(reportParts('only words')).toEqual([{ title: 'Report', note: '', body: 'only words' }])
})
