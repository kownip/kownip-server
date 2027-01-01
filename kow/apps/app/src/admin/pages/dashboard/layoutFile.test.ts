import { expect, test } from 'vitest'
import { MAX_WIDGETS } from '../../../portalPrefs'
import { WIDGET_IDS, widgetDef } from './catalog'
import { DEFAULT_LAYOUT } from './layout'
import { MAX_LAYOUT_BYTES, layoutFile, readLayoutFile, type LayoutReading } from './layoutFile'

const file = (widgets: unknown, over: object = {}) => JSON.stringify({ kownip: 'dashboard-layout', version: 1, widgets, ...over })
const read = (widgets: unknown) => readLayoutFile(file(widgets)) as LayoutReading

test('a layout that is shared and read again is the same one, with nothing to say', () => {
  expect(readLayoutFile(layoutFile(DEFAULT_LAYOUT))).toEqual({ widgets: DEFAULT_LAYOUT, notes: [] })
  const every = WIDGET_IDS.flatMap((id) => {
    const { sizes, choice } = widgetDef(id)
    return choice ? choice.options.map((option) => ({ id, size: sizes[0]!, option })) : [{ id, size: sizes.at(-1)! }]
  })
  expect(every.length).toBeLessThanOrEqual(MAX_WIDGETS)
  expect(readLayoutFile(layoutFile(every))).toEqual({ widgets: every, notes: [] })
})

test('the text holds the widget, its size and its range, and nothing else', () => {
  const saved = [{ id: 'egress', size: 'large', option: '7d', title: 'Maya' }, { id: 'users', size: 'large', option: 'Maya' }, { id: 'from-the-future', size: 'huge' }]
  expect(JSON.parse(layoutFile(saved))).toEqual({ kownip: 'dashboard-layout', version: 1, widgets: [{ id: 'egress', size: 'large', range: '7d' }, { id: 'users', size: 'large' }] })
})

test('what is not a layout gets one plain refusal', () => {
  const no = 'This is not a Dashboard layout from kownip.'
  for (const text of ['', 'hello', '{', 'null', '[]', '3', '"x"', '{}', file({}), file(null), file([], { kownip: 'quality-profiles' }), file([], { version: '1' }), `${file([])}${' '.repeat(MAX_LAYOUT_BYTES)}`, '['.repeat(50_000)]) {
    expect(readLayoutFile(text), text.slice(0, 40)).toBe(no)
  }
  expect(readLayoutFile(file([], { version: 2 }))).toBe('This layout is from another version of kownip. This server cannot read it.')
})

test('unknown and damaged widgets are left out and counted, and their text is not repeated', () => {
  const bad = [null, 3, 'uptime', [], {}, { id: 'uptime' }, { id: 'uptime', size: 'huge' }, { id: '__proto__', size: 'small' }, { id: 'constructor', size: 'small' }, { id: '<b>hello</b>', size: 'small' }, { id: ['uptime'], size: 'small' }]
  const { widgets, notes } = read([...bad, { id: 'uptime', size: 'small', extra: '<b>hello</b>' }])
  expect(widgets).toEqual([{ id: 'uptime', size: 'small' }])
  expect(notes).toEqual(['11 widgets are left out: this version of kownip does not know them.'])
})

test('a size, a range or a second widget that does not exist here is put right, and said', () => {
  expect(read([{ id: 'decades', size: 'wide' }, { id: 'egress', size: 'large', range: '5y' }, { id: 'egress', size: 'medium', range: 7 }, { id: 'users', size: 'large' }, { id: 'users', size: 'small' }])).toEqual({
    widgets: [{ id: 'decades', size: 'large' }, { id: 'egress', size: 'large' }, { id: 'egress', size: 'medium' }, { id: 'users', size: 'large' }],
    notes: [
      'Left out the second time: Users.',
      'Plays By Release Decade is 2 × 2 here: it does not have the size in the text.',
      'With the usual range, because the one in the text does not exist here: Egress.',
    ],
  })
})

test('it takes no more widgets than a Dashboard holds', () => {
  const { widgets, notes } = read(Array.from({ length: MAX_WIDGETS + 5 }, () => ({ id: 'egress', size: 'medium' })))
  expect(widgets).toHaveLength(MAX_WIDGETS)
  expect(notes).toEqual(['5 widgets are left out: a Dashboard holds 60.'])
  expect(read([])).toEqual({ widgets: [], notes: [] })
})
