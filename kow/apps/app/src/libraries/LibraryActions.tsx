import { ChevronIcon, DotsIcon, GearIcon, InfoIcon, LibraryIcon, Menu, PinIcon, ScanIcon, slideTo, useAuth, type MenuEntry } from '@kow/shared'
import { Link, useNavigate } from 'react-router'
import { loadAdmin } from '../adminChunk'
import type { Library } from './model'
import { useScanLibrary } from '../queries/libraries'

/** A library's ⋯ menu: what everyone can do, Pin included. `onInfo` opens the Get info drawer. `open` adds a button
    beside the menu that opens the library, for a row that has no other link to it. `manage` adds to the menu, for an
    admin, Scan library and Library settings (the library's edit drawer in System). */
export function LibraryActions({ lib, pinned, onPin, onInfo, open = false, manage = false }: { lib: Library; pinned: boolean; onPin: () => void; onInfo: () => void; open?: boolean; manage?: boolean }) {
  const navigate = useNavigate()
  const { state } = useAuth()
  const admin = manage && state.status === 'signedIn' && state.user.is_admin
  const scan = useScanLibrary()
  const items: MenuEntry[] = [
    { label: 'Open library', icon: <LibraryIcon />, onSelect: () => navigate(`/library/${lib.id}`) },
    { label: 'Get info', icon: <InfoIcon />, onSelect: onInfo },
    'separator',
    { label: pinned ? 'Unpin from Browse' : 'Pin to Browse', icon: <PinIcon />, onSelect: onPin, key: 'pin' },
    ...(admin ? ['separator' as const,
      { label: 'Scan library', icon: <ScanIcon />, disabled: scan.isPending, onSelect: () => scan.mutate(lib.id) },
      { label: 'Library settings', icon: <GearIcon />, onSelect: () => void slideTo(navigate, `/admin/library?edit=${encodeURIComponent(lib.id)}`, 'fade', loadAdmin) },
    ] : []),
  ]
  return (
    <span className="lb-actions">
      {open && <Link to={`/library/${lib.id}`} className="btn primary lb-open" aria-label={`Open ${lib.name}`}><span>Open</span><ChevronIcon /></Link>}
      <Menu label={`${lib.name} actions`} triggerLabel={`${lib.name} actions`} triggerClassName="icon-btn" alignStart={false} navigateOnArrows items={items}><DotsIcon /></Menu>
    </span>
  )
}
