/* The .strm export: kownip writes a .strm file for each video into a folder, and another app (Jellyfin, Plex, Emby)
   adds that folder as a library. The settings are moss's (KOWNIP_EXPORT_STRM_*); moss checks them, and its refusal
   shows under the field it names. The page checks nothing of its own beyond marking the fields the export needs. */
import { useId, useMemo, useState } from 'react'
import { ApiError, ErrorPanel, Segmented, SettingsGroup, SettingsSection, Surface, Switch, useAcquisition, useNow, useToast } from '@kow/shared'
import { useSettings } from '../api/queries/settings'
import { useRebuildStrm, useStrmTimer, type RunStatus } from '../api/queries/otherApps'
import { Link } from '../router'
import { ago } from '../../title/acquisition'
import { PUBLIC_URL_KEY, STRM_KEYS } from './otherAppsModel'
import { AccessKeyRow, OptionRow, settingText as text, TextSetting } from './settingRows'
import { useSettingSaver } from './useSettingSaver'
import './OtherApps.css'

const RUN_STATE: Record<RunStatus['state'], { label: string; tone: string }> = {
  ok: { label: 'Done', tone: 'positive' },
  error: { label: 'Failed', tone: 'negative' },
  off: { label: 'Off', tone: '' },
}

const count = (n: number, one: string) => `${n} ${n === 1 ? one : `${one}s`}`

/** How the last pass went, and Rebuild now. */
function LastRun({ enabled }: { enabled: boolean }) {
  const toast = useToast()
  const now = useNow(30_000)
  const timerQ = useStrmTimer()
  const rebuild = useRebuildStrm()
  const [refused, setRefused] = useState<string>()
  const timer = timerQ.data
  const status = timer?.status

  const run = () => {
    setRefused(undefined)
    rebuild.mutate(undefined, {
      onSuccess: (job) => toast(job.promoted ? 'A pass was already waiting. It runs next.' : 'The export is running.'),
      onError: (error) => setRefused(error instanceof ApiError && error.code === 'export_off'
        ? 'The export is off. Turn it on first.'
        : (error instanceof Error ? error.message : "Couldn't start the export.")),
    })
  }

  return (
    <SettingsSection title="Last Run" about="kownip updates the folder about 5 seconds after a change, and every hour.">
      <Surface variant="panel" className="oa-run">
        {timerQ.isError ? (
          <ErrorPanel error={timerQ.error} title="Couldn't load the last run" onRetry={() => void timerQ.refetch()} />
        ) : (
          <div className="oa-status-body">
            {status ? (
              <>
                <div className="oa-status-head">
                  <span className={`pill ${RUN_STATE[status.state].tone}`}>{RUN_STATE[status.state].label}</span>
                  {timer?.last_run && <span className="oa-status-when">{ago(timer.last_run, now.getTime())}</span>}
                </div>
                {status.message && <p className="oa-status-message">{status.message}</p>}
                {/* Off, moss reports no pass, so there is nothing to count. */}
                {status.state !== 'off' && <dl className="oa-run-counts">
                  <div><dt>Written</dt><dd>{status.files_written.toLocaleString()}</dd></div>
                  <div><dt>Removed</dt><dd>{status.files_removed.toLocaleString()}</dd></div>
                  <div data-tone={status.errors > 0 ? 'negative' : undefined}><dt>Errors</dt><dd>{status.errors.toLocaleString()}</dd></div>
                </dl>}
                {status.errors > 0 && <p className="oa-status-note">{count(status.errors, 'file')} failed. <Link to="/jobs">Jobs</Link> lists them.</p>}
              </>
            ) : (
              <p className="oa-status-message">{timerQ.isPending ? 'Loading…' : 'The export has not run yet.'}</p>
            )}
            <div className="oa-run-actions">
              <button type="button" className="btn" disabled={!enabled || rebuild.isPending} onClick={run}>
                {rebuild.isPending ? 'Starting…' : 'Rebuild Now'}
              </button>
              {!enabled && <span className="oa-run-hint">Turn the export on to run it.</span>}
            </div>
            {refused && <p className="kow-set-error" role="alert">{refused}</p>}
          </div>
        )}
      </Surface>
    </SettingsSection>
  )
}

/** The .strm export section of the Sharing tab. */
export function StrmExport() {
  const settingsQ = useSettings()
  // Without acquisition no file is on demand, and the export holds all files.
  const acquisition = useAcquisition()
  const saver = useSettingSaver()
  const ids = { dir: useId(), base: useId(), key: useId() }
  const items = settingsQ.data?.items
  const byKey = useMemo(() => new Map((items ?? []).map((s) => [s.key, s])), [items])

  if (settingsQ.isError) return <ErrorPanel error={settingsQ.error} title="Couldn't load the settings" onRetry={() => void settingsQ.refetch()} />
  if (!items) return <p className="oa-loading" role="status">Loading…</p>

  const get = (key: string) => byKey.get(key)
  const enabledSetting = get(STRM_KEYS.enabled)
  const enabled = text(enabledSetting) === 'true'
  const dir = text(get(STRM_KEYS.dir))
  const keyId = text(get(STRM_KEYS.key))
  const baseUrl = text(get(STRM_KEYS.baseUrl))
  const publicUrl = text(get(PUBLIC_URL_KEY))
  const files = text(get(STRM_KEYS.files)) || 'on_demand'
  const locked = (key: string) => saver.saving || get(key)?.writable === false

  return (
    <div className="set-stack">
      <SettingsSection title=".strm export" about="kownip writes a .strm file for each video into a folder. Add the folder as a library in the other app: each file holds a link that plays the video from kownip.">
        <div className="set-stack">
          <SettingsGroup>
            <OptionRow
              id={STRM_KEYS.enabled}
              name="Export"
              desc="Write a .strm file for each video into the folder."
              error={saver.errors[STRM_KEYS.enabled]}
              saved={saver.savedKey === STRM_KEYS.enabled}
            >
              <Switch label={enabled ? 'On' : 'Off'} checked={enabled} disabled={locked(STRM_KEYS.enabled)} onChange={(on) => saver.save(STRM_KEYS.enabled, on ? 'true' : 'false')} />
            </OptionRow>
            <OptionRow
              id={STRM_KEYS.dir}
              name="Folder"
              nameId={ids.dir}
              desc="A full path on the server, outside the libraries and the data folder. kownip only cleans a folder it made."
              required={!dir}
              error={saver.errors[STRM_KEYS.dir]}
              saved={saver.savedKey === STRM_KEYS.dir}
            >
              <TextSetting
                setting={get(STRM_KEYS.dir)}
                labelId={ids.dir}
                placeholder="/srv/kownip-strm"
                invalid={!!saver.errors[STRM_KEYS.dir]}
                disabled={locked(STRM_KEYS.dir)}
                onSave={(value) => saver.save(STRM_KEYS.dir, value)}
                onClear={() => saver.setError(STRM_KEYS.dir, undefined)}
              />
            </OptionRow>
            <AccessKeyRow
              settingKey={STRM_KEYS.key}
              keyId={keyId}
              nameId={ids.key}
              desc="The links open the library as this key's user. The export holds the libraries that user may see."
              revokedEffect="the export writes nothing"
              saver={saver}
              locked={locked(STRM_KEYS.key)}
            />
            <OptionRow
              id={STRM_KEYS.baseUrl}
              name="Base URL"
              nameId={ids.base}
              desc="The address the links use, such as http://kownip:8080 for an app on the same network. Empty uses the public URL."
              required={!baseUrl && !publicUrl}
              error={saver.errors[STRM_KEYS.baseUrl] ?? saver.errors[PUBLIC_URL_KEY]}
              saved={saver.savedKey === STRM_KEYS.baseUrl}
            >
              <TextSetting
                setting={get(STRM_KEYS.baseUrl)}
                labelId={ids.base}
                placeholder={publicUrl || 'No public URL set'}
                invalid={!!saver.errors[STRM_KEYS.baseUrl]}
                disabled={locked(STRM_KEYS.baseUrl)}
                onSave={(value) => saver.save(STRM_KEYS.baseUrl, value)}
                onClear={() => saver.setError(STRM_KEYS.baseUrl, undefined)}
              />
            </OptionRow>
            {acquisition && <OptionRow
              id={STRM_KEYS.files}
              name="Files"
              desc="On-demand files (Usenet, torrents) are not on disk, so other apps can't read them any other way. That is why they are the default."
              error={saver.errors[STRM_KEYS.files]}
              saved={saver.savedKey === STRM_KEYS.files}
            >
              <Segmented
                label="Files"
                options={['on_demand', 'all']}
                labels={{ on_demand: 'Only On-demand', all: 'All Files' }}
                value={files}
                disabled={locked(STRM_KEYS.files)}
                onChange={(value) => saver.save(STRM_KEYS.files, value)}
              />
            </OptionRow>}
          </SettingsGroup>
          <p className="oa-note">
            When the other app scans the folder, it reads each video {acquisition && 'from the provider '}through kownip to probe it and make
            thumbnails. A first scan of a large folder can take a long time.
          </p>
        </div>
      </SettingsSection>
      <LastRun enabled={enabled} />
    </div>
  )
}
