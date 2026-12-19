/* What each widget of `catalog.ts` draws. A body is on the page only while its widget is, so a widget that nobody chose
   reads nothing. */
import type { ComponentType } from 'react'
import { Surface } from '@kow/shared'
import type { Dashboard as DashboardData } from '../../api/queries/jobs'
import type { WidgetId, WidgetSize } from './catalog'
import { LibraryCardWidget, ViewingTimeWidget } from './Cards'
import { EgressWidget, PlaybackWidget, TopPeopleWidget, TopTitlesWidget } from './Charts'
import { FIGURES } from './Figures'
import { LibrariesWidget, NowPlaying, RecentActivityWidget, UsersWidget } from './Lists'
import { DownloadsWidget, RequestsWidget, UsersFigure } from './Media'
import type { Attention } from './model'
import { ActivityWidget, IssuesWidget, LogErrorsWidget, ScheduledWidget } from './Server'

export interface BodyProps {
  size: WidgetSize
  /** The widget's own choice (its range), and how to change it. */
  option: string | undefined
  onOption: (option: string) => void
  data: DashboardData
  attention: Attention[]
}

export const BODIES: Record<WidgetId, ComponentType<BodyProps>> = {
  ...FIGURES,
  activity: ({ size }) => <ActivityWidget size={size} />,
  recent: ({ data }) => <RecentActivityWidget data={data} />,
  scheduled: ({ size }) => <ScheduledWidget size={size} />,
  logs: ({ size }) => <LogErrorsWidget size={size} />,
  issues: ({ size }) => <IssuesWidget size={size} />,
  // Now playing draws no surface of its own, so its cell gives it one.
  'now-playing': ({ data }) => (
    <Surface variant="data" className="dash-w" data-cell="">
      <NowPlaying streams={data.streams} />
    </Surface>
  ),
  playback: ({ option, onOption }) => <PlaybackWidget range={option} onRange={onOption} />,
  egress: ({ option, onOption }) => <EgressWidget range={option} onRange={onOption} />,
  'top-titles': ({ size, option, onOption }) => <TopTitlesWidget size={size} range={option} onRange={onOption} />,
  'top-people': ({ size, option, onOption }) => <TopPeopleWidget size={size} range={option} onRange={onOption} />,
  libraries: ({ data }) => <LibrariesWidget data={data} />,
  users: ({ size }) => (size === 'small' ? <UsersFigure /> : <UsersWidget />),
  requests: ({ size }) => <RequestsWidget size={size} />,
  downloads: ({ size }) => <DownloadsWidget size={size} />,
  'viewing-time': () => <ViewingTimeWidget />,
  'first-play': () => <LibraryCardWidget id="first-play" />,
  ratings: () => <LibraryCardWidget id="ratings" />,
  decades: () => <LibraryCardWidget id="decades" />,
  genres: () => <LibraryCardWidget id="genres" />,
  coverage: () => <LibraryCardWidget id="coverage" />,
}
