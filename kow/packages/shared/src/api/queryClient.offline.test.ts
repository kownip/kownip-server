import { onlineManager } from '@tanstack/react-query'
import { afterEach, expect, test } from 'vitest'
import { createQueryClient } from './queryClient'
import { NetworkError } from './request'

afterEach(() => onlineManager.setOnline(true))

test('a query asked for while the browser is offline fails instead of waiting without a word', async () => {
  onlineManager.setOnline(false)
  const client = createQueryClient()
  const asked = client.fetchQuery({ queryKey: ['x'], retry: false, queryFn: () => Promise.reject(new NetworkError("Can't reach the server.")) })
  await expect(asked).rejects.toThrow("Can't reach the server.")
})
