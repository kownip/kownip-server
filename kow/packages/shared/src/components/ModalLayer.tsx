import { createContext, useContext, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type ReactNode } from 'react'
import { useLayerEntry } from '../shell/useLayerEntry'
import './ModalLayer.css'

/** The open modal `<dialog>` that holds the current subtree, or null on the page. While a modal dialog is open,
    the browser makes everything outside it inert. A panel that portals out of its own place (a menu, a spotlight)
    must portal into this element, not into `<body>`, or nobody can click it. */
const OverlayRoot = createContext<HTMLElement | null>(null)

/** Where a portalled panel goes: the open modal dialog that holds the caller, or `<body>`. */
export function useOverlayRoot(): HTMLElement {
  return useContext(OverlayRoot) ?? document.body
}

/** The open modal dialog drawn last (a sheet over the page, a dialog over the sheet), or null. The page under a modal
    dialog is covered and inert, so what must stay in use while one is open (a toast, the mini player) goes inside it. */
export function topModal(): HTMLDialogElement | null {
  if (typeof document === 'undefined') return null
  const open = [...document.getElementsByTagName('dialog')].filter((d) => {
    if (!d.open) return false
    try { return d.matches(':modal') } catch { return true }
  })
  return open[open.length - 1] ?? null
}

/** Tells when a dialog opens, closes, or leaves the page, whoever made it. */
function watchDialogs(tell: () => void): () => void {
  const observer = new MutationObserver(tell)
  observer.observe(document.body, { subtree: true, childList: true, attributes: true, attributeFilter: ['open'] })
  return () => observer.disconnect()
}
const watchNothing = () => () => {}
const noModal = () => null

/** `topModal`, followed as dialogs open and close. It watches the whole page, so turn it on only while it is needed. */
export function useTopModal(on: boolean): HTMLDialogElement | null {
  return useSyncExternalStore(on ? watchDialogs : watchNothing, on ? topModal : noModal)
}

interface ModalLayerOptions {
  /** Called when the person asks to close: Escape, the Android back gesture, or another close request. */
  onClose: () => void
  /** The layer has an address of its own (a route, or a parameter that a link sets), so Back leaves it already. Else Back
      asks it to close, as Escape does (shell/layerHistory.ts). */
  addressed?: boolean
  /** The address (a hash) that the layer's history entry shows, for one that a reload or Forward opens again. */
  address?: string
  /** Where focus goes when the dialog opens. The dialog itself when it returns null. */
  initialFocus?: (dialog: HTMLDialogElement) => HTMLElement | null
  /** Where focus goes when the dialog closes and its opener is no longer in the page. */
  fallbackFocus?: () => HTMLElement | null | undefined
}

/** Scrolls the bodies that hold `target` by the least that shows it, and never the dialog or a clipped box. A target
    taller than its body shows its top. */
function reveal(target: HTMLElement, dialog: HTMLElement) {
  if (target === dialog) return
  for (let box = target.parentElement; box && box !== dialog; box = box.parentElement) {
    if (!/^(auto|scroll)$/.test(getComputedStyle(box).overflowY)) continue
    const field = target.getBoundingClientRect()
    const view = box.getBoundingClientRect()
    const above = field.top - view.top
    const below = field.bottom - view.bottom
    const by = above < 0 || field.height > view.height ? above : Math.max(0, below)
    // The boxes are measured on the screen, and scrollTop is in the body's own pixels: a zoomed panel has both.
    if (by) box.scrollTop += by / (view.height / box.offsetHeight || 1)
  }
}

/** A full-window, transparent native modal `<dialog>`. The browser keeps the page behind it inert, draws it in the top
    layer above everything, and keeps focus inside it. The panel, the backdrop and the motion are the caller's children.
    The layer opens on mount and closes on unmount. */
export function ModalLayer({
  className,
  label,
  labelledBy,
  describedBy,
  role,
  onClose,
  addressed,
  address,
  initialFocus,
  fallbackFocus,
  children,
}: ModalLayerOptions & {
  className?: string
  label?: string
  labelledBy?: string
  describedBy?: string
  role?: 'alertdialog'
  children: ReactNode
}) {
  const [dialog, setDialog] = useState<HTMLDialogElement | null>(null)
  const latest = useRef({ onClose, initialFocus, fallbackFocus })
  useEffect(() => {
    latest.current = { onClose, initialFocus, fallbackFocus }
  })
  const opener = useRef<HTMLElement | null>(null)
  useLayerEntry(dialog, onClose, addressed, address)

  // Return focus after the whole unmount commit, not in the layout cleanup below: the opener can unmount in the same
  // commit (a bulk remove clears the selection, and the toolbar button that opened the dialog goes with it), and it
  // is still in the page while layout cleanups run. Fall back when it is gone.
  useEffect(() => () => {
    const back = opener.current
    // Not opened yet: StrictMode runs this cleanup once before the dialog is up. Moving the focus here would make the
    // fallback the opener.
    if (!back) return
    // Without a scroll: the opener was on the screen when it was pressed, and the page is put back where it was.
    if (back.isConnected) back.focus({ preventScroll: true })
    else latest.current.fallbackFocus?.()?.focus({ preventScroll: true })
  }, [])

  useLayoutEffect(() => {
    if (!dialog) return
    // Read the opener before showModal moves focus into the dialog.
    const active = document.activeElement
    opener.current = active instanceof HTMLElement ? active : null
    let closing = false
    if (!dialog.open) dialog.showModal()
    const target = latest.current.initialFocus?.(dialog) ?? dialog.querySelector<HTMLElement>('[data-autofocus]') ?? dialog
    // The panel can still be below the screen: a focus that scrolls would leave it too high once it is in.
    target.focus({ preventScroll: true })
    reveal(target, dialog)

    // A close request that is not a keydown (the Android back gesture) arrives as `cancel`.
    const onCancel = (event: Event) => {
      event.preventDefault()
      latest.current.onClose()
    }
    // After repeated close requests with no user activation in between, the browser can close the dialog without a
    // `cancel` first. Show it again, because the owner decides when it goes, then tell the owner.
    const onNativeClose = () => {
      if (closing) return
      if (dialog.isConnected) dialog.showModal()
      latest.current.onClose()
    }
    dialog.addEventListener('cancel', onCancel)
    dialog.addEventListener('close', onNativeClose)
    return () => {
      closing = true
      dialog.removeEventListener('cancel', onCancel)
      dialog.removeEventListener('close', onNativeClose)
      if (dialog.open) dialog.close()
    }
  }, [dialog])

  return (
    // The layer handles Escape itself, so it can stop the key there: the dialog is portalled, and React would
    // otherwise pass the key to the opener's parents (a page that clears its selection on Escape).
    <dialog
      ref={setDialog}
      className={`modal-layer${className ? ` ${className}` : ''}`}
      role={role}
      aria-label={label}
      aria-labelledby={labelledBy}
      aria-describedby={describedBy}
      tabIndex={-1}
      onKeyDown={(event) => {
        if (event.key !== 'Escape') return
        event.stopPropagation()
        // Something inside took the key already (an open menu closes on it): leave the dialog open.
        if (event.defaultPrevented) return
        // Stop the browser's own close request: the owner decides when the dialog goes.
        event.preventDefault()
        latest.current.onClose()
      }}
    >
      <OverlayRoot.Provider value={dialog}>{children}</OverlayRoot.Provider>
    </dialog>
  )
}
