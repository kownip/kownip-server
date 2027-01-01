import './Downloader.css'
import '../AcquisitionDownloads.css'
import '../Dashboard.css'
import { useId, type ReactNode } from 'react'
import { useParams, useSearchParams } from 'react-router'
import { EmptyState, ErrorPanel, SkeletonBar, Surface } from '@kow/shared'
import { useClients } from '../../api/queries/downloadClients'
import { isDownloader, useDownloaderLive, type Downloader, type DownloaderLive, type UsenetSnapshot } from '../../api/queries/downloader'
import { Crumb } from '../../components/Crumb'
import { CLIENTS_PATH } from '../../components/navItems'
import { SettingsButton } from '../../components/SettingsToggle'
import { Link, Navigate } from '../../router'
import { Widget } from '../dashboard/Widget'
import { AccountCards } from './AccountCards'
import { count, isActive, torrentsText } from './downloaderModel'
import { kindBesideName } from './flavours'
import { QueueTable } from './QueueTable'
import { SpeedChart } from './SpeedChart'
import { StatusStrip } from './StatusStrip'
import { StorageFacts } from './StorageFacts'
import { StreamsTable } from './StreamsTable'
import { TorrentTable } from './TorrentTable'
import { WarningList } from './WarningList'
import { DownloaderSettingsModal } from './settings/DownloaderSettingsModal'
import { useSettingsLink } from './settings/settingsLink'

/** The page of one of kownip's own downloaders (`/download/clients/<id>`): a way back to Clients, its name and kind
    with the Settings button, the status strip, and the widgets its kind and mode have. An external client has no page: its
    address goes to Clients, where its dialog opens. */
export function DownloaderPage() {
  const id = useParams().id ?? ''
  const clientsQ = useClients()
  const found = clientsQ.data?.items.find((c) => c.id === id)
  const client = found && isDownloader(found) ? found : undefined
  const live = useDownloaderLive(client?.id)
  const link = useSettingsLink()

  if (clientsQ.isPending) return <Frame><Loading /></Frame>
  if (clientsQ.isError && !clientsQ.data) {
    return <Frame><ErrorPanel error={clientsQ.error} title="Couldn't load the download clients" onRetry={() => void clientsQ.refetch()} /></Frame>
  }
  if (found && !client) return <Navigate to={CLIENTS_PATH} replace />
  if (!client) {
    return (
      <Frame>
        <EmptyState className="acq-empty dlr-empty" fill={false} action={<Link className="btn" to={CLIENTS_PATH}>Go to Clients</Link>}>
          This downloader is gone. It was deleted, or the link is wrong.
        </EmptyState>
      </Frame>
    )
  }
  return (
    <Frame client={client} onSettings={() => link.open()}>
      {live.isError && !live.data ? (
        <ErrorPanel error={live.error} title="Couldn't load the downloader" onRetry={() => void live.refetch()} />
      ) : !live.data ? (
        <Loading />
      ) : (
        <Body client={client} live={live.data} stale={live.isError} retry={() => void live.refetch()} retrying={live.isFetching} onEditAccount={link.editAccount} />
      )}
      {link.section && (
        <DownloaderSettingsModal client={client} live={live.data?.kind === 'usenet' ? live.data.accounts : []} section={link.section} account={link.account}
          onSection={link.open} onAccount={link.editAccount} onClose={link.close} />
      )}
    </Frame>
  )
}

/** Under the name: the kind when the name does not already say it, and Off while the downloader is off. */
function KindLine({ client }: { client: Downloader }) {
  const text = [kindBesideName(client), client.enabled ? undefined : 'Off'].filter(Boolean).join(' · ')
  return text ? <p className="dlr-kind">{text}</p> : null
}

/** The page's frame: the crumb back to Clients, and the name, the kind and the Settings button once the downloader is
    known. */
function Frame({ client, onSettings, children }: { client?: Downloader; onSettings?: () => void; children: ReactNode }) {
  return (
    <div className="list-page acquisition-page dlr-page">
      <div className="kow-page-title">
        <div className="title-stack">
          <Crumb to={CLIENTS_PATH}>Clients</Crumb>
          <h1>{client?.name ?? 'Downloader'}</h1>
          {client && <KindLine client={client} />}
        </div>
        {onSettings && <SettingsButton title="Downloader Settings" onClick={onSettings} />}
      </div>
      {children}
    </div>
  )
}

/** The loading look: the strip's frame and a few rows, where the real ones will be. */
function Loading() {
  return (
    <div className="dlr-loading" aria-busy="true" aria-label="Loading the Downloader">
      <Surface variant="panel" className="dlr-strip">
        <SkeletonBar width={96} />
        <SkeletonBar width={160} />
        <SkeletonBar width={120} />
      </Surface>
      <SkeletonBar width="70%" />
      <SkeletonBar width="90%" />
    </div>
  )
}

/** The strip and the widgets. `?job=` in the address is the job a link names: its row is lit. */
function Body({ client, live, stale, retry, retrying, onEditAccount }: { client: Downloader; live: DownloaderLive; stale: boolean; retry: () => void; retrying: boolean; onEditAccount: (id: string) => void }) {
  const job = useSearchParams()[0].get('job') ?? undefined
  return (
    <>
      {stale && <p className="dlr-note" role="status">Can&apos;t reach the server. These are the last numbers it gave.</p>}
      <StatusStrip client={client} live={live} />
      <div className="dlr-grid">
        {live.kind === 'torrent' ? (
          <Widget size="full" title="Torrents" stats={live.torrents.length > 0 ? torrentsText(live.torrents) : undefined}>
            <TorrentTable torrent={live} job={job} />
          </Widget>
        ) : (
          <UsenetWidgets usenet={live} client={client.name} job={job} onRetry={retry} retrying={retrying} onEditAccount={onEditAccount} />
        )}
      </div>
    </>
  )
}

/** A Usenet downloader's widgets: its warnings while there are any, the speed beside the article cache, what it works on
    (the queue, or the streams and the checks of releases kownip grabbed), then its accounts. */
function UsenetWidgets({ usenet: u, client, job, onRetry, retrying, onEditAccount }: {
  usenet: UsenetSnapshot
  client: string
  job?: string
  onRetry: () => void
  retrying: boolean
  onEditAccount: (id: string) => void
}) {
  const onDemand = u.mode === 'on_demand'
  const active = u.jobs.filter(isActive).length
  return (
    <>
      {u.warnings.length > 0 && (
        <Widget size="full" title="Warnings">
          <WarningList usenet={u} />
        </Widget>
      )}
      <Widget size="wide" title="Speed" range="last 5 min">
        <SpeedChart history={u.rate_history} />
      </Widget>
      <Widget size="narrow" title={onDemand ? 'Article Cache' : 'Cache and Folder'}>
        <StorageFacts usenet={u} />
      </Widget>
      {onDemand ? (
        <>
          <Widget size="full" title="Streams">
            <StreamsTable usenet={u} />
          </Widget>
          {(u.jobs.length > 0 || job) && (
            <Widget size="full" title="Checks">
              <QueueTable usenet={u} client={client} job={job} label="Checks"
                empty="Nothing is being checked. A release that kownip grabs is checked here before its files are added to the library." />
            </Widget>
          )}
        </>
      ) : (
        <Widget size="full" title="Queue" stats={active > 0 ? `${count(active)} open` : undefined}>
          <QueueTable usenet={u} client={client} job={job} />
        </Widget>
      )}
      <Accounts usenet={u} onRetry={onRetry} retrying={retrying} onEdit={onEditAccount} />
    </>
  )
}

/** The accounts sit on the page, not on a panel: each is a card of its own. */
function Accounts(props: { usenet: UsenetSnapshot; onRetry: () => void; retrying: boolean; onEdit: (id: string) => void }) {
  const id = useId()
  return (
    <section className="dlr-accounts" aria-labelledby={id}>
      <h2 id={id}>Accounts</h2>
      <AccountCards {...props} />
    </section>
  )
}
