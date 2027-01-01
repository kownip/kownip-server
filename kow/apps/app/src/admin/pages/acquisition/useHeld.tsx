/* What an administrator does with a waiting release: download it now, or let it go. The table under the queue and the
   phone's Downloads drawer share it. */
import { useState } from 'react'
import { ConfirmDialog, Switch, describeError, useErrorToast, useToast } from '@kow/shared'
import { useGrabHeld, useRemoveHeld, type HeldRelease } from '../../api/queries/downloads'

/** Download a waiting release now. The toast says where it went, or why it did not start. */
export function useDownloadNow() {
  const toast = useToast()
  const showError = useErrorToast()
  const grab = useGrabHeld()
  return {
    pending: grab.isPending,
    download: (h: HeldRelease) => grab.mutate(h.id, {
      onSuccess: (g) => toast(`Sent ${g.release_title} to ${g.client_name}.`),
      onError: (err) => showError(err, "Couldn't start the download"),
    }),
  }
}

/** Remove, with its question: whether to block the release too. */
function RemoveHeld({ held, onClose }: { held: HeldRelease; onClose: () => void }) {
  const toast = useToast()
  const remove = useRemoveHeld()
  const [block, setBlock] = useState(false)
  const confirm = () => remove.mutate({ id: held.id, blocklist: block }, {
    onSuccess: () => {
      toast(block ? `Removed and blocked ${held.release_title}.` : `Removed ${held.release_title}.`)
      onClose()
    },
  })
  const blocked = held.releases > 1
    ? 'The next release that kownip found then waits in its place.'
    : 'kownip then looks for another release at the next search.'
  return (
    <ConfirmDialog
      tone="danger"
      layer="page"
      title={`Remove ${held.release_title}?`}
      confirmLabel="Remove"
      pendingLabel="Removing…"
      pending={remove.isPending}
      onConfirm={confirm}
      onCancel={onClose}
    >
      <p>kownip does not download it when the wait is over.</p>
      <Switch label="Add the Release to the Blocklist" checked={block} onChange={setBlock} />
      <p>{block ? blocked : 'A later search can find it again.'}</p>
      {remove.isError && <p className="form-error" role="alert">{describeError(remove.error, "Couldn't remove the release.").message}</p>}
    </ConfirmDialog>
  )
}

/** `ask(held)` opens the question; render `dialog`. */
export function useHeldRemove() {
  const [removing, setRemoving] = useState<HeldRelease>()
  const dialog = removing && <RemoveHeld key={removing.id} held={removing} onClose={() => setRemoving(undefined)} />
  return { ask: setRemoving, dialog }
}
