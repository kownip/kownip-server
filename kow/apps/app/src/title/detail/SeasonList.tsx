import { useEffect, useEffectEvent, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from 'react'
import { useQuery } from '@tanstack/react-query'
import { BookmarkIcon, BookmarkOffIcon, WatchedIcon, Checkbox, ChevronIcon, ScanIcon, SearchIcon, afterTransition, isKeyboardInput, useAuth, onForward, usePageForward, type MenuEntry, SkeletonBar } from '@kow/shared'
import { seriesProgressQuery, seriesResumeQuery } from '../../queries/titles'
import { titleFilesQuery } from '../../queries/titleAdmin'
import { DeleteEpisodeDialog } from './DeleteEpisodeDialog'
import { type Progress } from '../playback'
import { useEpisodeMonitorToggle, useSeriesMonitoring } from '../Monitoring'
import { episodeActivity, useAcquisitionActions, useImportRefresh, useTitleAcquisition } from '../acquisition'
import { ChipCount, type SeasonCount } from '../AcquisitionStatus'
import { usePhoneLayout } from '../../phone/PhoneChrome'
import { useTitlePhone } from '../titleFrame'
import { mainFile } from '../titleMore'
import { setWatchedLabel } from '../watchedLabel'
import { SegmentsDialog } from '../SegmentsDialog'
import { episodeAddress, useAskedEpisode } from '../askedEpisode'
import { dropPeekEpisode, leaveEpisode, leftEpisode, titlePeek } from '../transition'
import { type SwipeChoices } from '../SwipeRow'
import { useSwipes, type SwipeSlot } from '../swipeActions'
import { type Episode, type EpisodeListItem, type OwnedEpisode, type Play, type RowMonitor, type Season, type Series, episodeEyebrow, episodeKey, episodePlace, isHeldSeason, isOwned, seasonLabel } from './model'
import { useEpisodeSearches } from './episodeSearches'
import { useEpisodesWatched, useListedSeasons, useSeriesGuide, useWatchedToggle } from './hooks'
import { SeasonDetails, episodeLinks, seasonCurrent } from './SeasonDetails'
import { EpisodePage } from './EpisodePage'
import { PhoneEpisodeRow, SWIPE_KEYS, episodeSwipe } from './PhoneEpisode'
import { EpisodeRow, MissingRow, type ClickMods } from './EpisodeRow'
import { revealRow, scrollToStart } from './scroll'
import { EpisodeTable } from './EpisodeTable'
import { useSegmentSeries, type AdminSegment, type SegmentKind } from '../../queries/segments'
import { type EpisodeSegments } from './segmentSummary'
import { EpisodeSelectionBar, type SelectionAction } from './EpisodeSelectionBar'
import { clickKind, extendMarks, noMarks, type Marks } from './selection'

let returningEpisode: { seriesId: string; season: number; episodeId: string } | undefined

/** What a list shows above the episode that the page opened for: two rows, so that its place in the season is seen. */
const leadRow = (row: Element) => row.previousElementSibling?.previousElementSibling ?? row.previousElementSibling ?? row

/** Season chips above the episodes, which are part of the page. */
export function SeasonList({ series, progress, progressPending, play, onCurrent, focus, reveal, view = 'list', viewSwitch }: {
  series: Series; progress: Map<string, Progress>; progressPending: boolean; play: Play
  /** The episode for the hero to play. It can still change until it is `final`. */
  onCurrent: (ep: OwnedEpisode, season: Season, final: boolean) => void; focus?: Episode
  /** Scroll the page down to the episode once the list is ready (arriving from Continue watching or an episode link). */
  reveal?: boolean
  /** How the episodes are listed, and the switch between the views, beside the count. */
  view?: 'list' | 'table'; viewSwitch?: ReactNode
}) {
  const guide = useSeriesGuide(series.id)
  const listed = useListedSeasons(series)
  const { state: auth } = useAuth()
  const admin = auth.status === 'signedIn' && auth.user.is_admin
  const acquisition = useTitleAcquisition(series.id)
  const justAdded = useImportRefresh(series.id, acquisition.data)
  const acqActions = useAcquisitionActions(series.id)
  const acqItems = acquisition.data?.items ?? []
  /** What moss does to fetch (or upgrade) an episode, or null. */
  const activityOf = (e: EpisodeListItem) => episodeActivity(acqItems, e.season_number, e.number, isOwned(e))
  /** A season's chip count: held, all aired ones, and on the way. Undefined until the guide arrives. */
  const countOf = (n: number): SeasonCount | undefined => {
    if (!guide.data) return undefined
    const eps = guide.data.items.filter((e) => e.season_number === n && e.availability !== 'unaired')
    return { owned: eps.filter(isOwned).length, total: eps.length, coming: eps.filter((e) => !isOwned(e) && activityOf(e)).length }
  }
  const monitoring = useSeriesMonitoring(series.id)
  const searches = useEpisodeSearches(series, monitoring)
  const toggleMonitor = useEpisodeMonitorToggle(series.id)
  /** The episode whose Intro and credits dialog is open. */
  const [segmentsOf, setSegmentsOf] = useState<EpisodeListItem>()
  /** The episode whose Delete confirm is open. */
  const [deleting, setDeleting] = useState<OwnedEpisode>()
  /** An administrator's Delete for an episode with a file, last in its menu. */
  const deleteOf = (e: EpisodeListItem) => (admin && isOwned(e) && e.files.length > 0 ? () => setDeleting(e) : undefined)
  /** An administrator's entries for an episode: the searches, then Intro and credits when the episode has a file. */
  const adminEntries = (e: EpisodeListItem): MenuEntry[] => [
    ...searches.entries(e),
    ...(admin && isOwned(e) && mainFile(e.files) ? [{ label: 'Intro/Credits', icon: <ScanIcon />, onSelect: () => setSegmentsOf(e) }] : []),
  ]
  const swipeSettings = useSwipes()
  const toggleWatched = useWatchedToggle()
  /** An administrator's dimming and bookmark for a row; nothing for anyone else, and nothing for an episode whose flag is
      not known: the guide lists the episodes of a new series before the library has their rows. */
  const monitorOf = (e: EpisodeListItem): RowMonitor | undefined =>
    monitoring.episode(e.season_number, e.number) ? { unmonitored: !monitoring.wanted(e.season_number, e.number), off: monitoring.off(e.season_number, e.number) } : undefined
  // Until the guide arrives the chips come from the seasons the series itself lists; specials go last, as moss orders them.
  const seasons: Season[] = guide.data?.seasons ?? listed.toSorted((a, b) => (a.number || Infinity) - (b.number || Infinity))
  const resume = useQuery(seriesResumeQuery(series.id))
  const numberOf = (seasonId: string | undefined) => series.seasons.find((s) => s.id === seasonId)?.number
  const upNext = useQuery(seriesProgressQuery(series.id))
  // The season of the episode that Play starts, as moss picks it: the one in Continue watching (not a replay, which does
  // not move the place in the series), else the one to watch next.
  const playSeason = resume.data?.items.find((i) => i.series_id === series.id && !progress.get(i.item_id)?.watched)?.season_number
    ?? guide.data?.items.find((e) => isOwned(e) && e.id === upNext.data?.next_episode_id)?.season_number
  const [chosen, setChosen] = useState<number | undefined>(() => returningEpisode?.seriesId === series.id ? returningEpisode.season : undefined)
  const [seasonDirection, setSeasonDirection] = useState<-1 | 0 | 1>(0)
  /** The season that the page opened on. A mark set here moves the episode to watch next, not the list. */
  const [openedOn, setOpenedOn] = useState<number>()
  const heldSeasons = seasons.filter(isHeldSeason)
  // With no episode to go on with, the first season that has a file: Specials only when no other season has one.
  const playable = heldSeasons.find((s) => s.number === playSeason) ?? heldSeasons.find((s) => s.number > 0) ?? heldSeasons[0]
  const season = seasons.find((s) => s.number === (chosen ?? numberOf(focus?.season_id) ?? openedOn))
    ?? playable ?? seasons.find((s) => s.number > 0) ?? seasons[0]
  const itemsOf = (s: Season | undefined) => (guide.data?.items ?? []).filter((e) => e.season_number === s?.number)
  const items = itemsOf(season)
  const settled = !!guide.data && !progressPending && !resume.isPending
  // The episode to watch: one part way through, else the first not yet watched, else the first. One the server lacks cannot be it.
  const current = seasonCurrent(items, progress)
  // What the hero plays: that episode, or the one of the season to go on with when this season has no file.
  const heroSeason = current ? season : playable
  const heroEpisode = current ?? seasonCurrent(itemsOf(playable), progress)
  /** The answers are the newest ones, not those kept from an earlier visit. */
  const fresh = settled && !guide.isFetching && !resume.isFetching && !upNext.isFetching
  if (fresh && openedOn === undefined && season && current) setOpenedOn(season.number)
  /** The episode that is open. An `id` of undefined is a pick that closed the open one. */
  const [picked, setPicked] = useState<{ season?: number; id?: string }>()
  // The episode that the address names. Its row goes by its key: an episode that the server does not hold has no id of its own there.
  const focused = numberOf(focus?.season_id) === season?.number ? items.find((e) => e.number === focus?.number) : undefined
  const selectedId = picked && picked.season === season?.number ? picked.id : focused ? episodeKey(focused) : current?.id
  /** The number of the season whose details are open (from the info button on its chip). */
  const [seasonInfo, setSeasonInfo] = useState<number>()
  const phone = useTitlePhone()
  /** The table follows the width alone (TitleDetail.css). */
  const narrow = usePhoneLayout()
  /** The table is an administrator's view, on a phone too. */
  const table = admin && view === 'table'
  /** Intro and credits found for each episode, for the table (the admin answer covers the regular seasons). */
  const segmentData = useSegmentSeries(table ? series.id : undefined)
  // The quality names of the files, for the table's Status column.
  const files = useQuery({ ...titleFilesQuery({ kind: 'series', id: series.id }), enabled: table })
  const quality = new Map((files.data?.items ?? []).flatMap((f) => (f.quality ? [[f.id, f.quality.name] as const] : [])))
  /** The episodes marked (shift, cmd or ctrl click; the check boxes of the table) for an action on all of them. */
  const [marks, setMarks] = useState<Marks>(noMarks)
  const marked = marks.season === season?.number ? marks.keys : noMarks.keys
  /** The row that a press (before its focus) found open: a click on it closes it again. */
  const pressed = useRef<{ key: string; openId?: string }>(undefined)
  const markWatched = useEpisodesWatched()
  const asked = useAskedEpisode()
  /** The episode whose page is open. An id is one that a Continue watching card or the address asked for: its page opens once the list
      holds the episode. */
  const [sheet, setSheet] = useState<EpisodeListItem | string | undefined>(() => asked?.episode ?? titlePeek(series.id)?.episode)
  /** The page of the asked episode stood there before the list had it, or the app was loaded on it: it does not come in again. */
  const [stood, setStood] = useState(false)
  /** The title stays at its top under the page that was asked for. Moved down to the episode, a swipe down would scroll a phone's
      title and not close it. */
  const [underSheet] = useState(phone && !!sheet)
  // The request is used once: coming back from the player opens the title alone.
  useEffect(() => dropPeekEpisode(series.id), [series.id])
  const scroller = useRef<HTMLElement>(null)
  const revealed = useRef(false)
  /** The season that was asked for while the rows of the one before go out, and the side they go to. */
  const [turn, setTurn] = useState<{ to: number; direction: 1 | -1 }>()
  /** The height that the rows of the season before had: the page keeps it until the new ones are there, so that it does not jump. */
  const [held, setHeld] = useState(0)
  useEffect(() => {
    const list = scroller.current
    if (!turn || !list) return
    return afterTransition(list, 'opacity', () => { setHeld(list.offsetHeight); setSeasonDirection(turn.direction); setChosen(turn.to); setTurn(undefined) })
  }, [turn])

  // Escape clears the marks and keeps the key: the page (Escape is Back) and the title sheet (a dialog) do not also
  // close. The listener captures, so it runs before the page's listener and before the dialog closes. A menu, a text
  // field or a dialog over the list keeps the key.
  const anyMarked = marked.size > 0
  useEffect(() => {
    if (!anyMarked) return
    const clear = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || event.defaultPrevented || event.isComposing) return
      if (event.target instanceof Element && event.target.closest('input, textarea, select, [contenteditable]')) return
      if (document.querySelector('[role="menu"]')) return
      const top = [...document.querySelectorAll('dialog[open]')].at(-1)
      if (top && !(scroller.current && top.contains(scroller.current))) return
      event.preventDefault()
      setMarks(noMarks)
    }
    document.addEventListener('keydown', clear, true)
    return () => document.removeEventListener('keydown', clear, true)
  }, [anyMarked])
  /** The React key of the rows: another season or view is a new element, which comes in. */
  const listKey = `${table ? 'table' : 'list'}-${season?.number}`
  /** The view that came in after a press on the switch: the table from the right, the list from the left, as they lie on it. */
  const [shownView, setShownView] = useState({ table, moved: false })
  if (shownView.table !== table) setShownView({ table, moved: true })
  const enter = settled && seasonDirection ? (seasonDirection > 0 ? 'forward' : 'backward') : shownView.moved ? (table ? 'forward' : 'backward') : undefined

  /** A phone row's swipes, from the settings: Play and Play from beginning play as the episode's sheet does. */
  const swipesOf = (e: EpisodeListItem): SwipeChoices => {
    const p = isOwned(e) ? progress.get(e.id) : undefined
    const auto = searches.entries(e)[0]
    const act = {
      start: (at: number | undefined) => {
        if (!isOwned(e) || !season) return
        play(e.id, at, e.title || `Episode ${e.number}`, episodeEyebrow(series.title, season, e), () => { returningEpisode = { seriesId: series.id, season: season.number, episodeId: e.id } })
      },
      toggleWatched: () => { if (isOwned(e)) toggleWatched(e.id, p, (e.runtime_s ?? 0) * 1000, e.series_id) },
      search: auto && auto !== 'separator' && 'onSelect' in auto ? auto.onSelect : undefined,
    }
    const out: SwipeChoices = {}
    for (const slot of Object.keys(SWIPE_KEYS) as SwipeSlot[]) out[SWIPE_KEYS[slot]] = episodeSwipe(swipeSettings[slot], e, p, act)
    return out
  }

  /** The open row grows, and the one above it shrinks: once both stand, it is brought into view. */
  const revealSelected = (row: HTMLElement | null | undefined) => {
    const more = row?.querySelector<HTMLElement>('.td-more')
    if (row && more) afterTransition(more, 'grid-template-rows', () => { if (row.isConnected && row.contains(document.activeElement)) revealRow(row) })
  }

  const select = (id: string) => {
    if (!season) return
    setPicked({ season: season.number, id })
    const row = [...(scroller.current?.querySelectorAll<HTMLElement>('[data-ep]') ?? [])].find((item) => item.dataset.ep === id)
    row?.querySelector<HTMLElement>('.td-pick')?.focus({ preventScroll: true })
    revealSelected(row)
  }

  const closeOpen = () => { if (season) setPicked({ season: season.number, id: undefined }) }

  /** `open` is the episode that was open before the click (a mouse press focuses its row, which opens it). */
  const mark = (key: string, how: 'range' | 'toggle', open = selectedId) => {
    if (!season) return
    const next = extendMarks(items.map(episodeKey), marked, marks.season === season.number ? marks.anchor : undefined, table ? undefined : open, key, how)
    setMarks({ season: season.number, keys: next.keys, anchor: next.anchor })
    closeOpen()
  }

  /** A click on a row: shift or cmd/ctrl marks it, a plain click opens it (or closes it when it was open). */
  const choose = (key: string, ev: ClickMods) => {
    const how = clickKind(ev)
    const openId = pressed.current?.key === key ? pressed.current.openId : selectedId
    pressed.current = undefined
    if (how !== 'plain') return mark(key, how, openId)
    const wasOpen = openId === key
    if (marked.size) setMarks(noMarks)
    if (wasOpen) closeOpen()
    else select(key)
  }

  // The page a card asked for came in before the list had its episode (askedEpisode.ts). The list takes it over once that one
  // stands in its place with no finger on it; both change in one paint. An episode that the list does not have is not shown, nor one whose
  // page the person closed before.
  const has = typeof sheet === 'string' && settled && focus?.id === sheet
  const awaited = has && (!asked || asked.first === 'ready' || asked.first === 'list')
  const askedNow = awaited ? focused : undefined
  const missing = awaited && !focused
  const takeOver = !!askedNow || missing
  const inPlace = stood || asked?.first === 'ready' || !!asked?.placed
  if (takeOver && inPlace && !stood) setStood(true)
  useLayoutEffect(() => { if (has) asked?.found() }, [has, asked])
  useLayoutEffect(() => { if (takeOver) asked?.done() }, [takeOver, asked])

  // The sheet follows the list: an episode that arrives while its sheet is open turns into the owned one.
  const opened = typeof sheet === 'string' ? askedNow : sheet
  const listedAs = (e: { season_number: number; number: number }) => guide.data?.items.find((i) => i.season_number === e.season_number && i.number === e.number)
  const sheetEp = opened && (listedAs(opened) ?? opened)
  const closeSheet = () => {
    if (sheetEp) leaveEpisode({ title: series.id, season: sheetEp.season_number, number: sheetEp.number })
    setSheet(undefined)
  }
  // The list goes to the episode that the page showed last, once the page under it scrolls again and the focus is back where it was.
  const shown = sheetEp && season && sheetEp.season_number === season.number ? episodeKey(sheetEp) : undefined
  const last = useRef(shown)
  const comeBack = useEffectEvent((key: string) => select(key))
  useEffect(() => {
    const key = last.current
    last.current = shown
    if (shown || !key) return
    const frame = requestAnimationFrame(() => comeBack(key))
    return () => cancelAnimationFrame(frame)
  }, [shown])
  // Forward, by a swipe to the left or in the browser: the episode that was just left comes back.
  const left = sheetEp ? undefined : leftEpisode(series.id)
  const again = left && listedAs({ season_number: left.season, number: left.number })
  usePageForward(() => scroller.current?.closest<HTMLElement>('.drawer') ?? null, again && phone ? () => setSheet(again) : undefined)
  const forwardTo = again?.id ? episodeAddress(series.id, again.id) : undefined
  const reopen = useEffectEvent(() => setSheet(again))
  useEffect(() => { if (forwardTo) return onForward(forwardTo, reopen) }, [forwardTo])

  useEffect(() => { if (settled && heroEpisode && heroSeason) onCurrent(heroEpisode, heroSeason, fresh) }, [settled, heroEpisode, heroSeason, fresh, onCurrent])

  useLayoutEffect(() => {
    const el = scroller.current
    if (!el || !settled) return
    if (returningEpisode?.seriesId === series.id && returningEpisode.season === season?.number) {
      const { episodeId } = returningEpisode
      const row = [...el.querySelectorAll<HTMLElement>('[data-ep]')].find((item) => item.dataset.ep === episodeId)
      const pick = row?.querySelector<HTMLElement>('.td-pick')
      if (row && pick) {
        requestAnimationFrame(() => {
          if (!pick.isConnected || returningEpisode?.episodeId !== episodeId) return
          pick.focus({ preventScroll: true })
          returningEpisode = undefined
          revealRow(row)
        })
      }
    }
    const row = selectedId ? el.querySelector<HTMLElement>(`[data-ep="${selectedId}"]`) : null
    if (reveal && !underSheet && focus && row && !revealed.current) {
      revealed.current = true
      requestAnimationFrame(() => scrollToStart(leadRow(row)))
    }
  }, [settled, season?.number, selectedId, reveal, underSheet, focus, series.id, table])

  if (!season) return null
  const onRowFocus = (key: string) => {
    setPicked({ season: season.number, id: key })
    if (isKeyboardInput()) revealSelected(document.activeElement?.closest<HTMLElement>('.td-ep'))
  }
  const chooseSeason = (n: number) => {
    if (n === (turn?.to ?? season.number)) return
    setMarks(noMarks)
    setSheet(undefined)
    leaveEpisode(undefined)
    const at = (number: number) => seasons.findIndex((s) => s.number === number)
    setTurn({ to: n, direction: at(n) < at(season.number) ? -1 : 1 })
  }
  /** Opens an episode's page, and the row it belongs to. */
  const openEpisode = (key: string) => {
    const e = items.find((i) => episodeKey(i) === key)
    if (!e) return
    if (!phone) setPicked({ season: season.number, id: key })
    setSheet(e)
  }
  const markedItems = items.filter((e) => marked.has(episodeKey(e)))
  const seasonCount = countOf(season.number)
  const allMarked = items.length > 0 && markedItems.length === items.length
  const markAll = (on: boolean) => setMarks(on ? { season: season.number, keys: new Set(items.map(episodeKey)) } : noMarks)
  const ownedMarked = markedItems.filter(isOwned)
  const allWatched = ownedMarked.length > 0 && ownedMarked.every((e) => progress.get(e.id)?.watched)
  /** The marked episodes' Search (an administrator's): the ones that have it and are not searching already. */
  const searchesOf = markedItems.flatMap((e) => { const entry = searches.entries(e)[0]; return entry && entry !== 'separator' && 'onSelect' in entry && !entry.disabled ? [entry.onSelect] : [] })
  /** The marked episodes' monitoring (an administrator's, while the series is monitored): Monitor while one of them is
      left out of search, else Unmonitor. */
  const monitorable = monitoring.series ? markedItems.filter((e) => monitoring.episode(e.season_number, e.number)) : []
  const allMonitored = monitorable.length > 0 && monitorable.every((e) => !monitoring.off(e.season_number, e.number))
  /** What applies to the marked episodes: an action shows when at least one of them can take it. */
  const bulkActions: SelectionAction[] = [
    ...(monitorable.length ? [{ key: 'monitor', label: allMonitored ? 'Unmonitor' : 'Monitor', icon: allMonitored ? <BookmarkOffIcon /> : <BookmarkIcon />, onSelect: () => void toggleMonitor(season.number, monitorable.map((e) => e.number), !allMonitored) }] : []),
    ...(searchesOf.length ? [{ key: 'search', label: 'Search', icon: <SearchIcon />, onSelect: () => searchesOf.forEach((run) => run()) }] : []),
    ...(ownedMarked.length ? [{ key: 'watched', label: setWatchedLabel(allWatched), icon: <WatchedIcon on={allWatched} />, onSelect: () => void markWatched(ownedMarked, !allWatched, progress) }] : []),
  ]
  const sheetSeason = (sheetEp && seasons.find((s) => s.number === sheetEp.season_number)) ?? season
  return (
    <section className="td-list" aria-label="Episodes">
      <div className="td-lhead">
        <div className="td-chips" role="group" aria-label="Season">
          {seasons.map((s) => {
            // The counts, bars and checks belong to the table, which only an administrator has.
            const count = table ? countOf(s.number) : undefined
            const on = s.number === (turn?.to ?? season.number)
            return (
              <span key={s.number} className="td-chip-slot" data-on={on || undefined}>
                {/* The chosen chip opens the season's details. */}
                <button type="button" data-press="parent" className={`td-chip quiet${count ? ' acq-chip' : ''}`} data-material="control" aria-pressed={on}
                  aria-label={count ? `${seasonLabel(s.number)}, ${count.owned} of ${count.total}` : undefined}
                  aria-haspopup={on ? 'dialog' : undefined} data-tip={on ? 'Click for season info' : undefined} data-tip-side="top"
                  onClick={() => (on ? setSeasonInfo(s.number) : chooseSeason(s.number))}>
                  {seasonLabel(s.number)}{count && <ChipCount count={count} />}
                </button>
              </span>
            )
          })}
        </div>
        <span className="td-lhead-end">
          {/* A phone's table has no header row: the box that marks all sits before the count. */}
          {admin && narrow && <span className="td-all" data-open={table || undefined} inert={!table}><span><Checkbox aria-label="Select All Episodes" checked={allMarked} indeterminate={!allMarked && marked.size > 0} onChange={() => markAll(!allMarked)} /></span></span>}
          <span className="td-count">{admin && seasonCount ? <SeasonSummary count={seasonCount} /> : guide.data ? <>{items.length} {items.length === 1 ? 'episode' : 'episodes'}</> : !guide.isError && <SkeletonBar width={80} />}</span>
          {viewSwitch}
        </span>
      </div>
      {guide.isError && <p className="tp-error" role="alert">The episodes could not be loaded.</p>}
      {table ? (
        <div key={listKey} ref={scroller as RefObject<HTMLDivElement>} className="td-scroll td-scroll--table" data-season-transition={enter} data-season-leaving={turn?.direction} style={settled ? undefined : { minHeight: held }}>
          <EpisodeTable items={items} marks={marked} onMark={(key, how) => mark(key, how)} onMarkAll={markAll}
            progress={progress} eyebrow={(e) => episodeEyebrow(series.title, season, e)} play={play} monitorOf={monitorOf} adminEntries={adminEntries} searching={searches.searching} activityOf={activityOf}
            quality={quality} segments={season.number > 0 ? foundSegments(segmentData.data) : undefined}
            onSegments={setSegmentsOf} onMonitor={monitoring.series ? (e, on) => void toggleMonitor(e.season_number, [e.number], on) : undefined} onSearch={searches.run} onDelete={deleteOf} onDetails={openEpisode} />
        </div>
      ) : (
      <ul key={listKey} ref={scroller as RefObject<HTMLUListElement>} className="td-scroll" data-season-transition={enter} data-season-leaving={turn?.direction} style={settled ? undefined : { minHeight: held }}
        onMouseDownCapture={(event) => {
          const key = event.target instanceof Element ? event.target.closest<HTMLElement>('[data-ep]')?.dataset.ep : undefined
          if (event.shiftKey) event.preventDefault() // no text range between the rows
          pressed.current = key ? { key, openId: selectedId } : undefined
        }}>
        {phone ? items.map((e) => <PhoneEpisodeRow key={isOwned(e) ? e.id : `${e.season_number}-${e.number}`} ep={e} progress={isOwned(e) ? progress.get(e.id) : undefined} onOpen={() => setSheet(e)} monitor={monitorOf(e)} swipes={swipesOf(e)}
          acq={activityOf(e)} searching={searches.searching(e)} justAdded={justAdded(e.season_number, e.number)} />)
        : items.map((e) => !isOwned(e) ? <MissingRow key={episodeKey(e)} ep={e} eyebrow={episodeEyebrow(series.title, season, e)} monitor={monitorOf(e)} searches={searches.entries(e)} searching={searches.searching(e)} acq={activityOf(e)} admin={admin} actions={acqActions} onChoose={searches.choose(e)} selected={episodeKey(e) === selectedId} marked={marked.has(episodeKey(e))} onSelect={(ev) => choose(episodeKey(e), ev)} onFocus={() => onRowFocus(episodeKey(e))} onDetails={() => openEpisode(episodeKey(e))} /> : (
          <EpisodeRow key={e.id} ep={e} monitor={monitorOf(e)} adminEntries={adminEntries(e)} onDelete={deleteOf(e)} searching={searches.searching(e)} acq={activityOf(e)} admin={admin} actions={acqActions} justAdded={justAdded(e.season_number, e.number)} progress={progress.get(e.id)} eyebrow={episodeEyebrow(series.title, season, e)} selected={e.id === selectedId} marked={marked.has(e.id)} play={play}
            onSelect={(ev) => choose(e.id, ev)} onFocus={() => onRowFocus(e.id)} onDetails={() => openEpisode(e.id)} rememberReturn={() => { returningEpisode = { seriesId: series.id, season: season.number, episodeId: e.id } }} />
        ))}
      </ul>
      )}
      {guide.data && <SeasonSteps seasons={seasons} current={season.number} onStep={(n) => { chooseSeason(n); const head = scroller.current?.parentElement?.querySelector('.td-lhead'); if (head) scrollToStart(head) }} />}
      {sheetEp && <EpisodePage ep={sheetEp} season={sheetSeason} series={series} enter={typeof sheet !== 'string' || !inPlace} address={sheetEp.id ? episodeAddress(series.id, sheetEp.id) : undefined}
        items={itemsOf(sheetSeason)} onEpisode={(e) => { setSheet(e); if (!phone && e.season_number === season.number) setPicked({ season: season.number, id: episodeKey(e) }) }}
        adminEntries={adminEntries(sheetEp)} searching={searches.searching(sheetEp)} onDelete={deleteOf(sheetEp)} links={(full) => episodeLinks(series, sheetEp, full)} progress={progress} play={play} onClose={closeSheet}
        acq={activityOf(sheetEp)} activityOf={activityOf} admin={admin} actions={acqActions} onChoose={searches.choose(sheetEp)}
        rememberReturn={(id) => { returningEpisode = { seriesId: series.id, season: sheetSeason.number, episodeId: id } }} />}
      {seasonInfo !== undefined && seasons.some((s) => s.number === seasonInfo) && (
        <SeasonDetails series={series} seasons={seasons} number={seasonInfo} episodes={guide.data?.items ?? []} progress={progress} play={play}
          onStep={(n) => { setSeasonInfo(n); chooseSeason(n) }} onClose={() => setSeasonInfo(undefined)}
          rememberReturn={(n, id) => { returningEpisode = { seriesId: series.id, season: n, episodeId: id } }} />
      )}
      {(!phone || table) && markedItems.length > 0 && <EpisodeSelectionBar count={markedItems.length} actions={bulkActions} onClear={() => setMarks(noMarks)} />}
      {searches.dialog}
      {deleting && (
        <DeleteEpisodeDialog seriesId={series.id} name={`${episodePlace(season, deleting.number)}${deleting.title ? ` · ${deleting.title}` : ''}`}
          fileIds={deleting.files.map((f) => f.id)} monitored={monitoring.wanted(deleting.season_number, deleting.number) && monitoring.on}
          onClose={() => setDeleting(undefined)} onDeleted={() => setSheet(undefined)} />
      )}
      {segmentsOf?.id && mainFile(segmentsOf.files) && (
        <SegmentsDialog series={series} onClose={() => setSegmentsOf(undefined)} episode={{
          id: segmentsOf.id, season: segmentsOf.season_number, fileId: mainFile(segmentsOf.files)!.id, fileCount: segmentsOf.files.length,
          name: [episodePlace(season, segmentsOf.number), segmentsOf.title].filter(Boolean).join(' · '),
        }} />
      )}
    </section>
  )
}

/** The intro and credits found for each episode id, from the series' segment answer; undefined while it loads. */
function foundSegments(data: ReturnType<typeof useSegmentSeries>['data']): ReadonlyMap<string, EpisodeSegments> | undefined {
  if (!data) return undefined
  // An episode with several files: the segments and hand-set kinds of all of them.
  const found = new Map<string, { segments: AdminSegment[]; locked_kinds: SegmentKind[] }>()
  for (const e of data.episodes) {
    const held = found.get(e.episode_id) ?? { segments: [], locked_kinds: [] }
    held.segments.push(...e.segments)
    held.locked_kinds.push(...e.locked_kinds)
    found.set(e.episode_id, held)
  }
  return found
}

/** The table's count: "18 of 24 in the library", then how many are on the way. Unaired episodes are not counted. */
function SeasonSummary({ count }: { count: SeasonCount }) {
  return <>{count.owned} of {count.total} in the library{count.coming > 0 && <> · <span className="td-count-coming">{count.coming} on the way</span></>}</>
}

/** Under the episodes: the seasons before and after this one, in the chips' order. The page goes back up to the chips, so the new season
    starts at its first episode. */
function SeasonSteps({ seasons, current, onStep }: { seasons: readonly Season[]; current: number; onStep: (n: number) => void }) {
  const at = seasons.findIndex((s) => s.number === current)
  const before = at > 0 ? seasons[at - 1] : undefined
  const after = at >= 0 ? seasons[at + 1] : undefined
  if (!before && !after) return null
  return (
    <nav className="td-season-steps" aria-label="Seasons">
      {before && <button type="button" className="td-season-step td-season-step-back quiet" data-material="control" onClick={() => onStep(before.number)}><ChevronIcon />{seasonLabel(before.number)}</button>}
      {after && <button type="button" className="td-season-step quiet" data-material="control" onClick={() => onStep(after.number)}>{seasonLabel(after.number)}<ChevronIcon /></button>}
    </nav>
  )
}
