// The Edit dialog of a title, as Sonarr's and Radarr's: monitored, quality profile, tags, the series options (series
// type, monitor new seasons, episode numbering) or the film's minimum availability, and the folder. Save sends only the changed fields.
// A new folder moves the files, so Save asks first. Without acquisition only the episode numbering and the
// folder show.
import { useId, useState, type ReactNode } from 'react'
import { useQuery, useQueryClient, type QueryClient } from '@tanstack/react-query'
import { ConfirmDialog, Select, Switch, TextInput, useAcquisition, useToast, DrawerCancel } from '@kow/shared'
import { TitleDialog } from './TitleDialog'
import { TagField } from './TagField'
import { continueKeys, seriesEpisodesKeys, seriesProgressKeys, titleKeys } from '../queries/titles'
import { refreshAcquisition } from './acquisition'
import { jobsChanged, markOld } from '../changed'
import { normalizeTag, refusalText, refusedField, tagProblem } from './titleAdmin'
import {
  monitoringQuery, saveSettings, tagsQuery, titleSettingsKey, titleSettingsQuery,
  type MovieSettings, type SeriesSettings, type SettingsPatch, type TitleRef,
} from '../queries/titleAdmin'
import { qualityProfilesQuery } from '../queries/qualities'

type Settings = SeriesSettings | MovieSettings
type Draft = {
  monitored: boolean
  profile_id: string | null
  tags: string[]
  path: string | null
  series_type?: SeriesSettings['series_type']
  monitor_new_seasons?: SeriesSettings['monitor_new_seasons']
  episode_order?: SeriesSettings['episode_order']
  minimum_availability?: MovieSettings['minimum_availability']
}

export const SERIES_TYPES: Array<{ value: SeriesSettings['series_type']; label: string }> = [
  { value: 'standard', label: 'Standard' }, { value: 'daily', label: 'Daily' }, { value: 'anime', label: 'Anime' },
]
export const NEW_SEASONS: Array<{ value: SeriesSettings['monitor_new_seasons']; label: string }> = [
  { value: 'all', label: 'All Seasons' }, { value: 'none', label: 'None' },
]
export const EPISODE_ORDERS: Array<{ value: SeriesSettings['episode_order']; label: string }> = [
  { value: 'seasons', label: 'Seasons and episodes' }, { value: 'absolute', label: 'Absolute' },
]
export const AVAILABILITY: Array<{ value: MovieSettings['minimum_availability']; label: string }> = [
  { value: 'announced', label: 'Announced' }, { value: 'in_cinemas', label: 'In Cinemas' }, { value: 'released', label: 'Released' },
]

const draftOf = (s: Settings): Draft => ({
  monitored: s.monitored, profile_id: s.profile_id, tags: s.tags, path: s.path,
  ...('series_type' in s ? { series_type: s.series_type, monitor_new_seasons: s.monitor_new_seasons, episode_order: s.episode_order } : { minimum_availability: s.minimum_availability }),
})

/** The body to send: the fields of `draft` that differ from `base`. A path is compared without its outer slashes. */
export function settingsPatch(base: Draft, draft: Draft): SettingsPatch {
  const patch: SettingsPatch = {}
  if (draft.monitored !== base.monitored) patch.monitored = draft.monitored
  if (draft.profile_id !== base.profile_id) patch.profile_id = draft.profile_id
  if (draft.tags.join() !== base.tags.join()) patch.tags = draft.tags
  if (draft.series_type && draft.series_type !== base.series_type) patch.series_type = draft.series_type
  if (draft.monitor_new_seasons && draft.monitor_new_seasons !== base.monitor_new_seasons) patch.monitor_new_seasons = draft.monitor_new_seasons
  if (draft.episode_order && draft.episode_order !== base.episode_order) patch.episode_order = draft.episode_order
  if (draft.minimum_availability && draft.minimum_availability !== base.minimum_availability) patch.minimum_availability = draft.minimum_availability
  if (draft.path !== null && trimSlashes(draft.path) !== trimSlashes(base.path ?? '')) patch.path = trimSlashes(draft.path)
  return patch
}
const trimSlashes = (p: string) => p.trim().replace(/^\/+|\/+$/g, '')

/** A labelled control. The Select names itself, so its label is only for the eye. */
export function Row({ label, hint, error, children }: { label: string; hint?: string; error?: string; children: ReactNode }) {
  return (
    <div className="tdf-field">
      <span className="tdf-label" aria-hidden="true">{label}</span>
      {children}
      {hint && <span className="tdf-hint">{hint}</span>}
      {error && <span className="tdf-error" role="alert">{error}</span>}
    </div>
  )
}

const choose = <T extends string>(options: Array<{ value: T; label: string }>, value: T | undefined, set: (v: T) => void) =>
  options.map((o) => ({ label: o.label, checked: o.value === value, onSelect: () => set(o.value) }))

/** Loads the seasons, episodes, progress, monitoring and requests of series `id` again. */
function reloadSeasons(client: QueryClient, id: string) {
  for (const key of [titleKeys.one(id), seriesEpisodesKeys.series(id), seriesProgressKeys.series(id), continueKeys.series(id), monitoringQuery(id).queryKey]) {
    void client.invalidateQueries({ queryKey: key })
  }
  void refreshAcquisition(client)
}

export function EditTitleDialog({ title, onClose }: { title: TitleRef; onClose: () => void }) {
  const client = useQueryClient()
  const toast = useToast()
  const uid = useId()
  const settings = useQuery(titleSettingsQuery(title))
  const acquisition = useAcquisition()
  const profiles = useQuery({ ...qualityProfilesQuery(), enabled: acquisition })
  const [edits, setEdits] = useState<Draft | null>(null)
  const [tagText, setTagText] = useState('')
  const [askMove, setAskMove] = useState(false)
  const [saving, setSaving] = useState(false)
  const [refusal, setRefusal] = useState<{ field?: string; text: string } | null>(null)
  const base = settings.data ? draftOf(settings.data) : null
  const draft = edits ?? base
  const set = (change: Partial<Draft>) => { if (draft) { setEdits({ ...draft, ...change }); setRefusal(null) } }

  // A tag typed but not added with Enter is added on Save, when it is valid.
  const pendingTag = normalizeTag(tagText)
  const tagError = pendingTag ? tagProblem(pendingTag) : null
  const final = draft && pendingTag && !tagError && !draft.tags.includes(pendingTag) ? { ...draft, tags: [...draft.tags, pendingTag].toSorted() } : draft
  const patch = base && final ? settingsPatch(base, final) : {}
  const changed = Object.keys(patch).length > 0
  const moves = patch.path !== undefined

  const send = async () => {
    setSaving(true)
    setRefusal(null)
    try {
      const res = await saveSettings(title, patch)
      void client.invalidateQueries({ queryKey: titleSettingsKey(title) })
      if (patch.tags) { void client.invalidateQueries({ queryKey: tagsQuery().queryKey }); markOld(client, ['request-options']) }
      if (patch.monitored !== undefined && title.kind === 'series') void client.invalidateQueries({ queryKey: monitoringQuery(title.id).queryKey })
      // moss moves the episodes to the new seasons before it answers, so the title page loads them again.
      if (patch.episode_order) reloadSeasons(client, title.id)
      if (res && 'promoted' in res) { jobsChanged(client); toast('Moving the files. The job runs in the background.') }
      onClose()
    } catch (err) {
      setAskMove(false)
      setSaving(false)
      const field = refusedField(err)
      setRefusal({ field: field === 'tags' || field === 'path' ? field : undefined, text: refusalText(err, "Couldn't save the changes") })
    }
  }
  const save = () => {
    if (tagError) { setRefusal({ field: 'tags', text: tagError }); return }
    if (moves) setAskMove(true)
    else void send()
  }

  const footer = (
    <>
      {refusal && !refusal.field && <p className="tdf-error drawer-foot-start" role="alert">{refusal.text}</p>}
      <DrawerCancel />
      <button type="button" className="btn primary" disabled={saving || !changed} onClick={save}>{saving ? 'Saving…' : 'Save'}</button>
    </>
  )

  let body
  if (settings.isError) body = <p className="tdf-note" role="alert">The settings could not be loaded.</p>
  else if (!draft) body = <p className="tdf-note">Loading…</p>
  else {
    const profileItems = [
      { label: 'Library default', checked: draft.profile_id === null, onSelect: () => set({ profile_id: null }) },
      ...(profiles.data?.items ?? []).map((p) => ({ label: p.name, checked: p.id === draft.profile_id, onSelect: () => set({ profile_id: p.id }) })),
    ]
    const profileName = draft.profile_id === null ? 'Library default' : profiles.data?.items.find((p) => p.id === draft.profile_id)?.name ?? (profiles.isPending ? 'Loading…' : 'Unknown profile')
    body = (
      <div className="tdf">
        {acquisition && <>
          <Switch label="Monitored" hint={title.kind === 'series' ? 'While this is off, search skips every episode.' : 'While this is off, search skips this movie.'}
            checked={draft.monitored} onChange={(monitored) => set({ monitored })} />
          <Row label="Quality profile">
            <Select field name="Quality profile" value={profileName} items={profileItems} />
          </Row>
        </>}
        {title.kind === 'series' ? <>
          {acquisition && <>
            <Row label="Series type" hint="How episodes are numbered in release names.">
              <Select field name="Series type" value={SERIES_TYPES.find((o) => o.value === draft.series_type)?.label ?? ''} items={choose(SERIES_TYPES, draft.series_type, (series_type) => set({ series_type }))} />
            </Row>
            <Row label="Monitor new seasons" hint="Whether a season that is added later is monitored.">
              <Select field name="Monitor new seasons" value={NEW_SEASONS.find((o) => o.value === draft.monitor_new_seasons)?.label ?? ''} items={choose(NEW_SEASONS, draft.monitor_new_seasons, (monitor_new_seasons) => set({ monitor_new_seasons }))} />
            </Row>
          </>}
          <Row label="Episode numbering" hint="Absolute puts all episodes in season 1, numbered 1, 2, 3 and on. Files keep their names.">
            <Select field name="Episode numbering" value={EPISODE_ORDERS.find((o) => o.value === draft.episode_order)?.label ?? ''} items={choose(EPISODE_ORDERS, draft.episode_order, (episode_order) => set({ episode_order }))} />
          </Row>
        </> : acquisition && (
          <Row label="Minimum availability" hint="When search starts to look for the movie.">
            <Select field name="Minimum availability" value={AVAILABILITY.find((o) => o.value === draft.minimum_availability)?.label ?? ''} items={choose(AVAILABILITY, draft.minimum_availability, (minimum_availability) => set({ minimum_availability }))} />
          </Row>
        )}
        {acquisition && <TagField label="Tags" value={draft.tags} onChange={(tags) => set({ tags })} text={tagText} onText={(t) => { setTagText(t); if (refusal?.field === 'tags') setRefusal(null) }}
          error={refusal?.field === 'tags' ? refusal.text : undefined} />}
        <div className="tdf-field">
          <label htmlFor={`${uid}-path`}>Path</label>
          <span id={`${uid}-path-hint`} className="tdf-hint">
            {draft.path === null ? 'The title has no files, so there is no folder to move.' : 'The folder in the library. A new folder moves the files.'}
          </span>
          <TextInput id={`${uid}-path`} value={draft.path ?? ''} disabled={draft.path === null} autoCapitalize="none" autoCorrect="off" spellCheck={false}
            aria-describedby={`${uid}-path-hint${refusal?.field === 'path' ? ` ${uid}-path-error` : ''}`} aria-invalid={refusal?.field === 'path' ? true : undefined}
            onChange={(e) => set({ path: e.currentTarget.value })} />
          {refusal?.field === 'path' && <span id={`${uid}-path-error`} className="tdf-error" role="alert">{refusal.text}</span>}
        </div>
      </div>
    )
  }

  return (
    <TitleDialog title="Edit" description={title.title} footer={footer} unsaved={(changed || !!pendingTag) && !saving} onClose={onClose}>
      {body}
      {askMove && (
        <ConfirmDialog layer="page" title="Move files?" confirmLabel="Move" pending={saving} pendingLabel="Moving…" onConfirm={() => void send()} onCancel={() => setAskMove(false)}>
          <p>kownip moves the files of {title.title} from "{base?.path}" to "{patch.path}".</p>
          <p>A job moves the files in the background. The other changes are saved now.</p>
        </ConfirmDialog>
      )}
    </TitleDialog>
  )
}
