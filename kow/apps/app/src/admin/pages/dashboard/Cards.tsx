import { useMemo } from 'react'
import { useNow } from '@kow/shared'
import { useInsightsLibrary, useInsightsPlayback } from '../../api/queries/insights'
import { CoverageBody, DecadesBody, FirstPlayBody, GenresBody, RatingsBody, ViewingTimeBody } from '../insights/cardBodies'
import { DEFAULT_RANGE, filtersOf } from '../insights/insightsModel'
import { PIN_CARDS, type PinId } from '../insights/pins'
import { RANK_TITLE } from './series'
import { QueryBody, Widget } from './Widget'
import { browserZone } from '../../dates'

/** The filters of a card from Insights: the default range of that page, cut in the browser's time zone. */
function useCardFilters() {
  const now = useNow(60_000)
  return useMemo(() => filtersOf({ range: DEFAULT_RANGE }, now, null, null, browserZone()), [now])
}

const headOf = (id: PinId) => ({ title: PIN_CARDS[id].title, range: RANK_TITLE[DEFAULT_RANGE], to: `/insights?tab=${PIN_CARDS[id].tab}` })

export function ViewingTimeWidget() {
  const query = useInsightsPlayback(useCardFilters())
  return (
    <Widget {...headOf('viewing-time')}>
      <QueryBody query={query} what="the viewing time card">{(data) => <ViewingTimeBody data={data} />}</QueryBody>
    </Widget>
  )
}

/** A card of the Library tab of Insights. The cards share one call. */
export function LibraryCardWidget({ id }: { id: Exclude<PinId, 'viewing-time'> }) {
  const query = useInsightsLibrary(useCardFilters())
  return (
    <Widget {...headOf(id)}>
      <QueryBody query={query} what={`the ${PIN_CARDS[id].title.toLowerCase()} card`}>
        {(data) => {
          switch (id) {
            case 'first-play': return <FirstPlayBody items={data.first_play} />
            case 'ratings': return <RatingsBody items={data.ratings} />
            case 'decades': return <DecadesBody items={data.decades} />
            case 'genres': return <GenresBody items={data.genres} />
            case 'coverage': return <CoverageBody items={data.coverage} />
          }
        }}
      </QueryBody>
    </Widget>
  )
}
