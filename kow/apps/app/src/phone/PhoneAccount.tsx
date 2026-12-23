import { useRef, type MouseEvent } from 'react'
import type { NavigateFunction } from 'react-router'
import { useLocation, useNavigate } from 'react-router'
import { Avatar, revealFrom, useAuth, usePressSpring } from '@kow/shared'

/** Router state of a More screen that the account button opened over another page: closing it goes back to that page. */
interface MoreArrival { over?: boolean }

/** Close More: back in history when it was opened over a page (so the browser Back does not return to it), else to Home,
    as More's own Back does. More slides out to the right. */
function closeMore(navigate: NavigateFunction, arrival: MoreArrival | null, pressed: Element | null) {
  revealFrom(navigate, arrival?.over ? -1 : '/', 'close', undefined, pressed)
}

/** The pages one step or more in from More: My requests, its Preferences and System lists, and the pages those open. */
const underMore = (pathname: string) => /^\/(more|requests|preferences|admin)\//.test(`${pathname}/`)

/** The account button at the right of the phone top bar: the avatar. It opens the More screen (the person, My requests, Preferences, System, Sign out), which slides in from the right. On a page under More (My requests, the
    lists, a preference page, a System page) it goes back to More: that page slides out to the right. On More it stays, marked as
    the current page, and closes More. */
export function PhoneAccount() {
  const navigate = useNavigate()
  const { pathname, state: arrival } = useLocation()
  const { state } = useAuth()
  const button = useRef<HTMLButtonElement>(null)
  usePressSpring(button, () => 'account', undefined, '.account-btn')
  const here = pathname === '/more'
  const user = state.status === 'signedIn' ? state.user : null
  const press = (event: MouseEvent) => {
    // A key press is a click too, with no press to spring back from.
    const pressed = event.detail > 0 ? button.current : null
    if (here) closeMore(navigate, arrival as MoreArrival | null, pressed)
    else if (underMore(pathname)) revealFrom(navigate, '/more', 'close', undefined, pressed)
    else revealFrom(navigate, '/more', 'open', { over: true } satisfies MoreArrival, pressed)
  }
  const name = user ? user.display_name || user.username : 'Account'
  return (
    <button ref={button} type="button" className="ph-account" aria-label="Account" aria-current={here ? 'page' : undefined}
      onClick={press}>
      <span className="account-btn" data-material="control"><Avatar name={name} /></span>
    </button>
  )
}
