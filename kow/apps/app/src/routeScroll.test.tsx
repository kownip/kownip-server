import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { HashRouter, Route, Routes, useLocation, useNavigate } from 'react-router'
import { afterEach, expect, test, vi } from 'vitest'
import { RouteScroll } from './routeScroll'

afterEach(() => vi.unstubAllGlobals())

function App() {
  const location = useLocation()
  const navigate = useNavigate()
  return (
    <>
      <RouteScroll at={location} />
      <button onClick={() => void navigate('/calendar')}>Calendar</button>
      <button onClick={() => void navigate(-1)}>Back</button>
      <button onClick={() => void navigate('?tab=2')}>Tab</button>
      <Routes><Route path="*" element={<p>{location.pathname}</p>} /></Routes>
    </>
  )
}

test('a new page starts at its top, Back returns to the old position, and a new query does not move', async () => {
  let y = 0
  vi.stubGlobal('scrollY', 0)
  const scrollTo = vi.fn((_x: number, to: number) => { y = to })
  vi.stubGlobal('scrollTo', scrollTo)
  location.hash = '#/'
  render(<HashRouter useTransitions={false}><App /></HashRouter>)
  vi.stubGlobal('scrollY', 640)
  fireEvent.scroll(document)
  fireEvent.click(screen.getByText('Calendar'))
  await screen.findByText('/calendar')
  expect(y).toBe(0)
  scrollTo.mockClear()
  fireEvent.click(screen.getByText('Tab'))
  await waitFor(() => expect(location.hash).toBe('#/calendar?tab=2'))
  expect(scrollTo).not.toHaveBeenCalled()
  fireEvent.click(screen.getByText('Back'))
  await waitFor(() => expect(location.hash).toBe('#/calendar'))
  fireEvent.click(screen.getByText('Back'))
  await screen.findByText('/')
  expect(y).toBe(640)
})
