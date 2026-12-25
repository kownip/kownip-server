/* The bodies of the cards that can be pinned. The Insights tabs and the Dashboard's pinned widgets draw the same body from
   the same data, so a pinned card never differs from its original. */
import type { InsightsCount, InsightsLibrary, InsightsPlayback } from '../../api/queries/insights'
import { BarList, ColumnChart } from '../../components/charts'
import { HOURS, WEEKDAYS, WEEKDAYS_SHORT, count, countTick, formatShare, hourSpan, plural, zonePlace } from './insightsModel'

const PLAYS = [{ id: 'plays', name: 'Plays', color: 'accent' }] as const

/** How long after being added a title was first played, by the five names moss sends. */
const FIRST_PLAY_NAME: Record<string, string> = {
  day: 'Within 1 day',
  week: 'Within 7 days',
  month: 'Within 30 days',
  longer: 'Later than 30 days',
  never: 'Not played in this range',
}

const playsText = (n: number) => plural(n, 'play', 'plays')

/** Plays by the hour of the day and by the day of the week, from the two lists moss adds up in the range's time zone. */
export function ViewingTimeBody({ data }: { data: Pick<InsightsPlayback, 'by_hour' | 'by_weekday'> }) {
  return (
    <div className="ins-split">
      <ColumnChart
        label="Plays by hour of the day"
        category="Hour"
        series={[...PLAYS]}
        columns={data.by_hour.map((n, h) => ({ key: HOURS[h]!, label: HOURS[h]!, long: hourSpan(h), values: [n] }))}
        format={count}
        tick={countTick}
        empty="No plays started in this range."
      />
      <ColumnChart
        label="Plays by day of the week"
        category="Day"
        series={[...PLAYS]}
        columns={data.by_weekday.map((n, d) => ({ key: WEEKDAYS[d]!, label: WEEKDAYS_SHORT[d]!, long: WEEKDAYS[d]!, values: [n] }))}
        format={count}
        tick={countTick}
        empty="No plays started in this range."
      />
    </div>
  )
}

/** Titles added in the range, by how soon each was first played. The counts add up to the titles added. */
export function FirstPlayBody({ items }: { items: InsightsCount[] }) {
  const total = items.reduce((sum, i) => sum + i.count, 0)
  return (
    <BarList
      label="Titles added by time to first play"
      max={total}
      items={items.map((i) => ({
        key: i.name,
        name: FIRST_PLAY_NAME[i.name] ?? i.name,
        value: i.count,
        display: `${plural(i.count, 'title', 'titles')}${total > 0 ? ` (${formatShare(i.count / total)})` : ''}`,
      }))}
      empty="No title was added in this range."
    />
  )
}

/** Plays per content rating, most first. */
export function RatingsBody({ items }: { items: InsightsCount[] }) {
  return (
    <BarList
      label="Plays by content rating"
      ordered
      items={items.map((i) => ({ key: i.name, name: i.name, value: i.count, display: playsText(i.count) }))}
      empty="Nobody played a title in this range."
    />
  )
}

/** Plays per release decade, oldest first. */
export function DecadesBody({ items }: { items: InsightsCount[] }) {
  return (
    <BarList
      label="Plays by release decade"
      items={items.map((i) => ({ key: i.name, name: i.name, value: i.count, display: playsText(i.count) }))}
      empty="Nobody played a title with a release year in this range."
    />
  )
}

/** Plays per genre, most first. */
export function GenresBody({ items }: { items: InsightsCount[] }) {
  return (
    <BarList
      label="Plays by genre"
      ordered
      items={items.map((g) => ({ key: g.name, name: g.name, value: g.count, display: playsText(g.count) }))}
      empty="Nobody played a title with a genre in this range."
    />
  )
}

/** The share of each library's titles that had a play. */
export function CoverageBody({ items }: { items: InsightsLibrary['coverage'] }) {
  return (
    <BarList
      label="Share of each library played"
      max={1}
      items={items.map((l) => {
        const share = l.titles > 0 ? l.played / l.titles : 0
        return { key: l.id, name: l.name, detail: `${count(l.played)} of ${plural(l.titles, 'title', 'titles')} played`, value: share, display: formatShare(share) }
      })}
      empty="No library has titles yet."
    />
  )
}

/** What each card says it shows. The Dashboard repeats it under the title of a pinned card. */
export const CARD_ABOUT = {
  'viewing-time': (tz: string) => `Plays by the hour of the day and by the day of the week they started, in the ${zonePlace(tz)} time zone, added over the whole range.`,
  'first-play': () => 'The movies and shows added in the range, by how long after being added each was first played. Only plays in the range count.',
  ratings: () => 'Plays in this range per content rating of the title, most first, at most 12. A title with none is Not rated.',
  decades: () => 'Plays in this range per release decade of the title, oldest first. A title with no year is left out.',
  genres: () => 'Plays in this range per genre, most first, at most 12. A play counts once for each genre of its title.',
  coverage: () => "The share of each library's movies or shows that had a play in this range.",
} as const
