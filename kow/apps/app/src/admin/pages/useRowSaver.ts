/* Saving one row at a time on a settings page whose rows are not server settings (those use `useSettingSaver`): which
   row saves, which row was just saved (the "Saved" stamp) and moss's refusal under the row. */
import { useState } from 'react'
import { useBrief } from '@kow/shared'
import { refusal } from './settings/SettingRow'

export function useRowSaver() {
  const [saving, setSaving] = useState<string>()
  const [saved, setSaved] = useBrief<string>()
  const [errors, setErrors] = useState<Record<string, string>>({})
  const save = (row: string, write: () => Promise<unknown>) => {
    setSaving(row)
    setErrors({})
    write()
      .then(() => setSaved(row), (error: unknown) => setErrors({ [row]: refusal(error) }))
      .finally(() => setSaving(undefined))
  }
  return { save, saving, saved, errors }
}
