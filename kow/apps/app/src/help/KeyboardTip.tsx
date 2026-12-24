import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { Link, useLocation } from 'react-router'
import { HelpIcon, Keycap, Preview, Spotlight, Switch, TOUCH_QUERY, defineKeys, defineTextKey, readStored, useAuth, writeStored, reducedMotion } from '@kow/shared'
import { APP_KEYS } from '../storageKeys'
import { useHelpButton, useHelpButtonHidden } from './helpButton'
import { KEYS, KeyList } from './KeyList'
import { KeypressTipContent, TIP_VISIBLE_MS, type TipKind } from './KeypressTipContent'
import './KeyboardTip.css'

/** A tip was shown to this user: the id is the user and the kind. Stored as '1'. */
const tipSeen = defineKeys((id) => defineTextKey(APP_KEYS.keyboardTipSeenPrefix + id, false, (v) => !!v, () => '1'))

/** Where the keyboard help does not belong: the sign-in page, the admin portal (its own shell) and the player. */
const ELSEWHERE = /^\/(login|admin|watch)(\/|$)/

/** A phone or a touch screen has no keyboard to need the help, so it is not drawn. */
const watchNoKeyboard = (notify: () => void) => {
  const list = window.matchMedia?.(TOUCH_QUERY)
  list?.addEventListener('change', notify)
  return () => list?.removeEventListener('change', notify)
}
function useNoKeyboard(): boolean {
  return useSyncExternalStore(watchNoKeyboard, () => window.matchMedia?.(TOUCH_QUERY).matches ?? false, () => false)
}

/** Whether a key press is going into a text field, where `?` is just a character. */
function isTyping(target: EventTarget | null) {
  const el = target as HTMLElement | null
  return !!el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.tagName === 'SELECT' || el.isContentEditable)
}

/** All the keyboard shortcuts in a preview, opened with `?` or by the round button hovering at the bottom right. A
    switch in the preview's header turns that button off (the `?` key keeps working); the setting is saved on moss. */
export function KeyboardTip() {
  const { state } = useAuth()
  const { pathname, key } = useLocation()
  const [open, setOpen] = useState(false)
  const [preview, setPreview] = useState(false)
  const button = useRef<HTMLButtonElement>(null)
  const previewTarget = useCallback(() => button.current, [])
  const closePreview = useCallback(() => setPreview(false), [])
  const help = useHelpButton()
  const hidden = useHelpButtonHidden()
  const noKeyboard = useNoKeyboard()
  const here = state.status === 'signedIn' && !ELSEWHERE.test(pathname) && !noKeyboard

  useEffect(() => {
    if (!here) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== '?' || e.ctrlKey || e.metaKey || e.altKey || e.defaultPrevented || isTyping(e.target)) return
      e.preventDefault()
      setOpen((o) => !o)
    }
    document.addEventListener('keydown', onKey)
    return () => document.removeEventListener('keydown', onKey)
  }, [here])

  useEffect(() => {
    const show = () => setPreview(true)
    document.addEventListener('kow:preview-keyboard-tip', show)
    return () => document.removeEventListener('kow:preview-keyboard-tip', show)
  }, [])

  if (!here) return null
  return (
    <>
      {(preview || (help.ready && help.shown && !hidden)) && (
        <button ref={button} type="button" className="icon-btn kb-help" data-material="menu" aria-label="Keyboard shortcuts" aria-keyshortcuts="?" aria-haspopup="dialog" onClick={() => setOpen(true)}>
          <HelpIcon />
          <span className="tip" aria-hidden="true" data-material="tip">Keyboard shortcuts · <Keycap>?</Keycap></span>
        </button>
      )}
      <KeypressTip key={`${state.user.id}:${key}`} userId={state.user.id} helpShown={help.shown}
        ready={help.tipsReady} disabled={help.tipsDisabled} />
      {preview && (
        <Spotlight target={previewTarget} label="Keyboard tip preview" title="Keyboard tips" animateCard={false} onClose={closePreview}
          overlay={<KeyboardTipExample />}>
          Keyboard tips appear here when you navigate with the keyboard.
        </Spotlight>
      )}
      {open && (
        <Preview
          title="Keyboard shortcuts"
          onClose={() => setOpen(false)}
          actions={<Switch label="Show ? button" checked={help.shown} disabled={!help.ready} onChange={help.set} />}
        >
          {help.failed && <p className="kb-error" role="alert">Could not save that. Try again.</p>}
          <KeyList keys={state.status === 'signedIn' && state.user.is_admin
            ? [...KEYS.slice(0, 2), ['.', 'Open system'], ['G then .', 'Go to system'], ...KEYS.slice(2)]
            : KEYS} />
        </Preview>
      )}
    </>
  )
}

/** Each tip is shown once in this browser; the account-wide opt-out lives on moss. */
function KeypressTip({ userId, helpShown, ready, disabled }: {
  userId: string; helpShown: boolean; ready: boolean; disabled: boolean
}) {
  const [hint, setHint] = useState<TipKind | false>(false)
  const seen = useRef(new Set<TipKind>())
  const timer = useRef(0)
  const dismissLater = () => { window.clearTimeout(timer.current); timer.current = window.setTimeout(() => setHint(false), TIP_VISIBLE_MS) }
  useEffect(() => {
    if (!ready || disabled) return
    const onHint = (event: Event) => {
      const show = (event as CustomEvent<boolean | 'episode' | 'summary'>).detail
      if (!show || hint) return
      const kind = show === 'episode' || show === 'summary' ? show : 'poster'
      const key = tipSeen(`${userId}.${kind}`)
      if (seen.current.has(kind) || readStored(key)) return
      seen.current.add(kind)
      writeStored(key, true)
      setHint(kind)
      dismissLater()
    }
    document.addEventListener('kow:poster-hint', onHint)
    return () => { document.removeEventListener('kow:poster-hint', onHint) }
  }, [ready, disabled, hint, userId])
  useEffect(() => () => window.clearTimeout(timer.current), [])
  if (!hint || disabled) return null
  return <KeypressTipBubble kind={hint} helpShown={helpShown} onEnter={() => window.clearTimeout(timer.current)} onLeave={dismissLater} />
}

/** Let the Spotlight vignette settle before showing the example briefly. */
function KeyboardTipExample() {
  const [visible, setVisible] = useState(false)
  useEffect(() => {
    // Match Spotlight's --dur-slow entrance (MOTION.md); reduced motion starts immediately.
    const delay = reducedMotion() ? 0 : 380
    const show = window.setTimeout(() => setVisible(true), delay)
    const hide = window.setTimeout(() => setVisible(false), delay + 2500)
    return () => { window.clearTimeout(show); window.clearTimeout(hide) }
  }, [])
  return <KeypressTipBubble kind="poster" preview visible={visible} />
}

/** The live tip and the example share the same placement, material and content. */
function KeypressTipBubble({ kind, helpShown = true, preview = false, visible = true, onEnter, onLeave }: {
  kind: TipKind; helpShown?: boolean; preview?: boolean; visible?: boolean; onEnter?: () => void; onLeave?: () => void
}) {
  const content = <KeypressTipContent kind={kind} />
  return (
    <div className={`kb-poster-hint${helpShown ? '' : ' kb-poster-hint--standalone'}${preview ? ' kb-preview-example' : ''}`} aria-hidden={preview || undefined} data-visible={preview ? visible : undefined}>
      {preview ? <span className="kb-poster-hint-content" data-material="menu">{content}</span> : (
        <Link to="/preferences/general" className="kb-poster-hint-content" data-material="menu"
          aria-label="Keyboard tip. Open general preferences to change keyboard tips"
          onMouseEnter={onEnter} onMouseLeave={onLeave} onFocus={onEnter} onBlur={onLeave}>
          <span role="status">{content}</span>
        </Link>
      )}
      {!helpShown && <i data-material="menu" aria-hidden="true"><HelpIcon /></i>}
    </div>
  )
}
