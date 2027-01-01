import { useQuery } from '@tanstack/react-query'
import { serverInfoQuery } from '@kow/shared'
import './Attributions.css'

/** The licence lines of the outside data the server uses now, for example the IntroDB line while IntroDB is on. moss
    decides which lines apply; nothing shows when there are none. */
export function Attributions({ className }: { className?: string }) {
  const lines = useQuery(serverInfoQuery()).data?.attributions ?? []
  if (lines.length === 0) return null
  return (
    <ul className={['attributions', className].filter(Boolean).join(' ')} aria-label="Data Licences">
      {lines.map((line) => <li key={line}>{line}</li>)}
    </ul>
  )
}
