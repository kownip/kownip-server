// The times of an episode's intro and credits, set by hand on a timeline. The marks are the times kownip
// already has for the file: the editor reads them and never starts a check. A view of the Intro and credits dialog.
import { useEffect, useId, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { AddIcon, ApiError, MinusIcon, ResetIcon, Tabs, TextInput, tabPanelId, useDebounced } from '@kow/shared'
import { framesUrl, useChangeSegmentFile, type FileChange, type SegmentCandidate, type SegmentFile } from '../queries/segments'
import { KIND_LABEL, SOURCE_LABEL, clockOf, confidenceText, draftOf, editWindow, formatTime, parseTime, spansOf, type DraftSpan } from '../segments'
import { SegmentsTrack, moveEdge, type Range } from './SegmentsTrack'
import './SegmentsEditor.css'

const KINDS = ['intro', 'credits'] as const
type EditKind = (typeof KINDS)[number]

/** What a kind will be after Save. `auto`: kownip decides. `hand`: the times in the fields. `none`: no skip button. */
interface Draft extends DraftSpan { mode: 'auto' | 'hand' | 'none' }

/** The times of a kind as the fields start. Automatic times show too; they become a hand edit on the first change. */
function draftFrom(file: SegmentFile, kind: EditKind): Draft {
  const [span] = draftOf(file.segments.filter((s) => s.kind === kind))
  const mode = !file.locked_kinds.includes(kind) ? 'auto' : span ? 'hand' : 'none'
  return { mode, ...(span ?? { start: '', end: '', final: kind === 'credits' }) }
}

/** Times to start from where there are none: they only have to be easy to find and drag. */
function firstTimes(kind: EditKind, duration: number): Pick<DraftSpan, 'start' | 'end'> {
  if (kind === 'credits') return { start: formatTime(Math.max(0, Math.floor(duration / 1000) * 1000 - Math.min(60_000, duration / 4))), end: '' }
  return { start: '0:00', end: formatTime(Math.floor(Math.min(60_000, duration / 4) / 1000) * 1000) }
}

const usable = (file: SegmentFile, kind: EditKind) => file.candidates.filter((c) => c.kind === kind && !c.stale && c.source !== 'manual')

const refusalOf = (err: unknown) =>
  err instanceof ApiError && err.code === 'not_probed' ? 'kownip does not know the length of this video yet. Try again after the next scan.'
    : err instanceof Error ? err.message : 'The times could not be saved.'

/** The view. Cancel and Save go into `foot`, the pinned footer of the dialog. */
export function SegmentsEditor({ file, versions, foot, onAdvanced, onDone }: {
  file: SegmentFile & { duration_ms: number }
  /** How many versions of the episode there are. Only the one that plays is edited. */
  versions: number
  foot: HTMLElement | null
  /** Opens the portal's page of the file, which edits every kind and more than one span. */
  onAdvanced: () => void
  onDone: () => void
}) {
  const formId = useId()
  const change = useChangeSegmentFile(file.file_id)
  // Both kinds keep what was typed while the other shows. A check that ends meanwhile does not move them.
  const [saved] = useState(() => ({ intro: draftFrom(file, 'intro'), credits: draftFrom(file, 'credits') }))
  const [drafts, setDrafts] = useState(saved)
  const [windows] = useState(() => ({ intro: editWindow(file, 'intro'), credits: editWindow(file, 'credits') }))
  const [kind, setKind] = useState<EditKind>('intro')
  const [error, setError] = useState<{ kind: EditKind; field?: 'start' | 'end'; message: string }>()
  const [saving, setSaving] = useState(false)
  // The button that opened the view is gone: focus goes to the chosen tab.
  const form = useRef<HTMLFormElement>(null)
  useEffect(() => { form.current?.querySelector<HTMLElement>('[role="tab"][aria-selected="true"]')?.focus() }, [])

  const duration = file.duration_ms
  const draft = drafts[kind]
  const noun = kind === 'intro' ? 'intro' : 'credits'
  const several = file.segments.filter((s) => s.kind === kind).length > 1
  const found = usable(file, kind)
  const edit = (patch: Partial<Draft>) => {
    setError(undefined)
    setDrafts((d) => ({ ...d, [kind]: { ...d[kind], ...patch } }))
  }
  const toRange = (d: Pick<DraftSpan, 'start' | 'end'>): Range | undefined => {
    const start = parseTime(d.start)
    const end = d.end.trim() === '' ? duration : parseTime(d.end)
    return start === undefined || end === undefined || end <= start ? undefined : { start, end }
  }
  const fromRange = (r: Range) => ({ mode: 'hand' as const, start: formatTime(r.start), end: r.end >= duration ? '' : formatTime(r.end) })
  const shown = draft.mode === 'none' || several ? undefined : toRange(draft)

  const changed = (k: EditKind) => {
    const [a, b] = [saved[k], drafts[k]]
    // Times typed that are the same as kownip's own are no change. Locking them would change nothing a person sees.
    if (a.mode === 'auto' && b.mode === 'hand') return a.start !== b.start || a.end !== b.end
    return a.mode !== b.mode || (b.mode === 'hand' && (a.start !== b.start || a.end !== b.end))
  }
  const dirty = KINDS.filter(changed)

  const save = async () => {
    const work: { kind: EditKind; change: FileChange }[] = []
    for (const k of dirty) {
      const d = drafts[k]
      if (d.mode === 'auto') { work.push({ kind: k, change: { op: 'delete', kind: k } }); continue }
      const result = d.mode === 'none' ? { ok: true as const, spans: [] } : spansOf([d], k, duration)
      if (!result.ok) {
        setKind(k)
        setError({ kind: k, field: result.field === 'end' ? 'end' : 'start', message: result.message })
        return
      }
      work.push({ kind: k, change: { op: 'set', kind: k, spans: result.spans } })
    }
    setSaving(true)
    for (const w of work) {
      try { await change.mutateAsync(w.change) } catch (err) {
        setSaving(false)
        setKind(w.kind)
        setError({ kind: w.kind, message: refusalOf(err) })
        return
      }
    }
    onDone()
  }

  const state = draft.mode === 'none' ? 'No skip button' : draft.mode === 'hand' ? 'Set by you' : shown ? 'Found by kownip' : 'Nothing found'
  const add = () => edit({ mode: 'hand', ...(saved[kind].start !== '' ? { start: saved[kind].start, end: saved[kind].end } : firstTimes(kind, duration)) })
  // Whole-file window, so a time typed outside the part that shows can still be stepped.
  const whole = { start_ms: 0, len_ms: duration }
  const stepBy = (edge: 'start' | 'end', by: number) => { if (shown) edit(fromRange(moveEdge(shown, edge, shown[edge] + by, whole))) }
  const mine = error?.kind === kind ? error : undefined
  const same = (c: SegmentCandidate) => !!shown && shown.start === c.start_ms && shown.end === (c.end_ms ?? duration)
  const card = (edge: 'start' | 'end', label: string, placeholder: string) => (
    <TimeCard key={edge} label={label} placeholder={placeholder} fileId={file.file_id} duration={duration} ms={shown?.[edge]}
      text={draft[edge]} invalid={mine?.field === edge} describedBy={mine ? `${formId}-error` : undefined}
      onText={(text) => edit({ mode: 'hand', [edge]: text })} onStep={shown ? (by) => stepBy(edge, by) : undefined} />
  )

  return (
    <form ref={form} id={formId} className="sge" aria-label="Change times" onSubmit={(e) => { e.preventDefault(); void save() }}>
      <div className="sge-head">
        <Tabs label="What to change" tabs={KINDS.map((k) => ({ id: k, label: KIND_LABEL[k] }))} value={kind} onChange={(v) => setKind(v as EditKind)} />
        <span className="sge-state" data-kind={kind} data-state={draft.mode === 'hand' ? 'hand' : undefined}>{state}</span>
      </div>
      <div className="sge-panel" role="tabpanel" id={tabPanelId(kind)} data-kind={kind}>
        {several ? (
          <p className="sge-says">This episode has more than one part here. <button type="button" className="sge-link" onClick={onAdvanced}>Edit them in the Library settings</button></p>
        ) : draft.mode === 'none' ? (
          <div className="sge-empty" data-material="well">
            <p>Players show no skip button for the {noun}.</p>
            <button type="button" className="btn" onClick={add}>{kind === 'intro' ? 'Add an intro' : 'Add credits'}</button>
          </div>
        ) : (
          <>
            <SegmentsTrack key={kind} kind={kind} title={KIND_LABEL[kind]} fileId={file.file_id} window={windows[kind]} durationMs={duration}
              marks={found.map((c) => ({ start: c.start_ms, end: c.end_ms ?? duration, label: SOURCE_LABEL[c.source] }))}
              range={shown} onChange={(r) => edit(fromRange(r))} />
            {draft.start === '' && draft.end === '' ? (
              <div className="sge-empty" data-material="well">
                <p>{saved[kind].mode === 'auto' ? `kownip has not found ${kind === 'intro' ? 'an intro' : 'credits'} in this episode.` : 'kownip decides the times when you save.'}</p>
                <button type="button" className="btn" onClick={add}>{kind === 'intro' ? 'Add an intro' : 'Add credits'}</button>
              </div>
            ) : (
              <div className="sge-times">{card('start', 'Start', '0:00')}{card('end', 'End', 'End of video')}</div>
            )}
            {mine && <p className="sge-error" id={`${formId}-error`} role="alert">{mine.message}</p>}
            {found.length > 0 && (
              <section className="sge-found" aria-label="What kownip found">
                <h3>What kownip found</h3>
                <ul>
                  {found.map((c, i) => (
                    <li key={i}>
                      <span><b>{clockOf(c.start_ms)} to {c.end_ms === null ? 'the end' : clockOf(c.end_ms)}</b><small>{SOURCE_LABEL[c.source]}, {confidenceText(c.confidence)} sure</small></span>
                      {same(c) ? <span className="sge-used">In use</span>
                        : <button type="button" className="btn sgd-small" aria-label={`Use ${SOURCE_LABEL[c.source]}`} onClick={() => edit(fromRange({ start: c.start_ms, end: c.end_ms ?? duration }))}>Use</button>}
                    </li>
                  ))}
                </ul>
              </section>
            )}
          </>
        )}
      </div>
      {versions > 1 && <p className="sge-says">This episode has {versions} versions. These times are for the one that plays. <button type="button" className="sge-link" onClick={onAdvanced}>See every version</button></p>}
      {foot && createPortal(
        <>
          {!several && (
            <span className="drawer-foot-start sge-foot-start">
              {draft.mode !== 'none' && <button type="button" className="btn" onClick={() => edit({ mode: 'none' })}>{kind === 'intro' ? 'No intro here' : 'No credits here'}</button>}
              {draft.mode !== 'auto' && (
                <button type="button" className="btn" onClick={() => edit(saved[kind].mode === 'auto' ? saved[kind] : { mode: 'auto', start: '', end: '' })}><ResetIcon />Back to automatic</button>
              )}
            </span>
          )}
          <button type="button" className="btn" onClick={onDone}>Cancel</button>
          <button type="submit" className="btn primary" form={formId} disabled={saving || dirty.length === 0}>{saving ? 'Saving…' : 'Save'}</button>
        </>, foot)}
    </form>
  )
}

/** The picture at a time, to know what the time is. It follows when the time stops changing. */
function Frame({ fileId, ms, duration }: { fileId: string; ms: number; duration: number }) {
  const target = Math.floor(Math.min(Math.max(ms, 0), Math.max(0, duration - 1000)) / 1000) * 1000
  const wanted = useDebounced(target, 250)
  const url = framesUrl(fileId, { start_ms: wanted, len_ms: 1000 }, 1)
  const [shown, setShown] = useState<string>()
  useEffect(() => {
    const image = new Image()
    image.onload = () => setShown(url)
    image.src = url
    return () => { image.onload = null }
  }, [url])
  return <div className="sge-frame" aria-hidden="true" style={shown ? { backgroundImage: `url("${shown}")` } : undefined} />
}

/** One end of the times: the picture there, the time as text, and a button for a second earlier or later. */
function TimeCard({ label, placeholder, fileId, duration, ms, text, invalid, describedBy, onText, onStep }: {
  label: string; placeholder: string; fileId: string; duration: number
  /** The time in ms; none while the text is not a time. */
  ms: number | undefined
  text: string
  invalid: boolean
  describedBy: string | undefined
  onText: (text: string) => void
  onStep: ((by: number) => void) | undefined
}) {
  return (
    <div className="sge-card" data-material="well">
      <span className="sge-card-name">{label}</span>
      {ms !== undefined ? <Frame fileId={fileId} ms={ms} duration={duration} /> : <div className="sge-frame" aria-hidden="true" />}
      <div className="sge-card-time">
        <button type="button" className="icon-btn" disabled={!onStep} aria-label={`${label} 1 second earlier`} title="1 second earlier" onClick={() => onStep?.(-1000)}><MinusIcon /></button>
        <TextInput aria-label={label} value={text} placeholder={placeholder} inputMode="text" autoComplete="off" aria-invalid={invalid || undefined} aria-describedby={describedBy}
          onChange={(e) => onText(e.target.value)} />
        <button type="button" className="icon-btn" disabled={!onStep} aria-label={`${label} 1 second later`} title="1 second later" onClick={() => onStep?.(1000)}><AddIcon /></button>
      </div>
    </div>
  )
}
