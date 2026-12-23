import { queryOptions } from '@tanstack/react-query'
import { api, apiWithStatus, type ApiAnswer, type components } from '@kow/shared'

/* Title requests: what a user asks for, and the actions on a request. The portal uses the actions too. */

export type RequestOptions = components['schemas']['RequestOptions']
export type TitleRequest = components['schemas']['TitleRequest']
export type TitleRequestCreated = components['schemas']['TitleRequestCreated']
export type RequestBody = components['schemas']['TitleRequestInput']
/** The caller's requests, and what others' open requests ask for, without who asked. */
export type RequestList = ApiAnswer<'get', '/api/v1/requests'>

export const requestOptionsQuery = (metadataId: string) =>
  queryOptions({ queryKey: ['request-options', metadataId], queryFn: () => api.get('/api/v1/requests/options', { query: { metadata_id: metadataId } }) })
export const myRequestsQuery = () => queryOptions({ queryKey: ['my-requests'], queryFn: () => api.get('/api/v1/requests') })

/** moss's answer to `POST /requests`. `existing` is true for a 200: an open request already covered everything asked,
    so nothing new was stored. */
export type CreateAnswer = { created: TitleRequestCreated; existing: boolean }
export async function createRequest(body: RequestBody): Promise<CreateAnswer> {
  const { status, data } = await apiWithStatus('post', '/api/v1/requests', { body })
  return { created: data, existing: status === 200 }
}

export const cancelRequest = (id: string) => api.delete('/api/v1/requests/{id}', { path: { id } })
export const approveRequest = (id: string) => api.post('/api/v1/admin/requests/{id}/approve', { path: { id } })
/** moss shows `reason` to the user who asked. */
export const declineRequest = (id: string, reason?: string) =>
  api.post('/api/v1/admin/requests/{id}/decline', { path: { id }, body: reason ? { reason } : undefined })
export const searchRequest = (id: string) => api.post('/api/v1/admin/requests/{id}/search', { path: { id } })
