import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { HashRouter, Route, Routes, useLocation, useNavigate } from 'react-router'
import { afterEach, expect, test, vi } from 'vitest'
import { RouteScroll } from './routeScroll'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

function App() {
  const location = useLocation()
  const navigate = useNavigate()
  return (
    <>
      <RouteScroll at={location} />
      <button onClick={() => void navigate('/calendar')}>Calendar</button>
      <button onClick={() => void navigate(-1)}>Back</button>
      <button onClick={() => void navigate('?tab=2')}>Tab</button>
      <button onClick={() => void navigate('?genre=noir', { state: { fromTop: true } })}>Genre</button>
      <button onClick={() => void navigate('?filter=1', { replace: true })}>Filter</button>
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

test('Back to a page whose query was replaced after the last scroll returns to where it was', async () => {
  let y = 0
  vi.stubGlobal('scrollTo', (_x: number, to: number) => { y = to })
  location.hash = '#/'
  render(<HashRouter useTransitions={false}><App /></HashRouter>)
  vi.stubGlobal('scrollY', 480)
  fireEvent.scroll(document)
  fireEvent.click(screen.getByText('Filter'))
  await waitFor(() => expect(location.hash).toBe('#/?filter=1'))
  fireEvent.click(screen.getByText('Calendar'))
  await screen.findByText('/calendar')
  expect(y).toBe(0)
  fireEvent.click(screen.getByText('Back'))
  await screen.findByText('/')
  expect(y).toBe(480)
})

test('a link that says so starts at the top although only the query changes, and Back returns', async () => {
  let y = 0
  vi.stubGlobal('scrollTo', (_x: number, to: number) => { y = to })
  location.hash = '#/discover'
  render(<HashRouter useTransitions={false}><App /></HashRouter>)
  vi.stubGlobal('scrollY', 900)
  fireEvent.scroll(document)
  y = 900
  fireEvent.click(screen.getByText('Genre'))
  await waitFor(() => expect(location.hash).toBe('#/discover?genre=noir'))
  expect(y).toBe(0)
  fireEvent.click(screen.getByText('Back'))
  await waitFor(() => expect(location.hash).toBe('#/discover'))
  await waitFor(() => expect(y).toBe(900))
})

test('Back puts the focus on the tile that was pressed, also when its title is there twice', async () => {
  const List = () => { const navigate = useNavigate(); return <main>{[1, 2].map((n) => <button key={n} data-place="t1" onClick={() => void navigate('/title')}>Tile {n}</button>)}</main> }
  const Routed = () => { const at = useLocation(); const navigate = useNavigate(); return <><RouteScroll at={at} /><Routes><Route path="/" element={<List />} /><Route path="/title" element={<button onClick={() => void navigate(-1)}>Leave</button>} /></Routes></> }
  vi.stubGlobal('scrollTo', vi.fn())
  location.hash = '#/'
  render(<HashRouter useTransitions={false}><Routed /></HashRouter>)
  fireEvent.click(await screen.findByText('Tile 2'))
  fireEvent.click(await screen.findByText('Leave'))
  await waitFor(() => expect(document.activeElement).toBe(screen.getByText('Tile 2')))
})
