// Test-only: a page with the two round buttons on it, in the app's own order.
import type { ReactNode } from 'react'
import { render } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, Route, Routes, useLocation } from 'react-router'
import { AuthProvider } from '@kow/shared'
import { KeyboardTip } from '../help/KeyboardTip'
import BugButton from './BugButton'

function Address() { return <output aria-label="address">{useLocation().pathname}</output> }

/** `routes`: pages of the portal, for their own tests. Any other address shows a page with one field. */
export function app(at = '/title/7', routes?: ReactNode) {
  return render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <AuthProvider>
        <MemoryRouter initialEntries={[at]}>
          <Address />
          <Routes>
            {routes}
            <Route path="*" element={<input aria-label="A page" />} />
          </Routes>
          <KeyboardTip />
          <BugButton />
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
  )
}
