import { useEffect, useEffectEvent, useRef, useState, type ReactNode } from 'react'
import { MoreGroup, WatchPartyIcon, PlayIcon, SettingGroup, SettingRow, SettingStepperRow, SettingSwitchRow, SettingValueRow, SyncIcon, TextInput, isCommitEnter } from '@kow/shared'
import { isHostLike, findMe } from '../roster'
import type { Settings } from '../protocol'
import { useDraft } from '../draft'
import { useWatchParty } from '../useWatchParty'
import { setWatchPartyPrefs, useWatchPartyPrefs } from '../prefs'
import { LeaveRoom } from './Exit'

/* ---- settings ---- */

export type SettingsSection = 'room' | 'playback' | 'device'

const CONTROL = [{ value: 'everyone', label: 'Everyone' }, { value: 'host', label: 'Host only' }] as const

const CONTROL_NOTE = { everyone: 'Everyone can play, pause and seek.', host: 'Only the host and the acting host can play, pause and seek.' }

const QUEUE_ADDS = [{ value: 'host', label: 'Only the host' }, { value: 'ask', label: 'Ask the host' }, { value: 'anyone', label: 'Anyone adds' }] as const

const QUEUE_NOTE = {
  host: 'Only the host adds titles to the queue.',
  ask: 'Members ask. The host accepts or declines.',
  anyone: 'Every member adds titles to the end of the queue.',
}

const STALL = [{ value: 'pause_once', label: 'Pause once' }, { value: 'never', label: 'Never pause' }, { value: 'always', label: 'Always pause' }] as const

const STALL_NOTE = {
  pause_once: 'The room waits for a member who stalls. After 3 stalls, that member catches up alone.',
  never: 'The room plays on. A member who stalls catches up alone.',
  always: 'The room waits each time a member stalls.',
}

const ACCESS = [{ value: 'open', label: 'Open' }, { value: 'closed', label: 'Closed' }, { value: 'hidden', label: 'Hidden' }] as const

const ACCESS_NOTE = { open: 'Anyone with access can join.', closed: 'People need the code or an invite.', hidden: 'Only invited people see the room.' }

/** The wait choices (seconds), inside the range moss takes (3 to 30 s). */
const WAITS = [3, 5, 10, 20, 30]

export const MEMBER_LIMIT = { min: 2, max: 16 }

/** A number that the person steps: shown at once, sent to the room when the steps stop, or when the control goes (the settings close, the phone turns). */
function useStepped(value: number, commit: (v: number) => void): [number, (v: number) => void] {
  const [own, setOwn] = useState<number>()
  const timer = useRef(0)
  const flush = useEffectEvent(() => { if (own !== undefined) commit(own) })
  useEffect(() => () => { window.clearTimeout(timer.current); flush() }, [])
  return [own ?? value, (v) => {
    setOwn(v)
    window.clearTimeout(timer.current)
    timer.current = window.setTimeout(() => { commit(v); setOwn(undefined) }, 300)
  }]
}

const PLACES = [{ value: 'player', label: 'Player' }, { value: 'menu', label: 'Watch Party menu' }] as const

/** This device's own sync setting: any member changes it, and it stays on this device. */
function DeviceSection() {
  const p = useWatchPartyPrefs()
  return (
    <SettingGroup footer="Small gaps to the room close without a seek: the video plays up to 5% faster or slower. Off: a seek closes them.">
      <SettingSwitchRow label="Smooth Catch-Up" checked={p.nudge} onChange={(v) => setWatchPartyPrefs({ nudge: v })} />
    </SettingGroup>
  )
}

const choiceLabel = <T extends string>(choices: readonly { value: T; label: string }[], value: T): string => choices.find((c) => c.value === value)?.label ?? value

/** "Open", "Closed" or "Hidden". */
export const accessLabel = (access: Settings['access']): string => choiceLabel(ACCESS, access)

/** Opt-in debug readouts for this device only. */
function DebugSection() {
  const p = useWatchPartyPrefs()
  const anyOn = p.showRoomTime || p.showDelta || p.showSyncMeter
  return (
    <SettingGroup title="Debug" footer="The gap and meter show this device against the room: + ahead (rushing), − behind (dragging).">
      <SettingSwitchRow label="Show Room Time" checked={p.showRoomTime} onChange={(v) => setWatchPartyPrefs({ showRoomTime: v })} />
      <SettingSwitchRow label="Show Time Gap" checked={p.showDelta} onChange={(v) => setWatchPartyPrefs({ showDelta: v })} />
      <SettingSwitchRow label="Show Sync Meter" checked={p.showSyncMeter} onChange={(v) => setWatchPartyPrefs({ showSyncMeter: v })} />
      <SettingValueRow label="Show Them In" value={p.timePlace} choices={PLACES} disabled={!anyOn} onChange={(v) => setWatchPartyPrefs({ timePlace: v })} />
    </SettingGroup>
  )
}

/** One section of the room's settings as grouped lists. The room and playback sections are the host's: a member who
    cannot change them never gets them (`editableSettingsTabs`). */
export function SettingsFields({ section }: { section: SettingsSection }) {
  const watchParty = useWatchParty()!
  const s = watchParty.room!.settings
  // The typed name, until the room has another name than the one it was typed over.
  const [typed, setTyped] = useDraft<{ over: string; name: string } | null>('settings/name', null)
  const name = typed?.over === s.name ? typed.name : s.name
  const set = (settings: Partial<Settings>) => watchParty.send({ t: 'set_settings', ...settings })
  const saveName = () => { const t = name.trim(); if (t && t !== s.name) set({ name: t }) }
  const [limit, stepLimit] = useStepped(s.max_members, (v) => set({ max_members: v }))
  const wait = Math.round(s.gate_timeout_ms / 1000)
  const waits = (WAITS.includes(wait) ? WAITS : [...WAITS, wait].sort((x, y) => x - y)).map((n) => ({ value: String(n), label: `${n} s` }))

  return (
    <div className="wp-settings">
      {section === 'room' && (
        <>
          <SettingGroup>
            <SettingRow label="Name">
              <TextInput className="wp-name-input" aria-label="Name" value={name} maxLength={40} onChange={(e) => setTyped({ over: s.name, name: e.target.value })} onBlur={saveName} onKeyDown={(e) => { if (isCommitEnter(e)) saveName() }} />
            </SettingRow>
          </SettingGroup>
          <SettingGroup title="Joining" footer={ACCESS_NOTE[s.access]}>
            <SettingValueRow label="Who Can Join" value={s.access} choices={ACCESS} onChange={(v) => set({ access: v })} />
            <SettingStepperRow label="Member Limit" value={limit} min={MEMBER_LIMIT.min} max={MEMBER_LIMIT.max} onChange={stepLimit} />
          </SettingGroup>
        </>
      )}
      {section === 'playback' && (
        <>
          <SettingGroup footer={`${CONTROL_NOTE[s.control]} ${STALL_NOTE[s.stall_policy]} ${QUEUE_NOTE[s.queue_adds]}`}>
            <SettingValueRow label="Who Controls Playback" value={s.control} choices={CONTROL} onChange={(v) => set({ control: v })} />
            <SettingValueRow label="When Someone Stalls" value={s.stall_policy} choices={STALL} onChange={(v) => set({ stall_policy: v })} />
            <SettingSwitchRow label="Play the Next Episode" checked={s.auto_next} onChange={(v) => set({ auto_next: v })} />
            <SettingValueRow label="Who Can Add Titles" value={s.queue_adds} choices={QUEUE_ADDS} onChange={(v) => set({ queue_adds: v })} />
          </SettingGroup>
          <SettingGroup title="Waiting" footer="The room waits this long for a slow member, then plays on.">
            <SettingValueRow label="Wait for Slow Members" value={String(wait)} choices={waits} onChange={(v) => set({ gate_timeout_ms: Number(v) * 1000 })} />
          </SettingGroup>
        </>
      )}
      {section === 'device' && (
        <>
          <DeviceSection />
          <DebugSection />
        </>
      )}
    </div>
  )
}

export interface SectionTab {
  id: SettingsSection
  label: string
  icon: ReactNode
  /** The section holds only the host's settings: a member who is not the host or acting host does not get it. */
  hostOnly?: boolean
}

export const SETTINGS_TABS: readonly SectionTab[] = [
  { id: 'room', label: 'Room', icon: <WatchPartyIcon />, hostOnly: true },
  { id: 'playback', label: 'Playback', icon: <PlayIcon />, hostOnly: true },
  { id: 'device', label: 'Device', icon: <SyncIcon /> },
]

/** The sections a member can change: all three for the host and the acting host, only Device for the others. */
export const editableSettingsTabs = (hostLike: boolean): readonly SectionTab[] =>
  hostLike ? SETTINGS_TABS : SETTINGS_TABS.filter((t) => !t.hostOnly)

/** The sections this member can change, in the room they are in. */
export function useSettingsTabs(): readonly SectionTab[] {
  const watchParty = useWatchParty()
  return editableSettingsTabs(!!watchParty?.room && isHostLike(watchParty.room, findMe(watchParty)))
}

/** Room Settings in the phone drawer, the player's dropdown and the phone page, laid out as More: a row for each section that opens its page, then Leave Room. `done` runs after
    the person leaves or ends the room. */
export function SettingsList({ onPick, done }: { onPick: (section: SettingsSection) => void; done: () => void }) {
  return (
    <div className="wp-more">
      <MoreGroup group={{
        label: 'Sections',
        hideLabel: true,
        items: useSettingsTabs().map((tab) => ({ key: tab.id, label: tab.label, icon: tab.icon, navigates: true, onSelect: () => onPick(tab.id) })),
      }} />
      <LeaveRoom form="row" done={done} />
    </div>
  )
}
