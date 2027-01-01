// One release as a row: poster, title, episode, what it is and whether it can be watched. The list, the phone's agenda and the
// panel of a full day all use it.
import { Link } from 'react-router'
import { DotsIcon, Menu, MinusIcon, PlayIcon } from '@kow/shared'
import { useRoomPlay } from '../watch-party/roomPlay'
import { episodeTitle, nextToPlay, releaseCode, releaseName, releasePath, stateText, type Release } from './model'
import { Art, OPEN_EPISODE, StateMark } from './parts'
import { useCalendarToggle } from './useCalendarToggle'

export function ReleaseRow({ release, past }: { release: Release; past?: boolean }) {
  const play = useRoomPlay()
  const { remove } = useCalendarToggle()
  const { seriesId, seriesTitle, premiere } = release
  const code = releaseCode(release)
  const title = episodeTitle(release)
  const state = stateText(release)
  const next = nextToPlay(release)
  return (
    <li className="cal-row" data-past={past || undefined}>
      <Link className="cal-row-open" to={releasePath(release)} state={OPEN_EPISODE} aria-label={releaseName(release)}>
        <Art url={release.poster} width={44} />
        <span className="cal-row-text">
          <span className="cal-row-title">{seriesTitle}</span>
          <span className="cal-row-what"><span className="cal-code">{code}</span>{title && <> · {title}</>}</span>
        </span>
        {(premiere || state) && (
          <span className="cal-row-facts">
            {premiere && <span>{premiere}</span>}
            {state && <span className="cal-state"><StateMark release={release} />{state}</span>}
          </span>
        )}
      </Link>
      {next && (
        <button type="button" className="btn cal-play" aria-label={`Play ${seriesTitle}, season ${next.season_number} episode ${next.number}`}
          onClick={() => play({ id: next.id, title: next.title || `Episode ${next.number}`, sub: `${seriesTitle} · S${next.season_number} · E${next.number}` })}>
          <PlayIcon filled /><span className="cal-play-label">Play</span>
        </button>
      )}
      <Menu label={`${seriesTitle} actions`} triggerLabel={`More Actions for ${seriesTitle}`} triggerClassName="icon-btn" items={[
        { label: 'Remove From Calendar', icon: <MinusIcon />, onSelect: () => remove({ id: seriesId, title: seriesTitle, poster_url: release.poster }) },
      ]}>
        <DotsIcon />
      </Menu>
    </li>
  )
}

/** The releases of one day. */
export function ReleaseRows({ releases, past }: { releases: readonly Release[]; past?: boolean }) {
  return <ul className="cal-rows">{releases.map((release) => <ReleaseRow key={release.key} release={release} past={past} />)}</ul>
}
