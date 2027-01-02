import { useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { AddIcon, useErrorToast, type SearchHit } from '@kow/shared'
import { requestOptionsQuery } from '../queries/requests'
import { RequestDialog } from './RequestDialog'
import { isRequestExists, requestRefusal, useCreateRequest, useRequestInFlight } from './requests'
import './RequestPlus.css'

/** Request on a search result that no library has: a round plus on the poster, or at the end of the row. It does what Request on the
    title's page does: it asks at once, or opens the dialog when moss cannot choose the library. */
export function RequestPlus({ hit }: { hit: Pick<SearchHit, 'id' | 'title'> }) {
  const client = useQueryClient()
  const create = useCreateRequest(hit.id)
  const sending = useRequestInFlight(hit.id)
  const showError = useErrorToast()
  const [asking, setAsking] = useState(false)
  const [choosing, setChoosing] = useState(false)
  const ask = async () => {
    setAsking(true)
    try {
      const options = await client.fetchQuery(requestOptionsQuery(hit.id))
      // Without a library the dialog says why.
      if (options.libraries.length === 0 || (options.libraries.length > 1 && !options.defaults.library_id)) setChoosing(true)
      else await create.mutateAsync({ metadata_id: hit.id })
    } catch (err) {
      // The mutation has said "Already requested." itself.
      if (!isRequestExists(err)) showError(err, requestRefusal(err))
    } finally {
      setAsking(false)
    }
  }
  const busy = asking || sending
  return (
    <>
      <button type="button" className="sr-plus" aria-label={`Request ${hit.title}`} title="Request" aria-busy={busy || undefined} disabled={busy} onClick={() => void ask()}><AddIcon /></button>
      {choosing && <RequestDialog metadataId={hit.id} title={hit.title} onClose={() => setChoosing(false)} />}
    </>
  )
}
