/* The libraries as the portal manages them: add, import, change, scan and remove. */
import { queryOptions, useMutation, useQueries, useQuery, useQueryClient } from '@tanstack/react-query'
import { useEffect, useRef } from 'react'
import { api, jobsKeys, librariesQuery, libraryKeys, on404, scanKeys, useErrorToast, useToast, type components } from '@kow/shared'
import { jobsChanged, librariesChanged } from '../../../changed'
import { refreshLibraryMetadata, scanLibrary, type Library } from '../../../queries/libraries'
import { segmentKeys, setLibraryScope } from '../../../queries/segments'
import { useRefreshInterval } from '../../prefs'
import { batchToast, bulkAll, invalidateBatch, invalidateLibraryData, mutationMessage, startedToast } from '../jobActions'

export type { Library }
export type LibraryCreate = components['schemas']['LibraryCreate']
export type LibraryPatch = components['schemas']['LibraryPatch']
export type LibraryImport = components['schemas']['LibraryImport']
export type LibraryImportPreview = components['schemas']['LibraryImportPreview']
export type LibraryImportCandidate = LibraryImportPreview['items'][number]
export type LibraryImportResults = components['schemas']['LibraryImportResult']

export const createLibrary = (body: LibraryCreate) => api.post('/api/v1/libraries', { body })
/** The subdirectories of a host folder; omit `path` for `/`. Loopback-only until accounts exist. */
export const listDirectories = (path?: string) => api.get('/api/v1/admin/fs', { query: { path: path || undefined } })
/** The subfolders of `path` as candidate libraries, each with a guessed kind. Writes nothing. */
export const previewLibraryImport = (path: string) => api.get('/api/v1/libraries/import/preview', { query: { path } })
export const importLibraries = (body: LibraryImport) => api.post('/api/v1/libraries/import', { body })
export const updateLibrary = (id: string, body: LibraryPatch) => api.patch('/api/v1/libraries/{id}', { path: { id }, body })
/** Removes the library; with `deleteFiles` moss also deletes the media it tracks and answers with the counts. */
export const deleteLibrary = (id: string, deleteFiles = false) =>
  api.delete('/api/v1/libraries/{id}', { path: { id }, query: { delete_files: deleteFiles || undefined } })

export type DisabledTitle = components['schemas']['DisabledTitle']
const disabledKey = (libraryId: string) => [...libraryKeys.all, libraryId, 'disabled-titles'] as const

/** The titles that were disabled in a library, the newest first. */
export function useDisabledTitles(libraryId: string) {
  return useQuery({
    queryKey: disabledKey(libraryId),
    queryFn: () => api.get('/api/v1/admin/libraries/{id}/disabled-titles', { path: { id: libraryId } }).then((r) => r.items),
  })
}

/** Lets the next scan add a disabled title again. */
export function useEnableTitle(libraryId: string) {
  const queryClient = useQueryClient()
  const toast = useToast()
  const showError = useErrorToast()
  return useMutation({
    mutationFn: (title: DisabledTitle) =>
      api.post('/api/v1/admin/libraries/{id}/disabled-titles/enable', { path: { id: libraryId }, body: { paths: title.paths } }),
    onSuccess: (_, title) => toast(`Enabled "${title.title}". The next scan adds it again.`),
    onError: (error, title) => showError(error, `Couldn't enable "${title.title}".`),
    onSettled: () => queryClient.invalidateQueries({ queryKey: disabledKey(libraryId) }),
  })
}

/** The latest scan job for a library, or null when none has run (moss answers 404 not_found). */
export const getLatestScan = (id: string) => api.get('/api/v1/libraries/{id}/scan', { path: { id } }).catch(on404(null))

export const latestScanQuery = (libraryId: string) => queryOptions({ queryKey: scanKeys.library(libraryId), queryFn: () => getLatestScan(libraryId) })

/** The libraries. No timer: they change when an admin edits them, and when a scan ends (see `useLatestScans`). */
export function useLibraries() {
  return useQuery(librariesQuery())
}

/** The latest scan job of each library, in library order. Holds the failed-file lists.
 *  When a scan starts or ends, the libraries refetch too, so `last_scan_at` stays current. */
export function useLatestScans(libraryIds: string[]) {
  const refresh = useRefreshInterval()
  const queryClient = useQueryClient()
  const scans = useQueries({
    queries: libraryIds.map((id) => ({
      ...latestScanQuery(id),
      refetchInterval: refresh,
    })),
  })
  const signature = scans.map((scan) => (scan.data ? `${scan.data.id}:${scan.data.state}` : '')).join(',')
  const loaded = scans.every((scan) => scan.data !== undefined)
  const seen = useRef<string | undefined>(undefined)
  useEffect(() => {
    if (!loaded) return
    if (seen.current !== undefined && seen.current !== signature) void queryClient.invalidateQueries({ queryKey: libraryKeys.all })
    seen.current = signature
  }, [loaded, signature, queryClient])
  return scans
}

/** What a person chose in the Add library wizard for the libraries it makes. */
export interface NewLibraryChoices {
  /** Scan each library as soon as it is set up. */
  scan: boolean
  /** A scan hands new titles to the metadata lookup (`auto_metadata`). */
  metadata: boolean
  /** The scheduled detection of intros and outros reads the library (its segment scope is not `off`). */
  segments: boolean
}

/** A new library, and what was done to set it up. */
export interface NewLibrarySetUp {
  library: Library
  scanning: boolean
  /** What did not work. With `metadata` or `segments` in it, the library was not scanned and its schedule is Manual. */
  failed: ('metadata' | 'segments' | 'schedule' | 'scan')[]
}

export interface AddedLibraries {
  /** One row for each folder that was sent, also for those that did not become a library. */
  results: LibraryImportResults['results']
  setUp: NewLibrarySetUp[]
}

/** Sets up one new library: the settings first, then the schedule, then the scan. When a setting cannot be turned off,
    the other two do not happen: a scan would then do what the person asked it not to do. */
async function setUpLibrary(library: Library, choices: NewLibraryChoices, heldSchedule: string | undefined): Promise<NewLibrarySetUp> {
  const failed: NewLibrarySetUp['failed'] = []
  const did = (what: NewLibrarySetUp['failed'][number], call: Promise<unknown>) =>
    call.then(() => true, () => { failed.push(what); return false })
  // moss makes a library with both settings on, so only an unchecked box needs a call.
  if (!choices.metadata) await did('metadata', updateLibrary(library.id, { auto_metadata: false }))
  if (!choices.segments) await did('segments', setLibraryScope(library.id, { mode: 'off' }))
  if (failed.length > 0) return { library, scanning: false, failed }
  if (heldSchedule !== undefined) await did('schedule', updateLibrary(library.id, { scan_schedule: heldSchedule }))
  const scanning = choices.scan && (await did('scan', scanLibrary(library.id)))
  return { library, scanning, failed }
}

/** Makes one library, or one for each item, and sets each one up. Fails only when nothing was made. */
async function addLibraries({ body, choices }: { body: (LibraryCreate | LibraryImport) & { scan_schedule: string }; choices: NewLibraryChoices }): Promise<AddedLibraries> {
  // moss's scan timer starts the first scan of a library on an interval by itself, within seconds. A library that has a
  // setting to turn off is made with the schedule Manual, and gets its own schedule after that setting is off.
  const held = (!choices.metadata || !choices.segments) && body.scan_schedule !== 'manual' ? body.scan_schedule : undefined
  const sent = held === undefined ? body : { ...body, scan_schedule: 'manual' }
  const results: AddedLibraries['results'] = 'items' in sent
    ? (await importLibraries(sent)).results
    : [{ name: sent.name, root_path: sent.root_path, status: 'created', library: await createLibrary(sent) }]
  const made = results.flatMap((r) => (r.status === 'created' && r.library ? [r.library] : []))
  return { results, setUp: await Promise.all(made.map((library) => setUpLibrary(library, choices, held))) }
}

/** Add libraries with the choices of the wizard. It is one mutation from the first call to the last, so it goes on, and
    `onAdded` or `onError` is called, also when the wizard closes in the middle. */
export function useAddLibraries({ onAdded, onError }: { onAdded: (added: AddedLibraries) => void; onError: (error: unknown) => void }) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: addLibraries,
    onSuccess: (added) => {
      librariesChanged(queryClient)
      invalidateBatch(queryClient, added.setUp.map((s) => s.library.id))
      void queryClient.invalidateQueries({ queryKey: segmentKeys.scope })
      onAdded(added)
    },
    onError,
  })
}

/** One host folder's subdirectories, for the folder picker. Always read again: the person makes a missing folder outside
    kow, then opens the picker to find it. */
export function useDirectories(path: string | undefined) {
  return useQuery({ queryKey: ['directories', path ?? '/'], queryFn: () => listDirectories(path), staleTime: 0 })
}

/** Looks inside a folder and says what it is: one library, or a media root of libraries. Cached per folder. */
export function useDetectFolder() {
  const queryClient = useQueryClient()
  return (path: string) =>
    queryClient.fetchQuery({ queryKey: ['library-import-preview', path], queryFn: () => previewLibraryImport(path), staleTime: 0 })
}

export function useScanLibrary() {
  const queryClient = useQueryClient()
  const toast = useToast()
  return useMutation({
    mutationFn: scanLibrary,
    onSuccess: (started, libraryId) => {
      toast(startedToast('Scan started.', started))
      invalidateLibraryData(queryClient, libraryId)
    },
    onError: (error) => toast(mutationMessage(error, 'scan')),
  })
}

/** Scan every library. One toast for the batch, not one per library. */
export function useScanAllLibraries() {
  const queryClient = useQueryClient()
  const toast = useToast()
  return useMutation({
    mutationFn: (libraryIds: string[]) => Promise.all(libraryIds.map(scanLibrary)),
    onSuccess: (jobs, libraryIds) => {
      const moved = jobs.filter((j) => j.promoted).length
      toast(moved > 0 ? `Scanning all libraries. ${moved} already running, moved to the front.` : 'Scanning all libraries.')
      jobsChanged(queryClient)
      void queryClient.invalidateQueries({ queryKey: libraryKeys.all })
      void queryClient.invalidateQueries({ queryKey: jobsKeys.all })
      for (const id of libraryIds) void queryClient.invalidateQueries({ queryKey: scanKeys.library(id) })
    },
    onError: (error) => toast(mutationMessage(error, 'scan')),
  })
}

export function useRefreshLibraryMetadata() {
  const queryClient = useQueryClient()
  const toast = useToast()
  return useMutation({
    mutationFn: refreshLibraryMetadata,
    onSuccess: (started, libraryId) => {
      toast(startedToast('Metadata refresh started.', started))
      invalidateLibraryData(queryClient, libraryId)
    },
    onError: (error) => toast(mutationMessage(error, 'metadata')),
  })
}

export function useUpdateLibrary() {
  const queryClient = useQueryClient()
  const toast = useToast()
  return useMutation({
    mutationFn: ({ id, patch }: { id: string; patch: Parameters<typeof updateLibrary>[1] }) =>
      updateLibrary(id, patch),
    onSuccess: (library) => {
      toast('Library saved.')
      librariesChanged(queryClient)
      return invalidateLibraryData(queryClient, library.id)
    },
    onError: (error) => toast(mutationMessage(error, 'update')),
  })
}

/** Scan a selection. One toast for the batch, never one per library. */
export function useScanLibraries() {
  const queryClient = useQueryClient()
  const toast = useToast()
  return useMutation({
    mutationFn: (ids: string[]) => bulkAll(ids, scanLibrary),
    onSuccess: (outcome, ids) => {
      toast(batchToast(outcome, 'scan'))
      invalidateBatch(queryClient, ids)
    },
  })
}

/** Refresh metadata for a selection. One toast for the batch. */
export function useRefreshLibrariesMetadata() {
  const queryClient = useQueryClient()
  const toast = useToast()
  return useMutation({
    mutationFn: (ids: string[]) => bulkAll(ids, refreshLibraryMetadata),
    onSuccess: (outcome, ids) => {
      toast(batchToast(outcome, 'metadata'))
      invalidateBatch(queryClient, ids)
    },
  })
}

/** Remove a selection. Callers read the outcome to keep the failed libraries selected. */
export function useDeleteLibraries() {
  const queryClient = useQueryClient()
  const toast = useToast()
  return useMutation({
    mutationFn: ({ ids, deleteFiles }: { ids: string[]; deleteFiles?: boolean }) =>
      bulkAll(ids, (id) => deleteLibrary(id, deleteFiles)),
    onSuccess: (outcome, { ids }) => {
      toast(batchToast(outcome, 'delete'))
      librariesChanged(queryClient)
      invalidateBatch(queryClient, ids)
    },
  })
}
