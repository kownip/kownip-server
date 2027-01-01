import { Drawer } from '@kow/shared'
import { agoText, countText, type Library, type Server } from './model'

/** The Get info drawer: what a person can know about a library. */
export function LibraryInfo({ lib, server, onClose }: { lib: Library; server: Server; onClose: () => void }) {
  const rows: [string, string][] = [
    ['Server', server.name],
    ['Type', lib.kind === 'movies' ? 'Movies' : 'Shows'],
    ['Titles', countText(lib)],
    ['Last Scan', agoText(lib.last_scan_at) ?? 'Never'],
  ]
  return (
    <Drawer title={lib.name} onClose={onClose}>
      <dl className="lb-facts">{rows.map(([k, v]) => <div key={k}><dt>{k}</dt><dd>{v}</dd></div>)}</dl>
    </Drawer>
  )
}
