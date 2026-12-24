import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { useRef } from 'react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { useMiniBox } from './useMiniBox'

function Card({ on = true, over }: { on?: boolean; over?: HTMLElement }) {
  const root = useRef<HTMLDivElement>(null)
  const mini = useMiniBox(root, on, over)
  return <div ref={root} data-testid="card" style={mini.style} onPointerDown={mini.start}><button type="button" onClick={mini.cycle}>Size {mini.size}</button></div>
}
const place = () => { const { left, top } = screen.getByTestId('card').style; return { left, top } }
const press = (pointerType: string) => fireEvent.pointerDown(screen.getByTestId('card'), { pointerType, button: 0, clientX: 100, clientY: 100 })
const move = (clientX: number, clientY: number) => fireEvent.pointerMove(window, { clientX, clientY })

const turn = (w: number, h: number) => { vi.stubGlobal('innerWidth', w); vi.stubGlobal('innerHeight', h); fireEvent(window, new Event('resize')) }
const width = () => screen.getByTestId('card').style.width

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

describe('useMiniBox', () => {
  it('leaves a finger that goes up or down to the page, and lets go when the browser takes it to scroll', () => {
    render(<Card />)
    const before = place()
    press('touch')
    move(103, 130)
    expect(place()).toEqual(before)
    fireEvent.pointerCancel(window)
    move(180, 130) // the press is over: nothing follows the pointer any more
    expect(place()).toEqual(before)
  })

  it('takes the card with a finger that goes sideways first, then moves it anywhere', () => {
    render(<Card />)
    press('touch')
    move(120, 102)
    move(130, 160)
    expect(place()).toEqual({ left: '30px', top: '60px' })
    fireEvent.pointerUp(window)
  })

  it('moves the card with a mouse in any direction', () => {
    render(<Card />)
    press('mouse')
    move(100, 140)
    expect(place()).toEqual({ left: '0px', top: '40px' })
    fireEvent.pointerUp(window)
  })

  it('leaves a pen that goes up or down to the page, as touch-action does for it too', () => {
    render(<Card />)
    const before = place()
    press('pen')
    move(103, 130)
    expect(place()).toEqual(before)
    fireEvent.pointerCancel(window)
  })

  it('follows only the pointer that pressed the card', () => {
    render(<Card />)
    const card = screen.getByTestId('card')
    fireEvent.pointerDown(card, { pointerId: 1, isPrimary: true, pointerType: 'touch', button: 0, clientX: 100, clientY: 100 })
    fireEvent.pointerMove(window, { pointerId: 1, clientX: 130, clientY: 100 })
    fireEvent.pointerDown(card, { pointerId: 2, isPrimary: false, pointerType: 'touch', button: 0, clientX: 200, clientY: 100 })
    fireEvent.pointerMove(window, { pointerId: 2, clientX: 260, clientY: 140 })
    fireEvent.pointerUp(window, { pointerId: 2 })
    expect(place()).toEqual({ left: '30px', top: '0px' })
    fireEvent.pointerMove(window, { pointerId: 1, clientX: 150, clientY: 120 }) // the first finger still has the card
    expect(place()).toEqual({ left: '50px', top: '20px' })
    fireEvent.pointerUp(window, { pointerId: 1 })
  })

  it('over a dialog, takes the card with a finger that goes up or down, as nothing scrolls under it', () => {
    const dialog = document.createElement('dialog')
    render(<Card over={dialog} />)
    press('touch')
    move(100, 140)
    expect(place()).toEqual({ left: '0px', top: '40px' })
    fireEvent.pointerUp(window)
  })

  it.each([[320, 288], [390, 340], [430, 340]])('on a phone %ipx wide a drag keeps the first size (%ipx) and the whole card in the window, also after a turn', (vw, w) => {
    turn(vw, 700)
    render(<Card />)
    press('touch')
    move(120, 100)
    expect(width()).toBe(`${w}px`)
    move(2000, 2000)
    expect(place()).toEqual({ left: `${vw - w}px`, top: `${Math.round(700 - (w * 9) / 16)}px` })
    fireEvent.pointerUp(window)
    turn(700, vw)
    const side = parseFloat(width())
    expect(parseFloat(place().left) + side).toBeLessThanOrEqual(700)
    expect(parseFloat(place().top) + (side * 9) / 16).toBeLessThanOrEqual(vw + 1)
    turn(vw, 700)
    expect(width()).toBe(`${w}px`)
  })

  it('ends a press when the corner card goes away under it', () => {
    const { rerender } = render(<Card />)
    press('mouse')
    move(140, 100)
    const at = place()
    rerender(<Card on={false} />) // the full player
    move(300, 300)
    rerender(<Card />)
    expect(place()).toEqual(at)
  })

  it('keeps the size that the person chose, through a drag and a smaller window', () => {
    turn(390, 700)
    render(<Card />)
    fireEvent.click(screen.getByRole('button')) // a phone has two sizes: from the large one to the small one
    expect(width()).toBe('260px')
    press('touch')
    move(120, 100)
    fireEvent.pointerUp(window)
    expect(width()).toBe('260px')
    fireEvent.click(screen.getByRole('button'))
    expect(width()).toBe('340px')
    turn(320, 700)
    expect(width()).toBe('288px')
    turn(390, 700)
    expect(width()).toBe('340px')
  })
})
