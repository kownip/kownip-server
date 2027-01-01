// The Library tab at phone width: a grouped inset list. With more than one server it lists the servers first; a server
// opens its libraries. With one server it lists the libraries at once.
import { Link } from 'react-router'
import { EmptyState, DotsIcon, InfoIcon, Menu, MovieIcon, PinIcon, SeriesIcon, ServerIcon, Surface, type MenuEntry } from '@kow/shared'
import { byName, countText, scopePath, serverOf, type Library, type Server } from './model'
import './PhoneLibraries.css'

export interface PhoneLibrariesProps {
  servers: Server[]
  libs: Library[]
  /** The server the person opened (from `?scope=`), when there are several. */
  serverId?: string
  isPinned: (id: string) => boolean
  onPin: (id: string) => void
  onInfo: (lib: Library, server: Server) => void
}

/** One library: its type icon, name and count (a tap opens it); the trailing … holds Get info and Pin. */
function LibraryRow({ lib, server, pinned, onPin, onInfo }: { lib: Library; server: Server; pinned: boolean; onPin: () => void; onInfo: () => void }) {
  const items: MenuEntry[] = [
    { label: 'Get Info', icon: <InfoIcon />, onSelect: onInfo },
    'separator',
    { label: pinned ? 'Unpin From Browse' : 'Pin to Browse', icon: <PinIcon />, onSelect: onPin },
  ]
  return (
    <li className="plb-item">
      <Link to={`/library/${lib.id}`} className="plb-row" data-server={server.id}>
        <span className="plb-icon" aria-hidden="true">{lib.kind === 'movies' ? <MovieIcon /> : <SeriesIcon />}</span>
        <span className="plb-text"><b>{lib.name}</b><span>{countText(lib)}</span></span>
        {pinned && <PinIcon className="plb-pinned" aria-label="Pinned" role="img" />}
      </Link>
      <Menu label={`${lib.name} actions`} triggerLabel={`${lib.name} actions`} triggerClassName="icon-btn plb-more" alignStart={false} items={items}><DotsIcon /></Menu>
    </li>
  )
}

export function PhoneLibraries({ servers, libs, serverId, isPinned, onPin, onInfo }: PhoneLibrariesProps) {
  const picked = servers.find((s) => s.id === serverId)
  // Several servers and none picked: the servers come first.
  if (servers.length > 1 && !picked) {
    return (
      <div className="plb">
        <h1 className="plb-title">Library</h1>
        <section className="plb-group" aria-label="Servers">
          <h2 className="plb-head">Servers</h2>
          <Surface as="ul" variant="panel" className="plb-list">
            {servers.map((s) => {
              const n = libs.filter(() => serverOf() === s.id).length
              return (
                <li key={s.id} className="plb-item">
                  <Link to={scopePath(s.id)} className="plb-row">
                    <span className="plb-icon" aria-hidden="true"><ServerIcon /></span>
                    <span className="plb-text"><b>{s.name}</b><span>{[s.online ? `${n} ${n === 1 ? 'library' : 'libraries'}` : 'Offline', s.host].join(' · ')}</span></span>
                  </Link>
                </li>
              )
            })}
          </Surface>
        </section>
      </div>
    )
  }
  const server = picked ?? servers[0]!
  const mine = libs.filter(() => serverOf() === server.id).sort(byName)
  return (
    <div className="plb">
      <h1 className="plb-title">{picked && servers.length > 1 ? server.name : 'Library'}</h1>
      <section className="plb-group" aria-label={`Libraries on ${server.name}`}>
        <h2 className="plb-head">{server.name}<span className="plb-host">{server.host}</span></h2>
        {mine.length === 0 ? <EmptyState>No libraries yet.</EmptyState> : (
          <Surface as="ul" variant="panel" className="plb-list">
            {mine.map((lib) => <LibraryRow key={lib.id} lib={lib} server={server} pinned={isPinned(lib.id)} onPin={() => onPin(lib.id)} onInfo={() => onInfo(lib, server)} />)}
          </Surface>
        )}
      </section>
    </div>
  )
}
