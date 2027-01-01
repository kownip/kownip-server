import { cleanup, render } from '@testing-library/react'
import { afterEach, expect, it } from 'vitest'
import { Sparkline } from './Sparkline'

afterEach(cleanup)

it('draws the values from 0 to the highest one, and hides from a screen reader', () => {
  const { container } = render(<Sparkline values={[0, 2, 4]} title="The Last 24 Hours" />)
  expect(container.querySelector('.chart-spark-line')).toHaveAttribute('d', 'M0.00,100.00L50.00,50.00L100.00,0.00')
  expect(container.firstElementChild).toHaveAttribute('aria-hidden', 'true')
})

it('draws nothing when there is nothing to see', () => {
  for (const values of [[], [3], [0, 0, 0]]) {
    const { container } = render(<Sparkline values={values} title="The Last 24 Hours" />)
    expect(container).toBeEmptyDOMElement()
  }
})
