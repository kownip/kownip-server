import { ConfirmDialog } from '@kow/shared'
import { CopyButton } from '../components/CopyButton'

/** The secret of an app, shown once. It lives only in the state of whoever opened this dialog: closing forgets it. */
export function AppSecret({ clientId, secret, layer, onClose }: { clientId: string; secret: string; layer: 'drawer' | 'page'; onClose: () => void }) {
  return (
    <ConfirmDialog
      layer={layer}
      title="Copy the Secret"
      confirmLabel="Close"
      hideConfirm
      cancelLabel="Close"
      onConfirm={onClose}
      onCancel={onClose}
    >
      <div className="app-secret">
        <p><strong>Copy the secret now. kownip shows it only once.</strong></p>
        <div className="app-secret-row">
          <span className="app-secret-k">Client ID</span>
          <code className="mono app-secret-v" aria-label="Client ID">{clientId}</code>
          <CopyButton value={clientId} label="Copy Client ID" />
        </div>
        <div className="app-secret-row">
          <span className="app-secret-k">Secret</span>
          <code className="mono app-secret-v" aria-label="Secret">{secret}</code>
          <CopyButton value={secret} label="Copy Secret" />
        </div>
      </div>
    </ConfirmDialog>
  )
}
