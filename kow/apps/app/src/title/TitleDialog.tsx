// The shell of a title's editing dialogs (Manage files, History, Monitoring, Edit and Delete). It is the shared
// Drawer: a modal in the middle of the window on a wide screen, and a bottom sheet at phone width (grab bar, drag down
// or a tap on the backdrop closes it, safe-area padding). Escape closes both.
import type { ComponentProps, ReactNode } from 'react'
import { Drawer, usePhoneLayout } from '@kow/shared'
import './TitleDialog.css'

export function TitleDialog({ title, description, footer, className, wide, back, bodyRef, unsaved, onClose, children }: {
  title: string
  /** A short line under the title (the title's name). Only the modal shows it. */
  description?: ReactNode
  /** The actions under the scrolling body, for example Cancel and Save. */
  footer?: ReactNode
  className?: string
  /** A list to read (History, Manage files) rather than a form: a wider modal. */
  wide?: boolean
  /** A view inside the dialog: a back arrow in place of the X. See the Drawer's `back`. */
  back?: ComponentProps<typeof Drawer>['back']
  /** The scrolling body. */
  bodyRef?: ComponentProps<typeof Drawer>['bodyRef']
  /** Changes that are not saved: every way out asks first. See the Drawer's `unsaved`. */
  unsaved?: boolean
  onClose: () => void
  children: ReactNode
}) {
  const phone = usePhoneLayout()
  return (
    <Drawer variant={phone ? 'bottom' : 'modal'} title={title} description={description} footer={footer} back={back} bodyRef={bodyRef} unsaved={unsaved} onClose={onClose}
      className={`tdlg${wide ? ' tdlg-wide' : ''}${className ? ` ${className}` : ''}`}>
      {children}
    </Drawer>
  )
}
