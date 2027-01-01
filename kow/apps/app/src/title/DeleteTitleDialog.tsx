// The Delete dialog of a title: a plain confirm. Delete the files too, or keep them and add the folder to the scan
// exclusions. A movie has no other delete, so its files go by default; a series keeps them by default. Nothing removes a
// scan exclusion, and a scan skips a new download in an excluded folder too, so a movie is not excluded by default: a
// later request for it must show up. Delete closes the dialog and the title at once; the title leaves the lists before moss answers, and comes
// back with a toast if moss refuses (dropTitle.ts).
// A title that is completely on demand has no video on the disk, only links: there is no choice, and the links go. Kept,
// they would bring the title back, or keep a later download of it out.
import { useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Checkbox, Spinner, useToast } from '@kow/shared'
import { TitleDialog } from './TitleDialog'
import { deleteTitleNow } from './dropTitle'
import { isOnDemand, titleFilesQuery, type TitleRef } from '../queries/titleAdmin'

/** `onDeleted` runs at once when the person presses Delete, before moss answers: close the dialog and the title. */
export function DeleteTitleDialog({ title, onClose, onDeleted }: { title: TitleRef; onClose: () => void; onDeleted: () => void }) {
  const client = useQueryClient()
  const toast = useToast()
  const movie = title.kind === 'movie'
  const files = useQuery(titleFilesQuery(title))
  const items = files.data?.items ?? []
  const links = items.filter(isOnDemand).length
  const onlyLinks = links > 0 && links === items.length
  const some = links > 0 && !onlyLinks
  const empty = files.isSuccess && items.length === 0
  const asks = !files.isPending && !onlyLinks && !empty // also when the files cannot be read
  const [withFiles, setWithFiles] = useState(movie)
  const [exclude, setExclude] = useState(!movie)
  const excludeHint = withFiles ? 'There are no files left to exclude.'
    : !movie ? 'A scan does not add the series again.'
    : exclude ? 'A scan does not add the movie again. It also skips a new download of the movie in the same folder.'
    : 'The next scan adds the movie again, because its files are still there.'

  const remove = () => {
    void deleteTitleNow(client, title, { deleteFiles: asks ? withFiles : onlyLinks, exclude: asks && !withFiles && exclude }, toast)
    onDeleted()
  }

  const footer = (
    <>
      <button type="button" className="btn" onClick={onClose}>Cancel</button>
      <button type="button" className="btn danger" disabled={files.isPending} onClick={remove}>Delete</button>
    </>
  )
  return (
    <TitleDialog title={movie ? 'Delete Movie' : 'Delete Series'} description={`Delete "${title.title}" from the library?`} footer={footer} onClose={onClose}>
      <div className="tdf">
        {movie && <p className="tdf-note">"{title.title}" leaves the library, with its history and the watch history of every user.</p>}
        {files.isPending && <Spinner />}
        {onlyLinks && <p className="tdf-note">It streams on demand, so the library has only links to the video. They are deleted too. To watch it again, add it again.</p>}
        {asks && <div className="tdf-checks">
          <Checkbox label={movie ? 'Delete the movie folder and its files' : 'Delete the series folder and its files'} checked={withFiles}
            onChange={(e) => setWithFiles(e.currentTarget.checked)} />
          <span className="tdf-hint">{withFiles
            ? some ? 'The files are deleted from disk, and so are the links of what streams on demand. This cannot be undone.' : 'The files are deleted from disk. This cannot be undone.'
            : some ? 'The files and the links of what streams on demand stay.' : 'The files stay on disk.'}</span>
          <Checkbox label="Exclude from scans" checked={withFiles ? false : exclude} disabled={withFiles} onChange={(e) => setExclude(e.currentTarget.checked)} />
          <span className="tdf-hint">{excludeHint}</span>
        </div>}
      </div>
    </TitleDialog>
  )
}
