// The phone's top bar (760px and below), shared by the client and the admin portal: flush with the top edge, the kownip
// mark (or Back) on the left, a search field in the middle that opens the app's Search, and the app's buttons on the
// right (the account menu, given by the app through PhoneBarActions).
import { createContext, useContext, useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react'
import { Link, useLocation, useNavigate, useSearchParams } from 'react-router'
import { rememberSearch, SEARCH_MAX, searchText } from '../api/search'
import { BackIcon } from '../icons/BackIcon'
import { CloseIcon } from '../icons/CloseIcon'
import { KownipMark } from '../icons/KownipMark'
import { SearchIcon } from '../icons/SearchIcon'
import './PhoneTopBar.css'

/** The buttons at the right of the phone top bar: the app puts them here once, so every page that uses the bar shows the
    same buttons. */
export const PhoneBarActions = createContext<ReactNode>(null)

/** Router state that tells the Search page's top bar field to take the focus. */
export interface SearchArrival { focusSearch?: boolean }

/** The field on the Search page (at phone width the page hides its own field, so this is the one field there): the
    page's own query (`?q=`). Enter searches. Focus opens it (the bar gives it the full
    width). While it is open one X at its right end clears the text (and keeps the focus), or, when it is empty, closes
    search: it leaves the field and goes back. */
function LiveSearch({ open, onOpen, onClose }: { open: boolean; onOpen: () => void; onClose: () => void }) {
  const [params, setParams] = useSearchParams()
  const { state } = useLocation()
  const q = searchText(params.get('q') ?? '')
  const [draft, setDraft] = useState(q)
  const [seen, setSeen] = useState(q)
  // A query set from somewhere else (a recent search, a link) replaces the draft.
  if (seen !== q) { setSeen(q); setDraft(q) }
  const input = useRef<HTMLInputElement>(null)
  const focus = (state as SearchArrival | null)?.focusSearch === true
  useEffect(() => { if (focus) input.current?.focus() }, [focus])
  const submit = (event: FormEvent) => {
    event.preventDefault()
    const next = new URLSearchParams(params)
    const text = draft.trim()
    if (text) { rememberSearch(text); next.set('q', text) } else next.delete('q')
    setParams(next, { replace: true })
    input.current?.blur()
  }
  return (
    <form className="ph-search" role="search" onSubmit={submit}>
      <SearchIcon />
      <input ref={input} type="search" enterKeyHint="search" aria-label="Search" placeholder="Search" maxLength={SEARCH_MAX} value={draft} onFocus={onOpen} onChange={(e) => setDraft(e.target.value)}
        // A tap outside an empty field is a cancel, as the empty X is. With text the field stays open. (The X keeps the
        // focus, so it never blurs the field.)
        onBlur={() => { if (!draft.trim()) onClose() }} />
      {(open || draft) && (
        <button type="button" className="ph-clear" aria-label={draft.trim() ? 'Clear search' : 'Close search'} onPointerDown={(e) => e.preventDefault()}
          onClick={() => {
            if (draft.trim()) {
              // Clearing also clears the query, so the page goes back to its empty state.
              setDraft('')
              const next = new URLSearchParams(params)
              next.delete('q')
              setParams(next, { replace: true })
              input.current?.focus()
              return
            }
            // Leaving the empty field closes search (onBlur); a field without focus closes at once.
            if (document.activeElement === input.current) input.current?.blur()
            else onClose()
          }}>
          <CloseIcon />
        </button>
      )}
    </form>
  )
}

/** The flush top bar. `hidden` tucks it away while the page scrolls down; it stays while something in it has focus.
    `onBack` (a title page) puts a Back button where the mark is. On the Search page, while the field is open, the mark
    and the buttons at the right step aside; the field's X closes it again and goes back. */
export function PhoneTopBar({ hidden, onBack, backLabel = 'Back' }: { hidden: boolean; onBack?: () => void; backLabel?: string }) {
  const navigate = useNavigate()
  const slot = useContext(PhoneBarActions)
  const { pathname } = useLocation()
  const [searching, setSearching] = useState(false)
  const [page, setPage] = useState(pathname)
  if (page !== pathname) { setPage(pathname); setSearching(false) }
  const close = () => {
    setSearching(false)
    if (window.history.length > 1) void navigate(-1)
    else void navigate('/')
  }
  return (
    <header className="ph-bar" data-material="bar" data-hidden={hidden || undefined} data-searching={searching || undefined}>
      {onBack
        ? <button type="button" className="ph-brand ph-back" aria-label={backLabel} tabIndex={searching ? -1 : undefined} onClick={onBack}><BackIcon /></button>
        : <Link className="ph-brand" to="/" aria-label="kownip home" tabIndex={searching ? -1 : undefined}><KownipMark aria-hidden="true" /></Link>}
      {pathname === '/search'
        ? <LiveSearch open={searching} onOpen={() => setSearching(true)} onClose={close} />
        : (
          <button type="button" className="ph-search" onClick={() => void navigate('/search', { state: { focusSearch: true } satisfies SearchArrival })}>
            <SearchIcon />
            <span>Search</span>
          </button>
        )}
      <div className="ph-tools" inert={searching}><div className="ph-tools-in">{slot}</div></div>
    </header>
  )
}

