/* The local mount: moss mounts the library, read-only, at a folder on the computer that runs it. On macOS it mounts its
   own NFS export (so the export must be on); on Linux it serves the folder over FUSE. The settings are moss's
   (KOWNIP_EXPORT_NFS_*, KOWNIP_EXPORT_MOUNT_*); moss checks them, and its refusal shows under the field it names. The
   states of the mount and the NFS listener are the `mount` and `nfs` entries of the services route. The API
   does not say which platform the server runs on, so the page shows the NFS export everywhere and says where it is
   needed. */
import { useId, useMemo } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { ErrorPanel, SettingsGroup, SettingsSection, Surface, Switch, useNow } from '@kow/shared'
import { useSettings } from '../api/queries/settings'
import { servicesKey, useService, type MountStatus } from '../api/queries/otherApps'
import { ago } from '../../title/acquisition'
import { ListenerPill } from './ListenerPill'
import { MOUNT_KEYS, plainReason } from './otherAppsModel'
import { parseDraft } from './settingsModel'
import { AccessKeyRow, OptionRow, settingText, TextSetting } from './settingRows'
import { useSettingSaver } from './useSettingSaver'
import './OtherApps.css'

const FIELDS: ReadonlySet<string> = new Set(Object.values(MOUNT_KEYS))

const MOUNT_STATE: Record<MountStatus['state'], { label: string; tone: string }> = {
  off: { label: 'Off', tone: '' },
  mounting: { label: 'Mounting', tone: 'warning' },
  mounted: { label: 'Mounted', tone: 'positive' },
  error: { label: 'Error', tone: 'negative' },
  unsupported: { label: 'Not Supported', tone: 'warning' },
}

/** The mount's state: a pill, since when, the folder, and why it failed or what to know about it. */
function MountState() {
  const now = useNow(30_000)
  const entryQ = useService('mount')
  const mount = entryQ.data
  return (
    <SettingsSection title="State" about="kownip checks the mounted folder about every 10 seconds. A folder that does not answer is mounted again.">
      <Surface variant="panel">
        {entryQ.isError ? (
          <ErrorPanel error={entryQ.error} title="Couldn't load the mount state" onRetry={() => void entryQ.refetch()} />
        ) : (
          <div className="oa-status-body">
            {mount ? (
              <>
                <div className="oa-status-head">
                  <span className={`pill ${MOUNT_STATE[mount.state].tone}`}>{MOUNT_STATE[mount.state].label}</span>
                  <span className="oa-status-when">{ago(mount.since, now.getTime())}</span>
                </div>
                {mount.path && <p className="oa-status-message">Folder <code className="mono oa-path">{mount.path}</code></p>}
                {mount.error && <p className={mount.state === 'error' ? 'kow-set-error' : 'oa-status-message'} role={mount.state === 'error' ? 'alert' : undefined}>{plainReason(mount.error)}</p>}
                {mount.note && <p className="oa-warning" role="note">{plainReason(mount.note)}</p>}
                {mount.last_error && mount.state !== 'error' && (
                  <p className="oa-status-note">
                    Last Error{mount.last_error_at ? `, ${ago(mount.last_error_at, now.getTime())}` : ''}: {plainReason(mount.last_error)}
                  </p>
                )}
              </>
            ) : (
              <p className="oa-status-message">{entryQ.isPending ? 'Loading…' : 'This server does not report a mount state.'}</p>
            )}
          </div>
        )}
      </Surface>
    </SettingsSection>
  )
}

/** The local mount sections of the Sharing tab. */
export function LocalMount() {
  const queryClient = useQueryClient()
  const settingsQ = useSettings()
  const nfsQ = useService('nfs')
  // A saved change can start or stop the mount and the listener: ask for their state again at once.
  const saver = useSettingSaver({ onSaved: () => void queryClient.invalidateQueries({ queryKey: servicesKey }) })
  const ids = { key: useId(), path: useId(), port: useId() }
  const items = settingsQ.data?.items
  const byKey = useMemo(() => new Map((items ?? []).map((s) => [s.key, s])), [items])

  if (settingsQ.isError) return <ErrorPanel error={settingsQ.error} title="Couldn't load the settings" onRetry={() => void settingsQ.refetch()} />
  if (!items) return <p className="oa-loading" role="status">Loading…</p>

  const get = (key: string) => byKey.get(key)
  const locked = (key: string) => saver.saving || get(key)?.writable === false
  const keyId = settingText(get(MOUNT_KEYS.key))
  const nfsOn = settingText(get(MOUNT_KEYS.nfs)) === 'true'
  const portSetting = get(MOUNT_KEYS.port)
  // A refusal that names a setting this page has no field for goes under the folder, the field that needs the others.
  const stray = Object.entries(saver.errors).find(([key]) => !FIELDS.has(key))?.[1]

  const savePort = (value: string | null) => {
    if (value === null || !portSetting) return saver.save(MOUNT_KEYS.port, value)
    const parsed = parseDraft(portSetting, value)
    if (!parsed.ok) return saver.setError(MOUNT_KEYS.port, parsed.message)
    saver.save(MOUNT_KEYS.port, parsed.value)
  }

  return (
    <div className="set-stack">
      <SettingsSection title="Local Mount" about="A read-only folder on the computer that runs kownip. Plex, Jellyfin or a file manager there reads it as files. Sonarr and Radarr cannot use it as a root folder, because they cannot write to it.">
        <div className="set-stack">
          <SettingsGroup>
            <AccessKeyRow
              settingKey={MOUNT_KEYS.key}
              keyId={keyId}
              nameId={ids.key}
              desc="The folder holds the libraries that this key's user may see."
              revokedEffect="the folder shows no libraries"
              saver={saver}
              locked={locked(MOUNT_KEYS.key)}
            />
            <OptionRow
              id={MOUNT_KEYS.path}
              name="Mount the Library at"
              nameId={ids.path}
              desc="A full path on the server, such as /Users/you/kownip on a Mac or /home/you/kownip on Linux (not ~). Use an empty or new folder that belongs to the user kownip runs as. Clear the field to stop mounting."
              error={saver.errors[MOUNT_KEYS.path] ?? stray}
              saved={saver.savedKey === MOUNT_KEYS.path}
            >
              <TextSetting
                setting={get(MOUNT_KEYS.path)}
                labelId={ids.path}
                placeholder="/Users/you/kownip"
                invalid={!!(saver.errors[MOUNT_KEYS.path] ?? stray)}
                disabled={locked(MOUNT_KEYS.path)}
                onSave={(value) => saver.save(MOUNT_KEYS.path, value)}
                onClear={() => saver.setError(MOUNT_KEYS.path, undefined)}
              />
            </OptionRow>
          </SettingsGroup>
          <p className="oa-note">The setup steps for each platform, such as Docker and FUSE on Linux, are in the kownip documentation.</p>
        </div>
      </SettingsSection>
      <SettingsSection title="NFS Export" about="On macOS, kownip mounts the library through this export, so it must be on. Linux does not use it.">
        <SettingsGroup>
          <OptionRow
            id={MOUNT_KEYS.nfs}
            name="NFS Export"
            desc="Serve the library over NFS, read-only, on 127.0.0.1 only. Turning it off unmounts the folder on macOS."
            error={saver.errors[MOUNT_KEYS.nfs]}
            saved={saver.savedKey === MOUNT_KEYS.nfs}
            extra={<ListenerPill on={nfsOn} listener={nfsQ.data} />}
          >
            <Switch label={nfsOn ? 'On' : 'Off'} checked={nfsOn} disabled={locked(MOUNT_KEYS.nfs)} onChange={(on) => saver.save(MOUNT_KEYS.nfs, on ? 'true' : 'false')} />
          </OptionRow>
          <OptionRow
            id={MOUNT_KEYS.port}
            name="Port"
            nameId={ids.port}
            desc="The port on 127.0.0.1 for NFS and the mount protocol. Empty uses the default."
            error={saver.errors[MOUNT_KEYS.port]}
            saved={saver.savedKey === MOUNT_KEYS.port}
          >
            <TextSetting
              setting={portSetting}
              labelId={ids.port}
              placeholder={portSetting?.default === undefined ? undefined : String(portSetting.default)}
              numeric
              invalid={!!saver.errors[MOUNT_KEYS.port]}
              disabled={locked(MOUNT_KEYS.port)}
              onSave={savePort}
              onClear={() => saver.setError(MOUNT_KEYS.port, undefined)}
            />
          </OptionRow>
        </SettingsGroup>
      </SettingsSection>
      <MountState />
    </div>
  )
}
