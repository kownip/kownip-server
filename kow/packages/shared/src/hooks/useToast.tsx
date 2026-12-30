import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { describeError, type ErrorDescription } from '../api/errors'
import { ErrorDialog } from '../components/ErrorDialog'
import { Toast, type ToastAction } from '../components/Toast'

const HIDE_AFTER_MS = 3800
/** A toast with a button stays longer, so there is time to reach it. */
const HIDE_WITH_ACTION_MS = 8000

export interface ToastOptions {
  /** One button after the message. */
  action?: ToastAction
  /** Stays until the next toast replaces it, for work that is still running (a search job). */
  sticky?: boolean
  /** The toast stays when its provider unmounts (a page or sheet closes): the newest provider still open, or the next
      one to open, shows it. Use it for a result that comes after its page closed. */
  lasting?: boolean
}

type ShowToast = (message: ReactNode, options?: ToastOptions) => void

/** The open providers' `show`, oldest first. A lasting toast goes to the newest one. */
const live: ShowToast[] = []
/** A lasting toast that came when no provider was open. The next provider to open shows it, if it is not too old. */
let waiting: { message: ReactNode; options?: ToastOptions; at: number } | undefined
const WAIT_MS = 10_000

function passOn(message: ReactNode, options?: ToastOptions) {
  const newest = live[live.length - 1]
  if (newest) newest(message, options)
  else waiting = { message, options, at: Date.now() }
}

/** Shows a toast from code outside every `ToastProvider` (the player host). It is a lasting toast: the page that is
    open shows it, or the next one to open. */
export const announce = (message: ReactNode, options?: ToastOptions) => passOn(message, { ...options, lasting: true })

interface ToastApi {
  show: ShowToast
  /** Opens the error details dialog. */
  details: (error: ErrorDescription) => void
}

const ToastContext = createContext<ToastApi | null>(null)

export function ToastProvider({ children }: { children: ReactNode }) {
  const [toast, setToast] = useState<{ message: ReactNode; action?: ToastAction }>({ message: null })
  const [error, setError] = useState<ErrorDescription | null>(null)
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  const wait = useRef(HIDE_AFTER_MS)
  const held = useRef(false)
  const sticky = useRef(false)
  const alive = useRef(false)
  /** The lasting toast on show now, to pass on if this provider unmounts. */
  const lasting = useRef<{ message: ReactNode; options?: ToastOptions } | undefined>(undefined)

  const arm = useCallback(() => {
    clearTimeout(timer.current)
    if (held.current || sticky.current) return
    timer.current = setTimeout(() => { lasting.current = undefined; setToast({ message: null }) }, wait.current)
  }, [])

  const show = useCallback<ShowToast>((message, options) => {
    // A closed provider cannot show it: a lasting toast goes to another one, any other toast is dropped.
    if (!alive.current) { if (options?.lasting) passOn(message, options); return }
    lasting.current = options?.lasting ? { message, options } : undefined
    wait.current = options?.action ? HIDE_WITH_ACTION_MS : HIDE_AFTER_MS
    held.current = false
    sticky.current = !!options?.sticky
    setToast({ message, action: options?.action })
    arm()
  }, [arm])

  const onHold = useCallback((on: boolean) => {
    held.current = on
    if (on) clearTimeout(timer.current)
    else arm()
  }, [arm])

  useEffect(() => {
    alive.current = true
    live.push(show)
    const late = waiting
    waiting = undefined
    if (late && Date.now() - late.at < WAIT_MS) show(late.message, late.options)
    return () => {
      alive.current = false
      live.splice(live.lastIndexOf(show), 1)
      clearTimeout(timer.current)
      const keep = lasting.current
      lasting.current = undefined
      if (keep) passOn(keep.message, keep.options)
    }
  }, [show])

  const close = useCallback(() => {
    clearTimeout(timer.current)
    lasting.current = undefined
    // The button goes away with the toast, so no blur or mouse leave says that it is let go.
    held.current = false
    sticky.current = false
    setToast({ message: null })
  }, [])

  const value = useMemo<ToastApi>(() => ({ show, details: setError }), [show])
  const action = toast.action && {
    ...toast.action,
    onClick: () => {
      lasting.current = undefined
      setToast({ message: null })
      toast.action?.onClick()
    },
  }
  return (
    <ToastContext.Provider value={value}>
      {children}
      <Toast message={toast.message} action={action} onClose={close} onHold={onHold} />
      {error && <ErrorDialog error={error} onClose={() => setError(null)} onDone={(text) => show(text)} />}
    </ToastContext.Provider>
  )
}

export function useToast(): ShowToast {
  const ctx = useContext(ToastContext)
  if (!ctx) throw new Error('useToast needs a ToastProvider')
  return ctx.show
}

/** Opens the error details dialog: code, request id, the report and Send to admin. Does nothing outside a
    `ToastProvider`. */
export function useErrorDetails(): (error: ErrorDescription) => void {
  const ctx = useContext(ToastContext)
  return ctx?.details ?? noop
}

/** Shows an error as a toast with a "Details" button. `fallback` is the title, such as "Couldn't save the
    profile". */
export function useErrorToast(): (err: unknown, fallback: string) => void {
  const ctx = useContext(ToastContext)
  if (!ctx) throw new Error('useErrorToast needs a ToastProvider')
  const { show, details } = ctx
  return useCallback(
    (err: unknown, fallback: string) => {
      const error = describeError(err, fallback)
      show(`${error.title}. ${error.message}`, { action: { label: 'Details', onClick: () => details(error) } })
    },
    [show, details],
  )
}

const noop = () => {}
