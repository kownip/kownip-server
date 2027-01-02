// The Back button that floats at the top left in the phone layout, shared by the client and the admin portal. There is no top
// bar: Search and More, with the account, are in the bottom bar.
import type { ReactNode } from 'react'
import { BackIcon } from '../icons/BackIcon'
import './PhoneTopBar.css'

/** The floating Back button; nothing on a page without `onBack`. `hidden` tucks it away while the page scrolls down; it stays
    while it has focus. `actions` float at the other side. */
export function PhoneTopBar({ hidden, onBack, backLabel = 'Back', actions }: { hidden: boolean; onBack?: () => void; backLabel?: string; actions?: ReactNode }) {
  if (!onBack) return null
  return (
    <header className="ph-bar" data-hidden={hidden || undefined}>
      <button type="button" className="account-btn ph-back" data-material="control" aria-label={backLabel} onClick={onBack}><BackIcon /></button>
      {actions && <span className="ph-bar-end">{actions}</span>}
    </header>
  )
}
