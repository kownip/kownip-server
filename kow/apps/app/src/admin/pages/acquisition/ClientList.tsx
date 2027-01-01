import '../../components/SettingsCard.css'
import './ClientList.css'
import type { ReactNode } from 'react'
import { ChevronIcon, DownloadIcon, Pill, type PillTone } from '@kow/shared'
import { kindInfo, type DownloadClient } from '../../api/queries/downloadClients'
import { isDownloader, useDownloaderLive, useDownloaders, type Downloader, type DownloaderSummary } from '../../api/queries/downloader'
import { downloaderPath } from '../../components/navItems'
import { Link } from '../../router'
import { count, rate } from '../downloader/downloaderModel'
import { flavourOf } from '../downloader/flavours'
import { byName } from '../acquisitionModel'
import { CLIENT_SECRET_UNREADABLE_TEXT } from '../../../queries/releases'

const STATE: Record<DownloaderSummary['state'], { word: string; tone: PillTone }> = {
  downloading: { word: 'Downloading', tone: 'positive' },
  streaming: { word: 'Streaming', tone: 'positive' },
  idle: { word: 'Idle', tone: 'neutral' },
  paused: { word: 'Paused', tone: 'warning' },
  error: { word: "Can't Work", tone: 'negative' },
}

const DISABLED = { word: 'Disabled', tone: 'neutral' as const }

const plural = (n: number, one: string, many: string) => `${count(n)} ${n === 1 ? one : many}`

/** The live facts of a built-in downloader: the speed while bytes move, the queue (download) or the streams (on demand),
    and the connections in use (Usenet). */
export function summaryFacts(s: DownloaderSummary): string[] {
  return [
    s.rate_bytes_per_second > 0 ? rate(s.rate_bytes_per_second) : null,
    s.mode === 'download' ? (s.queue > 0 ? plural(s.queue, 'job in the queue', 'jobs in the queue') : 'Queue Empty') : plural(s.streams, 'stream', 'streams'),
    s.connections ? `${s.connections.busy} of ${s.connections.limit} connections in use` : null,
  ].filter((fact): fact is string => fact != null)
}

interface Fact { text: string; warning?: boolean }

/** The facts every client has: its protocol, priority and category. */
function commonFacts(client: DownloadClient): Fact[] {
  return [
    { text: client.protocol === 'usenet' ? 'Usenet' : 'Torrents' },
    { text: `Priority ${client.priority}` },
    ...(client.category ? [{ text: `Category ${client.category}` }] : []),
  ]
}

/** The state when the saved password or key does not open: the client cannot sign in until someone enters it again. */
function unreadable(client: DownloadClient): { word: string; tone: PillTone } | undefined {
  if (client.secret_problem !== 'secret_unreadable') return undefined
  return { word: kindInfo(client.kind).secret === 'API Key' ? "Can't read API key" : "Can't read password", tone: 'warning' }
}

interface RowProps {
  /** The control that opens the client. It covers the whole row. */
  opener: ReactNode
  kind: string
  state?: { word: string; tone: PillTone }
  live?: string
  facts: Fact[]
  note?: { text: string; tone: 'warning' | 'negative' }
  action?: { label: string; icon: ReactNode; onPress: () => void }
  /** `off`, `error` or the live state; the CSS greys an off row and rings one in error. */
  dataState?: string
}

/** One client: the name and engine, the facts as chips, the state pill with the live facts, and a chevron. */
function ClientRow({ opener, kind, state, live, facts, note, action, dataState }: RowProps) {
  return (
    <li className="client-row" data-material="well" data-state={dataState}>
      <span className="client-row-main">
        {opener}
        <span className="client-row-kind">{kind}</span>
        {facts.length > 0 && (
          <span className="client-row-facts">
            {facts.map((fact) => (
              <span key={fact.text} className="card-chip" data-kind={fact.warning ? 'warning' : undefined}>
                <span className="card-chip-text">{fact.text}</span>
              </span>
            ))}
          </span>
        )}
      </span>
      <span className="client-row-state">
        {state && <Pill tone={state.tone}>{state.word}</Pill>}
        {live && <span className="client-row-live">{live}</span>}
      </span>
      {action && (
        <button type="button" className="icon-btn client-row-action" aria-label={action.label} title={action.label} onClick={action.onPress}>
          {action.icon}
        </button>
      )}
      <ChevronIcon className="client-row-go" aria-hidden="true" />
      {note && <p className="client-row-note" data-tone={note.tone}>{note.text}</p>}
    </li>
  )
}

/** A built-in downloader. Its state and facts come from the brief state of all downloaders; a Usenet one also reads its
    own live state for the warnings and the accounts that cannot connect. The row opens the downloader's page. */
function DownloaderRow({ client, summary }: { client: Downloader; summary?: DownloaderSummary }) {
  const liveQ = useDownloaderLive(client.enabled && client.kind === 'usenet' ? client.id : undefined)
  const usenet = liveQ.data?.kind === 'usenet' ? liveQ.data : undefined
  const warnings = usenet?.warnings.length ?? 0
  const failing = usenet?.accounts.filter((a) => a.state === 'error').length ?? 0
  const accounts = client.accounts?.length ?? 0
  const secret = unreadable(client)
  const state = !client.enabled ? DISABLED : secret ?? (summary ? STATE[summary.state] : undefined)
  const error = client.enabled ? summary?.error : null
  return (
    <ClientRow
      opener={<Link className="client-row-open" to={downloaderPath(client.id)} aria-label={`Open ${client.name}`}>{client.name}</Link>}
      kind={`kownip downloader · ${flavourOf(client).label}`}
      state={state}
      live={client.enabled && summary ? summaryFacts(summary).join(' · ') : undefined}
      facts={[
        ...commonFacts(client),
        ...(client.kind === 'usenet' ? [{ text: plural(accounts, 'account', 'accounts') }] : []),
        ...(warnings > 0 ? [{ text: plural(warnings, 'warning', 'warnings'), warning: true }] : []),
        ...(failing > 0 ? [{ text: `${plural(failing, 'account', 'accounts')} can't connect`, warning: true }] : []),
      ]}
      note={error ? { text: error, tone: 'negative' } : client.enabled && secret ? { text: CLIENT_SECRET_UNREADABLE_TEXT, tone: 'warning' } : undefined}
      dataState={!client.enabled ? 'off' : error ? 'error' : summary?.state}
    />
  )
}

/** An outside program. kownip does not keep a connection result for it, so the state is Enabled or Disabled (or the
    saved password that does not open). The row opens its dialog; the icon shows its queue. */
function ExternalRow({ client, onEdit, onQueue }: { client: DownloadClient; onEdit: () => void; onQueue: () => void }) {
  const secret = unreadable(client)
  const mappings = client.path_mappings?.length ?? 0
  return (
    <ClientRow
      opener={<button type="button" className="client-row-open" aria-label={`Edit ${client.name}`} onClick={onEdit}>{client.name}</button>}
      kind={kindInfo(client.kind).label}
      state={!client.enabled ? DISABLED : secret ?? { word: 'Enabled', tone: 'positive' }}
      facts={[
        ...commonFacts(client),
        ...(client.host ? [{ text: `${client.host}${client.port ? `:${client.port}` : ''}` }] : []),
        ...(mappings > 0 ? [{ text: plural(mappings, 'path mapping', 'path mappings') }] : []),
      ]}
      note={client.enabled && secret ? { text: CLIENT_SECRET_UNREADABLE_TEXT, tone: 'warning' } : undefined}
      action={{ label: `Queue of ${client.name}`, icon: <DownloadIcon />, onPress: onQueue }}
      dataState={client.enabled ? undefined : 'off'}
    />
  )
}

/** Every download client in one list: kownip's own downloaders first, then the outside programs, each group by name. */
export function ClientList({ clients, onEdit, onQueue }: { clients: DownloadClient[]; onEdit: (client: DownloadClient) => void; onQueue: (client: DownloadClient) => void }) {
  const downloaders = byName(clients.filter(isDownloader))
  const external = byName(clients.filter((c) => !isDownloader(c)))
  const summaries = useDownloaders(downloaders.length > 0).data?.items ?? []
  return (
    <ul className="client-list" aria-label="Download Clients">
      {downloaders.map((client) => (
        <DownloaderRow key={client.id} client={client} summary={summaries.find((s) => s.client_id === client.id)} />
      ))}
      {external.map((client) => (
        <ExternalRow key={client.id} client={client} onEdit={() => onEdit(client)} onQueue={() => onQueue(client)} />
      ))}
    </ul>
  )
}
