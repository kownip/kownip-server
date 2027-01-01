import { act, cleanup, render, screen } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { Hero, HeroTitle } from './Hero'

afterEach(cleanup)

it('keeps complete backdrop layers in order when changes interrupt each other', () => {
  const { container, rerender } = render(<Hero label="First" art="red">First</Hero>)
  const first = container.querySelector('.hero-safari-layer')!
  rerender(<Hero label="Second" art="blue">Second</Hero>)
  let layers = container.querySelectorAll('.hero-safari-layer')
  expect(layers).toHaveLength(2)
  expect(layers[0]).toBe(first)
  expect(layers[1]).toHaveClass('is-entering')
  const second = layers[1]
  rerender(<Hero label="Third" art="green">Third</Hero>)
  layers = container.querySelectorAll('.hero-safari-layer')
  expect(layers).toHaveLength(2)
  expect(layers[0]).toBe(second)
  expect(layers[0]).not.toHaveClass('is-entering')
  for (const [layer, colour] of [[layers[0]!, 'blue'], [layers[1]!, 'green']] as const) {
    expect((layer.querySelector('.hero-wide-blur') as HTMLElement).style.background).toContain(colour)
    expect((layer.querySelector('.hero-picture') as HTMLElement).style.background).toContain(colour)
  }
})

it('draws each picture once after the art changes', () => {
  const { container, rerender } = render(<Hero label="First" art='url("first.jpg")'>First</Hero>)
  rerender(<Hero label="Second" art='url("second.jpg")'>Second</Hero>)
  const pictures = [...container.querySelectorAll<HTMLElement>('.hero-wide-blur, .hero-edge, .hero-picture')]
  expect(pictures.length).toBeGreaterThan(0)
  for (const { style } of pictures) {
    expect(style.backgroundRepeat).toBe('no-repeat')
    expect(style.backgroundSize).toMatch(/100%$/)
  }
})

it('measures the text block again when only its padding changes', () => {
  const height = vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockReturnValue(340)
  // A change of padding alone is a change of the border box only.
  const paddingChanges: (() => void)[] = []
  vi.stubGlobal('ResizeObserver', class {
    constructor(private readonly changed: () => void) {}
    observe(_: Element, options?: ResizeObserverOptions) { if (options?.box === 'border-box') paddingChanges.push(this.changed) }
    disconnect() {}
  })
  try {
    render(<Hero label="First" art="red">First</Hero>)
    height.mockReturnValue(700)
    act(() => paddingChanges.forEach((changed) => changed()))
    expect(screen.getByRole('region', { name: 'First' }).style.getPropertyValue('--foot')).toBe('700px')
  } finally { vi.unstubAllGlobals(); height.mockRestore() }
})

it('puts a text title in the element that is clamped, with and without a button around it', () => {
  const { container, rerender } = render(<HeroTitle title="A very long title" />)
  expect(container.querySelector('.hero-title-text')).toHaveTextContent('A very long title')
  rerender(<HeroTitle title="A very long title" onOpen={() => {}} />)
  expect(screen.getByRole('button', { name: 'A very long title' }).querySelector('.hero-title-text')).toHaveTextContent('A very long title')
})
