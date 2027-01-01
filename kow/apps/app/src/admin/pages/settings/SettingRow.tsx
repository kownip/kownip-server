import { useEffect, useId, useRef, useState } from 'react'
import { ApiError, describeError, Segmented, Switch, TextInput, ResetIcon, isCommitEnter, SettingsRow, titleCase } from '@kow/shared'
import { type ServerSetting, type SettingValue } from '../../api/queries/settings'
import { ScheduleInput } from '../../components/ScheduleInput'
import { DurationInput } from '../../components/DurationInput'
import { durationSeconds } from '../durationModel'
import { plainReason } from '../otherAppsModel'
import { LimitInput } from './LimitInput'
import { KEY_HELP, LIMIT_KEYS, PROVIDED_KEYS, optionLabels, draftOf, dotKeyOf, isSize, parseDraft, settingLabel, settingText, SOURCE_LABEL, secretState, settingsKey } from '../settingsModel'

/** What to do before a change after which no admin could sign in. `details.fix` names it; the reason depends on the setting. */
function lockoutText({ key, fix }: { key?: string; fix?: string }): string {
  const url = key === 'KOWNIP_SERVER_PUBLIC_URL'
  switch (fix) {
    case 'set_password':
      return url
        ? 'First set a password for yourself in Users. Your passkeys do not work with this public URL, so you could not sign in.'
        : 'First set a password for yourself in Users. Without passkeys you could not sign in.'
    case 'add_passkey': return 'Add a passkey first. Without passwords you could not sign in.'
    case 'use_passkey': return 'Sign out and sign in with your passkey first, so kownip knows that it works.'
    case 'turn_on_passwords': return 'Turn passwords on first. Your passkeys do not work with this public URL, so you could not sign in.'
    case 'set_public_url': return 'Set a public URL with a host name first. Passkeys do not work without one.'
    default: return 'No admin could sign in after this change. First set a password for another admin in Users.'
  }
}

/** What moss's refusal means, chosen by `code` and never by the message (API.md). */
export function refusal(error: unknown): string {
  if (error instanceof ApiError) {
    const reason = (error.details as { reason?: string } | undefined)?.reason
    if (error.code === 'invalid_value') return plainReason(reason ?? '')
    if (error.code === 'sign_in_lockout') return lockoutText((error.details ?? {}) as { key?: string; fix?: string })
    if (error.code === 'invalid_setting') return 'kownip does not allow changing this setting.'
  }
  return describeError(error, '').message
}

interface RowProps {
  setting: ServerSetting
  advanced: boolean
  /** The Advanced switch is on: show the setting's key. */
  showKey: boolean
  saving: boolean
  saved: boolean
  error?: string
  onSave: (key: string, value: SettingValue | null) => void
  onInvalid: (key: string, message: string | undefined) => void
  /** Replaces the choices moss lists, for an enum whose valid values depend on this machine. */
  options?: string[]
}

/** Settings that hold a list. moss stores it on one line, comma-separated; the field shows one entry on each line. */
const LIST_KEYS = new Set(['KOWNIP_SERVER_TRUSTED_PROXIES'])

const listLines = (text: string) => text.split(/[\s,]+/).filter(Boolean)

/** A folder, a file or an address: it gets a wider field, as its end matters as much as its start. */
const isLong = (setting: ServerSetting) => setting.type === 'path' || settingsKey(setting.key).endsWith('_URL')

/** On/off settings drawn as a switch. */
const SWITCH_KEYS = new Set(['KOWNIP_ACQUISITION_ENABLED'])

export const PROXY_ABOUT = 'If a reverse proxy (for example Traefik, nginx, Caddy or Cloudflare Tunnel) is in front of kownip, add its address here. kownip then reads the visitor\'s real address from the X-Forwarded-For header that the proxy sends. If you do not add the proxy, every request seems to come from the proxy. Then sign-in limits apply to all visitors as one, and logs show the proxy, not the visitor. Do not add an address that you do not control: kownip trusts the header only from the addresses in this list.'

/** The last address that sent a forwarding header but is not a trusted proxy, under the Proxy heading. */
export function ProxyNotice({ address }: { address: string }) {
  return (
    <div className="set-notice" data-material="panel" aria-label="Proxy Notice">
      <div className="set-notice-body" role="status">
        <span>Requests with a forwarding header came from <code>{address}</code>, which is not a trusted proxy. If this is your proxy, add it.</span>
      </div>
    </div>
  )
}

/** Schedule settings where `manual` (never on its own) is an answer. */
const MANUAL_SCHEDULES = new Set(['KOWNIP_LIBRARIES_DEFAULT_SCAN_SCHEDULE'])

/** A list setting, one entry on each line. It saves when the field loses focus; Escape puts the saved list back. */
function ListInput({ value, labelId, hintId, invalid, disabled, onCommit, onCancel }: {
  value: string
  labelId: string
  hintId: string
  invalid: boolean
  disabled: boolean
  onCommit: (value: string) => void
  onCancel: () => void
}) {
  const shown = listLines(value).join('\n')
  const [text, setText] = useState(shown)
  const editing = useRef(false)
  useEffect(() => {
    if (!editing.current) setText(shown)
  }, [shown])
  const restore = () => { editing.current = false; setText(shown); onCancel() }
  return (
    <textarea
      className="kow-input set-list"
      aria-labelledby={labelId}
      aria-describedby={hintId}
      aria-invalid={invalid ? true : undefined}
      spellCheck={false}
      autoCapitalize="none"
      autoComplete="off"
      rows={Math.max(3, text.split('\n').length + 1)}
      value={text}
      disabled={disabled}
      onChange={(e) => { editing.current = true; setText(e.target.value) }}
      onBlur={() => {
        const next = listLines(text).join(', ')
        if (next === listLines(value).join(', ')) { restore(); return }
        editing.current = false
        onCommit(next)
      }}
      onKeyDown={(e) => { if (e.key === 'Escape') restore() }}
    />
  )
}

export function SettingRow({ setting, advanced, showKey, saving, saved, error, onSave, onInvalid, options }: RowProps) {
  const labelId = useId()
  const hintId = useId()
  const [draft, setDraft] = useState(draftOf(setting))
  const typing = useRef(false)
  const key = settingsKey(setting.key)
  const label = settingLabel(key)
  const labels = optionLabels(setting)

  // A fresh value from moss replaces the draft, unless the person is in the middle of typing.
  useEffect(() => {
    if (!typing.current) setDraft(draftOf(setting))
  }, [setting])

  const commit = () => {
    typing.current = false
    if (draft.trim() === draftOf(setting)) { onInvalid(setting.key, undefined); return }
    const parsed = parseDraft(setting, draft)
    if (!parsed.ok) { onInvalid(setting.key, parsed.message); return }
    onSave(setting.key, parsed.value)
  }

  const reset = () => {
    typing.current = false
    onSave(setting.key, null)
  }

  const [entering, setEntering] = useState(false)
  // A key moss may ship its own of: "Use provided" or "Bring your own". Choosing "Bring your own" opens the field before
  // anything is stored, so the choice is held here until a key is saved or the person goes back.
  const provided = setting.type === 'secret' && setting.writable && PROVIDED_KEYS.has(key)
  const [picking, setPicking] = useState(false)
  const own = provided && (setting.source === 'stored' || picking)
  const state = secretState(setting)
  const noun = key.endsWith('_TOKEN') ? 'token' : 'key'
  const [secret, setSecret] = useState('')
  const secretField = useRef<HTMLInputElement>(null)
  // Opening the field puts the cursor in it, once.
  useEffect(() => { if (entering) secretField.current?.focus() }, [entering])
  const sendSecret = () => {
    const value = secret.trim()
    if (!value) { onInvalid(setting.key, `Paste the ${noun} first.`); return }
    onSave(setting.key, value)
    setSecret('')
    setEntering(false)
    setPicking(false)
  }
  const cancelSecret = () => { setSecret(''); setEntering(false); setPicking(false); onInvalid(setting.key, undefined) }
  const chooseSource = (next: string) => {
    if (next === 'own') { setPicking(true); setEntering(setting.source !== 'stored'); return }
    cancelSecret()
    if (setting.source === 'stored') onSave(setting.key, null)
  }
  const help = KEY_HELP[key]

  const secretForm = (
    <form className="set-secret" onSubmit={(e) => { e.preventDefault(); sendSecret() }}>
      <TextInput
        type="password"
        aria-labelledby={labelId}
        aria-describedby={hintId}
        autoComplete="off"
        spellCheck={false}
        ref={secretField}
        placeholder={`Paste your ${noun}`}
        value={secret}
        disabled={saving}
        onChange={(e) => setSecret(e.target.value)}
        onKeyDown={(e) => { if (e.key === 'Escape') cancelSecret() }}
      />
      <button type="submit" className="btn primary" disabled={saving}>Save</button>
      <button type="button" className="btn" onClick={cancelSecret}>Cancel</button>
    </form>
  )

  let control
  if (provided) {
    control = (
      <Segmented
        label={`${label} source`}
        options={['provided', 'own']}
        labels={{ provided: 'Use Provided', own: 'Bring Your Own' }}
        value={own ? 'own' : 'provided'}
        disabled={saving}
        onChange={chooseSource}
      />
    )
  } else if (setting.type === 'secret' && setting.writable) {
    // The key is never shown again once saved: the row says whether one is set and lets you replace or remove it.
    control = entering ? secretForm : (
      <>
        <span className={`pill ${state.tone}`} title={state.hint}>{state.label}</span>
        <button type="button" className="btn" disabled={saving} onClick={() => setEntering(true)}>{setting.set ? 'Replace' : titleCase(`Add ${noun}`)}</button>
      </>
    )
  } else if (setting.type === 'secret') {
    control = <span className={`pill ${state.tone}`} title={state.hint}>{state.label}</span>
  } else if (!setting.writable) {
    control = <span className="set-readonly">{(labels?.[draftOf(setting)] ?? draftOf(setting)) || 'Not Set'}</span>
  } else if (SWITCH_KEYS.has(key)) {
    const on = draftOf(setting) === 'true'
    control = <Switch label={on ? 'On' : 'Off'} checked={on} disabled={saving} onChange={(next) => onSave(setting.key, String(next))} />
  } else if (LIMIT_KEYS.has(key) && typeof setting.value === 'number') {
    control = (
      <LimitInput
        value={setting.value}
        automatic={setting.automatic}
        label={label}
        labelledBy={labelId}
        describedBy={hintId}
        invalid={!!error}
        disabled={saving}
        onCommit={(value) => onSave(setting.key, value)}
        onInvalid={(message) => onInvalid(setting.key, message)}
      />
    )
  } else if (LIST_KEYS.has(key)) {
    control = (
      <ListInput
        value={draftOf(setting)}
        labelId={labelId}
        hintId={hintId}
        invalid={!!error}
        disabled={saving}
        onCommit={(value) => onSave(setting.key, value)}
        onCancel={() => onInvalid(setting.key, undefined)}
      />
    )
  } else if (setting.type === 'enum' && (options ?? setting.options)?.length === 1) {
    // One choice is no choice: show it, fixed.
    control = <span className="set-readonly">{labels?.[(options ?? setting.options)![0]!] ?? (options ?? setting.options)![0]}</span>
  } else if (setting.type === 'enum' && (options ?? setting.options)) {
    control = (
      <Segmented
        label={label}
        options={(options ?? setting.options)!}
        labels={labels}
        value={draftOf(setting)}
        disabled={saving}
        onChange={(value) => onSave(setting.key, value)}
      />
    )
  } else if (setting.type === 'schedule') {
    // moss checks the text; only a schedule it accepts, and that differs from the stored one, is saved.
    control = (
      <ScheduleInput
        value={draftOf(setting)}
        label={label}
        allowManual={MANUAL_SCHEDULES.has(key)}
        disabled={saving}
        onChange={(text, valid) => { if (valid && text !== draftOf(setting)) onSave(setting.key, text) }}
      />
    )
  } else if (setting.type === 'duration' && durationSeconds(draftOf(setting)) !== undefined) {
    control = (
      <DurationInput
        value={draftOf(setting)}
        label={label}
        labelledBy={labelId}
        describedBy={hintId}
        invalid={!!error}
        disabled={saving}
        onCommit={(text) => {
          const parsed = parseDraft(setting, text)
          if (!parsed.ok) onInvalid(setting.key, parsed.message)
          else onSave(setting.key, parsed.value)
        }}
        onInvalid={(message) => onInvalid(setting.key, message)}
      />
    )
  } else {
    control = (
      <TextInput
        className={isLong(setting) ? 'set-long' : undefined}
        aria-labelledby={labelId}
        aria-describedby={hintId}
        aria-invalid={error ? true : undefined}
        inputMode={setting.type === 'integer' && !isSize(setting) ? 'numeric' : undefined}
        spellCheck={false}
        autoComplete="off"
        value={draft}
        disabled={saving}
        onChange={(e) => { typing.current = true; setDraft(e.target.value) }}
        onBlur={commit}
        onKeyDown={(e) => {
          if (isCommitEnter(e)) e.currentTarget.blur()
          if (e.key === 'Escape') { typing.current = false; setDraft(draftOf(setting)); onInvalid(setting.key, undefined) }
        }}
      />
    )
  }

  const hasDefault = setting.default !== undefined && setting.default !== ''
  // A choice with one option has nothing to reset to.
  const fixed = setting.type === 'enum' && (options ?? setting.options)?.length === 1
  return (
    <SettingsRow
      id={setting.key}
      name={label}
      nameId={labelId}
      tag={advanced ? 'Advanced' : undefined}
      tone={advanced ? 'advanced' : undefined}
      badge={provided && <span className={`pill ${state.tone}`} title={state.hint}>{state.label}</span>}
      desc={setting.description}
      details={help && (
        <span className="kow-set-desc">
          Have your own {help.name} key? Add it here. <a href={help.href} target="_blank" rel="noreferrer">Get a {help.name} key</a>
        </span>
      )}
      meta={(
        <>
          {showKey && <code>{dotKeyOf(setting.key)}</code>}
          {SOURCE_LABEL[setting.source] && <span className="set-source" data-source={setting.source}>{SOURCE_LABEL[setting.source]}</span>}
          {setting.writable && hasDefault && setting.source !== 'default' && <span>Default {labels?.[String(setting.default)] ?? settingText(setting, setting.default)}</span>}
          {setting.restart_required && <span>Restart Needed</span>}
        </>
      )}
      metaId={hintId}
      error={error}
      saved={saved}
      extra={own && (
        <div className="set-extra">
          {entering ? secretForm : (
            <button type="button" className="btn" disabled={saving} onClick={() => setEntering(true)}>Replace Key</button>
          )}
        </div>
      )}
    >
      {control}
      {setting.writable && (setting.source === 'file' || setting.source === 'stored') && !fixed && !provided && (
        <button type="button" className="set-reset" aria-label={`Reset ${label}`} title="Reset to Default" disabled={saving} onClick={reset}>
          <ResetIcon />
        </button>
      )}
    </SettingsRow>
  )
}
