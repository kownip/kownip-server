// One file's segments: per kind, what the player skips and every source's candidates, with Edit (a dialog), Lock and
// Reset; for the file, Resolve again and Detect now. A movie opens its file here through its own route.
import { useId, useRef, useState } from 'react'
import { useParams, useSearchParams } from 'react-router'
import { ApiError, Checkbox, Drawer, ErrorPanel, LockIcon, Surface, TextInput, useErrorToast, usePhoneLayout, DrawerCancel, useChanged } from '@kow/shared'
import { useChangeSegmentFile, useFileChanging, useItemFiles, useSegmentFile, type AdminSegment, type FileChange, type SegmentFile, type SegmentKind } from '../../queries/segments'
import { FormNotice } from '../components/ModalForm'
import { SEGMENTS_PATH } from '../components/navItems'
import { Crumb } from '../components/Crumb'
import { Link, Navigate } from '../router'
import { KIND_LABEL, KIND_ORDER, SOURCE_LABEL, candidatesBySource, confidenceText, draftOf, filePath, formatTime, seriesPath, spanText, spansOf, type DraftSpan } from './segmentsModel'
import { DetectNow, DetectionOffNote, Timeline, useDetectionOn } from './SegmentsParts'
import '../components/ListPage.css'
import './JobPage.css'
import './Segments.css'

const MOVIE_NOTE = 'Detection finds movie credits only with a credits model. Without one, a movie gets segments from chapter marks, the community sources or a hand edit.'

/** The words for a refused change, or undefined to show moss's own message in a toast. */
function changeError(error: unknown): string | undefined {
  if (!(error instanceof ApiError)) return undefined
  if (error.code === 'not_probed') return 'kownip does not know the length of this file yet. It reads it at the next scan. Try again after that.'
  if (error.code === 'invalid_segments') return error.message
  return undefined
}

export function SegmentsFile() {
  const id = useParams().id ?? ''
  const [params] = useSearchParams()
  const series = params.get('series') ?? undefined
  const movie = params.get('movie') ?? undefined
  const label = params.get('label') ?? undefined
  const file = useSegmentFile(id)
  const change = useChangeSegmentFile(id)
  const changing = useFileChanging(id)
  const showError = useErrorToast()
  const on = useDetectionOn()
  const notFound = file.error instanceof ApiError && file.error.status === 404

  return (
    <div className="list-page job-page seg-page">
      <div className="kow-page-title">
        <div className="title-stack">
          {series ? <Crumb to={seriesPath(series)}>Series</Crumb>
            : <Crumb to={SEGMENTS_PATH}>Segments</Crumb>}
          <h1>{label ?? 'File'}</h1>
          {file.data && <p className="job-duration">{file.data.duration_ms === null ? 'Length not known' : `Length ${formatTime(file.data.duration_ms)}`}</p>}
        </div>
        <div className="kow-page-actions">
          <button
            type="button"
            className="btn"
            title="Choose the segments again from the stored candidates. Locked kinds stay."
            disabled={changing || !file.data}
            onClick={() => change.mutate({ op: 'resolve' }, { onError: (err) => showError(err, "Couldn't resolve the segments again") })}
          >
            Resolve again
          </button>
          <DetectNow target={movie ? { kind: 'movie', id: movie } : { kind: 'file', id }} />
        </div>
      </div>
      {on === false && <DetectionOffNote />}
      {movie && <p className="drawer-note">{MOVIE_NOTE}</p>}
      {notFound ? (
        <p className="empty"><span>There is no file with this id.</span><Link className="btn" to={SEGMENTS_PATH}>Back to segments</Link></p>
      ) : file.isError ? (
        <ErrorPanel error={file.error} title="Couldn't load the file's segments" onRetry={() => void file.refetch()} />
      ) : !file.data ? (
        <p className="drawer-note" role="status">Loading…</p>
      ) : (
        <>
          <Timeline segments={file.data.segments} durationMs={file.data.duration_ms} />
          <div className="seg-kinds">
            {KIND_ORDER.map((kind) => <KindPanel key={kind} file={file.data} kind={kind} />)}
          </div>
        </>
      )}
    </div>
  )
}

/** One kind: what the player uses, every source's candidates, and Edit, Lock and Reset. */
function KindPanel({ file, kind }: { file: SegmentFile; kind: SegmentKind }) {
  const change = useChangeSegmentFile(file.file_id)
  const changing = useFileChanging(file.file_id)
  const showError = useErrorToast()
  const [editing, setEditing] = useState(false)
  const [error, setError] = useState<string>()
  const segments = file.segments.filter((s) => s.kind === kind)
  const locked = file.locked_kinds.includes(kind)
  const sources = candidatesBySource(file.candidates, kind)
  const name = KIND_LABEL[kind]

  const run = (c: FileChange, fallback: string) => {
    setError(undefined)
    change.mutate(c, {
      onError: (err) => {
        const text = changeError(err)
        if (text) setError(text)
        else showError(err, fallback)
      },
    })
  }

  return (
    <Surface as="section" className="seg-kind" aria-label={name} data-kind={kind}>
      <div className="seg-kind-head">
        <h2>
          <i className="seg-swatch" data-kind={kind} aria-hidden="true" />
          {name}
          {locked && <span className="seg-lock" role="img" aria-label="locked"><LockIcon /></span>}
        </h2>
        <span className="seg-kind-actions">
          <button type="button" className="btn" aria-label={`Edit ${name}`} onClick={() => { setError(undefined); setEditing(true) }}>Edit</button>
          <button type="button" className="btn" aria-label={`Lock ${name}`} disabled={locked || changing}
            title={locked ? 'Already locked' : 'Keep these times. No source changes them.'}
            onClick={() => run({ op: 'lock', kind }, `Couldn't lock ${name.toLowerCase()}`)}>Lock</button>
          <button type="button" className="btn" aria-label={`Reset ${name}`} disabled={!locked || changing}
            title={locked ? 'Remove the hand edit and the lock. The sources decide again.' : 'Nothing to reset'}
            onClick={() => run({ op: 'delete', kind }, `Couldn't reset ${name.toLowerCase()}`)}>Reset</button>
        </span>
      </div>
      {error && <p className="form-error" role="alert">{error}</p>}
      {segments.length === 0 ? (
        <p className="drawer-note">{locked ? 'Hidden. The player shows no button for it.' : 'None found.'}</p>
      ) : (
        <ul className="seg-spans" aria-label={`${name} in use`}>
          {segments.map((s) => <SpanLine key={`${s.start_ms}`} span={s} kind={kind} />)}
        </ul>
      )}
      {sources.length > 0 && (
        <details className="seg-candidates">
          <summary>What each source found</summary>
          {sources.map(([source, list]) => (
            <div key={source} className="seg-source">
              <h3>{SOURCE_LABEL[source]}</h3>
              <ul>
                {list.map((c, i) => (
                  <li key={i} data-stale={c.stale || undefined}>
                    <span className="mono">{spanText(c)}</span>
                    <span className="seg-muted">{confidenceText(c.confidence)} sure</span>
                    {kind === 'credits' && c.final && <span className="seg-muted">Final</span>}
                    {c.stale && <span className="seg-muted">Older version of the file, not used</span>}
                  </li>
                ))}
              </ul>
            </div>
          ))}
        </details>
      )}
      {editing && (
        <SpanEditor
          kind={kind}
          durationMs={file.duration_ms}
          start={draftOf(segments)}
          busy={changing}
          onCancel={() => setEditing(false)}
          onSave={(spans, refused) => change.mutate({ op: 'set', kind, spans }, {
            onSuccess: () => setEditing(false),
            onError: (err) => refused(changeError(err) ?? (err instanceof Error ? err.message : `Couldn't save ${name.toLowerCase()}`)),
          })}
        />
      )}
    </Surface>
  )
}

function SpanLine({ span, kind }: { span: AdminSegment; kind: SegmentKind }) {
  return (
    <li>
      <span className="mono">{spanText(span)}</span>
      <span>{SOURCE_LABEL[span.source]}</span>
      {span.source !== 'manual' && <span className="seg-muted">{confidenceText(span.confidence)} sure</span>}
      {kind === 'credits' && span.final && <span className="seg-muted">Final</span>}
    </li>
  )
}

/** The edit dialog (a bottom sheet on a phone): one row per span, start and end as `m:ss` or `h:mm:ss`, an empty end for
    the end of the file, and for credits a Final box. Saving no rows hides the kind. Saving locks the kind. */
type Row = DraftSpan & { id: number }

function SpanEditor({ kind, durationMs, start, busy, onCancel, onSave }: {
  kind: SegmentKind
  durationMs: number | null
  start: DraftSpan[]
  busy: boolean
  onCancel: () => void
  onSave: (spans: Extract<FileChange, { op: 'set' }>['spans'], refused: (message: string) => void) => void
}) {
  const phone = usePhoneLayout()
  const formId = useId()
  // Each row keeps an id, so a key, an error and aria-invalid stay on their row when a row above it is removed.
  const nextId = useRef(start.length)
  const [rows, setRows] = useState<Row[]>(() => start.map((r, id) => ({ ...r, id })))
  const changed = useChanged(rows.map(({ start, end, final }) => [start, end, final]))
  const [bad, setBad] = useState<{ id: number; field: 'start' | 'end' | 'final'; message: string }>()
  const [refusal, setRefusal] = useState<string>()
  const name = KIND_LABEL[kind]
  const edit = (id: number, patch: Partial<DraftSpan>) => { setRefusal(undefined); setRows(rows.map((r) => (r.id === id ? { ...r, ...patch } : r))) }
  const save = () => {
    const result = spansOf(rows, kind, durationMs)
    if (!result.ok) { setBad({ id: rows[result.index]!.id, field: result.field, message: result.message }); return }
    setBad(undefined)
    setRefusal(undefined)
    onSave(result.spans, setRefusal)
  }
  const title = `Edit ${name.toLowerCase()}`
  const footer = (
    <>
      {refusal && <FormNotice tone="negative">{refusal}</FormNotice>}
      <DrawerCancel />
      <button type="submit" className="btn primary" form={formId} disabled={busy}>{busy ? 'Saving…' : 'Save'}</button>
    </>
  )
  return (
    <Drawer title={title} onClose={onCancel} unsaved={changed && !busy} variant={phone ? 'bottom' : 'modal'} className="seg-edit-modal" footer={footer}
      description="Saved times replace what the sources found, and the kind is locked until you reset it.">
      <form id={formId} className="seg-editor" aria-label={title} onSubmit={(e) => { e.preventDefault(); save() }}>
        {rows.length === 0 && <p className="drawer-note">No spans. Save to hide {name.toLowerCase()} in this file.</p>}
        {rows.map((row, i) => {
          const n = i + 1
          const errorId = `${formId}-error-${row.id}`
          const mine = bad?.id === row.id
          const wrong = (field: 'start' | 'end') => (mine && bad?.field === field ? true : undefined)
          return (
            <div key={row.id} className="seg-edit-row">
              <span className="seg-field">
                <span aria-hidden="true">Start</span>
                <TextInput aria-label={`Start ${n}`} aria-invalid={wrong('start')} aria-describedby={mine ? errorId : undefined}
                  value={row.start} placeholder="0:00" inputMode="decimal" data-autofocus={i === 0 ? '' : undefined} onChange={(e) => edit(row.id, { start: e.target.value })} />
              </span>
              <span className="seg-field">
                <span aria-hidden="true">End</span>
                <TextInput aria-label={`End ${n}`} aria-invalid={wrong('end')} aria-describedby={mine ? errorId : undefined}
                  value={row.end} placeholder="End of file" inputMode="decimal" onChange={(e) => edit(row.id, { end: e.target.value })} />
              </span>
              {kind === 'credits' && <Checkbox label="Final" checked={row.final} onChange={(e) => edit(row.id, { final: e.target.checked })} />}
              <button type="button" className="btn" aria-label={`Remove span ${n}`} onClick={() => setRows(rows.filter((r) => r.id !== row.id))}>Remove</button>
              {mine && <span className="form-error" id={errorId} role="alert">{bad.message}</span>}
            </div>
          )
        })}
        <div>
          <button type="button" className="btn" onClick={() => setRows([...rows, { id: nextId.current++, start: '', end: '', final: kind === 'credits' && !rows.some((r) => r.final) }])}>Add span</button>
        </div>
      </form>
    </Drawer>
  )
}

/** A movie or an episode opens its file's page; with several files (editions, versions) it lists them. */
export function SegmentsItem() {
  const id = useParams().id ?? ''
  const item = useItemFiles(id)
  const files = item.data?.files ?? []
  const [params] = useSearchParams()
  const title = params.get('title') ?? 'Title'
  const movie = item.data?.kind === 'movie' ? id : undefined
  if (item.data && files.length === 1) return <Navigate to={filePath(files[0]!.id, { movie, label: title })} replace />
  return (
    <div className="list-page job-page seg-page">
      <div className="kow-page-title">
        <div className="title-stack">
          <Crumb to={SEGMENTS_PATH}>Segments</Crumb>
          <h1>{title}</h1>
        </div>
        {movie && <div className="kow-page-actions"><DetectNow target={{ kind: 'movie', id: movie }} name={title} /></div>}
      </div>
      {movie && <p className="drawer-note">{MOVIE_NOTE}</p>}
      {item.isError ? (
        <ErrorPanel error={item.error} title="Couldn't load the title" onRetry={() => void item.refetch()} />
      ) : !item.data ? (
        <p className="drawer-note" role="status">Loading…</p>
      ) : files.length === 0 ? (
        <p className="empty">This title has no file.</p>
      ) : (
        <ul className="seg-hits" aria-label="Files">
          {files.map((f) => (
            <li key={f.id}>
              <Link to={filePath(f.id, { movie, label: `${title}${f.edition ? `: ${f.edition}` : ''}` })}>
                <b>{f.edition || 'File'}</b>
                <span>{f.duration_ms ? formatTime(f.duration_ms) : 'Length not known'}</span>
              </Link>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}
