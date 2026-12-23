import type { NavigateFunction } from 'react-router'
import { useLocation, useNavigate } from 'react-router'
import { WatchPartyIcon, cameFromApp, slideTo } from '@kow/shared'
import { useWatchPartyEnabled, useWatchPartyPlace } from '../watch-party/enabled'
import { useWatchParty } from '../watch-party/useWatchParty'

/** Close the Watch Party page: back in history when it was opened from inside the app, else to Home. */
export function closeWatchParty(navigate: NavigateFunction) {
  if (cameFromApp()) navigate(-1)
  else void slideTo(navigate, '/', 'fade')
}

/** The Watch Party button in the phone top bar, left of the account button. It shows only while Watch Party is on
    and placed in the top bar. On the Watch Party page it stays, marked as the current page, and closes the page. */
export function PhoneWatchPartyButton() {
  const navigate = useNavigate()
  const { pathname } = useLocation()
  const on = useWatchPartyEnabled()
  const place = useWatchPartyPlace()
  const inRoom = !!useWatchParty()?.room
  if (!on || place !== 'top') return null
  const here = pathname === '/watch-party'
  return (
    <button type="button" className="account-btn ph-watch-party-btn" data-material="control" aria-label={inRoom ? 'Watch Party, in a room' : 'Watch Party'} aria-current={here ? 'page' : undefined}
      onClick={() => { if (here) closeWatchParty(navigate); else void slideTo(navigate, '/watch-party', 'fade') }}>
      <WatchPartyIcon />
      {inRoom && <span className="ph-live" aria-hidden="true" />}
    </button>
  )
}
