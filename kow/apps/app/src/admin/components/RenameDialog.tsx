import { useEffect, useRef, useState } from 'react'
import { ApiError, Checkbox, Drawer, SkeletonBar, describeError } from '@kow/shared'
import { Link } from '../router'
import { type RenamePreview, type RenameResult, useApplyRename, usePreviewRename } from '../api/queries/naming'
import { STATUS_LABEL, STATUS_TIP, previewSummary, sortItems, splitPath } from '../pages/namingModel'
import './RenameDialog.css'

interface RenameDialogProps {
  library: { id: string; name: string }
  onClose: () => void
  onDone: (message: string) => void
}

const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? '' : 's'}`

/** What moss's refusal of an apply means to the person, and whether the preview must be made again. */
function applyRefusal(error: unknown): { text: string; again: boolean } {
  if (error instanceof ApiError) {
    if (error.status === 404) return { text: 'The preview was out of date, so kownip made it again. Check it, then rename.', again: true }
    if (error.code === 'library_busy') return { text: 'A scan or metadata refresh of this library is queued or running. Rename when it ends.', again: false }
    if (error.code === 'files_not_writable') return { text: 'The server cannot write to the library folder. Nothing was renamed.', again: false }
  }
  return { text: describeError(error, "Couldn't rename the files").message, again: false }
}

/** A library's rename, as in Sonarr and Radarr: moss lists the new name of each file, then renames on request.
    Nothing changes before "Rename". */
export function RenameDialog({ library, onClose, onDone }: RenameDialogProps) {
  const preview = usePreviewRename()
  const apply = useApplyRename()
  const [folders, setFolders] = useState(false)
  const [plan, setPlan] = useState<RenamePreview>()
  const [problem, setProblem] = useState<string>()
  const [result, setResult] = useState<RenameResult>()
  const run = useRef(preview.mutate)
  useEffect(() => { run.current = preview.mutate })

  const ask = (libraryId: string, withFolders: boolean) =>
    run.current({ libraryId, folders: withFolders }, {
      onSuccess: setPlan,
      onError: (error) => setProblem(describeError(error, "Couldn't preview the rename").message),
    })
  const load = (withFolders: boolean, keepProblem = false) => {
    if (!keepProblem) setProblem(undefined)
    setPlan(undefined)
    ask(library.id, withFolders)
  }
  const first = useRef(ask)
  useEffect(() => { first.current(library.id, false) }, [library.id])

  const moves = plan?.counts.move ?? 0
  const rename = () => {
    if (!plan) return
    setProblem(undefined)
    apply.mutate({ libraryId: library.id, planId: plan.plan_id }, {
      onSuccess: (done) => {
        if (done.changed === 0 && done.failed === 0) return onDone(`Renamed ${plural(done.moved, 'file')} in ${library.name}.`)
        setResult(done)
      },
      onError: (error) => {
        const { text, again } = applyRefusal(error)
        setProblem(text)
        if (again) load(folders, true)
      },
    })
  }

  const footer = result ? (
    <button className="btn primary" type="button" onClick={() => onDone(`Renamed ${plural(result.moved, 'file')} in ${library.name}.`)}>Done</button>
  ) : (
    <>
      <button className="btn" type="button" onClick={onClose}>Cancel</button>
      <button className="btn primary" type="button" disabled={!plan || moves === 0 || apply.isPending || preview.isPending} onClick={rename}>
        {apply.isPending ? 'Renaming…' : moves > 0 ? `Rename ${plural(moves, 'file')}` : 'Rename'}
      </button>
    </>
  )

  return (
    <Drawer title={`Rename Files in ${library.name}`} onClose={onClose} variant="modal" footer={footer} className="rename-dialog">
      {result ? (
        <div className="rename-body">
          <p className="rename-summary">
            {`Renamed ${plural(result.moved, 'file')}.`}
            {result.changed > 0 && ` ${plural(result.changed, 'file')} changed since the preview and kept ${result.changed === 1 ? 'its' : 'their'} name.`}
            {result.failed > 0 && ` ${plural(result.failed, 'file')} could not be renamed.`}
          </p>
          <ul className="rename-list" aria-label="Files Not Renamed">
            {result.results.filter((r) => r.result !== 'moved').map((r) => (
              <li key={r.file_id} className="rename-item">
                <span className="rename-status" data-status={r.result === 'failed' ? 'problem' : 'kept'}>{r.result === 'failed' ? 'Failed' : 'Changed'}</span>
                <PathText path={r.from} />
                {r.error && <span className="rename-why">{r.error}</span>}
              </li>
            ))}
          </ul>
        </div>
      ) : (
        <div className="rename-body">
          <Checkbox
            label="Also Move Each File Into the Folders the Naming Settings Make"
            checked={folders}
            disabled={preview.isPending || apply.isPending}
            onChange={(e) => { setFolders(e.target.checked); load(e.target.checked) }}
          />
          <p className="rename-hint">
            Off: each file keeps its folder, as in Sonarr and Radarr. Subtitle and .nfo files with the same name move with their video.
            The names come from the <Link to="/library/settings/naming">naming settings</Link>.
          </p>
          {problem && <p className="form-error" role="alert">{problem}</p>}
          {!plan ? (
            preview.isPending && (
              <div className="rename-loading" aria-label="Loading">
                <SkeletonBar width="50%" />
                <SkeletonBar width="90%" />
                <SkeletonBar width="80%" />
              </div>
            )
          ) : (
            <>
              <p className="rename-summary" role="status">{previewSummary(plan)}</p>
              {plan.items.length > 0 && (
                <ul className="rename-list" aria-label="New File Names">
                  {sortItems(plan.items).map((item) => (
                    <li key={item.file_id} className="rename-item" data-status={item.status}>
                      <span className="rename-status" data-status={item.status === 'move' ? 'move' : 'problem'} title={STATUS_TIP[item.status]}>
                        {STATUS_LABEL[item.status]}
                      </span>
                      <span className="rename-paths">
                        <PathText path={item.from} label="Now" />
                        {item.status !== 'missing_metadata' && <PathText path={item.to} label="New" />}
                        {item.extras.length > 0 && (
                          <span className="rename-extras">{`With ${plural(item.extras.length, 'file')} of the same name: ${item.extras.map((x) => splitPath(x.from).name).join(', ')}`}</span>
                        )}
                      </span>
                    </li>
                  ))}
                </ul>
              )}
            </>
          )}
        </div>
      )}
    </Drawer>
  )
}

/** A path with its folder faint and its file name in full. */
function PathText({ path, label }: { path: string; label?: string }) {
  const { folder, name } = splitPath(path)
  return (
    <span className="rename-path">
      {label && <span className="rename-path-k">{label}</span>}
      <span className="rename-path-v"><span className="rename-folder">{folder}</span>{name}</span>
    </span>
  )
}
