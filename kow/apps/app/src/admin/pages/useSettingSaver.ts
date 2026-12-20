/* Saving one server setting at a time from a page of its own (the .strm export, WebDAV, the local mount): which key is
   saving, which was just saved (the "Saved" stamp), and moss's refusal under the field it names. `onSaved` runs after
   each save that moss accepts, for a page that shows state the change can move (the mount's state). */
import { useState } from 'react'
import { useBrief } from '@kow/shared'
import { usePatchSettings, type SettingValue } from '../api/queries/settings'
import { refusedField } from './otherAppsModel'

export function useSettingSaver({ onSaved }: { onSaved?: (key: string) => void } = {}) {
  const patch = usePatchSettings()
  const [errors, setErrors] = useState<Record<string, string>>({})
  const [savingKey, setSavingKey] = useState<string>()
  // The stamp stays for a moment; saving another key replaces it and restarts the wait.
  const [savedKey, setSavedKey] = useBrief<string>()

  const setError = (key: string, message: string | undefined) =>
    setErrors((prev) => {
      const next = { ...prev }
      if (message) next[key] = message
      else delete next[key]
      return next
    })

  /** Saves `value` (null resets the key). A refusal can name another key than the one changed: turning the export on
      without a folder is refused on the folder. */
  const save = (key: string, value: SettingValue | null) => {
    setSavingKey(key)
    setErrors({})
    patch.mutate({ [key]: value }, {
      onSuccess: () => { setSavedKey(key); onSaved?.(key) },
      onError: (error) => {
        const refused = refusedField(error, key)
        setError(refused.key, refused.message)
      },
      onSettled: () => setSavingKey(undefined),
    })
  }

  return { save, errors, setError, savingKey, savedKey, saving: savingKey !== undefined }
}
