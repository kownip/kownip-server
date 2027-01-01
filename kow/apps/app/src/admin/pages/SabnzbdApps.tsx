/* The SABnzbd API: Sonarr, Radarr and other apps that send NZBs to SABnzbd add downloads to the built-in Usenet
   clients. The settings are moss's (KOWNIP_EXPORT_SABNZBD_*); both are live. The details to enter in the app come from
   the public URL (or this page's own address). Shown only while acquisition is on, as moss has no downloader without. */
import { useId, useMemo } from 'react'
import { ErrorPanel, SettingsGroup, SettingsSection, Surface, Switch } from '@kow/shared'
import { useSettings } from '../api/queries/settings'
import { CopyButton } from '../components/CopyButton'
import { ACCESS_KEYS_PATH } from '../components/navItems'
import { Link } from '../router'
import { PUBLIC_URL_KEY, SABNZBD_KEYS, sabnzbdServer } from './otherAppsModel'
import { PUBLIC_URL_LINK } from './signInProvidersModel'
import { OptionRow, settingText, TextSetting } from './settingRows'
import { useSettingSaver } from './useSettingSaver'
import './OtherApps.css'

/** The SABnzbd sections of the Sharing tab. */
export function SabnzbdApps() {
  const settingsQ = useSettings()
  const saver = useSettingSaver()
  const categoriesId = useId()
  const items = settingsQ.data?.items
  const byKey = useMemo(() => new Map((items ?? []).map((s) => [s.key, s])), [items])

  if (settingsQ.isError) return <ErrorPanel error={settingsQ.error} title="Couldn't load the settings" onRetry={() => void settingsQ.refetch()} />
  if (!items) return <p className="oa-loading" role="status">Loading…</p>

  const locked = (key: string) => saver.saving || byKey.get(key)?.writable === false
  const on = settingText(byKey.get(SABNZBD_KEYS.enabled)) === 'true'
  const categories = byKey.get(SABNZBD_KEYS.categories)
  const server = sabnzbdServer(settingText(byKey.get(PUBLIC_URL_KEY)), window.location.origin)

  return (
    <div className="set-stack">
      <SettingsSection title="SABnzbd Apps" about="Sonarr, Radarr and other apps that work with SABnzbd add downloads to a built-in Usenet client in download mode, as if kownip were SABnzbd. They see and delete only the downloads that such apps added.">
        <SettingsGroup>
          <OptionRow id={SABNZBD_KEYS.enabled} name="SABnzbd Apps" desc="Answer apps that use the SABnzbd API." error={saver.errors[SABNZBD_KEYS.enabled]} saved={saver.savedKey === SABNZBD_KEYS.enabled}>
            <Switch label={on ? 'On' : 'Off'} checked={on} disabled={locked(SABNZBD_KEYS.enabled)} onChange={(next) => saver.save(SABNZBD_KEYS.enabled, next ? 'true' : 'false')} />
          </OptionRow>
          <OptionRow
            id={SABNZBD_KEYS.categories}
            name="Categories"
            nameId={categoriesId}
            desc="The categories the apps can use, separated by commas. Each is a folder in the downloads folder. Empty uses the default."
            error={saver.errors[SABNZBD_KEYS.categories]}
            saved={saver.savedKey === SABNZBD_KEYS.categories}
          >
            <TextSetting
              setting={categories}
              labelId={categoriesId}
              placeholder={categories?.default === undefined ? undefined : String(categories.default)}
              invalid={!!saver.errors[SABNZBD_KEYS.categories]}
              disabled={locked(SABNZBD_KEYS.categories)}
              onSave={(value) => saver.save(SABNZBD_KEYS.categories, value)}
              onClear={() => saver.setError(SABNZBD_KEYS.categories, undefined)}
            />
          </OptionRow>
        </SettingsGroup>
      </SettingsSection>
      <SettingsSection title="Connect a SABnzbd App" about="In Sonarr or Radarr, add a download client of the type SABnzbd, with these details.">
        <Surface variant="panel" className="oa-connect">
          <dl className="oa-facts">
            <div className="oa-fact">
              <dt>Host</dt>
              <dd className="oa-url">
                <code className="mono" aria-label="SABnzbd Host">{server.host}</code>
                <CopyButton value={server.host} label="Copy Host" />
              </dd>
            </div>
            <div className="oa-fact"><dt>Port</dt><dd><code className="mono" aria-label="SABnzbd Port">{server.port}</code></dd></div>
            <div className="oa-fact"><dt>Use SSL</dt><dd>{server.ssl ? 'Yes' : 'No'}</dd></div>
            <div className="oa-fact"><dt>URL Base</dt><dd><code className="mono" aria-label="SABnzbd URL Base">{server.urlBase}</code></dd></div>
            <div className="oa-fact"><dt>API Key</dt><dd>The secret of an access key of an administrator. <Link to={ACCESS_KEYS_PATH}>Make an Access Key</Link></dd></div>
            <div className="oa-fact"><dt>Category</dt><dd>One of the categories above</dd></div>
          </dl>
          <p className="oa-note">
            Sonarr and Radarr import a finished download from a folder. A Usenet client that streams on demand writes no files, so kownip
            refuses a download when no client in download mode is on.
          </p>
          {!server.ssl && (
            <p className="oa-warning" role="note">
              This address does not use HTTPS, so the secret goes over the network as plain text. Use it only on a network you trust, or set
              an HTTPS public URL in <Link to={PUBLIC_URL_LINK}>Networking</Link>.
            </p>
          )}
        </Surface>
      </SettingsSection>
    </div>
  )
}
