import { afterEach, expect, test } from 'vitest'
import { takenIn } from './overModal'

afterEach(() => { document.body.replaceChildren() })

test('the controls of a page that still comes in from the right count where they will stand', () => {
  document.body.innerHTML = '<div><div class="drawer drawer-page"><button>Play</button></div></div>'
  const at = (el: Element, x: number, y: number, w: number, h: number) => { el.getBoundingClientRect = () => new DOMRect(x, y, w, h) }
  const dialog = document.body.firstElementChild as HTMLElement
  at(dialog.firstElementChild!, 300, 0, 800, 600) // offsetLeft is 0 here, so it has 300px to go
  at(dialog.querySelector('button')!, 320, 40, 100, 44)
  expect(takenIn(dialog)).toEqual([{ x: 20, y: 40, w: 100, h: 44, rank: 'control' }])
})
