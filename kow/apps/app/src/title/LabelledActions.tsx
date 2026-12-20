// The phone's action rows, shared by the title header and the episode sheet (as Plex): the Play row, then round icon
// actions in equal columns, each with a short muted label under it.
import type { ReactNode } from 'react'
import { Menu, useStateChange, type MenuEntry } from '@kow/shared'
import './LabelledActions.css'

/** The main row: Play or Resume across the width. */
export function PlayRow({ children }: { children: ReactNode }) {
  return <div className="la-play">{children}</div>
}

/** Inside Resume, after its label: a short bar of how far in the viewer is (`share`, 0 to 1), then the time left. */
export function PlayLeft({ share, left }: { share: number; left: string }) {
  return <span className="la-left"><i className="la-bar"><i style={{ width: `${Math.min(1, Math.max(0, share)) * 100}%` }} /></i>{left}</span>
}

/** The icon row: equal columns across the width. */
export function ActionRow({ label, children }: { label: string; children: ReactNode }) {
  return <div className="la-row" role="group" aria-label={label}>{children}</div>
}

/** A round action with its label under it. `name` is the full accessible name when the label is short. */
export function LabelledAction({ label, name, icon, pressed, busy, onClick }: { label: string; name?: string; icon: ReactNode; pressed?: boolean; /** Its work is running: dimmed, and it cannot be pressed again. */ busy?: boolean; onClick: () => void }) {
  const button = useStateChange<HTMLButtonElement>(pressed)
  return (
    <button ref={button} type="button" className="la-act" aria-label={name ?? label} aria-pressed={pressed} aria-busy={busy || undefined} disabled={busy} onClick={onClick}>
      <span className="la-disc" data-material="control" data-state-icon>{icon}</span>
      <span className="la-label" aria-hidden="true" data-state-text>{label}</span>
    </button>
  )
}

/** A round action that opens a menu (Subtitles, Audio, More). */
export function LabelledMenu({ label, menuLabel, triggerLabel, icon, items, selection }: { label: string; menuLabel?: string; triggerLabel?: string; icon: ReactNode; items: MenuEntry[]; selection?: 'single' }) {
  return (
    <Menu label={menuLabel ?? label} selection={selection} items={items} triggerClassName="la-act" triggerLabel={triggerLabel ?? label}>
      <span className="la-disc" data-material="control">{icon}</span>
      <span className="la-label" aria-hidden="true">{label}</span>
    </Menu>
  )
}
