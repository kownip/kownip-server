import { useState, type ReactNode } from 'react'
import { copyText, DownloadIcon, describeError, getConfig, Segmented, SettingsGroup, SettingsRow, SettingsSection, useToast } from '@kow/shared'
import { useLogStatus } from '../api/queries/logs'
import { usePatchSettings, useSettings, type SettingsPatch } from '../api/queries/settings'
import { Link } from '../router'
import { clock } from '../dates'
import './SettingsDeveloper.css'

/** The API and Diagnostics tabs of Settings, for the person who runs the server: the way to its API reference, and what
    helps when something goes wrong. */

function Row({ name, desc, meta, children }: { name: string; desc: string; meta?: string; children?: ReactNode }) {
  return <SettingsRow name={name} desc={desc} meta={meta && <code>{meta}</code>}>{children}</SettingsRow>
}

/** moss serves its own OpenAPI document (admin sign-in required), so KOW only links to it. The links use `apiBase`
    as requests do. The `download` attribute does nothing when moss is on another origin: the browser then opens the file. */
function ApiRows() {
  const toast = useToast()
  const links = { yaml: `${getConfig().apiBase}/openapi.yaml`, json: `${getConfig().apiBase}/openapi.json` }
  const copy = async () => {
    const ok = await copyText(new URL(links.yaml, window.location.href).href)
    toast(ok ? 'Link copied' : "Can't copy on this page.")
  }
  return (
    <Row name="OpenAPI specification" desc="Download the spec to generate a client or import it into another tool." meta="GET /openapi.yaml · /openapi.json">
      <a className="btn" href={links.yaml} download><DownloadIcon /> YAML</a>
      <a className="btn" href={links.json} download><DownloadIcon /> JSON</a>
      <button type="button" className="btn text" onClick={() => void copy()}>Copy link</button>
    </Row>
  )
}

const LOG_KEY = 'KOWNIP_SERVER_LOG_LEVEL'
const cap = (word: string) => word.charAt(0).toUpperCase() + word.slice(1)

/** The log level is moss's own setting (`KOWNIP_SERVER_LOG_LEVEL`); this is a shortcut to it for when you are chasing a problem. */
function DiagnosticsRows() {
  const settingsQ = useSettings()
  const patch = usePatchSettings()
  const [error, setError] = useState<string>()
  const setting = settingsQ.data?.items.find((s) => s.key === LOG_KEY)
  const options = setting?.options ?? ['debug', 'info', 'warn', 'error']
  const value = String(setting?.value ?? setting?.default ?? 'info')
  return (
    <Row name="Log level" desc="How much kownip writes to its log. Debug is detailed and noisy; go back to Info when you are done.">
      {setting && !setting.writable && <span className="dev-needs">kownip does not allow changing this here.</span>}
      {error && <span className="dev-error" role="alert">{error}</span>}
      <Segmented
        label="Log level"
        options={options.map(cap)}
        value={cap(value)}
        disabled={!setting?.writable || patch.isPending}
        onChange={(label) => {
          setError(undefined)
          // The choices are moss's own `options`.
          patch.mutate({ [LOG_KEY]: label.toLowerCase() as SettingsPatch[typeof LOG_KEY] }, { onError: (err) => setError(`Couldn't change the log level. ${describeError(err, '').message}`) })
        }}
      />
    </Row>
  )
}

const DEBUG_KEY = 'KOWNIP_LOGS_DEBUG_UNTIL'

/** Debug logging for a while: moss stores debug lines until the time is up, then goes back by itself. */
function DebugRows() {
  const status = useLogStatus()
  const patch = usePatchSettings()
  const [error, setError] = useState<string>()
  const until = status.data?.debug_until
  const change = (value: string | null) => {
    setError(undefined)
    patch.mutate({ [DEBUG_KEY]: value }, {
      onSuccess: () => void status.refetch(),
      onError: (err) => setError(`Couldn't change debug logging. ${describeError(err, '').message}`),
    })
  }
  return (
    <>
      <Row
        name="Debug logging"
        desc="Stores debug lines for a limited time, to find a problem. It stops by itself when the time is up."
        meta={until ? `On until ${clock(until)}` : 'Off'}
      >
        {error && <span className="dev-error" role="alert">{error}</span>}
        {until ? (
          <button type="button" className="btn" disabled={patch.isPending} onClick={() => change(null)}>Stop</button>
        ) : (
          <>
            <button type="button" className="btn" disabled={patch.isPending} onClick={() => change('1h')}>For 1 hour</button>
            <button type="button" className="btn" disabled={patch.isPending} onClick={() => change('24h')}>For 24 hours</button>
          </>
        )}
      </Row>
      <Row name="Server log" desc="Read the log, find a request by its id, and download the log files.">
        <Link className="btn" to="/logs">Open Logs</Link>
        <Link className="btn" to="/settings?area=logs">Log settings</Link>
      </Row>
    </>
  )
}

/** The API tab of Settings: kownip serves its own API reference. */
export function ApiPanel() {
  return (
    <SettingsSection className="dev-section" title="API" about="kownip serves its own API reference, so it always matches the version that is running.">
      <SettingsGroup><ApiRows /></SettingsGroup>
    </SettingsSection>
  )
}

/** The Diagnostics tab of Settings: the log level and debug logging, for finding out what went wrong. */
export function DiagnosticsPanel() {
  return (
    <SettingsSection className="dev-section" title="Diagnostics" about="Help for finding out what went wrong.">
      <SettingsGroup><DiagnosticsRows /><DebugRows /></SettingsGroup>
    </SettingsSection>
  )
}
