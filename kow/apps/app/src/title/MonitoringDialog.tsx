// The Monitoring dialog of a title, as Sonarr's: for a series the series flag, a preset, and the seasons with their
// episodes, each with a tick box, saved together; for a film one switch. Nothing is sent before Save.
import { useId, useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Checkbox, ChevronIcon, Select, Switch, useErrorToast, type components, DrawerCancel } from '@kow/shared'
import {
  applyPreset, monitoringQuery, saveSettings, setEpisodesMonitored, setSeasonMonitored, titleSettingsKey, titleSettingsQuery,
  type Preset, type SeriesMonitoring,
} from '../queries/titleAdmin'
import { seriesEpisodesQuery } from '../queries/titles'
import { TitleDialog } from './TitleDialog'
import { seasonLabel } from './detail/model'
import { markOld } from '../changed'
import './MonitoringDialog.css'

type EpisodeMonitoring = components['schemas']['EpisodeMonitoring']
type SeriesEpisodeItem = components['schemas']['SeriesEpisodeItem']

/** moss's presets, with Sonarr's names. */
export const PRESETS: Array<{ value: Preset; label: string }> = [
  { value: 'all', label: 'All Episodes' },
  { value: 'future', label: 'Future Episodes' },
  { value: 'missing', label: 'Missing Episodes' },
  { value: 'existing', label: 'Existing Episodes' },
  { value: 'recent', label: 'Recent Episodes' },
  { value: 'pilot', label: 'Pilot Episode' },
  { value: 'first_season', label: 'First Season' },
  { value: 'last_season', label: 'Last Season' },
  { value: 'monitor_specials', label: 'Monitor Specials' },
  { value: 'unmonitor_specials', label: 'Unmonitor Specials' },
  { value: 'none', label: 'None' },
]

/** The presets whose result kownip can show before Save: the rule needs only the season and episode numbers. The
    others need the air dates and files as moss sees them, so moss applies them on Save. */
const RULES: Partial<Record<Preset, (e: EpisodeMonitoring, last: number) => boolean>> = {
  all: () => true,
  none: () => false,
  pilot: (e) => e.season === 1 && e.number === 1,
  first_season: (e) => e.season === 1,
  last_season: (e, last) => e.season === last,
}

/** The flags after a preset, by moss's rule (setSeriesMonitoring), or null when kownip cannot know them before Save.
    The specials presets change season 0 only; the others change every season but 0. A changed season is monitored
    when one of its episodes is. Every preset but `none` turns the series on. */
export function previewPreset(data: SeriesMonitoring, preset: Preset): SeriesMonitoring | null {
  const specials = preset === 'monitor_specials' || preset === 'unmonitor_specials'
  const rule = specials ? () => preset === 'monitor_specials' : RULES[preset]
  if (!rule) return null
  const touched = (season: number) => (specials ? season === 0 : season !== 0)
  const last = Math.max(0, ...data.seasons.map((s) => s.number), ...data.episodes.map((e) => e.season))
  const episodes = data.episodes.map((e) => (touched(e.season) ? { ...e, monitored: rule(e, last) } : e))
  const seasons = data.seasons.map((s) => (touched(s.number) ? { ...s, monitored: episodes.some((e) => e.season === s.number && e.monitored) } : s))
  return { ...data, monitored: specials || preset !== 'none' ? true : data.monitored, seasons, episodes }
}

/** The most episode ids moss takes in one call. */
export const EPISODE_BATCH = 1000

export interface MonitoringChanges {
  series?: boolean
  seasons: Array<{ id: string; monitored: boolean }>
  /** The episode calls: the ids to turn on, then the ids to turn off, at most EPISODE_BATCH in one call. */
  episodes: Array<{ ids: string[]; monitored: boolean }>
}

/** What to send. A flag the person changed (it differs in `draft` from `base`) is sent when moss holds another value
    (`after`: the flags after the preset, or as read when there is none). */
export function monitoringChanges(base: SeriesMonitoring, draft: SeriesMonitoring, after: SeriesMonitoring): MonitoringChanges {
  const wants = <T extends { id: string; monitored: boolean }>(from: T[], to: T[], now: T[]) => {
    const was = new Map(from.map((x) => [x.id, x.monitored]))
    const held = new Map(now.map((x) => [x.id, x.monitored]))
    return to.filter((x) => was.get(x.id) !== x.monitored && held.get(x.id) !== x.monitored).map((x) => ({ id: x.id, monitored: x.monitored }))
  }
  const episodes = wants(base.episodes, draft.episodes, after.episodes)
  const calls: MonitoringChanges['episodes'] = []
  for (const monitored of [true, false]) {
    const ids = episodes.filter((e) => e.monitored === monitored).map((e) => e.id)
    for (let i = 0; i < ids.length; i += EPISODE_BATCH) calls.push({ ids: ids.slice(i, i + EPISODE_BATCH), monitored })
  }
  const series = draft.monitored !== base.monitored && draft.monitored !== after.monitored ? draft.monitored : undefined
  return { ...(series === undefined ? {} : { series }), seasons: wants(base.seasons, draft.seasons, after.seasons), episodes: calls }
}

const isEmpty = (c: MonitoringChanges) => c.series === undefined && c.seasons.length === 0 && c.episodes.length === 0
const episodeName = (season: number, n: number) => (season === 0 ? `Special ${n}` : `Season ${season} episode ${n}`)
const airDate = (d?: string | null) => (d ? new Date(d).toLocaleDateString(undefined, { month: 'short', day: 'numeric', year: 'numeric', timeZone: d.length === 10 ? 'UTC' : undefined }) : '')

function Footer({ saving, canSave, onSave }: { saving: boolean; canSave: boolean; onSave: () => void }) {
  return (
    <>
      <DrawerCancel />
      <button type="button" className="btn primary" disabled={saving || !canSave} onClick={onSave}>{saving ? 'Saving…' : 'Save'}</button>
    </>
  )
}

/** The series' Monitoring dialog. The flags come from the cache the title page fills; the episode titles and air dates
    from the episode guide. */
export function SeriesMonitoringDialog({ series, onClose }: { series: { id: string; title: string }; onClose: () => void }) {
  const client = useQueryClient()
  const showError = useErrorToast()
  const flags = useQuery(monitoringQuery(series.id))
  const guide = useQuery(seriesEpisodesQuery(series.id))
  const [edits, setEdits] = useState<SeriesMonitoring | null>(null)
  const [preset, setPreset] = useState<{ value: Preset; base: SeriesMonitoring } | null>(null)
  const [open, setOpen] = useState<ReadonlySet<number>>(new Set())
  const [saving, setSaving] = useState(false)
  const uid = useId()
  const data = flags.data
  const draft = edits ?? data

  const change = (next: (m: SeriesMonitoring) => SeriesMonitoring) => { if (draft) setEdits(next(draft)) }
  /** Turning the series off drops the unsaved preset and season and episode changes: they are hidden while it is off,
      and Save would otherwise send changes nobody can see. */
  const setSeries = (monitored: boolean) => {
    if (monitored || !data) return change((m) => ({ ...m, monitored }))
    setPreset(null)
    setEdits({ ...data, monitored: false })
  }
  // The season box sets the season and every episode in it, so a click on it monitors (or stops) the whole season.
  const setSeason = (sid: string, monitored: boolean) => change((m) => {
    const season = m.seasons.find((s) => s.id === sid)?.number
    return {
      ...m,
      seasons: m.seasons.map((s) => (s.id === sid ? { ...s, monitored } : s)),
      episodes: m.episodes.map((e) => (e.season === season ? { ...e, monitored } : e)),
    }
  })
  // Search wants an episode only when its season is on too: turning an episode on turns its season on, or the change
  // would do nothing. Turning one off changes only that one.
  const setEpisode = (eid: string, monitored: boolean) => change((m) => {
    const season = m.episodes.find((e) => e.id === eid)?.season
    return {
      ...m,
      seasons: monitored ? m.seasons.map((s) => (s.number === season ? { ...s, monitored: true } : s)) : m.seasons,
      episodes: m.episodes.map((e) => (e.id === eid ? { ...e, monitored } : e)),
    }
  })
  const choosePreset = (value: Preset) => {
    if (!draft) return
    const shown = previewPreset(draft, value)
    if (shown) setEdits(shown)
    setPreset({ value, base: shown ?? draft })
  }
  const toggleOpen = (n: number) => setOpen((s) => { const next = new Set(s); if (!next.delete(n)) next.add(n); return next })

  const changed = !!data && !!draft && (!!preset || !isEmpty(monitoringChanges(data, draft, data)))

  const save = async () => {
    if (!data || !draft) return
    setSaving(true)
    try {
      const after = preset ? await applyPreset(series.id, preset.value) : data
      const changes = monitoringChanges(preset?.base ?? data, draft, after)
      if (changes.series !== undefined) await saveSettings({ kind: 'series', id: series.id }, { monitored: changes.series })
      for (const s of changes.seasons) await setSeasonMonitored(s.id, s.monitored)
      for (const call of changes.episodes) await setEpisodesMonitored(call)
      // The Edit dialog shows the series' own flag.
      markOld(client, titleSettingsKey({ kind: 'series', id: series.id }))
      await client.invalidateQueries({ queryKey: monitoringQuery(series.id).queryKey })
      onClose()
    } catch (err) {
      showError(err, "Couldn't save the monitoring")
      // Some of the calls can be through.
      markOld(client, titleSettingsKey({ kind: 'series', id: series.id }))
      void client.invalidateQueries({ queryKey: monitoringQuery(series.id).queryKey })
      setSaving(false)
    }
  }

  const footer = <Footer saving={saving} canSave={changed} onSave={() => void save()} />
  let body
  if (flags.isError) body = <p className="mon-note" role="alert">The monitoring could not be loaded.</p>
  else if (!draft) body = <p className="mon-note">Loading…</p>
  else {
    const facts = new Map((guide.data?.items ?? []).map((e: SeriesEpisodeItem) => [`${e.season_number}-${e.number}`, e]))
    // Specials go last, as on the title page.
    const seasons = draft.seasons.toSorted((a, b) => (a.number || Infinity) - (b.number || Infinity))
    const chosen = preset ? PRESETS.find((p) => p.value === preset.value)!.label : 'No change'
    body = (
      <div className="mon">
        <Switch label="Monitored" hint="While this is off, search skips every episode." checked={draft.monitored}
          onChange={setSeries} />
        {/* While the series is off, search skips every episode: the preset and the seasons would change nothing, so they
            are hidden. The stored season and episode flags stay, and show again when the series is turned on. */}
        {draft.monitored && <>
        <div className="mon-preset">
          <span className="mon-label" aria-hidden="true">Monitor</span>
          <Select field name="Monitor" value={chosen}
            items={PRESETS.map((p) => ({ label: p.label, checked: p.value === preset?.value, onSelect: () => choosePreset(p.value) }))} />
          {preset && <p className="mon-hint">{RULES[preset.value] || preset.value.endsWith('specials')
            ? 'The list shows the result. Save applies it.'
            : 'kownip applies this preset when you save. Changes you make below come after it.'}</p>}
        </div>
        <ul className="mon-seasons" aria-label="Seasons">
          {seasons.map((s) => {
            const eps = draft.episodes.filter((e) => e.season === s.number).toSorted((a, b) => a.number - b.number)
            const on = eps.filter((e) => e.monitored).length
            // Checked when search wants the whole season, partly checked when it wants some of it.
            const all = s.monitored && on === eps.length
            const some = s.monitored && on > 0 && on < eps.length
            const expanded = open.has(s.number)
            const listId = `${uid}-s${s.number}`
            return (
              <li key={s.id} className="mon-season" data-material="well">
                <div className="mon-season-row">
                  <Checkbox aria-label={`Monitor ${seasonLabel(s.number)}`} checked={all} indeterminate={some} onChange={() => setSeason(s.id, !all)} />
                  <button type="button" className="mon-season-btn" aria-expanded={expanded} aria-controls={listId} disabled={eps.length === 0} onClick={() => toggleOpen(s.number)}>
                    <span className="mon-season-name">{seasonLabel(s.number)}</span>
                    <span className="mon-count">{on}/{eps.length}</span>
                    {eps.length > 0 && <ChevronIcon />}
                  </button>
                </div>
                {expanded && (
                  <ul id={listId} className="mon-eps">
                    {eps.map((e) => {
                      const fact = facts.get(`${e.season}-${e.number}`)
                      return (
                        <li key={e.id}>
                          <label className="mon-ep">
                            <Checkbox aria-label={`Monitor ${episodeName(e.season, e.number)}`} checked={e.monitored} onChange={(ev) => setEpisode(e.id, ev.currentTarget.checked)} />
                            <span className="mon-ep-n">{e.number}</span>
                            <span className="mon-ep-title">{fact?.title || `Episode ${e.number}`}</span>
                            <span className="mon-ep-date">{airDate(fact?.air_date)}</span>
                          </label>
                        </li>
                      )
                    })}
                  </ul>
                )}
              </li>
            )
          })}
        </ul>
        </>}
      </div>
    )
  }
  return <TitleDialog title="Series Monitoring" description={series.title} footer={footer} unsaved={changed && !saving} onClose={onClose}>{body}</TitleDialog>
}

/** The film's Monitoring dialog: one switch, saved through the film's settings. */
export function MovieMonitoringDialog({ movie, onClose }: { movie: { id: string; title: string }; onClose: () => void }) {
  const client = useQueryClient()
  const showError = useErrorToast()
  const ref = { kind: 'movie', id: movie.id } as const
  const settings = useQuery(titleSettingsQuery(ref))
  const [edited, setEdited] = useState<boolean | null>(null)
  const [saving, setSaving] = useState(false)
  const held = settings.data?.monitored
  const monitored = edited ?? held
  const changed = monitored !== undefined && monitored !== held

  const save = async () => {
    if (monitored === undefined) return
    setSaving(true)
    try {
      await saveSettings(ref, { monitored })
      await client.invalidateQueries({ queryKey: titleSettingsKey(ref) })
      onClose()
    } catch (err) {
      showError(err, "Couldn't save the monitoring")
      setSaving(false)
    }
  }

  return (
    <TitleDialog title="Monitoring" description={movie.title} unsaved={changed && !saving} onClose={onClose}
      footer={<Footer saving={saving} canSave={changed} onSave={() => void save()} />}>
      {settings.isError ? <p className="mon-note" role="alert">The monitoring could not be loaded.</p>
        : monitored === undefined ? <p className="mon-note">Loading…</p>
        : <div className="mon"><Switch label="Monitored" checked={monitored} onChange={setEdited} /></div>}
    </TitleDialog>
  )
}
