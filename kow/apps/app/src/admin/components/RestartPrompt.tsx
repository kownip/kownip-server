import { useMemo, useState } from 'react'
import { useErrorToast, useToast } from '@kow/shared'
import { useRestartServer, useSettings } from '../api/queries/settings'
import './RestartPrompt.css'

/** Shown on every admin page while a saved setting waits for a restart. "Restart now" restarts the server and waits
    for it to come back; "Later" hides the prompt until another setting needs a restart (the "Restart needed" label
    on the rows stays). Without `can_restart` (an ephemeral server) it only says what to do. */
export function RestartPrompt() {
  const settings = useSettings()
  const restart = useRestartServer()
  const toast = useToast()
  const errorToast = useErrorToast()
  const [later, setLater] = useState('')

  const waiting = useMemo(() => (settings.data?.items ?? []).filter((s) => s.restart_required).map((s) => s.key), [settings.data])
  // A new setting that needs a restart is a new prompt, so an earlier "Later" does not hide it.
  const signature = waiting.join(',')
  const busy = restart.isPending
  if (!busy && (waiting.length === 0 || signature === later)) return null

  const canRestart = settings.data?.can_restart ?? false
  const run = () => restart.mutate(undefined, {
    onSuccess: () => toast('The server restarted'),
    onError: (err) => errorToast(err, "Couldn't restart the server"),
  })
  const count = waiting.length === 1 ? '1 setting needs' : `${waiting.length} settings need`
  return (
    <div className="restart-prompt" role="status" aria-live="polite" data-material="toast">
      <p className="restart-text">
        {busy
          ? 'Restarting the server…'
          : canRestart
            ? `${count} a restart to apply.`
            : `${count} a restart to apply. Restart kownip yourself.`}
      </p>
      <div className="restart-actions">
        {!busy && <button type="button" className="btn" onClick={() => setLater(signature)}>Later</button>}
        {canRestart && <button type="button" className="btn primary" disabled={busy} onClick={run}>{busy ? 'Restarting…' : 'Restart Now'}</button>}
      </div>
    </div>
  )
}
