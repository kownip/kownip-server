// Delete in an episode's menu (an administrator's): a confirm, then moss deletes the episode's files from disk
// (POST /admin/files/delete, as Manage Episodes does). The episode stays in the guide, without a file.
import { useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { ConfirmDialog, useToast } from '@kow/shared'
import { titleFilesChanged } from '../../changed'
import { deleteFiles, monitoringQuery, titleFilesQuery } from '../../queries/titleAdmin'
import { seriesEpisodesKeys, titleKeys } from '../../queries/titles'
import { StopMonitoring } from '../StopMonitoring'
import { refusalText } from '../titleAdmin'

export function DeleteEpisodeDialog({ seriesId, name, fileIds, monitored, onClose, onDeleted }: {
  seriesId: string
  /** "S1 E4 · The Threat": the episode in the title and the toast. */
  name: string
  fileIds: string[]
  /** Search wants the episode: after the delete it is missing, so the dialog offers to stop monitoring it. */
  monitored: boolean
  onClose: () => void
  /** The file is gone: what showed the episode closes too. Not called on Cancel. */
  onDeleted?: () => void
}) {
  const client = useQueryClient()
  const toast = useToast()
  const [pending, setPending] = useState(false)
  const [refusal, setRefusal] = useState('')
  const [unmonitor, setUnmonitor] = useState(true)

  const remove = async () => {
    setPending(true)
    setRefusal('')
    try {
      const res = await deleteFiles(fileIds, monitored && unmonitor)
      titleFilesChanged(client)
      void client.invalidateQueries({ queryKey: titleFilesQuery({ kind: 'series', id: seriesId }).queryKey })
      void client.invalidateQueries({ queryKey: titleKeys.one(seriesId) })
      void client.invalidateQueries({ queryKey: seriesEpisodesKeys.series(seriesId) })
      if (monitored && unmonitor) void client.invalidateQueries({ queryKey: monitoringQuery(seriesId).queryKey })
      if (res.failed.length > 0) {
        setRefusal(`The file could not be deleted: ${res.failed.map((f) => f.reason).join('; ')}`)
        return
      }
      toast(`Deleted ${name}`)
      onClose()
      onDeleted?.()
    } catch (err) {
      setRefusal(refusalText(err, "Couldn't delete the episode"))
    } finally {
      setPending(false)
    }
  }

  return (
    <ConfirmDialog layer="page" title={`Delete ${name}?`} tone="danger" confirmLabel="Delete" pending={pending} pendingLabel="Deleting…"
      onConfirm={() => void remove()} onCancel={onClose}>
      <p>{fileIds.length === 1 ? 'The file is' : `The ${fileIds.length} files are`} deleted from disk. This cannot be undone.</p>
      {monitored && <StopMonitoring kind="series" checked={unmonitor} onChange={setUnmonitor} />}
      {refusal && <p className="tdf-error" role="alert">{refusal}</p>}
    </ConfirmDialog>
  )
}
