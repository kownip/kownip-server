import { useState } from 'react'
import { CloseIcon, Preview } from '@kow/shared'
import type { Shot } from './draft'
import './BugReports.css'

/** Images in a row; one opens large. With `onRemove` each has a button that takes it out. */
export function Shots({ shots, onRemove }: { shots: Shot[]; onRemove?: (key: string) => void }) {
  const [open, setOpen] = useState<string>()
  const at = shots.findIndex((shot) => shot.key === open)
  const large = shots[at]
  if (shots.length === 0) return null
  return (
    <>
      <ul className="bug-shots" aria-label="Images">
        {shots.map((shot, n) => (
          <li key={shot.key} data-busy={shot.name ? undefined : ''}>
            <button type="button" className="bug-shot" aria-label={`Open image ${n + 1}`} onClick={() => setOpen(shot.key)}>
              <img src={shot.url} alt="" loading="lazy" decoding="async" />
            </button>
            {!shot.name && (
              <span className="bug-shot-bar" role="progressbar" aria-label={`Image ${n + 1} is being saved`} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round((shot.progress ?? 0) * 100)}>
                <i style={{ scale: `${shot.progress ?? 0} 1` }} />
              </span>
            )}
            {onRemove && (
              <button type="button" className="bug-shot-x" data-material="menu" aria-label={`Remove image ${n + 1}`} onClick={() => onRemove(shot.key)}>
                <CloseIcon />
              </button>
            )}
          </li>
        ))}
      </ul>
      {large && (
        <Preview
          title={shots.length > 1 ? `Image ${at + 1} of ${shots.length}` : 'Image'}
          className="bug-large"
          onClose={() => setOpen(undefined)}
          actions={<a className="btn" href={large.url} target="_blank" rel="noreferrer">Full size</a>}
        >
          <img src={large.url} alt={`Screenshot ${at + 1}`} />
        </Preview>
      )}
    </>
  )
}
