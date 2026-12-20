// The Watch Party pages (`#/watch-party`, `#/watch-party/:code`) while this user has Watch Party off: a short notice and a button that
// turns it on. The page itself then shows in its place.
import type { ReactNode } from 'react'
import { useNavigate } from 'react-router'
import { Frame } from '../search/SearchPages'
import { setWatchPartyEnabled, useWatchPartyEnabled, useUserKey } from './enabled'
import './WatchPartyWidget.css'

export function WatchPartyGate({ children }: { children: ReactNode }) {
  const on = useWatchPartyEnabled()
  const user = useUserKey()
  const navigate = useNavigate()
  if (on) return <>{children}</>
  return (
    <Frame title="Watch Party is off">
      <div className="wp-enter">
        <p className="wp-note">You turned off Watch Party in Preferences. Turn it on to watch with other people.</p>
        <button type="button" className="btn primary" disabled={!user} onClick={() => { if (user) setWatchPartyEnabled(user, true) }}>Turn on Watch Party</button>
        <button type="button" className="btn" onClick={() => void navigate('/')}>Back to home</button>
      </div>
    </Frame>
  )
}
