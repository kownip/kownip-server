// The Manage files dialog of a title (Manage Episodes for a series), as Sonarr's: the title's files with their
// episodes, quality, languages, release group and size. Edit sets a file's quality, languages and release group;
// the chosen files can be deleted from disk, after a confirm that also stops monitoring what has no file left. The
// delete of every file of a movie is the delete of the movie (`onDeleteTitle`). With acquisition on, a
// Usenet stream file shows its article health, and Check now runs its health check.
import { useId, useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { ApiError, Checkbox, ConfirmDialog, Pill, Select, TextInput, useAcquisition, type PillTone } from '@kow/shared'
import { StopMonitoring } from './StopMonitoring'
import { TitleDialog } from './TitleDialog'
import { useQualityList } from './qualityNames'
import { seriesEpisodesKeys, titleKeys } from '../queries/titles'
import { agoText } from '../libraries/model'
import { titleFilesChanged } from '../changed'
import { episodeCode, refusalText } from './titleAdmin'
import { checkFileHealth, deleteFiles, monitoringQuery, titleFilesQuery, titleSettingsKey, updateFile, type FileHealth, type FilePatch, type TitleFile, type TitleRef } from '../queries/titleAdmin'
import { formatBytes } from '../bytes'

const fileName = (path: string) => path.split('/').at(-1) ?? path
const codes = (f: TitleFile) => f.episodes.map((e) => episodeCode(e.season, e.number)).join(', ')

/** Each health state in words, with its pill tone. */
export const HEALTH_LABEL: Record<FileHealth['state'], { text: string; tone: PillTone }> = {
  unknown: { text: 'Not checked yet', tone: 'neutral' },
  healthy: { text: 'Healthy', tone: 'positive' },
  suspect: { text: 'Checking again soon', tone: 'warning' },
  unhealthy: { text: 'Broken', tone: 'negative' },
  inconclusive: { text: 'Could not check', tone: 'warning' },
  repairing: { text: 'Repairing', tone: 'running' },
  repaired: { text: 'Repaired', tone: 'positive' },
}

/** The health line of a Usenet stream file: its state, the last check and Check now. */
function HealthLine({ file, health, checking, note, onCheck }: {
  file: TitleFile; health: FileHealth; checking: boolean; note?: string; onCheck: () => void
}) {
  const label = HEALTH_LABEL[health.state]
  const ago = agoText(health.last_check_at ?? undefined)
  const missing = health.missing_count > 0 && health.state !== 'healthy' && health.state !== 'repaired'
    ? `${health.missing_count} ${health.missing_count === 1 ? 'article' : 'articles'} missing` : null
  return (
    <div className="tdm-health">
      <Pill tone={checking ? 'running' : label.tone}>{checking ? 'Checking' : label.text}</Pill>
      {(ago || missing) && <span className="tdm-health-facts">{[ago && `Checked ${ago}`, missing].filter(Boolean).join(' · ')}</span>}
      <button type="button" className="btn tdm-check-btn" disabled={checking} aria-busy={checking}
        aria-label={`Check now ${fileName(file.rel_path)}`} onClick={onCheck}>{checking ? 'Checking…' : 'Check now'}</button>
      {note && <p className="tdm-health-note" role="alert">{note}</p>}
    </div>
  )
}

/** Whether the delete of the `chosen` files takes the last file of the film, or of an episode. */
export function losesLastFile(title: TitleRef, files: TitleFile[], chosen: ReadonlySet<string>): boolean {
  const left = files.filter((f) => !chosen.has(f.id))
  if (title.kind !== 'series') return chosen.size > 0 && left.length === 0
  const kept = new Set(left.flatMap((f) => f.episodes.map((e) => e.id)))
  return files.some((f) => chosen.has(f.id) && f.episodes.some((e) => !kept.has(e.id)))
}

/** The body of a file edit: only the fields that changed. Languages are a comma list; an empty group clears it. */
export function filePatch(file: TitleFile, draft: { quality: string; languages: string; release_group: string }) {
  const body: FilePatch = {}
  if (draft.quality && draft.quality !== file.quality?.key) body.quality = draft.quality
  const languages = draft.languages.split(',').map((l) => l.trim()).filter(Boolean)
  if (languages.join() !== file.languages.join()) body.languages = languages
  const group = draft.release_group.trim()
  if (group !== (file.release_group ?? '')) body.release_group = group || null
  return body
}

function FileEditor({ file, onDone }: { file: TitleFile; onDone: (saved: boolean) => void }) {
  const uid = useId()
  const qualities = useQualityList()
  const [draft, setDraft] = useState({ quality: file.quality?.key ?? '', languages: file.languages.join(', '), release_group: file.release_group ?? '' })
  const [saving, setSaving] = useState(false)
  const [refusal, setRefusal] = useState<string | null>(null)
  const body = filePatch(file, draft)
  const changed = Object.keys(body).length > 0
  const qualityName = qualities.data?.items.find((q) => q.key === draft.quality)?.name ?? file.quality?.name ?? 'Unknown'

  const save = async () => {
    setSaving(true)
    setRefusal(null)
    try {
      await updateFile(file.id, body)
      onDone(true)
    } catch (err) {
      setSaving(false)
      setRefusal(refusalText(err, "Couldn't save the file"))
    }
  }

  return (
    <div className="tdm-edit">
      <div className="tdf-field">
        <span className="tdf-label" aria-hidden="true">Quality</span>
        <Select field name="Quality" value={qualities.isPending ? 'Loading…' : qualityName}
          items={(qualities.data?.items ?? []).map((q) => ({ label: q.name, checked: q.key === draft.quality, onSelect: () => setDraft({ ...draft, quality: q.key }) }))} />
      </div>
      <div className="tdf-field">
        <label htmlFor={`${uid}-lang`}>Languages</label>
        <span id={`${uid}-lang-hint`} className="tdf-hint">Separate languages with a comma, for example English, French.</span>
        <TextInput id={`${uid}-lang`} value={draft.languages} aria-describedby={`${uid}-lang-hint`} onChange={(e) => setDraft({ ...draft, languages: e.currentTarget.value })} />
      </div>
      <div className="tdf-field">
        <label htmlFor={`${uid}-group`}>Release group</label>
        <TextInput id={`${uid}-group`} value={draft.release_group} autoCapitalize="none" autoCorrect="off" spellCheck={false} onChange={(e) => setDraft({ ...draft, release_group: e.currentTarget.value })} />
      </div>
      {refusal && <p className="tdf-error" role="alert">{refusal}</p>}
      <div className="tdm-edit-actions">
        <button type="button" className="btn" onClick={() => onDone(false)}>Cancel</button>
        <button type="button" className="btn primary" disabled={!changed || saving} onClick={() => void save()}>{saving ? 'Saving…' : 'Save'}</button>
      </div>
    </div>
  )
}

export function ManageFilesDialog({ title, onClose, onDeleteTitle }: {
  title: TitleRef
  onClose: () => void
  /** Every file of a movie is chosen: open the movie's Delete dialog in place of this one. */
  onDeleteTitle: () => void
}) {
  const client = useQueryClient()
  const acquisition = useAcquisition()
  const query = titleFilesQuery(title)
  const files = useQuery(query)
  const [chosen, setChosen] = useState<ReadonlySet<string>>(new Set())
  const [editing, setEditing] = useState<string | null>(null)
  const [asking, setAsking] = useState(false)
  const [unmonitor, setUnmonitor] = useState(true)
  const [pending, setPending] = useState(false)
  const [result, setResult] = useState<{ text: string; failed: string[] } | null>(null)
  const [checking, setChecking] = useState<ReadonlySet<string>>(new Set())
  const [checkNotes, setCheckNotes] = useState<ReadonlyMap<string, string>>(new Map())
  const items = files.data?.items ?? []
  const picked = items.filter((f) => chosen.has(f.id))
  const wholeMovie = title.kind === 'movie' && losesLastFile(title, items, chosen)
  const lastGoes = acquisition && title.kind === 'series' && losesLastFile(title, items, chosen)
  const pathOf = new Map(items.map((f) => [f.id, f.rel_path]))

  const toggle = (id: string, on: boolean) => setChosen((s) => { const next = new Set(s); if (on) next.add(id); else next.delete(id); return next })
  const refresh = () => {
    titleFilesChanged(client)
    void client.invalidateQueries({ queryKey: query.queryKey })
    void client.invalidateQueries({ queryKey: titleKeys.one(title.id) })
    if (title.kind === 'series') void client.invalidateQueries({ queryKey: seriesEpisodesKeys.series(title.id) })
  }
  const monitoringChanged = () => {
    void client.invalidateQueries({ queryKey: titleSettingsKey(title) })
    if (title.kind === 'series') void client.invalidateQueries({ queryKey: monitoringQuery(title.id).queryKey })
  }

  const note = (fileId: string, text?: string) => setCheckNotes((m) => {
    const next = new Map(m)
    if (text) next.set(fileId, text); else next.delete(fileId)
    return next
  })
  // A check can take minutes: the row stays busy until moss answers.
  const check = async (fileId: string) => {
    setChecking((s) => new Set(s).add(fileId))
    note(fileId)
    try {
      const res = await checkFileHealth(fileId)
      if (res.health === null) {
        // The check's action removed the file.
        refresh()
      } else {
        const health = res.health
        client.setQueryData(query.queryKey, (old) => old && { ...old, items: old.items.map((f) => (f.id === fileId ? { ...f, health } : f)) })
      }
    } catch (err) {
      note(fileId, err instanceof ApiError && err.status === 409 ? 'A check is already running.' : refusalText(err, "Couldn't check the file"))
    } finally {
      setChecking((s) => { const next = new Set(s); next.delete(fileId); return next })
    }
  }

  const remove = async () => {
    setPending(true)
    try {
      const res = await deleteFiles(picked.map((f) => f.id), lastGoes && unmonitor)
      setChosen(new Set())
      setResult(res.failed.length > 0
        ? { text: res.failed.length === 1 ? '1 file could not be deleted.' : `${res.failed.length} files could not be deleted.`, failed: res.failed.map((f) => `${pathOf.get(f.id) ?? f.id}: ${f.reason}`) }
        : null)
      refresh()
      if (lastGoes && unmonitor) monitoringChanged()
    } catch (err) {
      setResult({ text: refusalText(err, "Couldn't delete the files"), failed: [] })
    } finally {
      setAsking(false)
      setPending(false)
    }
  }

  const all = items.length > 0 && picked.length === items.length
  let body
  if (files.isError) body = <p className="tdf-note" role="alert">The files could not be loaded.</p>
  else if (files.isPending) body = <p className="tdf-note">Loading…</p>
  else if (items.length === 0) body = <p className="tdf-note">This title has no files.</p>
  else body = (
    <div className="tdm">
      <div className="tdm-all">
        <Checkbox label={all ? 'Clear the selection' : 'Select all files'} checked={all} indeterminate={picked.length > 0 && !all}
          onChange={(e) => setChosen(e.currentTarget.checked ? new Set(items.map((f) => f.id)) : new Set())} />
      </div>
      <ul className="tdm-files" aria-label="Files">
        {items.map((f) => {
          const facts = [f.quality?.name, f.languages.join(', '), f.release_group, formatBytes(f.size), acquisition && f.custom_format_score != null ? `Score ${f.custom_format_score}` : null].filter(Boolean)
          return (
            <li key={f.id} className="tdm-file" data-material="well">
              <div className="tdm-row">
                <Checkbox aria-label={`Select ${fileName(f.rel_path)}`} checked={chosen.has(f.id)} onChange={(e) => toggle(f.id, e.currentTarget.checked)} />
                <div className="tdm-text">
                  <p className="tdm-name" title={f.rel_path}>{f.episodes.length > 0 && <span className="tdm-code">{codes(f)}</span>}{fileName(f.rel_path)}</p>
                  <p className="tdm-facts">{facts.join(' · ')}</p>
                  {acquisition && f.health && <HealthLine file={f} health={f.health} checking={checking.has(f.id)} note={checkNotes.get(f.id)} onCheck={() => void check(f.id)} />}
                </div>
                <button type="button" className="btn tdm-edit-btn" aria-expanded={editing === f.id} aria-label={`Edit ${fileName(f.rel_path)}`}
                  onClick={() => setEditing(editing === f.id ? null : f.id)}>Edit</button>
              </div>
              {editing === f.id && <FileEditor file={f} onDone={(saved) => { setEditing(null); if (saved) refresh() }} />}
            </li>
          )
        })}
      </ul>
    </div>
  )

  return (
    <TitleDialog wide title={title.kind === 'series' ? 'Manage Episodes' : 'Manage Files'} description={title.title} onClose={onClose}
      footer={<>
        {result && (
          <div className="tdf-error drawer-foot-start" role="alert">
            <p>{result.text}</p>
            {result.failed.length > 0 && <ul className="tdf-failed">{result.failed.map((f) => <li key={f}>{f}</li>)}</ul>}
          </div>
        )}
        <button type="button" className="btn danger" disabled={picked.length === 0} onClick={() => { if (wholeMovie) { onDeleteTitle(); return } setResult(null); setUnmonitor(true); setAsking(true) }}>
          {picked.length > 0 && !wholeMovie ? `Delete ${picked.length}` : 'Delete'}
        </button>
        <button type="button" className="btn" onClick={onClose}>Close</button>
      </>}>
      {body}
      {asking && (
        <ConfirmDialog layer="page" title={picked.length === 1 ? 'Delete 1 file?' : `Delete ${picked.length} files?`} tone="danger" confirmLabel="Delete" pending={pending} pendingLabel="Deleting…"
          onConfirm={() => void remove()} onCancel={() => setAsking(false)}>
          <p>The files are deleted from disk. This cannot be undone.</p>
          {lastGoes && <StopMonitoring checked={unmonitor} onChange={setUnmonitor} />}
          <ul className="tdf-failed">{picked.map((f) => <li key={f.id}>{f.rel_path}</li>)}</ul>
        </ConfirmDialog>
      )}
    </TitleDialog>
  )
}
