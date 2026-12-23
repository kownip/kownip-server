import { QueryClient } from '@tanstack/react-query'
import { ApiError, NetworkError } from './request'

/** Whether a failed query runs again. Only a failure that can pass is worth a retry: the server did not answer, or it
    answered 5xx. At most two retries, and one after a timeout (each wait is up to `REQUEST_TIMEOUT_MS`). */
export function shouldRetry(failureCount: number, error: unknown): boolean {
  if (failureCount >= 2) return false
  if (error instanceof NetworkError) return !error.timedOut || failureCount < 1
  if (error instanceof ApiError) return error.status >= 500
  return false
}

/** The app's query client. An answer is fresh for 30 seconds: a screen that opens in that time shows it without a
    request, so a change must invalidate every key that it makes old. A mutation never retries: a POST that was sent
    twice can act twice. */
export function createQueryClient(): QueryClient {
  return new QueryClient({
    defaultOptions: {
      // 'always': a query runs although the browser says it is offline, and fails as it does when the server is down.
      // Paused, it is neither loading nor failed, and a page shows nothing. A reconnect asks again (not the default
      // with 'always'). Mutations still wait for the connection.
      queries: { retry: shouldRetry, staleTime: 30_000, refetchOnWindowFocus: true, networkMode: 'always', refetchOnReconnect: true },
      mutations: { retry: false },
    },
  })
}
