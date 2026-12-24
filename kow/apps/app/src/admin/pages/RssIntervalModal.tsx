/* Change how often the RSS sync runs, from its row on the Scheduled page. Its setting is a number of minutes (the RSS
   Sync Interval of the Downloads settings), not a schedule text, so it has a dialog of its own. */
import { useId, useState, type FormEvent } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { Drawer, TextInput, DrawerCancel } from '@kow/shared'
import { schedulesKey } from '../api/queries/jobs'
import { usePatchSettings, useSettings, type ServerSetting } from '../api/queries/settings'
import { refusedField } from './otherAppsModel'
import { RSS_INTERVAL, draftOf, parseDraft, settingLabel, settingsKey } from './settingsModel'

function IntervalForm({ setting, label, onClose }: { setting: ServerSetting; label: string; onClose: () => void }) {
  const queryClient = useQueryClient()
  const formId = useId()
  const fieldId = useId()
  const patch = usePatchSettings()
  const stored = draftOf(setting)
  const [text, setText] = useState(stored)
  const [error, setError] = useState<string>()
  const submit = (event: FormEvent) => {
    event.preventDefault()
    const parsed = parseDraft(setting, text)
    if (!parsed.ok) { setError(parsed.message); return }
    patch.mutate({ [setting.key]: parsed.value }, {
      onSuccess: () => {
        void queryClient.invalidateQueries({ queryKey: schedulesKey })
        onClose()
      },
      onError: (refused) => setError(refusedField(refused, setting.key).message),
    })
  }
  return (
    <Drawer
      title="Change schedule"
      description={label}
      onClose={onClose}
      unsaved={text.trim() !== stored && !patch.isPending}
      variant="modal"
      className="schedule-edit-modal"
      footer={(
        <>
          <DrawerCancel />
          <button className="btn primary" type="submit" form={formId} disabled={text.trim() === stored || patch.isPending}>{patch.isPending ? 'Saving…' : 'Save'}</button>
        </>
      )}
    >
      <form id={formId} className="mform" onSubmit={submit} aria-label={`Change the schedule of ${label}`}>
        <div className="mform-field">
          <label className="mform-label" htmlFor={fieldId}>{settingLabel(setting.key)}</label>
          <TextInput
            id={fieldId}
            inputMode="numeric"
            autoComplete="off"
            aria-invalid={error ? true : undefined}
            value={text}
            disabled={patch.isPending}
            onChange={(e) => { setText(e.target.value); setError(undefined) }}
          />
          {error && <p className="mform-error" role="alert">{error}</p>}
          <span className="mform-hint">{setting.description}</span>
        </div>
      </form>
    </Drawer>
  )
}

export function RssIntervalModal({ label, onClose }: { label: string; onClose: () => void }) {
  const setting = useSettings().data?.items.find((s) => settingsKey(s.key) === RSS_INTERVAL)
  return setting ? <IntervalForm setting={setting} label={label} onClose={onClose} /> : null
}
