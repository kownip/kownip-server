import { infiniteQueryOptions, queryOptions, skipToken } from '@tanstack/react-query'
import { api, type ApiBody, type components } from '@kow/shared'

/* What an administrator reads and changes of one title: its files, history, settings, tags and monitoring. */

type S = components['schemas']
export type TitleKind = 'movie' | 'series'
export type TitleRef = { kind: TitleKind; id: string; title: string }
export type TitleFile = S['TitleFile']
export type FileHealth = S['FileHealth']
export type HistoryEntry = S['HistoryEntry']
export type SeriesSettings = S['SeriesSettings']
export type MovieSettings = S['MovieSettings']
export type SettingsPatch = S['SeriesSettingsPatch'] & S['MovieSettingsPatch']
export type SeriesMonitoring = S['SeriesMonitoring']

type Title = Pick<TitleRef, 'kind' | 'id'>

/* ---- files ---- */

export const titleFilesQuery = ({ kind, id }: Title) =>
  queryOptions({ queryKey: ['title-files', kind, id], queryFn: () => api.get(kind === 'series' ? '/api/v1/admin/series/{id}/files' : '/api/v1/admin/movies/{id}/files', { path: { id } }) })
/** A small link file in the library, whose video comes from Usenet or a torrent when somebody plays it. */
export const isOnDemand = (file: Pick<TitleFile, 'health' | 'rel_path'>) => file.health !== null || file.rel_path.endsWith('.kownip-stream')
export type FilePatch = ApiBody<'patch', '/api/v1/admin/files/{id}'>
export const updateFile = (id: string, body: FilePatch) => api.patch('/api/v1/admin/files/{id}', { path: { id }, body })
/** Runs a Usenet stream file's health check now. It can take minutes. `health` is null when the check's action removed
    the file. 409 `already_running` when a check of the file runs. */
export const checkFileHealth = (id: string) => api.post('/api/v1/admin/files/{id}/health-check', { path: { id } })
/** Deletes the files from disk. `unmonitor`: in the same step, stop monitoring each film or episode left with no file. */
export const deleteFiles = (ids: string[], unmonitor: boolean) => api.post('/api/v1/admin/files/delete', { body: { ids, unmonitor } })

/* ---- history ---- */

export const titleHistoryQuery = ({ kind, id }: Title) =>
  infiniteQueryOptions({
    queryKey: ['title-history', kind, id],
    queryFn: ({ pageParam }) => api.get(kind === 'series' ? '/api/v1/admin/series/{id}/history' : '/api/v1/admin/movies/{id}/history', { path: { id }, query: { limit: 50, cursor: pageParam } }),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  })
export const markFailed = (id: string) => api.post('/api/v1/admin/history/{id}/failed', { path: { id } })

/* ---- settings and tags ---- */

export const titleSettingsKey = ({ kind, id }: Title) => [kind === 'series' ? 'series-settings' : 'movie-settings', id] as const
export const titleSettingsQuery = (title: Title) =>
  queryOptions({
    queryKey: titleSettingsKey(title),
    queryFn: () => api.get(title.kind === 'series' ? '/api/v1/admin/series/{id}/settings' : '/api/v1/admin/movies/{id}/settings', { path: { id: title.id } }),
  })
/** The settings after the change, or the move job when a new path started one (202). */
export const saveSettings = ({ kind, id }: Title, body: SettingsPatch) =>
  kind === 'series' ? api.patch('/api/v1/admin/series/{id}/settings', { path: { id }, body }) : api.patch('/api/v1/admin/movies/{id}/settings', { path: { id }, body })
export const tagsQuery = () => queryOptions({ queryKey: ['admin-tags'], queryFn: () => api.get('/api/v1/admin/tags') })

/** How a title leaves the library: with its files, or without them and out of every later scan. */
export type Removal = 'delete' | 'disable'
/** The browser finishes the call also when the person leaves the app at once. */
export const removeTitle = ({ kind, id }: Title, how: Removal) =>
  api.delete(kind === 'series' ? '/api/v1/admin/series/{id}' : '/api/v1/admin/movies/{id}', { path: { id }, query: { delete_files: how === 'delete', exclude: how === 'disable' }, keepalive: true })

/* ---- monitoring ---- */

/** The monitored flags of a series. An id of `undefined` gives a query that does not run. */
export const monitoringQuery = (id: string | undefined) =>
  queryOptions({ queryKey: ['series-monitoring', id], queryFn: id === undefined ? skipToken : () => api.get('/api/v1/admin/series/{id}/monitoring', { path: { id } }) })
export type Preset = ApiBody<'post', '/api/v1/admin/series/{id}/monitoring'>['preset']
export const applyPreset = (id: string, preset: Preset) => api.post('/api/v1/admin/series/{id}/monitoring', { path: { id }, body: { preset } })
export const setSeasonMonitored = (id: string, monitored: boolean) => api.patch('/api/v1/admin/seasons/{id}', { path: { id }, body: { monitored } })
export const setEpisodesMonitored = (body: ApiBody<'put', '/api/v1/admin/episodes/monitored'>) => api.put('/api/v1/admin/episodes/monitored', { body })
