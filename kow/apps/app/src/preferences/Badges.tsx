import { useEffect, useEffectEvent, useRef, useState } from 'react'
import { ChevronIcon, PosterArt, Segmented, Switch } from '@kow/shared'
import { BADGES, DEFAULT_BADGES, badgesOf, ratingShows, type BadgePlace, type BadgeCorner, type BadgeFacts, type BadgeId, type BadgeLook } from '../badges/model'
import { PosterBadges } from '../badges/PosterBadges'
import { useBadgeSettings } from '../badges/settings'
import { DrawnArt } from './preview/DrawnArt'
import { PreviewStage } from './preview/PreviewStage'
import { SaveProblem } from './follow/SaveProblem'
import { useClickRun } from './useClickRun'
import './Badges.css'

/** Two made-up titles that have a value for every badge that fits their kind. */
const ALWAYS = '9999-12-31T00:00:00Z'
const FILM: BadgeFacts = {
  resolution: '2160p', hdr: 'dolby_vision', audio: 'atmos', multi_audio: true, rating: { source: 'tmdb', value: 8.4 }, content_rating: 'PG-13', new_until: ALWAYS,
}
const SERIES: BadgeFacts = {
  resolution: '1080p', hdr: 'hdr10', audio: '5.1', multi_audio: true, rating: { source: 'tmdb', value: 7.9 }, content_rating: 'TV-MA', status: 'returning', unwatched: 12, new_until: ALWAYS,
}
const says = (facts: BadgeFacts, settings: Parameters<typeof badgesOf>[1]) => badgesOf(facts, settings).map((badge) => badge.label).join(', ') || 'no badges'

export function BadgesSwitch() {
  const { settings, known, change } = useBadgeSettings()
  return <Switch label="Badges" checked={settings.enabled} disabled={!known} onChange={(enabled) => change({ enabled })} />
}

/** A film and a series with the badges of the real cards, on a dark and on a bright picture. */
function BadgesPreview() {
  const { settings } = useBadgeSettings()
  return (
    <PreviewStage size="tall" play={JSON.stringify(settings)} caption={`The poster of a film: ${says(FILM, settings)}. The poster of a series: ${says(SERIES, settings)}.`}>
      {([['Film', FILM, 0], ['Series', SERIES, 1]] as const).map(([name, facts, scene]) => (
        <span key={name} className="bdg-card">
          <PosterArt><DrawnArt scene={scene} /><PosterBadges facts={facts} /></PosterArt>
          <span>{name}</span>
        </span>
      ))}
    </PreviewStage>
  )
}

/** Puts everything about the badges back as it was at first; the main switch too. */
function BadgesReset() {
  const { settings, known, change } = useBadgeSettings()
  const same = JSON.stringify(settings) === JSON.stringify(DEFAULT_BADGES)
  return <button type="button" className="btn" disabled={!known || same} onClick={() => change(DEFAULT_BADGES)}>Reset Badges</button>
}

/** The badges in the order of the list: the ones that are on first, in their order, then the others. */
const listed = (show: BadgeId[]) => [...show, ...BADGES.map((badge) => badge.id).filter((id) => !show.includes(id))]

/** Every badge with its switch. While the page is open a row keeps its place when its switch is used, so that the switch stays under the
    finger: only the move buttons, and a change from somewhere else, move it. */
function BadgeList() {
  const { settings, known, change } = useBadgeSettings()
  const { show } = settings
  const off = !known || !settings.enabled
  const list = useRef<HTMLUListElement>(null)
  const [news, setNews] = useState('')
  // A row that moves in the page can lose the focus: it goes back to the control that moved it.
  const pressed = useRef<{ id: BadgeId; control: string } | null>(null)
  const refocus = useEffectEvent(() => {
    const at = pressed.current
    pressed.current = null
    if (at) list.current?.querySelector<HTMLElement>(`[data-badge-row="${at.id}"] ${at.control}`)?.focus()
  })
  useEffect(() => refocus(), [show])
  const nameOf = (id: BadgeId) => BADGES.find((badge) => badge.id === id)!.name
  const [order, setOrder] = useState(() => listed(show))
  if (order.filter((id) => show.includes(id)).join() !== show.join()) setOrder(listed(show))
  const rows = order.map((id) => BADGES.find((badge) => badge.id === id)!)

  const toggle = (id: BadgeId, on: boolean) => {
    pressed.current = { id, control: '[role="switch"]' }
    change({
      show: order.filter((other) => (other === id ? on : show.includes(other))),
      // Home keeps what it shows: it has a switch of its own.
      ...(id === 'rating' && { ratingIn: { ...settings.ratingIn, home: ratingShows(settings, 'home') } }),
    })
    setNews('')
  }
  const move = (id: BadgeId, step: 1 | -1) => {
    const from = show.indexOf(id)
    const to = from + step
    if (to < 0 || to >= show.length) return
    // It changes places with the next badge that is on; the ones that are off between them stay.
    const other = show[to]!
    const next = order.map((at) => (at === id ? other : at === other ? id : at))
    setOrder(next)
    pressed.current = { id, control: `[data-step="${step}"]` }
    change({ show: next.filter((at) => show.includes(at)) })
    setNews(`${nameOf(id)} is now ${to + 1} of ${show.length}.`)
  }

  const run = useClickRun(move)

  return (
    <>
      <ul ref={list} className="bdg-list" aria-label="Badges to Show" onClickCapture={run.again}>
        {rows.map(({ id, name, about }) => {
          const at = show.indexOf(id)
          return (
            <li key={id} data-badge-row={id} data-on={at >= 0 || undefined}>
              <Switch label={name} hint={about} checked={at >= 0} disabled={off} onChange={(on) => toggle(id, on)} />
              {/* Its room is always there: the text of the row does not break in another way when the switch is used. */}
              <span className="bdg-move">
                {at >= 0 && <>
                  <button type="button" className="icon-btn" data-step="-1" aria-label={`Move ${name} up`} aria-disabled={off || at === 0 || undefined} onClick={(event) => { if (!off) run.press(event, id, -1) }}><ChevronIcon /></button>
                  <button type="button" className="icon-btn" data-step="1" aria-label={`Move ${name} down`} aria-disabled={off || at === show.length - 1 || undefined} onClick={(event) => { if (!off) run.press(event, id, 1) }}><ChevronIcon /></button>
                </>}
              </span>
            </li>
          )
        })}
      </ul>
      <p className="bdg-news" role="status">{news}</p>
    </>
  )
}

const PLACES: readonly { place: BadgePlace; name: string; about: string }[] = [
  { place: 'discover', name: 'Star Rating in Discover', about: 'On the titles that Discover suggests.' },
  { place: 'home', name: 'Star Rating on Home', about: 'On the rows of Home.' },
]
/** The star rating helps to choose something new, so the places where a person chooses have their own switch. */
function RatingPlaces() {
  const { settings, known, change } = useBadgeSettings()
  return (
    <ul className="bdg-list" aria-label="Star Rating By Page">
      {PLACES.map(({ place, name, about }) => (
        <li key={place}>
          <Switch label={name} hint={about} checked={ratingShows(settings, place)} disabled={!known || !settings.enabled} onChange={(on) => change({ ratingIn: { ...settings.ratingIn, [place]: on } })} />
        </li>
      ))}
    </ul>
  )
}

const CORNER_NAMES: Record<BadgeCorner, string> = { 'top-left': 'Top Left', 'top-right': 'Top Right', 'bottom-left': 'Bottom Left' }
function BadgePlace() {
  const { settings, known, change } = useBadgeSettings()
  return <Segmented label="Badge Position" options={Object.keys(CORNER_NAMES)} labels={CORNER_NAMES} value={settings.corner} disabled={!known || !settings.enabled} onChange={(corner) => change({ corner: corner as BadgeCorner })} />
}

const LOOK_NAMES: Record<BadgeLook, string> = { dark: 'Dark', light: 'Light', accent: 'Accent' }
function BadgeStyle() {
  const { settings, known, change } = useBadgeSettings()
  return <Segmented label="Badge Style" options={Object.keys(LOOK_NAMES)} labels={LOOK_NAMES} value={settings.look} disabled={!known || !settings.enabled} onChange={(look) => change({ look: look as BadgeLook })} />
}

/** All about the badges in one place: the two posters stay in view beside the choices, or above them on a narrow page, so a
    change is always seen. */
export function BadgesDesign() {
  return (
    <div className="bdg">
      <div className="bdg-body">
        <div className="bdg-stage"><BadgesPreview /><SaveProblem doc="badges" /></div>
        <div className="bdg-controls">
          <p className="pf-help">Move the most important badge to the top. A small poster shows only the first badges that fit.</p>
          <div className="bdg-choices"><BadgeList /></div>
          <RatingPlaces />
          <div className="pf-fld"><span className="pf-fld-label" aria-hidden="true">Position</span><BadgePlace /></div>
          <div className="pf-fld"><span className="pf-fld-label" aria-hidden="true">Style</span><BadgeStyle /></div>
          <BadgesReset />
        </div>
      </div>
    </div>
  )
}
