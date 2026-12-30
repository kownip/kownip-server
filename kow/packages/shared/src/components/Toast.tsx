import { useLayoutEffect, useReducer, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { topModal } from './ModalLayer'
import { CloseIcon } from '../icons'
import './Toast.css'

export interface ToastAction {
  label: string
  onClick: () => void
}

export interface ToastProps {
  message: ReactNode
  /** One button after the message, such as "Details". */
  action?: ToastAction
  /** The X closes the toast. */
  onClose: () => void
  /** True while the pointer or focus is on the toast: it then stays until both leave. */
  onHold?: (held: boolean) => void
}

export function Toast({ message, action, onClose, onHold }: ToastProps) {
  // Chosen when the message is shown: a dialog that opens later covers the toast until the next one. When its dialog
  // closes (the action that shows a toast often closes the dialog too), the toast moves to what is under it.
  const [, chooseAgain] = useReducer((n: number) => n + 1, 0)
  const host = message === null ? null : topModal()
  useLayoutEffect(() => {
    host?.addEventListener('close', chooseAgain)
    return () => host?.removeEventListener('close', chooseAgain)
  }, [host])
  const toast = (
    <div
      className="toast"
      role="status"
      aria-live="polite"
      hidden={message === null}
      data-material="toast"
      onMouseEnter={() => onHold?.(true)}
      onMouseLeave={() => onHold?.(false)}
      onFocus={() => onHold?.(true)}
      onBlur={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) onHold?.(false)
      }}
    >
      <span className="toast-text">{message}</span>
      {action && message !== null && (
        <button type="button" className="toast-action" onClick={action.onClick}>
          {action.label}
        </button>
      )}
      {message !== null && <button type="button" className="icon-btn toast-close" aria-label="Dismiss" onClick={onClose}><CloseIcon /></button>}
    </div>
  )
  return host ? createPortal(toast, host) : toast
}
