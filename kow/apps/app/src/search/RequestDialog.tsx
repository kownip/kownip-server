// The Request dialog, as Seerr's. It has two views. The first has the common choices: the seasons of a series, the
// library, and the quality profile and tags for a caller with the `request_advanced` permission. That caller also has
// More options: the download client, the series options (monitor, monitor new seasons, series type) or the film's minimum
// availability, the folder name, Search now and the server. The choices and defaults come from GET /requests/options.
// Request sends only what differs from the defaults.
import { useEffect, useId, useRef, useState, type RefObject } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Checkbox, ChevronIcon, Select, Switch, TextInput, getConfig, imageWidthFor, posterSrc, titleMetadataQuery, usePhoneLayout } from '@kow/shared'
import { TitleDialog } from '../title/TitleDialog'
import { TagField } from '../title/TagField'
import { AVAILABILITY, NEW_SEASONS, Row, SERIES_TYPES } from '../title/EditTitleDialog'
import { normalizeTag, refusedField, tagProblem } from '../title/titleAdmin'
import { MONITORS, draftFrom, folderProblem, isRequestExists, knownServers, libraryProfile, librarySeasons, moreSummary, requestBody, requestRefusal, seasonName, seasonsForLibrary, takenIn, useCreateRequest, useNoLibraryReason, useRequestInFlight, type RequestDraft, type Taken } from './requests'
import { myRequestsQuery, requestOptionsQuery, type RequestOptions, type TitleRequestCreated } from '../queries/requests'
import './RequestDialog.css'

const choose = <T extends string>(options: Array<{ value: T; label: string }>, value: T, set: (v: T) => void) =>
  options.map((o) => ({ label: o.label, checked: o.value === value, onSelect: () => set(o.value) }))
const labelOf = <T extends string>(options: Array<{ value: T; label: string }>, value: T) => options.find((o) => o.value === value)?.label ?? value

const REQUEST_NEW_SEASONS: Array<{ value: 'auto' | 'all' | 'none'; label: string }> = [{ value: 'auto', label: 'Automatic' }, ...NEW_SEASONS]

const PROTOCOL: Record<string, string> = { usenet: 'Usenet', torrent: 'Torrent' }

/** The fields a refusal is shown under, and whether the field is in More options. Any other refusal shows in the footer. */
const FIELDS: Record<string, 'main' | 'more'> = { tags: 'main', folder: 'more', client_id: 'more' }

type Refusal = { field?: string; text: string }
/** The view on the screen. `motion` is the side it comes in from; the first one has none. */
type View = { name: 'main' | 'more'; motion?: 'forward' | 'back' }
type SetDraft = (change: Partial<RequestDraft>) => void

export function RequestDialog({ metadataId, title, onClose, onDone }: {
  metadataId: string
  /** The title's name, under the dialog's heading. */
  title: string
  onClose: () => void
  /** After moss took the request. */
  onDone?: (created: TitleRequestCreated) => void
}) {
  const options = useQuery(requestOptionsQuery(metadataId))
  const create = useCreateRequest(metadataId)
  // A request for this title from any component (the card) blocks this one too.
  const sending = useRequestInFlight(metadataId)
  // moss's record of a title that no library holds has a poster and no backdrop.
  const art = posterSrc(useQuery(titleMetadataQuery(metadataId)).data?.poster_url, getConfig().apiBase, imageWidthFor(680))
  const phone = usePhoneLayout()
  const [view, setView] = useState<View>({ name: 'main' })
  const [refusal, setRefusal] = useState<Refusal | null>(null)
  const [draft, setDraft] = useState<RequestDraft | null>(null)
  const [tagText, setTagText] = useState('')
  const o = options.data
  const noLibrary = useNoLibraryReason(o)
  const form = draft ?? (o ? draftFrom(o) : null)
  const set: SetDraft = (change) => {
    if (!form) return
    setDraft({ ...form, ...change })
    if (refusal && (!refusal.field || refusal.field in change)) setRefusal(null)
  }

  // A tag typed but not added with Enter goes too, when it is valid.
  const pendingTag = normalizeTag(tagText)
  const tagError = pendingTag ? tagProblem(pendingTag) : null
  const folderError = form ? folderProblem(form.folder) : null
  const series = o?.kind === 'series'
  const requests = useQuery(myRequestsQuery()).data
  const taken = o && form ? takenIn(requests, metadataId, form.library_id, !!series, librarySeasons(o, form.library_id)) : null

  const tagged = form && pendingTag && !tagError && !form.tags.includes(pendingTag) ? { ...form, tags: [...form.tags, pendingTag].toSorted() } : form
  // A season that is asked for or here already is not asked for.
  const final = tagged && taken ? { ...tagged, seasons: tagged.seasons.filter((n) => !taken.requested.has(n) && !taken.complete.has(n)) } : tagged
  // The specials of a series can still be picked when nothing else is left.
  const nothingLeft = !!taken?.all && !(series && final && final.seasons.length > 0)
  const noSeasons = !nothingLeft && !!(o && series && final && librarySeasons(o, final.library_id).length > 0 && final.seasons.length === 0)

  const more = view.name === 'more'
  const showMore = () => setView({ name: 'more', motion: 'forward' })
  const showMain = () => setView({ name: 'main', motion: 'back' })
  const body = useRef<HTMLDivElement>(null)
  const moreButton = useRef<HTMLButtonElement>(null)
  const shown = useRef(view.name)
  // More options starts at its top, with focus on the refused field or else on the first control. Back on the request,
  // focus returns to the button that opened it.
  useEffect(() => {
    if (shown.current === view.name) return
    shown.current = view.name
    const el = body.current
    if (view.name === 'main' || !el) { moreButton.current?.focus(); return }
    el.scrollTop = 0
    const fields = el.querySelector('.rqd-view')
    ;(fields?.querySelector<HTMLElement>('[aria-invalid="true"]') ?? fields?.querySelector<HTMLElement>('button, input'))?.focus()
  }, [view.name])
  // A refused field on the first view takes focus (Request is only there).
  useEffect(() => {
    if (refusal?.field && FIELDS[refusal.field] === 'main') body.current?.querySelector<HTMLElement>('.rqd-view [aria-invalid="true"]')?.focus()
  }, [refusal])

  /** Shows why the request was refused: under its field in More options, or in the footer. */
  const refuse = (text: string, field?: string) => {
    const where = o?.advanced && field ? FIELDS[field] : undefined
    setRefusal({ field: where ? field : undefined, text })
    if (where === 'more') showMore()
  }

  const send = async () => {
    if (!o || !final) return
    if (tagError) { refuse(tagError, 'tags'); return }
    if (folderError) return
    setRefusal(null)
    try {
      const { created } = await create.mutateAsync(requestBody(o, final))
      onDone?.(created)
      onClose()
    } catch (err) {
      // The hook said "Already requested." and reloads the list: the card shows the open request.
      if (isRequestExists(err)) { onClose(); return }
      refuse(requestRefusal(err), refusedField(err))
    }
  }

  const footer = more ? <button type="button" className="btn primary" onClick={showMain}>Done</button> : (
    <>
      {refusal && !refusal.field && <p className="tdf-error drawer-foot-start" role="alert">{refusal.text}</p>}
      <button type="button" className="btn" onClick={onClose}>{noLibrary ? 'Close' : 'Cancel'}</button>
      {!noLibrary && (
        <button type="button" className="btn primary" disabled={!o || sending || nothingLeft || noSeasons || !!folderError || !form?.library_id} onClick={() => void send()}>
          {create.isPending ? 'Requesting…' : noSeasons ? 'Select seasons' : 'Request'}
        </button>
      )}
    </>
  )

  let content
  if (options.isError) content = <p className="tdf-note" role="alert">{requestRefusal(options.error)}</p>
  else if (!o || !form || !final) content = <p className="tdf-note">Loading…</p>
  // No choice in the form can work without a library, so the reason stands in its place.
  else if (noLibrary) content = <p className="tdf-note" role="alert">{noLibrary}</p>
  else {
    content = (
      <div key={view.name} className="tdf rqd-view" data-motion={view.motion}>
        {more
          ? <MoreOptions o={o} form={form} set={set} refusal={refusal} folderError={folderError} />
          : <MainChoices o={o} form={form} set={set} taken={taken} nothingLeft={nothingLeft} tagText={tagText} setTagText={setTagText} refusal={refusal}
            summary={moreSummary(o, final)} folderError={folderError} onMore={showMore} moreButton={moreButton} />}
      </div>
    )
  }

  const heading = !o ? 'Request' : series ? 'Request series' : 'Request movie'
  return (
    // A drag down leaves the phone's sheet off the screen, so there a close always closes the dialog.
    <TitleDialog title={more ? 'More options' : heading} description={title} footer={footer} className="rqd" bodyRef={body}
      back={more ? { label: 'Back to the request', onBack: showMain } : undefined} onClose={more && !phone ? showMain : onClose}>
      {art && <img className="rqd-art" src={art} alt="" />}
      {content}
    </TitleDialog>
  )
}

function MainChoices({ o, form, set, taken, nothingLeft, tagText, setTagText, refusal, summary, folderError, onMore, moreButton }: {
  o: RequestOptions
  form: RequestDraft
  set: SetDraft
  /** What cannot be asked for in the picked library. */
  taken: Taken | null
  /** Nothing is left to ask for in the picked library. */
  nothingLeft: boolean
  tagText: string
  setTagText: (text: string) => void
  refusal: Refusal | null
  /** The line under More options. */
  summary: string
  folderError: string | null
  onMore: () => void
  moreButton: RefObject<HTMLButtonElement | null>
}) {
  const uid = useId()
  const library = o.libraries.find((l) => l.id === form.library_id)
  const profileId = form.profile_id ?? libraryProfile(o, form.library_id)
  const profileName = o.profiles.find((p) => p.id === profileId)?.name ?? 'Library default'

  return (
    <>
      {o.kind === 'series' && <SeasonPicker o={o} form={form} set={set} taken={taken} />}
      <div className="rqd-grid">
        {o.advanced && (
          <Row label="Quality profile">
            <Select field name="Quality profile" value={profileName}
              items={o.profiles.map((p) => ({ label: p.name, checked: p.id === profileId, onSelect: () => set({ profile_id: p.id }) }))} />
          </Row>
        )}
        <Row label="Library" hint={nothingLeft ? 'Nothing is left to request in this library.' : undefined}>
          <Select field name="Library" value={library?.name ?? 'Pick a library'}
            items={o.libraries.map((l) => ({ label: l.name, checked: l.id === form.library_id, onSelect: () => set({ library_id: l.id, profile_id: null, seasons: seasonsForLibrary(o, form, l.id) }) }))} />
        </Row>
      </div>
      {o.advanced && (
        <TagField label="Tags" value={form.tags} onChange={(tags) => set({ tags })} text={tagText} onText={setTagText} known={o.tags}
          error={refusal?.field === 'tags' ? refusal.text : undefined} />
      )}
      {o.advanced && (
        <button ref={moreButton} type="button" className="rqd-more" data-material="well" aria-labelledby={`${uid}-more`} aria-describedby={`${uid}-sum`} onClick={onMore}>
          <span className="rqd-more-text">
            <span id={`${uid}-more`} className="rqd-more-label">More options</span>
            <span id={`${uid}-sum`} className="rqd-more-sum" data-error={folderError ? '' : undefined}>{folderError ? 'Check the folder name.' : summary}</span>
          </span>
          <ChevronIcon />
        </button>
      )}
    </>
  )
}

function SeasonPicker({ o, form, set, taken }: { o: RequestOptions; form: RequestDraft; set: SetDraft; taken: Taken | null }) {
  const uid = useId()
  const seasons = librarySeasons(o, form.library_id)
  const mark = (n: number) => (taken?.requested.has(n) ? 'Requested' : taken?.complete.has(n) ? 'In library' : null)
  const numbers = seasons.map((s) => s.number).filter((n) => !mark(n))
  const picked = new Set(form.seasons)
  const all = numbers.length > 0 && numbers.every((n) => picked.has(n))
  const toggle = (n: number, on: boolean) => set({ seasons: on ? [...form.seasons, n] : form.seasons.filter((s) => s !== n) })

  return (
    <fieldset className="rqd-seasons">
      <legend className="sr">Seasons</legend>
      {seasons.length === 0 ? (
        <p className="tdf-hint">The guide has no seasons for this series. kownip requests every season it finds later.</p>
      ) : (
        <div className="rqd-season-table" data-material="well">
          <label className="rqd-season-row is-head" htmlFor={`${uid}-all`}>
            <Checkbox id={`${uid}-all`} aria-label="All seasons" checked={all} indeterminate={numbers.some((n) => picked.has(n)) && !all}
              disabled={numbers.length === 0} onChange={(e) => set({ seasons: e.currentTarget.checked ? numbers : [] })} />
            <span>Season</span>
            <span>Episodes</span>
            <span>Year</span>
          </label>
          <ul className="rqd-season-list">
            {seasons.map((s) => (
              <li key={s.number}>
                <label className="rqd-season-row">
                  <Checkbox aria-label={seasonName({ number: s.number })} aria-describedby={`${uid}-${s.number}-count ${uid}-${s.number}-year`}
                    checked={picked.has(s.number) && !mark(s.number)} disabled={!!mark(s.number)} onChange={(e) => toggle(s.number, e.currentTarget.checked)} />
                  <span className="rqd-season-name">{seasonName(s)}{mark(s.number) && <span className="rqd-season-asked">{mark(s.number)}</span>}</span>
                  <span id={`${uid}-${s.number}-count`}>{s.episode_count}<span className="sr">{s.episode_count === 1 ? ' episode' : ' episodes'}</span></span>
                  <span id={`${uid}-${s.number}-year`}>{s.air_date?.slice(0, 4)}</span>
                </label>
              </li>
            ))}
          </ul>
        </div>
      )}
    </fieldset>
  )
}

function MoreOptions({ o, form, set, refusal, folderError }: {
  o: RequestOptions
  form: RequestDraft
  set: SetDraft
  refusal: Refusal | null
  folderError: string | null
}) {
  const uid = useId()
  const servers = knownServers()
  const clientName = (id: string | null) => {
    const c = o.clients.find((x) => x.id === id)
    return c ? `${c.name} (${PROTOCOL[c.protocol] ?? c.protocol})` : 'Automatic'
  }
  const fieldError = (field: string) => (refusal?.field === field ? refusal.text : undefined)
  const folderShown = folderError ?? fieldError('folder')

  return (
    <>
      <div className="rqd-grid">
        <Row label="Download client" hint="Automatic lets kownip pick the client when it grabs a release." error={fieldError('client_id')}>
          <Select field name="Download client" value={clientName(form.client_id)}
            items={[
              { label: 'Automatic', checked: form.client_id === null, onSelect: () => set({ client_id: null }) },
              ...o.clients.map((c) => ({ label: clientName(c.id), checked: c.id === form.client_id, onSelect: () => set({ client_id: c.id }) })),
            ]} />
        </Row>
        {o.kind === 'series' ? <>
          <Row label="Monitor" hint="The episodes of the selected seasons that kownip monitors.">
            <Select field name="Monitor" value={labelOf(MONITORS, form.monitor)} items={choose(MONITORS, form.monitor, (monitor) => set({ monitor }))} />
          </Row>
          <Row label="Monitor new seasons" hint="Seasons that are not listed yet. Automatic: on when you request every season. A series in your library keeps its setting.">
            <Select field name="Monitor new seasons" value={labelOf(REQUEST_NEW_SEASONS, form.monitor_new_seasons ?? 'auto')}
              items={choose(REQUEST_NEW_SEASONS, form.monitor_new_seasons ?? 'auto', (value) => set({ monitor_new_seasons: value === 'auto' ? null : value }))} />
          </Row>
          <Row label="Series type" hint="How episodes are numbered in release names.">
            <Select field name="Series type" value={labelOf(SERIES_TYPES, form.series_type)} items={choose(SERIES_TYPES, form.series_type, (series_type) => set({ series_type }))} />
          </Row>
        </> : (
          <Row label="Minimum availability" hint="When search starts to look for the movie.">
            <Select field name="Minimum availability" value={labelOf(AVAILABILITY, form.minimum_availability)}
              items={choose(AVAILABILITY, form.minimum_availability, (minimum_availability) => set({ minimum_availability }))} />
          </Row>
        )}
      </div>
      <div className="tdf-field">
        <label htmlFor={`${uid}-folder`}>Folder name</label>
        <span id={`${uid}-folder-hint`} className="tdf-hint">One folder in the library. Leave it empty to use the library's naming scheme.</span>
        <TextInput id={`${uid}-folder`} value={form.folder} autoCapitalize="none" autoCorrect="off" spellCheck={false}
          aria-describedby={`${uid}-folder-hint${folderShown ? ` ${uid}-folder-error` : ''}`} aria-invalid={folderShown ? true : undefined}
          onChange={(e) => set({ folder: e.currentTarget.value })} />
        {folderShown && <span id={`${uid}-folder-error`} className="tdf-error" role="alert">{folderShown}</span>}
      </div>
      <Switch label="Search now" hint="Search for a release when the request is made or approved." checked={form.search} onChange={(search) => set({ search })} />
      <Row label="Server" hint={servers.length < 2 ? 'kownip knows one server.' : undefined}>
        <Select field name="Server" value={servers[0]!.name} disabled={servers.length < 2}
          items={servers.map((s, i) => ({ label: s.name, checked: i === 0, onSelect: () => undefined }))} />
      </Row>
    </>
  )
}
