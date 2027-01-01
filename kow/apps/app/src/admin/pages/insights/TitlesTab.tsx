import { Segmented } from '@kow/shared'
import { useInsightsTitles, type InsightsSort, type InsightsTitleStat, type InsightsTitles } from '../../api/queries/insights'
import { BarList, type BarItem } from '../../components/charts'
import { Card, Pair, TabBody, TitleLink, type TabProps } from './InsightsParts'
import { SORTS, SORT_LABEL, count, formatDuration, formatShare, plural, shareOf } from './insightsModel'

type Figures = { plays: number; watch_ms: number; viewers: number }

/** The figure a list is ranked by, in words. */
function ranked(f: Figures, sort: InsightsSort): { value: number; display: string } {
  if (sort === 'watch') return { value: f.watch_ms, display: formatDuration(f.watch_ms) }
  if (sort === 'viewers') return { value: f.viewers, display: plural(f.viewers, 'viewer', 'viewers') }
  return { value: f.plays, display: plural(f.plays, 'play', 'plays') }
}

/** The other two figures, for the line under the name. */
function others(f: Figures, sort: InsightsSort): string[] {
  return [
    sort !== 'plays' && plural(f.plays, 'play', 'plays'),
    sort !== 'watch' && formatDuration(f.watch_ms),
    sort !== 'viewers' && plural(f.viewers, 'viewer', 'viewers'),
  ].filter((x): x is string => !!x)
}

function titleItems(stats: InsightsTitleStat[], sort: InsightsSort): BarItem[] {
  return stats.map((s) => ({
    key: `${s.title.kind}-${s.title.id}`,
    name: <TitleLink title={s.title} />,
    detail: [...others(s, sort), `${shareOf(s.completed, s.plays)} finished`].join(' · '),
    ...ranked(s, sort),
  }))
}

function libraryItems(libraries: InsightsTitles['libraries'], sort: InsightsSort): BarItem[] {
  return libraries.map((l) => ({ key: l.id, name: l.name, detail: others(l, sort).join(' · '), ...ranked(l, sort) }))
}

/** Unfinished: the share of a title's plays that did not finish, largest first. */
function unfinishedItems(stats: InsightsTitleStat[]): BarItem[] {
  return stats.map((s) => {
    const left = Math.max(0, s.plays - s.completed)
    const share = s.plays > 0 ? left / s.plays : 0
    return {
      key: `${s.title.kind}-${s.title.id}`,
      name: <TitleLink title={s.title} />,
      detail: `${count(left)} of ${plural(s.plays, 'play', 'plays')} not finished · ${plural(s.viewers, 'viewer', 'viewers')}`,
      value: share,
      display: `${formatShare(share)} unfinished`,
    }
  })
}

/** The most watched movies, shows and libraries, ranked by the chosen figure, and the titles people leave. */
export function TitlesTab({ filters, all, sort, onSort }: TabProps & { sort: InsightsSort; onSort: (sort: InsightsSort) => void }) {
  const query = useInsightsTitles(filters, sort)
  const by = SORT_LABEL[sort].toLowerCase()
  return (
    <TabBody query={query} what="the title rankings" all={all}>
      {(data) => (
        <>
          <div className="ins-rank">
            <span aria-hidden="true">Rank the Lists By</span>
            <Segmented label="Rank the Lists By" options={SORTS} labels={SORT_LABEL} value={sort} onChange={(v) => onSort(v as InsightsSort)} />
          </div>
          <Pair>
            <Card title="Movies" about={`The movies with the most ${by} in this range, top 10. Viewers counts different people.`}>
              <BarList label={`Movies by ${by}`} ordered items={titleItems(data.movies, sort)} empty="Nobody played a movie in this range." />
            </Card>
            <Card title="Shows" about={`The shows with the most ${by} in this range. A show adds up the plays of its episodes.`}>
              <BarList label={`Shows by ${by}`} ordered items={titleItems(data.shows, sort)} empty="Nobody played an episode in this range." />
            </Card>
          </Pair>
          <Pair>
            <Card title="Libraries" about={`The libraries with the most ${by} in this range.`}>
              <BarList label={`Libraries by ${by}`} ordered items={libraryItems(data.libraries, sort)} empty="Nobody played anything in this range." />
            </Card>
            <Card
              title="Often Left Unfinished"
              about="Titles with at least 3 plays, the largest share of plays that did not finish first. A play finishes when the title is marked watched or the position reaches 90%."
            >
              <BarList label="Titles Often Left Unfinished" ordered max={1} items={unfinishedItems(data.unfinished)} empty="No title with 3 plays or more was left unfinished in this range." />
            </Card>
          </Pair>
        </>
      )}
    </TabBody>
  )
}
