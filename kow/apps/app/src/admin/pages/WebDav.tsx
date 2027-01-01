/* WebDAV: the library as a read-only share for players and file managers, and the Usenet downloads for administrators. One switch (KOWNIP_EXPORT_WEBDAV_ENABLED);
   the address is the public URL (or this page's own address) plus /dav/library/. */
import { Fragment, useMemo } from 'react'
import { ErrorPanel, SettingsGroup, SettingsSection, Surface, Switch, useAcquisition } from '@kow/shared'
import { useSettings } from '../api/queries/settings'
import { CopyButton } from '../components/CopyButton'
import { ACCESS_KEYS_PATH } from '../components/navItems'
import { Link } from '../router'
import { davRoot, davUrl, isHttps, PUBLIC_URL_KEY, WEBDAV_KEY } from './otherAppsModel'
import { PUBLIC_URL_LINK } from './signInProvidersModel'
import { OptionRow } from './settingRows'
import { useSettingSaver } from './useSettingSaver'
import './OtherApps.css'

/** The address with a line-break chance after each slash, so a narrow screen wraps it between path parts. */
const breakAtSlashes = (url: string) => url.split(/(?<=\/)/).map((part, i) => <Fragment key={i}>{part}<wbr /></Fragment>)

/** The WebDAV sections of the Sharing tab. */
export function WebDav() {
  const acquisition = useAcquisition()
  const settingsQ = useSettings()
  const saver = useSettingSaver()
  const items = settingsQ.data?.items
  const byKey = useMemo(() => new Map((items ?? []).map((s) => [s.key, s])), [items])

  if (settingsQ.isError) return <ErrorPanel error={settingsQ.error} title="Couldn't load the settings" onRetry={() => void settingsQ.refetch()} />
  if (!items) return <p className="oa-loading" role="status">Loading…</p>

  const setting = byKey.get(WEBDAV_KEY)
  const on = String(setting?.value ?? '') === 'true'
  const publicUrl = byKey.get(PUBLIC_URL_KEY)?.value
  const url = davUrl(publicUrl === undefined ? undefined : String(publicUrl), window.location.origin)
  const root = davRoot(publicUrl === undefined ? undefined : String(publicUrl), window.location.origin)

  return (
    <div className="set-stack">
      <SettingsSection title="WebDAV" about="A read-only share that players and file managers (Infuse, VLC, Kodi, Finder) open. Off, the share does not exist: every request to it gets “not found”.">
        <SettingsGroup>
          <OptionRow id={WEBDAV_KEY} name="WebDAV" desc="Share the library over WebDAV." error={saver.errors[WEBDAV_KEY]} saved={saver.savedKey === WEBDAV_KEY}>
            <Switch label={on ? 'On' : 'Off'} checked={on} disabled={saver.saving || setting?.writable === false} onChange={(next) => saver.save(WEBDAV_KEY, next ? 'true' : 'false')} />
          </OptionRow>
        </SettingsGroup>
      </SettingsSection>
      <SettingsSection title="Connect" about="Add a WebDAV server in the app, with these details.">
        <Surface variant="panel" className="oa-connect">
          <dl className="oa-facts">
            <div className="oa-fact">
              <dt>Address</dt>
              <dd className="oa-url">
                <code className="mono" aria-label="WebDAV Address">{breakAtSlashes(url)}</code>
                <CopyButton value={url} label="Copy Address" />
              </dd>
            </div>
            <div className="oa-fact"><dt>User Name</dt><dd>Anything</dd></div>
            <div className="oa-fact"><dt>Password</dt><dd>An access key's secret. <Link to={ACCESS_KEYS_PATH}>Make an Access Key</Link></dd></div>
          </dl>
          {acquisition && (
            <p className="oa-note">
              With an access key of an administrator, <code className="mono">{breakAtSlashes(root)}</code> also has the Usenet downloads:
              the files of finished ones in <code className="mono">content</code>, and their NZB files in <code className="mono">nzbs</code>.
              Copy an NZB file into <code className="mono">nzbs</code> to add a download.
            </p>
          )}
          {!isHttps(url) && (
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
