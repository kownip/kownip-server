/* The indexers of the portal (moss `docs/downloaders.md`). */
import { api, type components } from '@kow/shared'
import { useQuery } from '@tanstack/react-query'
import { markOld } from '../../../changed'
import { titleAcquisitionKeys } from '../../../queries/downloads'
import { indexerErrorText } from '../../../queries/releases'
import { useSaving } from '../useSaving'
import { acquisitionKeys } from './acquisitionKeys'
import { clock, daysAgo, weekdayClock } from '../../dates'

type S = components['schemas']
export type Indexer = S['Indexer']
export type IndexerInput = S['IndexerInput']
export type IndexerTestResult = S['IndexerTestResult']
export type IndexerStatus = S['IndexerStatus']

const saveIndexer = (body: IndexerInput, id?: string) =>
  id ? api.put('/api/v1/admin/indexers/{id}', { path: { id }, body }) : api.post('/api/v1/admin/indexers', { body })
const deleteIndexer = (id: string) => api.delete('/api/v1/admin/indexers/{id}', { path: { id } })
const resumeIndexer = (id: string) => api.post('/api/v1/admin/indexers/{id}/resume', { path: { id } })
const testIndexer = (body: IndexerInput) => api.post('/api/v1/admin/indexer-tests', { body })

export const useIndexers = () => useQuery({ queryKey: acquisitionKeys.indexers, queryFn: () => api.get('/api/v1/admin/indexers') })

/** The title pages show indexer names, so a rename marks them old. */
export const useSaveIndexer = () =>
  useSaving(({ indexer, existing }: { indexer: IndexerInput; existing?: string }) => saveIndexer(indexer, existing), [acquisitionKeys.indexers],
    (client) => markOld(client, titleAcquisitionKeys.all))

export const useDeleteIndexer = () => useSaving(deleteIndexer, [acquisitionKeys.indexers])
export const useTestIndexer = () => useSaving(testIndexer, [acquisitionKeys.indexers])
export const useResumeIndexer = () => useSaving(resumeIndexer, [acquisitionKeys.indexers])
const at = (iso: string) => (daysAgo(iso, new Date()) === 0 ? clock : weekdayClock)(iso)

/** The indexer's state in a few words, `undefined` when it is fine. */
export function indexerPause(status: IndexerStatus): string | undefined {
  const until = (iso: string | null) => (iso ? ` until ${at(iso)}` : '')
  switch (status.state) {
    case 'failing': return `Paused${until(status.paused_until)} after ${status.failures} ${status.failures === 1 ? 'failure' : 'failures'}`
    case 'limited': return `Request limit reached${until(status.paused_until)}`
    case 'query_limit': return `Request limit used up${until(status.paused_until)}`
    case 'grab_limit': return `Grab limit used up${until(status.grabs_paused_until)}`
    case 'grabs_limited': return `Download limit reached${until(status.grabs_paused_until)}`
    default: return undefined
  }
}

/** Why the indexer last failed, in plain words. A failure from before moss kept its code has only moss's own text. */
export const indexerLastError = ({ last_error: message, last_error_code: code }: IndexerStatus): string | undefined =>
  message ? indexerErrorText({ code: code ?? '', message }) : undefined

/** Whether Resume clears the state: pauses can be cleared, used-up limits set on the indexer cannot. */
export const canResume = (status: IndexerStatus) => ['failing', 'limited', 'grabs_limited'].includes(status.state)
