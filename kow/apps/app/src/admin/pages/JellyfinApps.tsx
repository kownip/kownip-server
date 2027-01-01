/* Jellyfin apps: kownip answers Jellyfin apps (Infuse, Plezy) on a port of its own. The settings are moss's
   (KOWNIP_EXPORT_JELLYFIN_*); the listener's state is the `jellyfin` entry of the services route. The address to
   add in the app is the host of the public URL (or of this page) with that port. */
import { useId, useMemo } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { ErrorPanel, SettingsGroup, SettingsSection, Surface, Switch } from '@kow/shared'
import { useSettings } from '../api/queries/settings'
import { servicesKey, useService } from '../api/queries/otherApps'
import { CopyButton } from '../components/CopyButton'
import { ListenerPill } from './ListenerPill'
import { HTTP_ADDR_KEY, JELLYFIN_KEYS, jellyfinAddress, onlyThisComputer, PUBLIC_URL_KEY } from './otherAppsModel'
import { parseDraft } from './settingsModel'
import { OptionRow, settingText, TextSetting } from './settingRows'
import { useSettingSaver } from './useSettingSaver'
import './OtherApps.css'

/** The Jellyfin apps sections of the Sharing tab. */
export function JellyfinApps() {
  const queryClient = useQueryClient()
  const settingsQ = useSettings()
  const listenerQ = useService('jellyfin')
  // A saved change starts, moves or stops the listener: ask for its state again at once.
  const saver = useSettingSaver({ onSaved: () => void queryClient.invalidateQueries({ queryKey: servicesKey }) })
  const portId = useId()
  const items = settingsQ.data?.items
  const byKey = useMemo(() => new Map((items ?? []).map((s) => [s.key, s])), [items])

  if (settingsQ.isError) return <ErrorPanel error={settingsQ.error} title="Couldn't load the settings" onRetry={() => void settingsQ.refetch()} />
  if (!items) return <p className="oa-loading" role="status">Loading…</p>

  const get = (key: string) => byKey.get(key)
  const locked = (key: string) => saver.saving || get(key)?.writable === false
  const on = settingText(get(JELLYFIN_KEYS.enabled)) === 'true'
  const portSetting = get(JELLYFIN_KEYS.port)
  const port = Number(portSetting?.value ?? portSetting?.default ?? 8096)
  const publicUrl = get(PUBLIC_URL_KEY)?.value
  const address = jellyfinAddress(publicUrl === undefined ? undefined : String(publicUrl), window.location.origin, port)
  const local = onlyThisComputer(settingText(get(HTTP_ADDR_KEY)))

  const savePort = (value: string | null) => {
    if (value === null || !portSetting) return saver.save(JELLYFIN_KEYS.port, value)
    const parsed = parseDraft(portSetting, value)
    if (!parsed.ok) return saver.setError(JELLYFIN_KEYS.port, parsed.message)
    saver.save(JELLYFIN_KEYS.port, parsed.value)
  }

  return (
    <div className="set-stack">
      <SettingsSection title="Jellyfin Apps" about="Jellyfin apps, such as Infuse and Plezy, connect to kownip as if it were a Jellyfin server. People sign in with their kownip account and see the libraries they may see.">
        <SettingsGroup>
          <OptionRow
            id={JELLYFIN_KEYS.enabled}
            name="Jellyfin Apps"
            desc="Answer Jellyfin apps on a port of their own. Turning it off disconnects every app at once."
            error={saver.errors[JELLYFIN_KEYS.enabled]}
            saved={saver.savedKey === JELLYFIN_KEYS.enabled}
            extra={<ListenerPill on={on} listener={listenerQ.data} />}
          >
            <Switch label={on ? 'On' : 'Off'} checked={on} disabled={locked(JELLYFIN_KEYS.enabled)} onChange={(next) => saver.save(JELLYFIN_KEYS.enabled, next ? 'true' : 'false')} />
          </OptionRow>
          <OptionRow
            id={JELLYFIN_KEYS.port}
            name="Jellyfin Port"
            nameId={portId}
            desc="The port the apps connect to. The apps try 8096 first. Empty uses the default."
            error={saver.errors[JELLYFIN_KEYS.port]}
            saved={saver.savedKey === JELLYFIN_KEYS.port}
          >
            <TextSetting
              setting={portSetting}
              labelId={portId}
              placeholder={portSetting?.default === undefined ? undefined : String(portSetting.default)}
              numeric
              invalid={!!saver.errors[JELLYFIN_KEYS.port]}
              disabled={locked(JELLYFIN_KEYS.port)}
              onSave={savePort}
              onClear={() => saver.setError(JELLYFIN_KEYS.port, undefined)}
            />
          </OptionRow>
        </SettingsGroup>
      </SettingsSection>
      <SettingsSection title="Connect a Jellyfin App" about="In Infuse or Plezy, add a Jellyfin server with this address.">
        <Surface variant="panel" className="oa-connect">
          <dl className="oa-facts">
            <div className="oa-fact">
              <dt>Address</dt>
              <dd className="oa-url">
                <code className="mono" aria-label="Jellyfin Address">{address}</code>
                <CopyButton value={address} label="Copy Address" />
              </dd>
            </div>
            <div className="oa-fact"><dt>Sign in</dt><dd>A kownip user name and password</dd></div>
          </dl>
          <p className="oa-warning" role="note">
            The apps connect over plain HTTP, so the password goes over the network as plain text. Use it only on a network you trust.
          </p>
          {local && (
            <p className="oa-warning" role="note">
              kownip listens only on this computer, so apps on other devices cannot connect. To let them connect, start kownip with{' '}
              <code className="mono">KOWNIP_SERVER_HTTP_ADDR</code> set to an address such as <code className="mono">0.0.0.0:8080</code>.
            </p>
          )}
        </Surface>
      </SettingsSection>
    </div>
  )
}
