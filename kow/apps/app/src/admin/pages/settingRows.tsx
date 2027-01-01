/* The setting rows of the Library settings tabs that write moss settings one at a time (.strm export, WebDAV, local mount): a row
   with its name, text and moss's refusal; a text field that saves on blur or Enter; and the access key picker. */
import { useEffect, useRef, useState, type ReactNode } from 'react'
import { Select, SettingsRow, TextInput, isCommitEnter, type MenuEntry } from '@kow/shared'
import type { ServerSetting } from '../api/queries/settings'
import { useAccessKeys } from '../api/queries/otherApps'
import { ACCESS_KEYS_PATH } from '../components/navItems'
import { Link } from '../router'
import { keyLabel, usableKeys } from './otherAppsModel'
import type { useSettingSaver } from './useSettingSaver'

/** A setting's stored value as text; '' when it has none. */
export const settingText = (setting: ServerSetting | undefined) => (setting?.value === undefined || setting.value === null ? '' : String(setting.value))

/** One row of the panel: the name, what it does, a "Required" tag, moss's refusal, and the control with its stamp.
    `id` is the setting's key, so a link from search finds the row. `extra` are more lines under the description. */
export function OptionRow({ id, name, nameId, desc, required, error, saved, children, extra }: {
  id: string; name: string; nameId?: string; desc: ReactNode; required?: boolean; error?: string; saved?: boolean; children: ReactNode; extra?: ReactNode
}) {
  return (
    <SettingsRow id={id} name={name} nameId={nameId} desc={desc} tag={required ? 'Required' : undefined} details={extra} error={error} saved={saved ?? false}>
      {children}
    </SettingsRow>
  )
}

/** A text setting that saves when the field loses focus or on Enter, and only when the text changed. Escape puts the
    stored value back. A fresh value from moss replaces the text, unless the person is typing. */
export function TextSetting({ setting, labelId, placeholder, numeric, invalid, disabled, onSave, onClear }: {
  setting: ServerSetting | undefined; labelId: string; placeholder?: string; numeric?: boolean; invalid: boolean; disabled: boolean
  onSave: (value: string | null) => void; onClear: () => void
}) {
  const stored = settingText(setting)
  const [draft, setDraft] = useState(stored)
  const typing = useRef(false)
  useEffect(() => { if (!typing.current) setDraft(stored) }, [stored])
  const commit = () => {
    typing.current = false
    const next = draft.trim()
    if (next === stored) return
    // An empty field resets the setting to its default (for a folder: none).
    onSave(next === '' ? null : next)
  }
  return (
    <TextInput
      className="oa-text"
      aria-labelledby={labelId}
      aria-invalid={invalid || undefined}
      inputMode={numeric ? 'numeric' : undefined}
      spellCheck={false}
      autoComplete="off"
      placeholder={placeholder}
      value={draft}
      disabled={disabled}
      onChange={(e) => { typing.current = true; setDraft(e.target.value) }}
      onBlur={commit}
      onKeyDown={(e) => {
        if (isCommitEnter(e)) e.currentTarget.blur()
        if (e.key === 'Escape') { typing.current = false; setDraft(stored); onClear() }
      }}
    />
  )
}

/** The access key a setting holds (`settingKey`, the key's id), picked by name. Keys that are not revoked are offered,
    with "No key". A revoked or unknown key that is still set stays visible, so the row says what is wrong instead of
    showing nothing; `revokedEffect` says what that key does to the feature. With no usable key, the row says so and
    links to Access keys. */
export function AccessKeyRow({ settingKey, keyId, nameId, desc, revokedEffect, saver, locked }: {
  settingKey: string; keyId: string; nameId: string; desc: ReactNode; revokedEffect: string
  saver: ReturnType<typeof useSettingSaver>; locked: boolean
}) {
  const keysQ = useAccessKeys()
  const keys = keysQ.data ?? []
  const usable = usableKeys(keys)
  const current = keys.find((k) => k.id === keyId)
  const value = keysQ.isPending ? 'Loading…' : !keyId ? 'Choose a Key' : current ? keyLabel(current) : 'Unknown Key'
  const items: MenuEntry[] = [
    { label: 'No Key', checked: !keyId, onSelect: () => { if (keyId) saver.save(settingKey, null) } },
    ...(current?.revoked_at ? [{ label: keyLabel(current), checked: true, onSelect: () => {} }] : []),
    ...usable.map((k) => ({ label: keyLabel(k), checked: k.id === keyId, onSelect: () => { if (k.id !== keyId) saver.save(settingKey, k.id) } })),
  ]
  const problem = current?.revoked_at
    ? `This key is revoked, so ${revokedEffect}. Choose another key.`
    : keyId && keysQ.isSuccess && !current ? 'This key does not exist. Choose another key.' : undefined
  const link = keysQ.isSuccess && usable.length === 0
    ? <span className="kow-set-desc">No access keys yet. <Link to={ACCESS_KEYS_PATH}>Make an Access Key</Link></span>
    : <span className="kow-set-desc"><Link to={ACCESS_KEYS_PATH}>Make an Access Key</Link></span>
  return (
    <OptionRow
      id={settingKey}
      name="Access Key"
      nameId={nameId}
      desc={desc}
      required={!keyId}
      error={saver.errors[settingKey] ?? problem}
      saved={saver.savedKey === settingKey}
      extra={link}
    >
      <Select name="Access Key" field value={value} items={items} disabled={locked || keysQ.isPending} className="oa-select" />
    </OptionRow>
  )
}
