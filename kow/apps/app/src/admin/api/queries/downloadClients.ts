/* The download clients; an outside client keeps its own path mappings (moss `docs/downloaders.md`). */
import { api, pollWhile, type components } from '@kow/shared'
import { acquisitionKeys } from './acquisitionKeys'
import { useSaving } from '../useSaving'
import { downloadsChanged, titleFilesChanged } from '../../../changed'
import { useQuery, skipToken, type QueryClient, useMutation } from '@tanstack/react-query'

type S = components['schemas']
export type DownloadClient = S['DownloadClient']
export type ClientKind = DownloadClient['kind']
export type DownloadClientInput = S['DownloadClientInput']
export type DownloadClientTestResult = S['DownloadClientTestResult']
export type DownloadItem = S['DownloadItem']
export type PathMapping = S['PathMapping']
export type ClientDependents = S['ClientDependents']
/** What happens to library files that lose their source when a client is deleted or its provider changes: `keep`
    leaves them (they cannot play until a client has the source again); `redownload` removes them and searches again. */
export type DependentsChoice = components['parameters']['ClientDependents']

const saveClient = (client: DownloadClientInput, id?: string, dependents?: DependentsChoice) =>
  id
    ? api.put('/api/v1/admin/download-clients/{id}', { path: { id }, query: { dependents }, body: client })
    : api.post('/api/v1/admin/download-clients', { body: client })
const deleteClient = ({ client, dependents }: { client: string; dependents?: DependentsChoice }) =>
  api.delete('/api/v1/admin/download-clients/{id}', { path: { id: client }, query: { dependents } })
/** The library files, films, episodes and open downloads that lose their source if the client goes or its provider changes. */
const getClientDependents = (id: string) => api.get('/api/v1/admin/download-clients/{id}/dependents', { path: { id } })
const testClient = (client: DownloadClientInput) => api.post('/api/v1/admin/download-client-tests', { body: client })

export const useClients = (enabled = true) => useQuery({ queryKey: acquisitionKeys.clients, queryFn: () => api.get('/api/v1/admin/download-clients'), enabled })

/** The client's items, read live from the client; every 10 seconds while one downloads or is checked, else every minute. */
export const useClientItems = (client: string | undefined) =>
  useQuery({
    queryKey: ['client-items', client],
    queryFn: client ? () => api.get('/api/v1/admin/download-clients/{id}/items', { path: { id: client } }) : skipToken,
    refetchInterval: pollWhile<{ items: DownloadItem[] }>((d) => !!d?.items.some((i) => i.status === 'downloading' || i.status === 'checking')),
  })

/** A client that loses its provider can take the source of library files away, and moss can remove and search them again. */
const clientsChanged = (client: QueryClient) => { downloadsChanged(client); titleFilesChanged(client) }

export const useSaveClient = () =>
  useSaving(({ client, existing, dependents }: { client: DownloadClientInput; existing?: string; dependents?: DependentsChoice }) => saveClient(client, existing, dependents), [acquisitionKeys.clients, acquisitionKeys.downloaders], clientsChanged)

export const useDeleteClient = () => useSaving(deleteClient, [acquisitionKeys.clients, acquisitionKeys.downloaders], clientsChanged)

/** `getClientDependents` on demand: the client modal asks just before a delete or a save that can take a source away. */
export const useCheckClientDependents = () => useMutation({ mutationFn: getClientDependents })

export const useTestClient = () => useMutation({ mutationFn: testClient })

/** The client kinds, in the order the form lists them, with what each needs. `url` is the program's website. */
export const CLIENT_KINDS: { value: ClientKind; label: string; protocol: 'usenet' | 'torrent'; url?: string; port?: number; folders?: boolean; builtin?: boolean; user?: boolean; secret: string }[] = [
  { value: 'sabnzbd', label: 'SABnzbd', protocol: 'usenet', url: 'https://sabnzbd.org', port: 8080, secret: 'API Key' },
  { value: 'nzbget', label: 'NZBGet', protocol: 'usenet', url: 'https://nzbget.com', port: 6789, user: true, secret: 'Password' },
  { value: 'qbittorrent', label: 'qBittorrent', protocol: 'torrent', url: 'https://www.qbittorrent.org', port: 8080, user: true, secret: 'Password' },
  { value: 'transmission', label: 'Transmission', protocol: 'torrent', url: 'https://transmissionbt.com', port: 9091, user: true, secret: 'Password' },
  { value: 'deluge', label: 'Deluge', protocol: 'torrent', url: 'https://deluge-torrent.org', port: 8112, secret: 'Password' },
  { value: 'usenet_blackhole', label: 'Usenet Blackhole', protocol: 'usenet', folders: true, secret: '' },
  { value: 'torrent_blackhole', label: 'Torrent Blackhole', protocol: 'torrent', folders: true, secret: '' },
  { value: 'torrent', label: 'Torrent', protocol: 'torrent', builtin: true, secret: '' },
  { value: 'usenet', label: 'Usenet', protocol: 'usenet', builtin: true, secret: '' },
]

export const kindInfo = (kind: string) => CLIENT_KINDS.find((k) => k.value === kind) ?? CLIENT_KINDS[0]!
