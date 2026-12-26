import { Surface } from '@kow/shared'
import { useTranscodeHardware, type TranscodeBackend } from '../api/queries/settings'
import { usableBackends } from './hardwareModel'

const REASON: Record<string, string> = {
  encoder_missing: 'ffmpeg has no encoder for it',
  device_missing: 'no device found',
  permission_denied: 'no permission to use the device',
  driver_error: 'the driver refused the test encode',
  session_limit: 'the device is out of sessions',
  grid_failed: 'its segments do not line up',
  no_backend: 'kownip has no encoder for this GPU',
  timeout: 'the test encode timed out',
  unknown: 'failed for an unknown reason',
}

function Row({ backend, active }: { backend: TranscodeBackend; active: boolean }) {
  const ok = backend.usable
  return (
    <li className="hw-row" data-usable={ok}>
      <div className="hw-main">
        <span className="hw-name">{backend.name === 'gpu' ? 'GPU' : backend.name}</span>
        {backend.device && <span className="hw-facts">{backend.device}</span>}
        {active && <span className="pill positive">In use</span>}
        {backend.experimental && <span className="pill warning" title="The project has not verified this backend on real hardware.">Experimental</span>}
      </div>
      {ok ? (
        <span className="hw-facts">
          {backend.codecs.join(', ')} · {backend.speed.toFixed(1)}× realtime · first segment {backend.first_segment.toFixed(1)} s
        </span>
      ) : (
        <span className="hw-facts hw-bad">
          {REASON[backend.reason ?? ''] ?? backend.reason ?? 'not usable'}
          {backend.detail && <code title={backend.detail}>{backend.detail}</code>}
        </span>
      )}
    </li>
  )
}

/** What vod's probe found about this machine, with a suggestion on what to do about it. */
export function HardwareReport({ watching }: { watching: boolean }) {
  const q = useTranscodeHardware(true, watching)
  const body = q.data

  let note: string | undefined
  if (q.isPending) note = 'Checking this machine…'
  else if (q.isError || !body) note = "Couldn't read the encoder report from kownip."
  else if (body.waiting) note = "kownip is still waiting for ffmpeg, so it can't convert video yet. It keeps trying by itself."
  else if (!body.enabled) note = 'Transcoding is off, so there is nothing to probe.'
  else if (body.backends.length === 0) note = 'Probing this machine. This takes a few seconds after kownip starts.'

  const found = usableBackends(body?.backends)
  const testing = body?.testing ?? []
  return (
    <Surface variant="panel" className="hw-report" aria-label="Encoders found">
      <div className="hw-head">
        <h4>Encoders Found</h4>
      </div>
      {note ? <p className="hw-note" role="status">{note}</p> : (
        <>
          <p className="hw-note">
            {found.length === 0
              ? testing.length === 0 && 'No hardware encoder is usable on this machine.'
              : `${found.length === 1 ? 'One hardware encoder is' : `${found.length} hardware encoders are`} usable on this machine: ${found.map((b) => b.name).join(', ')}.`}
            {' '}{body?.active ? `New streams encode with ${body.active}.` : 'New streams encode in software.'}
          </p>
          {testing.length > 0 && <p className="hw-note" role="status">Still testing {testing.join(', ')}. The test waits while kownip converts a video.</p>}
          <ul className="hw-rows" aria-label="Encoders tried">
            {body?.backends.map((b) => <Row key={`${b.name} ${b.device ?? ''}`} backend={b} active={b.name === body.active && (b.name === 'software' || found.includes(b))} />)}
          </ul>
        </>
      )}
    </Surface>
  )
}
