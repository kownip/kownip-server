import { useState, type ReactNode } from 'react'
import { useAuth } from '../api/auth'
import { BrowseIcon } from '../icons/BrowseIcon'
import { InfoIcon } from '../icons/InfoIcon'
import { RequestsIcon } from '../icons/RequestsIcon'
import { SearchIcon } from '../icons/SearchIcon'
import { SettingsIcon } from '../icons/SettingsIcon'
import { SignOutIcon } from '../icons/SignOutIcon'
import { TvIcon } from '../icons/TvIcon'
import { UserIcon } from '../icons/UserIcon'
import { ConfirmDialog } from './ConfirmDialog'

/** The account menu's items, so every header names and draws them the same. The menu has these groups: Search, Browse
    and My Requests (only with acquisition); Preferences; Server Settings (admin only); Sign Out. The app's side rail names and
    draws My Requests the same. Sign in a Device and About are on the phone's More. Change password lives on the user preferences page. */
export const ACCOUNT_ITEMS = {
  search: { label: 'Search', icon: <SearchIcon />, to: '/search' },
  browse: { label: 'Browse', icon: <BrowseIcon />, to: '/library' },
  requests: { label: 'My Requests', icon: <RequestsIcon />, to: '/requests' },
  device: { label: 'Sign in a Device', icon: <TvIcon />, to: '/device' },
  preferences: { label: 'Preferences', icon: <UserIcon />, to: '/preferences' },
  settings: { label: 'Server Settings', icon: <SettingsIcon /> },
  about: { label: 'About', icon: <InfoIcon />, to: '/about' },
  signOut: { label: 'Sign Out', icon: <SignOutIcon /> },
} as const

/** Sign Out for a menu entry or a More row. `signOut` asks first: render `dialog` beside the entry. While moss ends the session the
    entry and the dialog are disabled and read "Signing Out…". `label` is the text to show; `busy` disables the entry. */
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
    <ConfirmDialog layer="page" title="Sign Out?" confirmLabel="Sign Out" pending={busy} pendingLabel="Signing Out…" onConfirm={leave} onCancel={() => setAsking(false)}>
      You must sign in again to use kownip on this device.
    </ConfirmDialog>
  )
  return { busy, label: busy ? 'Signing Out…' : ACCOUNT_ITEMS.signOut.label, signOut: () => setAsking(true), dialog }
}
