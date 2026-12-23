import { createContext, useContext, useEffect, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { DrawerCancel } from '@kow/shared'
import { FormNotice } from '../../../components/ModalForm'

/** What the dialog gives each of its sections: whether it is the one shown, the dialog's footer to put its buttons in
    (the sections stay mounted while another shows, so each keeps what was typed), and a way to say it holds changes. */
export interface SectionContextValue {
  active: boolean
  footer: HTMLElement | null
  setDirty: (dirty: boolean) => void
}

export const SectionContext = createContext<SectionContextValue>({ active: true, footer: null, setDirty: () => {} })

/** A section calls this with whether its form differs from what is saved. */
export function useReportDirty(dirty: boolean) {
  const { setDirty } = useContext(SectionContext)
  useEffect(() => {
    setDirty(dirty)
    return () => setDirty(false)
  }, [dirty, setDirty])
}

/** Puts its children in the dialog's footer while the section is the one shown. */
export function InFooter({ children }: { children: ReactNode }) {
  const { active, footer } = useContext(SectionContext)
  return active && footer ? createPortal(children, footer) : null
}

/** The footer of a form with one Save: Cancel (drops the edits) and Save while something changed, else Close. A
    refusal that names no field shows above the buttons; `start` sits at the left (a Delete). */
export function SaveFooter({ formId, dirty, saving, refusal, onCancel, start }: {
  formId: string
  dirty: boolean
  saving: boolean
  refusal?: string
  onCancel: () => void
  start?: ReactNode
}) {
  return (
    <InFooter>
      {refusal && <FormNotice tone="negative">{refusal}</FormNotice>}
      {start}
      {dirty ? (
        <>
          <button className="btn" type="button" onClick={onCancel} disabled={saving}>Cancel</button>
          <button className="btn primary" type="submit" form={formId} disabled={saving}>{saving ? 'Saving…' : 'Save'}</button>
        </>
      ) : (
        <DrawerCancel>Close</DrawerCancel>
      )}
    </InFooter>
  )
}
