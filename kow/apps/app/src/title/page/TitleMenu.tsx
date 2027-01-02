// The "…" of a title and of an episode. It is there twice with the same entries: at the end of the large buttons, and in the bar at the top.
import { useContext, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { DotsIcon, Menu, type MenuEntry } from '@kow/shared'
import { PageActions } from '../titleFrame'

export function TitleMenu({ items, label = 'More Actions', bar = false }: { items: MenuEntry[]; label?: string; bar?: boolean }) {
  if (items.length === 0) return null
  return (
    <Menu label={label} triggerLabel={label} items={items} triggerMaterial="control" triggerClassName={bar ? 'icon-btn drawer-float-x' : 'btn hero-btn hero-icon'}>
      <DotsIcon />
    </Menu>
  )
}

/** Draws in the bar at the top of the sheet or the page that the title is in. */
export function InPageBar({ children }: { children: ReactNode }) {
  const slot = useContext(PageActions)
  return slot && createPortal(children, slot)
}
