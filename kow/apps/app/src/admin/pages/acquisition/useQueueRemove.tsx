import { useState } from 'react'
import { ApiError, ConfirmDialog, Switch, useToast } from '@kow/shared'
import { useRemoveGrab, type QueueEntry } from '../../api/queries/downloads'

/** Remove a download, with its question: whether to blocklist the release too. `ask(entry)` opens it; render `dialog`.
    The Download page's queue and the phone's Downloads drawer share it. */
export function useQueueRemove() {
  const toast = useToast()
  const remove = useRemoveGrab()
  const [removing, setRemoving] = useState<QueueEntry>()
  const [block, setBlock] = useState(true)
  const [error, setError] = useState<string>()
  const ask = (e: QueueEntry) => { setBlock(true); setError(undefined); setRemoving(e) }
  const confirm = () => {
    if (!removing) return
    remove.mutate(
      { grab: removing.id, blocklist: block },
      {
        onSuccess: () => {
          toast(block ? `Removed and blocked ${removing.release_title}.` : `Removed ${removing.release_title}.`)
          setRemoving(undefined)
        },
        onError: (e) => setError(e instanceof ApiError ? e.message : "Couldn't remove the download."),
      },
    )
  }
  const dialog = removing && (
    <ConfirmDialog
      tone="danger"
      layer="page"
      title={`Remove ${removing.release_title}?`}
      confirmLabel="Remove"
      pendingLabel="Removing…"
      pending={remove.isPending}
      onConfirm={confirm}
      onCancel={() => setRemoving(undefined)}
    >
      <p>kownip removes the download from {removing.client_name}.</p>
      <Switch label="Add the Release to the Blocklist" checked={block} onChange={setBlock} />
      <p>{block ? 'A request for this title then gets the next release.' : 'A request for this title is cancelled.'}</p>
      {error && <p className="form-error" role="alert">{error}</p>}
    </ConfirmDialog>
  )
  return { ask, dialog }
}
