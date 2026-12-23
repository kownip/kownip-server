import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { useRef } from 'react'
import { afterEach, describe, expect, it } from 'vitest'
import { useMiniBox } from './useMiniBox'

function Card() {
  const root = useRef<HTMLDivElement>(null)
  const mini = useMiniBox(root, true)
  return <div ref={root} data-testid="card" style={mini.style} onPointerDown={mini.start} />
}
const place = () => { const { left, top } = screen.getByTestId('card').style; return { left, top } }
const press = (pointerType: string) => fireEvent.pointerDown(screen.getByTestId('card'), { pointerType, button: 0, clientX: 100, clientY: 100 })
const move = (clientX: number, clientY: number) => fireEvent.pointerMove(window, { clientX, clientY })

afterEach(cleanup)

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
})
