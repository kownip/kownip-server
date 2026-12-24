// The room's settings in tabs: Room and Playback for the host and the acting host, Device for everyone. The rail beside the
// screen shows them in place of the people while Room settings is on. A member gets only what they can change.
import { Tabs, tabPanelId } from '@kow/shared'
import { findMe, isHostLike } from '../roster'
import { useDraft } from '../draft'
import { useWatchParty } from '../useWatchParty'
import { CodeCard } from '../views/Invite'
import { SettingsFields, editableSettingsTabs, type SettingsSection } from '../views/RoomSettings'

export function RoomPanel() {
  const watchParty = useWatchParty()!
  const like = isHostLike(watchParty.room!, findMe(watchParty))
  const tabs = editableSettingsTabs(like).map((t) => ({ id: t.id, label: t.label }))
  const [pick, setPick] = useDraft<SettingsSection>('settings/tab', 'room')
  // The host can lose the role while the rail is open: their tab then goes, and the first one left shows.
  const tab = tabs.find((t) => t.id === pick) ?? tabs[0]!
  const body = (
    <>
      {tab.id === 'room' && <CodeCard />}
      <SettingsFields section={tab.id} />
    </>
  )
  if (tabs.length === 1) return <div className="dk-panel-in"><div className="dk-panel-body">{body}</div></div>
  return (
    <div className="dk-panel-in">
      <Tabs label="Room Settings" tabs={tabs} value={tab.id} onChange={(id) => setPick(id as SettingsSection)} />
      <div className="dk-panel-body" role="tabpanel" id={tabPanelId(tab.id)} aria-label={tab.label}>{body}</div>
    </div>
  )
}
