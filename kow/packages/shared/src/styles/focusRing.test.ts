// @vitest-environment node
/// <reference types="node" />
import { readdirSync, readFileSync } from 'node:fs'
import { expect, test } from 'vitest'

const GATE = ':where([data-input-mode="keyboard"] *)'
const root = new URL('../../../../', import.meta.url)

// Text fields keep the browser's own focus-visible: a caret field always shows focus, so its style is not gated.
// Each entry is a file and the selector text right before the bare `:focus-visible`.
const TEXT_FIELDS: { file: string; before: string }[] = [
  { file: 'packages/shared/src/styles/base.css', before: '[contenteditable])' },
  // The baseline that removes the browser's own ring outside keyboard mode: a line that starts with the bare selector.
  { file: 'packages/shared/src/styles/base.css', before: '' },
  { file: 'packages/shared/src/components/Fields.css', before: '.kow-input' },
  { file: 'apps/app/src/admin/components/FormatModal.css', before: '.kow-input' },
  { file: 'apps/app/src/admin/components/ModalForm.css', before: '.mform-field input' },
  { file: 'apps/app/src/admin/components/ModalForm.css', before: '.mform-field textarea' },
  { file: 'apps/app/src/admin/components/ModalForm.css', before: '.form-row-body > input' },
  { file: 'apps/app/src/admin/components/ListPage.css', before: '.edit-form input' },
  { file: 'apps/app/src/admin/components/ListPage.css', before: '.wiz-field input' },
  { file: 'apps/app/src/admin/components/ListPage.css', before: '.folder-path-input' },
  { file: 'apps/app/src/admin/components/AcquisitionForms.css', before: '.acq-name-input' },
  { file: 'apps/app/src/admin/pages/Apps.css', before: '.app-drawer textarea' },
  { file: 'apps/app/src/bug-reports/BugReports.css', before: '.bug-text' },
]

function stylesheets(dir: string): string[] {
  return readdirSync(new URL(dir, root), { recursive: true, encoding: 'utf8' })
    .filter((file) => file.endsWith('.css') && !file.split('/').some((part) => part === 'node_modules' || part === 'dist'))
    .map((file) => dir + file)
}

// A keyboard ring must not show after a click. Browsers guess :focus-visible for script focus (a dialog focusing
// its panel, a menu focusing its first item), so the style is gated on the input modality that kow tracks itself.
test('every :focus-visible style is gated on keyboard mode', () => {
  const sheets = [...stylesheets('apps/'), ...stylesheets('packages/')]
  expect(sheets.length).toBeGreaterThan(50)
  const bad: string[] = []
  for (const file of sheets) {
    readFileSync(new URL(file, root), 'utf8').split('\n').forEach((line, index) => {
      for (const match of line.matchAll(/:focus-visible/g)) {
        const at = match.index!
        if (line.startsWith(GATE, at + match[0].length)) continue
        const head = line.slice(0, at)
        if (TEXT_FIELDS.some((entry) => entry.file === file && (entry.before === '' ? head === '' : head.endsWith(entry.before)))) continue
        bad.push(`${file}:${index + 1}`)
      }
    })
  }
  expect(bad, `Write :focus-visible${GATE} so the style shows in keyboard mode only. Text-entry fields go in TEXT_FIELDS in this test.`).toEqual([])
})

// The global ring pulses its outline-offset from --focus-ring-start to --focus-ring-rest (base.css). A rule that sets
// outline-offset on the focused element itself makes the pulse end at one offset and then jump to another.
test('a focused element sets its ring offset through the pulse variables', () => {
  const bad: string[] = []
  for (const file of [...stylesheets('apps/'), ...stylesheets('packages/')]) {
    const css = readFileSync(new URL(file, root), 'utf8')
    for (const rule of css.matchAll(/([^{}]*)\{([^{}]*)\}/g)) {
      const [, selector = '', body = ''] = rule
      if (!/(^|[\s;])outline-offset\s*:/.test(body) || !selector.includes(':focus-visible')) continue
      const parts = selector.split(',').map((part) => part.trim())
      // A rule on another element (a :has() parent, a child, ::after) gets no global pulse, so a plain offset is right.
      if (!parts.some((part) => part.endsWith(`:focus-visible${GATE}`) || part.endsWith(':focus-visible'))) continue
      // An offset equal to where the pulse ends is allowed: the default rest (2px), a --focus-ring-rest in the same file,
      // or the variable itself (base.css).
      const offset = (body.match(/outline-offset\s*:\s*([^;]+)/)?.[1] ?? '').trim()
      const rest = [...css.matchAll(/--focus-ring-rest\s*:\s*([^;]+)/g)].map((m) => (m[1] ?? '').trim())
      if (offset === '2px' || offset.startsWith('var(--focus-ring-rest') || rest.includes(offset)) continue
      bad.push(`${file}: ${parts.join(', ').slice(-100)}`)
    }
  }
  expect(bad, 'Set --focus-ring-rest (and --focus-ring-start for a ring inside a clipped box) instead of outline-offset.').toEqual([])
})
