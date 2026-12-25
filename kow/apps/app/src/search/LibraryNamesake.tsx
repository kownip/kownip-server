import type { MouseEvent } from 'react'
import { Link } from 'react-router'
import type { SearchHit } from '@kow/shared'
import './LibraryNamesake.css'

/** Under a title that no library has: a library title without metadata has its name and year, so it may be the same one. */
export function LibraryNamesake({ hit, className = '', onOpen }: {
  hit: Pick<SearchHit, 'title' | 'library_namesake'>
  className?: string
  onOpen?: (e: MouseEvent) => void
}) {
  const copy = hit.library_namesake
  if (!copy) return null
  return (
    <p className={`sr-namesake ${className}`.trim()}>
      <span>{copy.library_name} has a title with this name and year.</span>{' '}
      <Link to={`/title/${copy.id}`} aria-label={`Open ${hit.title} in ${copy.library_name}`} onClick={onOpen}>Open</Link>
    </p>
  )
}
