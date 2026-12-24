/* The Downloads settings: the limits on what kownip downloads by itself (server settings), the delay before it does
   (the default delay profile), and the disk space for what plays from Usenet (a server setting). Every row saves at once and shows "Saved" under its control. */
import { useEffect, useId, useRef, useState, type ReactNode } from 'react'
import { ErrorPanel, Select, SettingsEmpty, SettingsGroup, SettingsRow, SettingsSection, Switch, TextInput, isCommitEnter } from '@kow/shared'
import { useDelayProfiles, useSaveDelayProfile, type DelayProfile, type DelayProfileInput } from '../../api/queries/delays'
import { useSettings, type ServerSetting } from '../../api/queries/settings'
import { SettingRow } from '../settings/SettingRow'
import { settingsKey } from '../settingsModel'
import { useRowSaver } from '../useRowSaver'
import { useSettingSaver } from '../useSettingSaver'
import { MAX_DELAY_MINUTES, MAX_SCORE, PROTOCOL_CHOICES, protocolChoice } from './delayModel'

/** The settings of the Releases section, in order. */
const RELEASE_KEYS = ['KOWNIP_ACQUISITION_MINIMUM_AGE_MINUTES', 'KOWNIP_ACQUISITION_RETENTION_DAYS', 'KOWNIP_ACQUISITION_MAXIMUM_SIZE_MB', 'KOWNIP_ACQUISITION_RSS_INTERVAL_MINUTES']

const CACHE_KEYS = ['KOWNIP_ACQUISITION_USENET_CACHE_BYTES']

/** A row with a whole number. It saves when the field loses focus or on Enter, and only a number that changed. Escape puts
    the saved one back. */
function NumberRow({ name, desc, value, min, max, disabled, error, saved, onSave }: {
  name: string; desc: ReactNode; value: number; min: number; max: number; disabled: boolean; error?: string; saved: boolean
  onSave: (value: number) => void
}) {
  const nameId = useId()
  const [draft, setDraft] = useState(String(value))
  const [invalid, setInvalid] = useState<string>()
  const typing = useRef(false)
  useEffect(() => { if (!typing.current) setDraft(String(value)) }, [value])
  const commit = () => {
    typing.current = false
    const text = draft.trim()
    const next = Number(text)
    if (!/^-?\d+$/.test(text) || next < min || next > max) {
      setInvalid(`Enter a whole number from ${min.toLocaleString('en-GB')} to ${max.toLocaleString('en-GB')}.`)
      return
    }
    setInvalid(undefined)
    if (next !== value) onSave(next)
  }
  const problem = invalid ?? error
  return (
    <SettingsRow name={name} nameId={nameId} desc={desc} error={problem} saved={saved}>
      <TextInput
        aria-labelledby={nameId}
        aria-invalid={problem ? true : undefined}
        inputMode={min < 0 ? undefined : 'numeric'}
        autoComplete="off"
        value={draft}
        disabled={disabled}
        onChange={(e) => { typing.current = true; setDraft(e.target.value) }}
        onBlur={commit}
        onKeyDown={(e) => {
          if (isCommitEnter(e)) e.currentTarget.blur()
          if (e.key === 'Escape') { typing.current = false; setInvalid(undefined); setDraft(String(value)) }
        }}
      />
    </SettingsRow>
  )
}

/** The rows of the default delay profile. A change replaces the whole profile, so the rows wait while one saves. */
function DelayRows({ profile }: { profile: DelayProfile }) {
  const replace = useSaveDelayProfile()
  const rows = useRowSaver()
  const busy = rows.saving !== undefined
  const current: DelayProfileInput = {
    enable_usenet: profile.enable_usenet,
    enable_torrent: profile.enable_torrent,
    preferred_protocol: profile.preferred_protocol,
    usenet_delay: profile.usenet_delay,
    torrent_delay: profile.torrent_delay,
    bypass_if_highest_quality: profile.bypass_if_highest_quality,
    bypass_if_above_score: profile.bypass_if_above_score,
    minimum_score: profile.minimum_score,
  }
  const save = (row: string, change: Partial<DelayProfileInput>) =>
    rows.save(row, () => replace.mutateAsync({ id: profile.id, profile: { ...current, ...change } }))
  const state = (row: string) => ({ error: rows.errors[row], saved: rows.saved === row })
  const chosen = protocolChoice(profile)
  return (
    <SettingsGroup label="Delay">
      <SettingsRow name="Protocol" desc="Which releases kownip may download, and which it takes first when two are equally good." {...state('protocol')}>
        <Select
          field
          name="Protocol"
          value={chosen.label}
          items={PROTOCOL_CHOICES.map((choice) => ({ label: choice.label, checked: choice === chosen, onSelect: () => { if (choice !== chosen) save('protocol', choice.value) } }))}
          disabled={busy}
          className="set-select"
        />
      </SettingsRow>
      <NumberRow
        name="Usenet Delay (minutes)"
        desc="How long a Usenet release waits, counted from its post. 0 for no wait."
        value={profile.usenet_delay} min={0} max={MAX_DELAY_MINUTES} disabled={busy || !profile.enable_usenet}
        onSave={(usenet_delay) => save('usenet', { usenet_delay })} {...state('usenet')}
      />
      <NumberRow
        name="Torrent Delay (minutes)"
        desc="How long a torrent waits, counted from its release. 0 for no wait."
        value={profile.torrent_delay} min={0} max={MAX_DELAY_MINUTES} disabled={busy || !profile.enable_torrent}
        onSave={(torrent_delay) => save('torrent', { torrent_delay })} {...state('torrent')}
      />
      <SettingsRow name="No Delay for the Highest Quality" desc="A release of the best quality that its profile allows is downloaded at once." {...state('quality')}>
        <Switch
          label={profile.bypass_if_highest_quality ? 'On' : 'Off'} checked={profile.bypass_if_highest_quality} disabled={busy}
          onChange={(bypass_if_highest_quality) => save('quality', { bypass_if_highest_quality })}
        />
      </SettingsRow>
      <SettingsRow name="No Delay for a High Score" desc="A release whose custom formats score high enough is downloaded at once." {...state('score')}>
        <Switch
          label={profile.bypass_if_above_score ? 'On' : 'Off'} checked={profile.bypass_if_above_score} disabled={busy}
          onChange={(bypass_if_above_score) => save('score', { bypass_if_above_score })}
        />
      </SettingsRow>
      {profile.bypass_if_above_score && (
        <NumberRow
          name="Score for No Delay"
          desc="The custom format score from which a release does not wait."
          value={profile.minimum_score} min={-MAX_SCORE} max={MAX_SCORE} disabled={busy}
          onSave={(minimum_score) => save('minimum', { minimum_score })} {...state('minimum')}
        />
      )}
    </SettingsGroup>
  )
}

export function DownloadSettingsPanel() {
  const settingsQ = useSettings()
  const delaysQ = useDelayProfiles()
  const saver = useSettingSaver()
  const find = (keys: string[]) => keys.flatMap((key) => settingsQ.data?.items.find((s) => settingsKey(s.key) === key) ?? [])
  const limits = find(RELEASE_KEYS)
  const cache = find(CACHE_KEYS)
  const row = (setting: ServerSetting) => (
    <SettingRow
      key={setting.key}
      setting={setting}
      advanced={false}
      showKey={false}
      saving={saver.savingKey === setting.key}
      saved={saver.savedKey === setting.key}
      error={saver.errors[setting.key]}
      onSave={saver.save}
      onInvalid={saver.setError}
    />
  )
  const profile = delaysQ.data?.items[0]

  return (
    <>
      <SettingsSection title="Releases" about="The limits on what kownip downloads by itself, and how often it asks the indexers for new releases. A change applies at once.">
        {settingsQ.isError && !settingsQ.data ? (
          <ErrorPanel error={settingsQ.error} title="Couldn't load the settings" onRetry={() => void settingsQ.refetch()} />
        ) : limits.length === 0 ? (
          <SettingsEmpty>{settingsQ.isPending ? 'Loading…' : 'This version of kownip has no release settings.'}</SettingsEmpty>
        ) : (
          <SettingsGroup label="Releases">
            {limits.map(row)}
          </SettingsGroup>
        )}
      </SettingsSection>

      <SettingsSection
        title="Delay"
        about="How long kownip waits for a better release before it downloads the one it found. A waiting release is in the queue. A download that you start yourself does not wait. With a preferred protocol, only releases of that protocol can skip the delay."
      >
        {delaysQ.isError && !delaysQ.data ? (
          <ErrorPanel error={delaysQ.error} title="Couldn't load the delay" onRetry={() => void delaysQ.refetch()} />
        ) : profile ? <DelayRows key={profile.id} profile={profile} /> : <SettingsEmpty>Loading…</SettingsEmpty>}
      </SettingsSection>

      {cache.length > 0 && (
        <SettingsSection title="Playing from Usenet" about="What kownip saves while a film plays from Usenet. A change applies at once.">
          <SettingsGroup label="Playing from Usenet">{cache.map(row)}</SettingsGroup>
        </SettingsSection>
      )}
    </>
  )
}
