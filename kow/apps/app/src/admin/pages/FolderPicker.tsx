import { useEffect, useState } from 'react'
import { ApiError, FolderIcon, describeError } from '@kow/shared'
import { useDirectories } from '../api/queries/libraries'

function messageFor(error: unknown): string {
  if (error instanceof ApiError) {
    switch (error.code) {
      case 'permission_denied':
        return 'Kownip cannot read that folder.'
      case 'path_not_found':
        return 'That folder does not exist.'
      default:
        return describeError(error, '').message
    }
  }
  return describeError(error, '').message
}

interface FolderPickerProps {
  /** Called with the typed folder once moss confirms it exists, or undefined while it does not. The text box is
      the choice: whatever it holds is the folder. */
  onChange?: (path: string | undefined) => void
  /** Import wants an explicit pick, because choosing starts a scan of the folder's contents. */
  onPick?: (path: string) => void
  pickLabel?: string
  /** The folder to open first, such as the server's media folder. Omitted means `/`. When moss cannot open it,
      the picker opens `/` and says why. */
  start?: string
}

const clean = (p: string) => p.trim().replace(/\/+$/, '') || '/'

/** Browse the moss server's folders one level at a time. The box at the top is the path itself: click through
    folders and it follows, or type a path and the list follows. `..` goes to the parent folder; Back returns to
    the folder viewed before, for people who do not think in parent folders. */
export function FolderPicker({ onChange, onPick, pickLabel, start }: FolderPickerProps) {
  const first = start ? clean(start) : '/'
  const [path, setPath] = useState(first)
  const [history, setHistory] = useState<string[]>([])
  const [typed, setTyped] = useState(first)
  const [startFailed, setStartFailed] = useState(false)
  const listing = useDirectories(path)

  // The start folder can be gone (a volume that is not mounted). Open `/` instead, but only while the person has
  // not moved yet, so a folder they open later keeps its own error. Set during render, as React advises, so the
  // error never shows.
  if (!startFailed && first !== '/' && path === first && history.length === 0 && listing.isError) {
    setStartFailed(true)
    setPath('/')
    setTyped('/')
  }

  const open = (to: string) => {
    if (to === path) return
    setHistory((h) => [...h, path])
    setPath(to)
    setTyped(to)
  }
  const back = () => {
    const previous = history[history.length - 1]
    if (previous === undefined) return
    setHistory((h) => h.slice(0, -1))
    setPath(previous)
    setTyped(previous)
  }

  // Typing moves the list once the person pauses, so half a path is not looked up.
  useEffect(() => {
    const wanted = clean(typed)
    if (!wanted.startsWith('/') || wanted === path) return
    const t = setTimeout(() => {
      setHistory((h) => [...h, path])
      setPath(wanted)
    }, 350)
    return () => clearTimeout(t)
  }, [typed, path])

  // The folder in effect is the one the box names and moss has confirmed.
  const confirmed = listing.data && clean(typed) === path ? listing.data.path : undefined
  useEffect(() => { onChange?.(confirmed) }, [confirmed, onChange])

  return (
    <div className="folder-picker">
      <div className="folder-here">
        <button className="btn" type="button" disabled={history.length === 0} onClick={back}>
          ← Back
        </button>
        <input
          className="folder-path-input"
          value={typed}
          onChange={(e) => setTyped(e.target.value)}
          aria-label="Folder"
          placeholder="/mnt/media"
          autoComplete="off"
          spellCheck={false}
        />
      </div>
      {startFailed && path === '/' && (
        <p className="drawer-note">Kownip cannot open the media folder {first}. Showing / instead.</p>
      )}
      {listing.isError && <p className="form-error" role="alert">{messageFor(listing.error)}</p>}
      {listing.data && (
        <ul className="folder-list" aria-label="Folders">
          {listing.data.parent != null && (
            <li>
              <button className="folder-entry up" type="button" aria-label="Parent Folder" onClick={() => open(listing.data.parent as string)}>
                <span className="folder-dots" aria-hidden="true">..</span>
              </button>
            </li>
          )}
          {listing.data.entries.map((e) => (
            <li key={e.path}>
              <button className="folder-entry" type="button" onClick={() => open(e.path)}>
                <FolderIcon className="folder-glyph" width={18} height={18} />
                <span>{e.name}</span>
              </button>
            </li>
          ))}
          {listing.data.entries.length === 0 && <li className="drawer-note">No folders in here.</li>}
        </ul>
      )}
      {listing.isPending && (
        // Placeholder rows instead of a word: they only fade in if the listing is slow, so a quick folder opens without a flash.
        <ul className="folder-list folder-skeleton" aria-busy="true" aria-label="Loading Folders">
          {[62, 44, 54, 38].map((w) => (
            <li key={w}><span style={{ width: `${w}%` }} /></li>
          ))}
        </ul>
      )}
      {listing.data?.truncated && <p className="drawer-note">Only the first folders are listed. Type a path to go deeper.</p>}
      {onPick && pickLabel && (
        <div className="edit-actions">
          <button className="btn primary" type="button" disabled={!confirmed} onClick={() => confirmed && onPick(confirmed)}>
            {pickLabel}
          </button>
        </div>
      )}
    </div>
  )
}
