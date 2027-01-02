import { useEffect, useId, useRef, useState, type KeyboardEvent, type ReactNode, type RefObject } from 'react'
import { createPortal } from 'react-dom'
import { ModalLayer, useOverlayRoot } from './ModalLayer'
import { useLayerEntry } from '../shell/useLayerEntry'
import './ConfirmDialog.css'

export interface ConfirmDialogProps {
  title: string
  children: ReactNode
  confirmLabel: string
  onConfirm: () => void
  onCancel: () => void
  /** "page" portals over the whole viewport; "drawer" (the default) sits inside the panel. */
  layer?: 'drawer' | 'page'
  /** "danger" for a destructive confirm (the red button); "default" (the primary button) otherwise. */
  tone?: 'default' | 'danger'
  /** Disables both buttons and shows progress on the confirm label while requests run. */
  pending?: boolean
  /** The confirm label while pending; defaults to the label followed by an ellipsis. */
  pendingLabel?: string
  /** Keeps the confirm button (and Enter) inert until a second confirmation is given. */
  confirmDisabled?: boolean
  /** Opens with focus on the confirm button, not on the dialog. Page layer only. */
  focusConfirm?: boolean
  /** Where focus goes when the opener is no longer in the page as the dialog closes. */
  returnFocus?: RefObject<HTMLElement | null>
  /** The cancel button's label; "Cancel" by default ("Close" when nothing is undone). */
  cancelLabel?: string
  /** More buttons, placed before Cancel (Copy, Download). */
  actions?: ReactNode
  /** Leaves out the confirm button, for a dialog that only shows things. */
  hideConfirm?: boolean
  /** A wider dialog, for text to read (a report). */
  wide?: boolean
}

/** A small centred dialog over the page or the drawer, with Cancel first and the confirm action last. Enter confirms and
    Escape cancels while focus is on the dialog itself, which is where it opens. Left and Right move between the buttons.
    Block content is allowed (a list of names), so the body is a div, not a p. */
export function ConfirmDialog({
  title,
  children,
  confirmLabel,
  onConfirm,
  onCancel,
  layer = 'drawer',
  tone = 'default',
  pending = false,
  pendingLabel,
  confirmDisabled = false,
  focusConfirm = false,
  returnFocus,
  cancelLabel = 'Cancel',
  actions,
  hideConfirm = false,
  wide = false,
}: ConfirmDialogProps) {
  const dialog = useRef<HTMLDivElement>(null)
  const cancel = useRef<HTMLButtonElement>(null)
  const confirm = useRef<HTMLButtonElement>(null)
  const titleId = useId()
  const bodyId = useId()
  const returnTo = useRef<HTMLElement | null>(null)
  const cancelNow = useRef(onCancel)
  const onConfirmNow = useRef(onConfirm)
  const fallbackTo = useRef(returnFocus)
  const root = useOverlayRoot()
  const page = layer === 'page'
  // On the page layer, ModalLayer has the history entry.
  const [box, setBox] = useState<HTMLDivElement | null>(null)
  useLayerEntry(box, () => { if (!pending) onCancel() }, page)

  useEffect(() => {
    cancelNow.current = onCancel
    onConfirmNow.current = onConfirm
    fallbackTo.current = returnFocus
  })

  useEffect(() => {
    // On the page layer, ModalLayer moves focus in and back out.
    if (page) return
    const active = document.activeElement
    returnTo.current = active instanceof HTMLElement ? active : null
    // Focus rests on the dialog, not on Cancel: Enter then means yes and Escape means no, and a button the
    // person Tabs to still does its own thing on Enter.
    dialog.current?.focus()
    return () => {
      const back = returnTo.current
      // The opener can be gone by the time the dialog closes: a bulk remove clears the selection,
      // and the toolbar button that opened the dialog unmounts with it. Fall back then.
      if (back?.isConnected) back.focus()
      else fallbackTo.current?.current?.focus()
    }
  }, [page])

  // Once the requests start, both buttons are disabled; the dialog itself takes focus so Tab and
  // Escape still belong to it rather than to the page behind.
  useEffect(() => {
    if (pending) dialog.current?.focus()
  }, [pending])

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    // The drawer listens for Escape and Tab as well; this dialog owns them while it is open.
    e.stopPropagation()
    if (e.key === 'Escape') {
      e.preventDefault()
      if (!pending && !e.repeat) cancelNow.current() // a held Escape that opened the dialog must not close it
      return
    }
    if (e.key === 'Enter') {
      if (!pending && !confirmDisabled && e.target === dialog.current) {
        e.preventDefault()
        onConfirmNow.current()
      }
      return
    }
    if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
      const buttons = Array.from(dialog.current?.querySelectorAll<HTMLElement>('.confirm-actions button:not([disabled])') ?? [])
      const at = buttons.indexOf(e.target as HTMLElement)
      if (at === -1) return
      e.preventDefault()
      buttons[at + (e.key === 'ArrowRight' ? 1 : -1)]?.focus()
      return
    }
    if (e.key !== 'Tab') return
    if (pending) {
      e.preventDefault()
      dialog.current?.focus()
      return
    }
    // Focus can be on the dialog itself, not only on one of its controls: the pending state moves
    // it there, and it stays there when the requests settle. Handle that case in both directions,
    // or Shift+Tab escapes to the page behind. The cycle runs over every enabled control inside.
    const controls = Array.from(
      dialog.current?.querySelectorAll<HTMLElement>(
        'button:not([disabled]), textarea:not([disabled]), input:not([disabled]), select:not([disabled]), a[href], summary, [tabindex="0"]',
      ) ?? [],
    )
    const first = controls[0]
    const last = controls[controls.length - 1]
    const active = document.activeElement
    if (e.shiftKey) {
      if (active === first || active === dialog.current) {
        e.preventDefault()
        last?.focus()
      }
    } else if (active === last || active === dialog.current) {
      e.preventDefault()
      first?.focus()
    }
  }

  const content = (
    <div ref={setBox} className={`confirm-layer${page ? ' page' : ''}`}>
      <div className="confirm-backdrop" data-press="none" aria-hidden="true" onClick={() => { if (!pending) cancelNow.current() }} />
      {/* The alert dialog owns Escape and Tab while it is open. */}
      <div
        ref={dialog}
        className={`confirm${wide ? ' wide' : ''}`}
        // On the page layer the native dialog around it carries the role and the name.
        role={page ? undefined : 'alertdialog'}
        aria-modal={page ? undefined : true}
        aria-labelledby={page ? undefined : titleId}
        aria-describedby={page ? undefined : bodyId}
        tabIndex={-1}
        data-material="sheet"
        onKeyDown={onKeyDown}
      >
        <h2 id={titleId}>{title}</h2>
        <div className="confirm-body" id={bodyId}>{children}</div>
        <div className={`confirm-actions${actions ? ' has-extra' : ''}`}>
          {actions && <div className="confirm-extra">{actions}</div>}
          <button
            ref={cancel}
            type="button"
            className="btn confirm-cancel"
            data-autofocus
            disabled={pending}
            onClick={() => cancelNow.current()}
          >
            {cancelLabel}
          </button>
          {!hideConfirm && (
            <button
              ref={confirm}
              type="button"
              className={`btn confirm-ok${tone === 'danger' ? ' danger' : ' primary'}`}
              disabled={pending || confirmDisabled}
              aria-busy={pending || undefined}
              onClick={onConfirm}
            >
              {pending ? pendingLabel ?? `${confirmLabel}…` : confirmLabel}
            </button>
          )}
        </div>
      </div>
    </div>
  )

  if (!page) return content
  // A native modal dialog: the page behind is inert, and the dialog draws above everything. `onClose` ignores Escape
  // while requests run.
  return createPortal(
    <ModalLayer
      role="alertdialog"
      labelledBy={titleId}
      describedBy={bodyId}
      onClose={() => { if (!pending) cancelNow.current() }}
      initialFocus={() => (focusConfirm ? confirm.current : dialog.current)}
      fallbackFocus={() => fallbackTo.current?.current}
    >
      {content}
    </ModalLayer>,
    root,
  )
}
