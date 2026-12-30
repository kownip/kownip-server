import { expect, test } from 'vitest'
import { cutMidRow } from './hooks'

/** A list `height` px high with rows of 100px, scrolled to its top. */
function list(height: number, rows: number) {
  const el = document.createElement('ul')
  const size = (of: HTMLElement, top: number, h: number) => { of.getBoundingClientRect = () => ({ top, height: h, bottom: top + h }) as DOMRect }
  size(el, 0, height)
  Object.defineProperties(el, { clientHeight: { value: height }, offsetHeight: { value: height }, scrollHeight: { value: rows * 100 } })
  for (let i = 0; i < rows; i++) {
    const row = document.createElement('li')
    row.dataset.ep = String(i)
    size(row, i * 100, 100)
    el.append(row)
  }
  return el
}
const cut = (el: HTMLElement) => { cutMidRow(el); return el.style.getPropertyValue('--td-cut') }

test('a list that ends on the edge of a row is cut back to the middle of that row', () => {
  expect(cut(list(500, 20))).toBe('50.0px')
  expect(cut(list(530, 20))).toBe('80.0px')
  expect(cut(list(560, 20))).toBe('10.0px')
})

test('a list with nothing more below is not cut', () => {
  expect(cut(list(500, 5))).toBe('')
})
