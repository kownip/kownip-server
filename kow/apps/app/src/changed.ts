/* What a change makes old on other screens. An answer is fresh for 30 seconds (`createQueryClient`), so a screen that
   opens right after a change made elsewhere would show the answer from before it. Each function here names one kind of
   change and marks the answers that depend on it. It sends no request: a screen reads the answer again when it opens.
   The code that makes a change still invalidates what is on show. */
import type { QueryClient, QueryKey } from '@tanstack/react-query'
import { dashboardKeys, jobKeys, jobsKeys, jobTaskKeys, libraryKeys, queueKeys, scanKeys, titleMetadataKeys } from '@kow/shared'
import { calendarKeys } from './queries/calendar'
import { searchKeys } from './queries/search'
import { continueKeys, episodeKeys, seriesEpisodesKeys, titleKeys } from './queries/titles'

export function markOld(client: QueryClient, ...keys: QueryKey[]): void {
  for (const queryKey of keys) void client.invalidateQueries({ queryKey, refetchType: 'none' })
}

/** A job started, ended or moved in the queue. */
export const jobsChanged = (client: QueryClient) =>
  markOld(client, jobsKeys.all, jobKeys.all, jobTaskKeys.all, queueKeys.all, scanKeys.all, dashboardKeys.all)

/** How long the download queue stays at its busy rate after something here may have started a grab. */
const WATCH_MS = 5 * 60_000
let watchUntil = 0
let searching = 0

/** True while a grab may be on its way from something done in this browser. The download queue then polls at its busy
    rate even when it is empty, so the badge shows a new grab within one busy interval. */
export const expectingDownloads = () => searching > 0 || Date.now() < watchUntil

/** A search job that can grab is followed: the queue stays at the busy rate until the returned function is called. */
export function followSearch(): () => void {
  searching++
  return () => { searching-- }
}

/** Something here may have started a grab (a grab, an approved request, a search): read the queue now, and keep reading
    it at the busy rate for a while. Moss cannot say when a search finds a release, so the queue is asked. */
export function expectDownloads(client: QueryClient): void {
  watchUntil = Date.now() + WATCH_MS
  void client.invalidateQueries({ queryKey: ['download-queue'] }, { cancelRefetch: false })
}

/** A request or a download was made, approved, searched, paused, removed or imported. The viewer's pages and the admin
    portal show the same ones. Most of these start a job too. */
export function downloadsChanged(client: QueryClient): void {
  markOld(client, ['title-acquisition'], ['title-history'], ['my-requests'], titleMetadataKeys.all, ['request-options'],
    ['title-requests'], ['grabs'], ['download-history'], ['client-items'], ['blocklist'])
  jobsChanged(client)
  expectDownloads(client)
}

/** A title's files were added, changed, renamed or deleted. Its history lists that, and its settings hold its folder.
    Search and the information modal say whether a library has it, and a delete cancels the requests it had filled. */
export const titleFilesChanged = (client: QueryClient) =>
  markOld(client, titleKeys.all, ['title-files'], ['title-history'], seriesEpisodesKeys.all, episodeKeys.all, ['series-languages'],
    ['series-settings'], ['movie-settings'], ['library-files'], ['library-titles'], titleMetadataKeys.all, searchKeys.all, searchKeys.online, ['my-requests'], dashboardKeys.all)

/** A library was added, changed or removed. Users have access to it, and a request can go into it. */
export const librariesChanged = (client: QueryClient) =>
  markOld(client, libraryKeys.all, ['library'], ['users'], ['search'], ['library-profiles'], ['request-options'], continueKeys.all, dashboardKeys.all)

/** The lists of titles with posters. moss puts what the user watched in them (`TitleBadges`). */
const POSTER_KEYS: QueryKey[] = [['row'], ['home-deferred-row'], ['library-all'], ['library-recent'], ['more-titles'], searchKeys.all]

/** Watch progress was saved or cleared. The season list opens at the season of Continue watching, so a page on show
    keeps its place. The calendar marks what was watched, and the badges on posters count the unwatched episodes. */
export const watchChanged = (client: QueryClient) => markOld(client, continueKeys.all, calendarKeys.all, ...POSTER_KEYS)

/** The user marked titles as watched or not watched. On a phone the title is a sheet over the list it came from, so a list on
    show reads its counts again now. The player saves every few seconds, and does not do this. */
export function markedWatched(client: QueryClient): void {
  watchChanged(client)
  for (const queryKey of POSTER_KEYS) void client.invalidateQueries({ queryKey })
}
