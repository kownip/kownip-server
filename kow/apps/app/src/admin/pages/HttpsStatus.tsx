import { ErrorPanel, SettingsGroup, SettingsRow } from '@kow/shared'
import { useServerTls } from '../api/queries/settings'
import { when } from '../dates'

/** What the running server does with HTTPS, as kownip reports it. A changed HTTPS setting shows here after the restart. */
export function HttpsStatus() {
  const tlsQ = useServerTls()
  const tls = tlsQ.data
  if (tlsQ.isError && !tls) return <ErrorPanel error={tlsQ.error} title="Couldn't load the HTTPS status" onRetry={() => void tlsQ.refetch()} />
  const now = new Date()
  const cert = tls?.certificate
  return (
    <SettingsGroup label="HTTPS status">
      <SettingsRow
        name="Status"
        badge={tls && <span className={`pill ${tls.enabled ? 'positive' : 'neutral'}`}>{tls.enabled ? 'On' : 'Off'}</span>}
        desc={tls && (tls.enabled
          ? `kownip serves HTTPS and HTTP/2 on port ${tls.port ?? ''}. The HTTP port stays on.`
          : 'kownip serves plain HTTP only. To turn HTTPS on, set the port and both files below, then restart kownip.')}
        error={tls?.load_error && `The certificate files cannot be used: ${tls.load_error.replace(/\.$/, '')}.${cert ? ' kownip keeps using the earlier certificate.' : ''}`}
      />
      {cert && (
        <SettingsRow
          name="Certificate"
          desc={cert.subject || 'No subject'}
          meta={(
            <>
              <span>For {cert.names.length > 0 ? cert.names.join(', ') : 'no names'}</span>
              <span>Expires {when(cert.expires_at, now)}</span>
              <span>Loaded {when(cert.loaded_at, now)}</span>
            </>
          )}
        />
      )}
    </SettingsGroup>
  )
}
