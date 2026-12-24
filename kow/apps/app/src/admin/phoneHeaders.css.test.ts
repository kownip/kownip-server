// @vitest-environment node
/// <reference types="node" />
import { readFileSync } from 'node:fs'
import { expect, test } from 'vitest'
import { RAIL_BAR_QUERY } from '@kow/shared'

// Read from disk because vitest blanks imported CSS, and jsdom has no layout to measure.
const css = (file: string) => readFileSync(new URL(file, import.meta.url), 'utf8')

test('a phone header with a gear gives the tools their own column, so a long note cannot push them over it', () => {
  expect(css('components/SectionNav.css')).toMatch(/\.page-head:has\(> \.kow-page-title \.section-gear\) \{[^}]*grid-template-columns: minmax\(0, 1fr\) auto;/)
})

test('on a phone the job page actions shrink to the row and wrap, against the title row rule that keeps them whole', () => {
  expect(css('pages/JobPage.css')).toMatch(/\.job-detail \.kow-page-title:not\(:has\(\.toolbar\)\) > \.job-heading-actions \{ flex: 0 1 auto; flex-wrap: wrap; min-width: 0; \}/)
  expect(css('../../../../packages/shared/src/components/PageHeader.css')).toMatch(/\.kow-page-title:not\(:has\(\.toolbar\)\) > :not\(h1, \.title-stack\) \{ flex: none;/)
})

test('the page selector shows at every width where the side rail is a bottom bar with no sub pages', () => {
  const shell = css('../../../../packages/shared/src/shell/Shell.css')
  const bar = /@media (\([^{]*\)) \{\s*\.side-rail \{ position: fixed;[\s\S]*?\.side-rail-sub \{ display: none; \}/.exec(shell)
  expect(bar?.[1]).toBe(RAIL_BAR_QUERY)
  expect(css('components/SectionNav.tsx')).toMatch(/const bar = usePhone\(\)\n[\s\S]*if \(!bar \|\| pages\.length < 2\) return null/)
})

test('a card of figures and its pager keep to the width of the card', () => {
  expect(css('pages/insights/Insights.css')).toMatch(/\.ins-card \{ display: grid; grid-template-columns: minmax\(0, 1fr\);/)
  expect(css('components/Pagination.css')).toMatch(/\.pager \.pager-prev, \.pager \.pager-next \{[^}]*flex: 0 1 96px;/)
})

test('a notice is a line of text: its links and full stops are not rows of a grid', () => {
  expect(css('components/ModalForm.css')).not.toMatch(/\.mform-notice \{[^}]*display: grid/)
})
