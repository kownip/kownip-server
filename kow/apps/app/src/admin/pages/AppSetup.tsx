import { useDiscovery, type OIDCClient } from '../api/queries/oidc'
import { CopyButton } from '../components/CopyButton'

function Value({ label, value }: { label: string; value: string | undefined }) {
  return (
    <div>
      <dt>{label}</dt>
      <dd>
        <code className="mono setup-v">{value ?? '…'}</code>
        {value && <CopyButton value={value} label={`Copy ${label.toLowerCase()}`} />}
      </dd>
    </div>
  )
}

/** The values the other app asks for. */
export function AppSetup({ client }: { client: OIDCClient }) {
  const discovery = useDiscovery(true)
  const issuer = discovery.data?.issuer
  const url = issuer ? `${issuer.replace(/\/+$/, '')}/.well-known/openid-configuration` : undefined
  return (
    <section className="drawer-section" aria-label="Setup Help">
      <h3>Setup Help</h3>
      <p className="drawer-note">Enter these values in the other app. Most apps need only the discovery URL, the client ID and the secret.</p>
      {discovery.isError && <p className="form-error" role="alert">Couldn't read the issuer from the server.</p>}
      <dl className="facts setup">
        <Value label="Issuer" value={issuer} />
        <Value label="Discovery URL" value={url} />
        <Value label="Client ID" value={client.id} />
      </dl>
      <p className="drawer-note">The other app must send people back to one of the redirect addresses above. The address must match exactly.</p>
    </section>
  )
}
