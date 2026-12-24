import { useState, type ReactNode } from 'react'
import { useAuth } from '../api/auth'
import { BrowseIcon } from '../icons/BrowseIcon'
import { RequestsIcon } from '../icons/RequestsIcon'
import { SearchIcon } from '../icons/SearchIcon'
import { SettingsIcon } from '../icons/SettingsIcon'
import { SignOutIcon } from '../icons/SignOutIcon'
import { UserIcon } from '../icons/UserIcon'
import { ConfirmDialog } from './ConfirmDialog'

/** The account menu's items, so every header names and draws them the same. The menu has these groups: Search, Browse
    and My requests (only with acquisition); Preferences; System (admin only); Sign out. The app's side rail names and
    draws My requests the same. Change password lives on the user preferences page. */
export const ACCOUNT_ITEMS = {
  search: { label: 'Search', icon: <SearchIcon />, to: '/search' },
  browse: { label: 'Browse', icon: <BrowseIcon />, to: '/library' },
  requests: { label: 'My requests', icon: <RequestsIcon />, to: '/requests' },
  preferences: { label: 'Preferences', icon: <UserIcon />, to: '/preferences' },
  settings: { label: 'System', icon: <SettingsIcon /> },
  signOut: { label: 'Sign out', icon: <SignOutIcon /> },
} as const

/** Sign out for a menu entry or a More row. `signOut` asks first: render `dialog` beside the entry. While moss ends the session the
    entry and the dialog are disabled and read "Signing out…". `label` is the text to show; `busy` disables the entry. */
export function useSignOut(): { busy: boolean; label: string; signOut: () => void; dialog: ReactNode } {
  const auth = useAuth()
  const [asking, setAsking] = useState(false)
  const [busy, setBusy] = useState(false)
  const leave = () => {
    if (busy) return
    setBusy(true)
    // The session is dropped here even when the call fails (AuthProvider), so a failure needs no message.
    void auth.signOut().catch(() => undefined).finally(() => { setBusy(false); setAsking(false) })
  }
  const dialog = asking && (
    <ConfirmDialog layer="page" title="Sign out?" confirmLabel="Sign out" pending={busy} pendingLabel="Signing out…" onConfirm={leave} onCancel={() => setAsking(false)}>
      You must sign in again to use kownip on this device.
    </ConfirmDialog>
  )
  return { busy, label: busy ? 'Signing out…' : ACCOUNT_ITEMS.signOut.label, signOut: () => setAsking(true), dialog }
}
