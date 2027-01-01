// The Delete dialog of a title: a confirm with two ways to take it out of the library, and no switches. Delete takes the
// title and its files. Disable takes the title and leaves the files: its folder goes to the scan exclusions, or the next
// scan would add it again. A scan skips a new download in that folder too, so the dialog
// says so. The library's details list the disabled titles, each with Enable. Both close the dialog and the title at once; the title leaves the lists before moss answers, and
// comes back with a toast if moss refuses (dropTitle.ts).
// A title with no file on the disk cannot be disabled: a link to what streams on demand is nothing to keep.
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Spinner, useToast } from '@kow/shared'
import { TitleDialog } from './TitleDialog'
import { removeTitleNow } from './dropTitle'
import { isOnDemand, titleFilesQuery, type Removal, type TitleRef } from '../queries/titleAdmin'

/** `onDone` runs at once when the person chooses, before moss answers: close the dialog and the title. */
export function DeleteTitleDialog({ title, onClose, onDone }: { title: TitleRef; onClose: () => void; onDone: () => void }) {
  const client = useQueryClient()
  const toast = useToast()
  const files = useQuery(titleFilesQuery(title))
  const items = files.data?.items ?? []
  const links = items.filter(isOnDemand).length
  const empty = files.isSuccess && items.length === 0
  const onlyLinks = links > 0 && links === items.length
  const onDisk = !files.isPending && !empty && !onlyLinks // also when the files cannot be read
  const noun = title.kind === 'movie' ? 'movie' : 'series'

  const remove = (how: Removal) => {
    void removeTitleNow(client, title, how, toast)
    onDone()
  }

  const footer = (
    <>
      <button type="button" className="btn" onClick={onClose}>Cancel</button>
      {onDisk && <button type="button" className="btn" onClick={() => remove('disable')}>Disable</button>}
      <button type="button" className="btn danger" disabled={files.isPending} onClick={() => remove('delete')}>Delete</button>
    </>
  )
  return (
    <TitleDialog title={title.kind === 'movie' ? 'Delete Movie' : 'Delete Series'} description={`Take "${title.title}" out of the library?`} footer={footer} onClose={onClose}>
      <div className="tdf">
        <p className="tdf-note">"{title.title}" leaves the library, with its history and the watch history of every user.</p>
        {files.isPending && <Spinner />}
        {empty && <p className="tdf-note">It has no files.</p>}
        {onlyLinks && <p className="tdf-note">It streams on demand, so the library has only links to the video. They are deleted too. To watch it again, add it again.</p>}
        {onDisk && <>
          <p className="tdf-note"><strong>Delete</strong> also deletes the {noun} folder and its files from disk{links > 0 && ', and the links of what streams on demand'}. This cannot be undone.</p>
          <p className="tdf-note"><strong>Disable</strong> keeps the files. Scans skip the folder from now on, also for a new download. You can enable it again in the library's details.</p>
        </>}
      </div>
    </TitleDialog>
  )
}
