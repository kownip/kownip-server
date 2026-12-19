import { defineKey, defineKeys, useStored } from '@kow/shared'

/** Whether a user sees the bug button, in this browser. The settings that moss keeps have no place for it, and giving them
    one would change the release. */
const shownKey = defineKeys((user) => defineKey<boolean>(`kownip.bugReports.button.${user}`, true, (raw) => (typeof raw === 'boolean' ? raw : undefined)))

export const useBugButtonShown = (userId: string) => useStored(shownKey(userId))

const OPEN = 'kownip:report-bug'

/** Opens the form for a new report. It belongs to the bug button, which hears this also while it is switched off. */
export const openReport = () => document.dispatchEvent(new CustomEvent(OPEN))

export function onOpenReport(fn: () => void) {
  document.addEventListener(OPEN, fn)
  return () => document.removeEventListener(OPEN, fn)
}
