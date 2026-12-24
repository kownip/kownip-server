// `#/watch-party` on a wide window (the phone keeps WatchPartyPage). Not in a room: Create room, Join with a code and the rooms to join.
// In a room: the room's screen (the one player, docked) with the queue under it, and a rail at their right. The rail shows the
// people, or the room's settings while Room settings is on.
import { CloseIcon, SlidersIcon } from '@kow/shared'
import { ChromeProvider } from '../../home/chrome'
import { tokensChrome } from '../../home/TokensChrome'
import { TopBar } from '../../home/page/TopBar'
import { useHideHelpButton } from '../../help/helpButton'
import { useClearDraft, useDraft } from '../draft'
import { useWatchParty } from '../useWatchParty'
import { LeaveRoom } from '../views/Exit'
import { BackHome } from './BackHome'
import { Lobby } from './Lobby'
import { People } from './People'
import { QueueBar } from './QueueBar'
import { RoomHead } from './RoomHead'
import { RoomPanel } from './RoomPanel'
import { Stage } from './Stage'
import './WatchPartyDesk.css'

const none = () => undefined

function Room() {
  const [settings, setSettings] = useDraft('settings/open', false)
  const clear = useClearDraft()
  const closeSettings = () => clear('settings')
  // The rail reaches the window's bottom right corner, where the floating ? button would cover End room.
  useHideHelpButton()
  return (
    <div className="dk-room">
      <RoomHead lead={<BackHome />}>
        <span className="dk-grow" />
        <button type="button" className={settings ? "btn primary" : "btn"} data-material={settings ? undefined : "control"} aria-pressed={settings} onClick={() => (settings ? closeSettings() : setSettings(true))}>
          <SlidersIcon />Settings
        </button>
      </RoomHead>
      {/* The sizes come from the space left under the head (WatchPartyDesk.css): the screen is the widest 16:9 that leaves the
          rail its least width and the queue its height. The rail takes the rest of the width and the full height. */}
      <div className="dk-body">
        <div className="dk-layout">
          <div className="dk-screen"><Stage /></div>
          <aside className="dk-rail" data-material="panel" aria-label={settings ? 'Room Settings' : 'People'}>
            {settings ? (
              <>
                <div className="dk-rail-top">
                  <h2 className="dk-rail-h">Room Settings</h2>
                  <button type="button" className="icon-btn" aria-label="Close Room Settings" title="Close Room Settings" onClick={closeSettings}>
                    <CloseIcon />
                  </button>
                </div>
                <RoomPanel />
              </>
            ) : <People />}
            <div className="dk-rail-foot"><LeaveRoom form="button" done={none} /></div>
          </aside>
          <QueueBar now />
        </div>
      </div>
    </div>
  )
}

export function WatchPartyDesk() {
  const room = useWatchParty()?.room
  return (
    <ChromeProvider value={tokensChrome}>
      <div className="hm dk" data-room={room ? '' : undefined}>
        <TopBar current={null} />
        <main className="dk-main">
          {room ? <Room /> : (
            <>
              <div className="dk-top"><BackHome /></div>
              <Lobby />
            </>
          )}
        </main>
      </div>
    </ChromeProvider>
  )
}
