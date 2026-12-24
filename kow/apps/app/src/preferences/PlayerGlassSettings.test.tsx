import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { applyLook, readStored, setLook } from '@kow/shared'
import { BALANCED, PLAYER_GLASS, PRESETS } from '../player/glass/settings'
import { setGlassLimit } from '../player/glass/support'
import { MemoryRouter } from 'react-router'
import { PLAYBACK } from './plan'
import { TabSection } from './PreferenceTabs'
import { GlassPresetControl, GlassSlider, LiquidGlassControl, LiquidGlassNote } from './PlayerGlassSettings'

beforeEach(() => { localStorage.clear(); applyLook(); act(() => setGlassLimit(null)) })
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const show = () => render(<><LiquidGlassControl /><LiquidGlassNote /><GlassPresetControl /><GlassSlider label="Transparency" field="transparency" /><GlassSlider label="Blur" field="blur" /></>)
const glass = () => screen.getByRole('switch', { name: 'Liquid glass' })
const slider = (name: string) => screen.getByRole('slider', { name })
const preset = (name: string) => screen.getByRole('radio', { name })
const reset = () => screen.getByRole('button', { name: 'Reset to default' })

test('a preset sets the sliders, a slider leaves the preset, and Reset brings Balanced back', () => {
  show()
  expect(preset('Balanced')).toBeChecked()
  expect(reset()).toBeDisabled()
  fireEvent.click(preset('Clear'))
  expect(slider('Transparency')).toHaveValue('100')
  expect(slider('Blur')).toHaveValue('20')
  fireEvent.change(slider('Blur'), { target: { value: '35' } })
  expect(readStored(PLAYER_GLASS)).toMatchObject({ transparency: 100, blur: 35 })
  for (const name of ['Clear', 'Balanced', 'Frosted']) expect(preset(name)).not.toBeChecked()
  fireEvent.click(reset())
  expect(readStored(PLAYER_GLASS)).toEqual({ on: true, ...BALANCED })
})

test('the sliders can stand at the exact values of each preset', () => {
  show()
  for (const { name, look } of PRESETS) {
    fireEvent.click(preset(name))
for (const [label, value] of [['Transparency', look.transparency], ['Blur', look.blur]] as const) {
      expect(slider(label), name).toHaveValue(String(value))
      // A browser moves a value that is between two steps to the next one: the slider would then show another value.
      expect((slider(label) as HTMLInputElement).validity.stepMismatch, `${name}, ${label}`).toBe(false)
    }
  }
})

test('off keeps the transparency, which the plain buttons take too', () => {
  show()
  fireEvent.click(glass())
  expect(readStored(PLAYER_GLASS).on).toBe(false)
  expect(slider('Transparency')).toBeEnabled()
  expect(slider('Blur')).toBeDisabled()
  expect(screen.getByText('The plain buttons take only the transparency from the settings below.')).toBeInTheDocument()
})

test('no line about the state of a setting stands above its control, where it would push the control away', () => {
  vi.stubGlobal('ResizeObserver', class { observe() {} disconnect() {} })
  const tab = PLAYBACK.find(({ id }) => id === 'video')!
  render(<MemoryRouter><TabSection tab={{ ...tab, groups: tab.groups.filter(({ title }) => title === 'Glass buttons') }} /></MemoryRouter>)
  const row = document.querySelector('[data-setting="liquid-glass"]')!
  const above = () => row.querySelector('.kow-set-text')!.textContent
  const before = above()
  expect(row.querySelector('.kow-set-extra')).toBeEmptyDOMElement()
  fireEvent.click(glass())
  expect(above()).toBe(before)
  expect(row.querySelector('.kow-set-extra')).toHaveTextContent('The plain buttons take only the transparency')
})

test('a browser without WebGL cannot turn it on, and the row says so', () => {
  act(() => setGlassLimit('unsupported'))
  show()
  expect(glass()).toBeDisabled()
  expect(glass()).not.toBeChecked()
  expect(screen.getByText('This browser cannot draw liquid glass, so the player shows its plain buttons.')).toBeInTheDocument()
})

test('a device that was too slow says so, and turning it off and on tries again', () => {
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({ getExtension: () => null } as never)
  act(() => setGlassLimit('slow'))
  show()
  expect(screen.getByText(/too slow on this device/)).toBeInTheDocument()
  expect(slider('Blur')).toBeDisabled()
  fireEvent.click(glass())
  fireEvent.click(glass())
  expect(screen.queryByText(/too slow/)).toBeNull()
  expect(slider('Blur')).toBeEnabled()
})

test('Reduce transparency turns every row off and says why', () => {
  setLook({ reduceTransparency: 'on' })
  show()
  for (const control of [glass(), preset('Clear'), slider('Transparency'), slider('Blur')]) expect(control).toBeDisabled()
  expect(screen.getByText('Reduce transparency is on, so the buttons are solid.')).toBeInTheDocument()
})
