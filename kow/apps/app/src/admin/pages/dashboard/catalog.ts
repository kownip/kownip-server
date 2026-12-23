/* The widgets of the Dashboard, as data: what each one is called, what it shows, the sizes it supports and what it needs.
   `bodies.tsx` draws them. A new widget is an entry here and a body there; the compiler asks for both. The ids are saved
   with a person's layout (`portalPrefs.ts`), so an id never changes its meaning. */
import type { ComponentType } from 'react'
import {
  CalendarIcon, CategoriesIcon, ClockIcon, DownloadIcon, DriveIcon, GlobeIcon, HistoryIcon, InfoIcon, InsightsIcon, IssuesIcon, JobsIcon, LayersIcon, LibrariesIcon,
  LogsIcon, MetadataIcon, MovieIcon, PlayIcon, PolicyIcon, RequestsIcon, RosetteIcon, SeriesIcon, TableIcon, UserIcon, UsersIcon, WarningIcon, type IconProps,
} from '@kow/shared'
import { LIVE_LABEL, LIVE_RANGES, LIVE_TITLE, RANK_LABEL, RANK_RANGES, RANK_TITLE } from './series'

/** The sizes, in cells of the grid (columns by rows). Wide takes the whole row, one or two cells high (`wideRows`). The
    names are saved with a person's layout, so a name never changes its cells. */
export const SIZES = ['small', 'medium', 'tall', 'large', 'extra-large', 'wide'] as const
export type WidgetSize = (typeof SIZES)[number]
export const isSize = (size: string): size is WidgetSize => (SIZES as readonly string[]).includes(size)
/** A size as a person reads it: what it measures. */
export const SIZE_LABEL: Record<WidgetSize, string> = { small: '1 × 1', medium: '2 × 1', tall: '1 × 2', large: '2 × 2', 'extra-large': '3 × 2', wide: 'Full row' }

export const GROUPS = ['server', 'playback', 'library', 'acquisition', 'insights'] as const
export type WidgetGroup = (typeof GROUPS)[number]
export const GROUP_LABEL: Record<WidgetGroup, string> = {
  server: 'Server', playback: 'Playback', library: 'Libraries and people', acquisition: 'Requests and downloads', insights: 'Insights',
}

/** A choice that belongs to one widget on the page, such as its range. Only a widget with a choice can be added twice. */
export interface WidgetChoice {
  /** What is chosen: "Range". */
  label: string
  options: readonly string[]
  /** The short text of an option, for its button. */
  labels: Record<string, string>
  /** The option after the widget's name: "last 24 h". */
  titles: Record<string, string>
  initial: string
}

/** The shape that a drawing of the widget has, where its data is not there to draw the widget itself. */
export type Sketch = 'figure' | 'columns' | 'line' | 'bars' | 'rows' | 'cards'

export interface WidgetDef {
  name: string
  /** What it shows, for the gallery. */
  text: string
  group: WidgetGroup
  icon: ComponentType<IconProps>
  sketch: Sketch
  /** The sizes it supports, smallest first: only those that look right at 390, 1400 and 3440 px, and show more or a better
      shape than the size before. */
  sizes: readonly WidgetSize[]
  /** The size it is added with, and that the size step of the gallery opens on. */
  start: WidgetSize
  /** How many cells high it is when Wide; 2 for long charts and lists. */
  wideRows?: 1 | 2
  /** How many cells high it is when Wide on two columns (a phone). One more than `wideRows` without it. */
  narrowRows?: 1 | 2
  choice?: WidgetChoice
  /** It shows only while kownip finds and downloads new media. */
  acquisition?: true
}

const LIVE_CHOICE: WidgetChoice = { label: 'Range', options: LIVE_RANGES, labels: LIVE_LABEL, titles: LIVE_TITLE, initial: '24h' }
const RANK_CHOICE: WidgetChoice = { label: 'Range', options: RANK_RANGES, labels: RANK_LABEL, titles: RANK_TITLE, initial: '7d' }

/** A figure: a Small widget and nothing else. */
const figure = (group: WidgetGroup, name: string, icon: ComponentType<IconProps>, text: string) =>
  ({ name, text, group, icon, sketch: 'figure', sizes: ['small'], start: 'small' }) as const satisfies WidgetDef

const FIGURE_DEFS = {
  streams: figure('playback', 'Active streams', PlayIcon, 'How many streams are open now, and how many of them transcode.'),
  'egress-now': figure('playback', 'Egress now', GlobeIcon, 'The speed at which kownip sends media now.'),
  people: figure('playback', 'People', UserIcon, 'How many people watched something in the last 24 hours.'),
  problems: figure('server', 'Problems', WarningIcon, 'How many things need a person.'),
  movies: figure('library', 'Total movies', MovieIcon, 'How many movies the libraries hold.'),
  shows: figure('library', 'Total shows', SeriesIcon, 'How many shows the libraries hold.'),
  storage: figure('library', 'Storage', LayersIcon, 'How much space the media takes.'),
  disk: figure('server', 'Data disk free', DriveIcon, 'The free space on the disk that holds the data of kownip.'),
  uptime: figure('server', 'Uptime', ClockIcon, 'How long kownip has run since its last start.'),
  database: figure('server', 'Database', TableIcon, 'Whether the database answers.'),
  providers: figure('server', 'Metadata providers', MetadataIcon, 'How many metadata providers are configured.'),
  version: figure('server', 'Version', InfoIcon, 'The version of kownip and of its API.'),
} as const
export type FigureId = keyof typeof FIGURE_DEFS

export const WIDGETS = {
  ...FIGURE_DEFS,
  activity: {
    name: 'Activity', text: 'The work kownip does now, and the tasks it finished in the last 24 hours.',
    group: 'server', icon: JobsIcon, sketch: 'columns', sizes: ['small', 'medium', 'large'], start: 'large',
  },
  recent: {
    name: 'Recent activity', text: 'What people watched last, and the last jobs.',
    group: 'server', icon: HistoryIcon, sketch: 'rows', sizes: ['large', 'extra-large', 'wide'], start: 'wide', wideRows: 2,
  },
  scheduled: {
    name: 'Scheduled', text: 'The work that kownip starts by itself next.',
    group: 'server', icon: CalendarIcon, sketch: 'rows', sizes: ['small', 'medium', 'large'], start: 'medium',
  },
  logs: {
    name: 'Errors in the log', text: 'The errors of the last 24 hours, newest first.',
    group: 'server', icon: LogsIcon, sketch: 'rows', sizes: ['small', 'medium', 'large'], start: 'medium',
  },
  issues: {
    name: 'Open issues', text: 'The problems people reported that are still open.',
    group: 'server', icon: IssuesIcon, sketch: 'rows', sizes: ['small', 'medium', 'tall', 'large'], start: 'small',
  },
  'now-playing': {
    name: 'Now playing', text: 'Every open stream, with who watches and how it is sent.',
    group: 'playback', icon: PlayIcon, sketch: 'cards', sizes: ['medium', 'large', 'wide'], start: 'wide', wideRows: 1, narrowRows: 1,
  },
  playback: {
    name: 'Playback activity', text: 'Streams or plays over time, transcoded or not.',
    group: 'playback', icon: InsightsIcon, sketch: 'columns', sizes: ['medium', 'large', 'extra-large', 'wide'], start: 'large', wideRows: 2, choice: LIVE_CHOICE,
  },
  egress: {
    name: 'Egress', text: 'The speed at which kownip sends media, over time.',
    group: 'playback', icon: GlobeIcon, sketch: 'line', sizes: ['medium', 'large', 'extra-large', 'wide'], start: 'large', wideRows: 2, choice: LIVE_CHOICE,
  },
  'top-titles': {
    name: 'Top titles', text: 'The movies and shows with the most plays.',
    group: 'playback', icon: RosetteIcon, sketch: 'bars', sizes: ['medium', 'tall', 'large'], start: 'large', choice: RANK_CHOICE,
  },
  'top-people': {
    name: 'Most active people', text: 'Who watched the most.',
    group: 'playback', icon: UserIcon, sketch: 'bars', sizes: ['medium', 'tall', 'large'], start: 'large', choice: RANK_CHOICE,
  },
  libraries: {
    name: 'Libraries', text: 'Each library with its counts, its size and what is left to probe or match.',
    group: 'library', icon: LibrariesIcon, sketch: 'rows', sizes: ['large', 'extra-large'], start: 'large',
  },
  users: {
    name: 'Users', text: 'The accounts, the most recently seen first.',
    group: 'library', icon: UsersIcon, sketch: 'rows', sizes: ['small', 'large'], start: 'large',
  },
  requests: {
    name: 'Requests waiting', text: 'The requests that wait for approval, oldest first.',
    group: 'acquisition', icon: RequestsIcon, sketch: 'rows', sizes: ['small', 'medium', 'large'], start: 'small', acquisition: true,
  },
  downloads: {
    name: 'Downloads', text: 'The open downloads and how far each one is.',
    group: 'acquisition', icon: DownloadIcon, sketch: 'rows', sizes: ['small', 'medium', 'large'], start: 'medium', acquisition: true,
  },
  'viewing-time': {
    name: 'Viewing time', text: 'Plays by the hour of the day and by the day of the week, over the last 30 days.',
    group: 'insights', icon: ClockIcon, sketch: 'columns', sizes: ['large', 'extra-large', 'wide'], start: 'large', wideRows: 2,
  },
  'first-play': {
    name: 'Time to first play', text: 'How soon after it was added a title was first played, over the last 30 days.',
    group: 'insights', icon: PlayIcon, sketch: 'bars', sizes: ['large'], start: 'large',
  },
  ratings: {
    name: 'Plays by content rating', text: 'Plays in the last 30 days for each content rating, most first.',
    group: 'insights', icon: PolicyIcon, sketch: 'bars', sizes: ['medium', 'tall', 'large'], start: 'large',
  },
  decades: {
    name: 'Plays by release decade', text: 'Plays in the last 30 days for each release decade, oldest first.',
    group: 'insights', icon: CalendarIcon, sketch: 'bars', sizes: ['large'], start: 'large',
  },
  genres: {
    name: 'Plays by genre', text: 'Plays in the last 30 days for each genre, most first.',
    group: 'insights', icon: CategoriesIcon, sketch: 'bars', sizes: ['medium', 'tall', 'large'], start: 'large',
  },
  coverage: {
    name: 'Coverage', text: 'How much of each library was played in the last 30 days.',
    group: 'insights', icon: LibrariesIcon, sketch: 'bars', sizes: ['large'], start: 'large',
  },
} as const satisfies Record<string, WidgetDef>

export type WidgetId = keyof typeof WIDGETS
export const WIDGET_IDS = Object.keys(WIDGETS) as WidgetId[]
export const isWidgetId = (id: string): id is WidgetId => Object.hasOwn(WIDGETS, id)
/** The entry of a widget, with its optional parts. */
export const widgetDef = (id: WidgetId): WidgetDef => WIDGETS[id]
/** Whether it is one figure: Small, and no other size. */
export const isFigure = (id: WidgetId): id is FigureId => Object.hasOwn(FIGURE_DEFS, id)
