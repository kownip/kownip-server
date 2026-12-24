/* Change how often one scheduled job runs, from its row on the Scheduled page. A server job saves the setting that moss
   names in `schedule.setting` (the same setting as the settings page); a library scan saves that library's own schedule.
   moss checks the text first (ScheduleInput), so a refusal here is rare; when it comes, the dialog closes and the row
   shows it. */
import { useId, useState, type FormEvent } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { Drawer, DrawerCancel } from '@kow/shared'
import { mutationMessage } from '../api/jobActions'
import { schedulesKey, type Schedule } from '../api/queries/jobs'
import { useUpdateLibrary } from '../api/queries/libraries'
import { usePatchSettings } from '../api/queries/settings'
import { ScheduleInput } from '../components/ScheduleInput'
import { refusedField } from './otherAppsModel'
import { settingLabel } from './settingsModel'

/** Whether the schedule of this row can be changed here: it names a setting, or it is a library's own scan. */
export const isChangeable = (schedule: Pick<Schedule, 'scope' | 'setting' | 'library_id'>): boolean =>
  schedule.scope === 'library' ? !!schedule.library_id : !!schedule.setting

export function ScheduleEditModal({ schedule, onClose, onRefused }: {
  schedule: Schedule
  onClose: () => void
  /** moss refused the change: the row shows why. */
  onRefused: (message: string) => void
}) {
  const queryClient = useQueryClient()
  const formId = useId()
  const patch = usePatchSettings()
  const update = useUpdateLibrary()
  const library = schedule.scope === 'library'
  const [text, setText] = useState(schedule.schedule)
  const [valid, setValid] = useState(true)
  const saving = patch.isPending || update.isPending
  const unchanged = text.trim() === schedule.schedule.trim()

  const saved = () => {
    // The change shows on the row at once: moss gives the new interval and next run in its next answer.
    void queryClient.invalidateQueries({ queryKey: schedulesKey })
    onClose()
  }
  const refused = (message: string) => {
    onRefused(message)
    onClose()
  }

  const submit = (event: FormEvent) => {
    event.preventDefault()
    if (!valid || unchanged || saving) return
    const next = text.trim()
    if (library) {
      update.mutate(
        { id: schedule.library_id!, patch: { scan_schedule: next } },
        { onSuccess: saved, onError: (error) => refused(mutationMessage(error, 'update')) },
      )
    } else if (schedule.setting) {
      const key = schedule.setting
      patch.mutate({ [key]: next }, { onSuccess: saved, onError: (error) => refused(refusedField(error, key).message) })
    }
  }

  const footer = (
    <>
      <DrawerCancel />
      <button className="btn primary" type="submit" form={formId} disabled={!valid || unchanged || saving}>{saving ? 'Saving…' : 'Save'}</button>
    </>
  )

  return (
    <Drawer
      title="Change schedule"
      description={schedule.label}
      onClose={onClose}
      unsaved={!unchanged && !saving}
      variant="modal"
      className="schedule-edit-modal"
      footer={footer}
    >
      <form id={formId} className="mform" onSubmit={submit} aria-label={`Change the schedule of ${schedule.label}`}>
        <div className="mform-field">
          <span className="mform-label">How often</span>
          <ScheduleInput
            label={`Schedule of ${schedule.label}`}
            allowManual={library}
            value={schedule.schedule}
            disabled={saving}
            onChange={(next, ok) => { setText(next); setValid(ok) }}
          />
          <span className="mform-hint">
            {library
              ? 'This library keeps its own schedule. New libraries start with the default one in the library settings.'
              : `This is the setting “${settingLabel(schedule.setting ?? '')}”. It applies at once.`}
          </span>
        </div>
      </form>
    </Drawer>
  )
}
