import type { ReactNode } from 'react'
import { ChevronIcon } from '../icons/ChevronIcon'
import { Avatar } from './Avatar'
import { Surface } from './Surface'
import './MoreList.css'

/** One row of a More list. `navigates` (it opens a page) ends it in a chevron; `tone="danger"` is Sign Out. */
export interface MoreItem {
  key: string
  label: string
  icon: ReactNode
  navigates?: boolean
  tone?: 'danger'
  /** The row cannot be chosen (it is busy). */
  disabled?: boolean
  onSelect: () => void
}

export interface MoreGroupData {
  /** The group's name: a small heading over the list, and the region's name. */
  label: string
  /** Leave the heading out (the name still names the region). Sign Out's group has none. */
  hideLabel?: boolean
  items: MoreItem[]
}

/** The phone's More screen title and its column. Both the client (`#/more`) and the admin portal use it. */
export function MoreScreen({ title = 'More', children }: { title?: string; children: ReactNode }) {
  return (
    <div className="kow-more">
      <h1 className="kow-more-title">{title}</h1>
      {children}
    </div>
  )
}

/** The card at the top of More: the avatar, the name, then a line (username, role) and an optional quiet line (the server). */
export function ProfileCard({ name, line, note }: { name: string; line?: string; note?: string }) {
  return (
    <Surface variant="panel" className="kow-more-profile" aria-label="Signed in As">
      <span className="kow-more-avatar"><Avatar name={name} /></span>
      <span className="kow-more-who">
        <b>{name}</b>
        {line && <span>{line}</span>}
        {note && <span className="kow-more-note">{note}</span>}
      </span>
    </Surface>
  )
}

/** A grouped inset list: a heading, then rows with an icon, a label and a chevron, divided by hairlines. A row's `data-key` is
    its item's key, so a caller can focus the row that the person came back to. */
export function MoreGroup({ group }: { group: MoreGroupData }) {
  return (
    <section className="kow-more-group" aria-label={group.label}>
      {!group.hideLabel && <h2 className="kow-more-head">{group.label}</h2>}
      <Surface as="ul" variant="panel" className="kow-more-list">
        {group.items.map((item) => (
          <li key={item.key}>
            <button type="button" className="kow-more-row" data-key={item.key} data-tone={item.tone} disabled={item.disabled} onClick={item.onSelect}>
              <span className="kow-more-icon" aria-hidden="true">{item.icon}</span>
              <span className="kow-more-label">{item.label}</span>
              {item.navigates && <ChevronIcon className="kow-more-chevron" />}
            </button>
          </li>
        ))}
      </Surface>
    </section>
  )
}
