import '../AcquisitionDownloads.css'
import { useState } from 'react'
import { AddIcon, Drawer, ErrorPanel, PlayIcon, SkeletonBar, useErrorToast, useToast, EmptyState } from '@kow/shared'
import { canResume, indexerLastError, indexerPause, useIndexers, useResumeIndexer, type Indexer } from '../../api/queries/indexers'
import { useClientItems, useClients, type DownloadClient } from '../../api/queries/downloadClients'
import type { Downloader, DownloaderMode } from '../../api/queries/downloader'
import { ClientModal } from '../../components/ClientModal'
import { CreateDownloaderModal } from '../downloader/CreateDownloaderModal'
import { ClientList } from './ClientList'
import { IndexerModal } from '../../components/IndexerModal'
import { AddCard, SettingsCard } from '../../components/SettingsCard'
import { byName } from '../acquisitionModel'
import { SECRET_UNREADABLE_TEXT } from '../../../queries/releases'
import { formatBytes } from '../../../bytes'

function Loading() {
  return (
    <ul className="acq-cards" aria-label="Loading">
      {[0, 1].map((card) => (
        <li key={card} className="settings-card">
          <SkeletonBar width={120} />
          <SkeletonBar width="80%" />
        </li>
      ))}
    </ul>
  )
}

// --- indexers --------------------------------------------------------------------

/** The indexers as cards. A card opens the editor; a paused one has a Resume action. */
export function IndexersPanel() {
  const toast = useToast()
  const showError = useErrorToast()
  const indexersQ = useIndexers()
  const resume = useResumeIndexer()
  const [open, setOpen] = useState<{ indexer?: Indexer } | null>(null)
  if (indexersQ.isPending) return <Loading />
  if (indexersQ.isError && !indexersQ.data) return <ErrorPanel error={indexersQ.error} title="Couldn't load the indexers" onRetry={() => void indexersQ.refetch()} />
  const indexers = byName(indexersQ.data?.items ?? [])
  return (
    <>
      <ul className="acq-cards" aria-label="Indexers">
        {indexers.map((indexer) => {
          const on = indexer.enable_automatic_search || indexer.enable_interactive_search
          const unreadable = indexer.secret_problem === 'secret_unreadable'
          const pause = unreadable ? SECRET_UNREADABLE_TEXT : indexerPause(indexer.status)
          const lastError = indexerLastError(indexer.status)
          const per = indexer.limit_period === 'hour' ? 'hour' : 'day'
          return (
            <SettingsCard
              key={indexer.id}
              name={indexer.name}
              openLabel={`Edit ${indexer.name}`}
              onOpen={() => setOpen({ indexer })}
              actions={canResume(indexer.status) ? [{
                label: `Resume ${indexer.name}`,
                icon: <PlayIcon />,
                onPress: () => resume.mutate(indexer.id, { onSuccess: () => toast(`Resumed ${indexer.name}.`), onError: (e) => showError(e, "Couldn't resume the indexer") }),
              }] : []}
              status={{
                dot: !on ? 'muted' : pause ? 'warning' : 'active',
                segments: [indexer.kind === 'newznab' ? 'Newznab' : 'Torznab', `Priority ${indexer.priority}`, on ? pause ?? null : 'Off'],
              }}
            >
              <span className="card-chips">
                {indexer.enable_automatic_search && <span className="card-chip"><span className="card-chip-text">Automatic</span></span>}
                {indexer.enable_interactive_search && <span className="card-chip"><span className="card-chip-text">Interactive</span></span>}
                {!indexer.api_key_set && <span className="card-chip"><span className="card-chip-text">No API key</span></span>}
                {indexer.query_limit != null && (
                  <span className="card-chip"><span className="card-chip-text">{indexer.status.queries_used} of {indexer.query_limit} requests this {per}</span></span>
                )}
                {indexer.grab_limit != null && (
                  <span className="card-chip"><span className="card-chip-text">{indexer.status.grabs_used} of {indexer.grab_limit} grabs this {per}</span></span>
                )}
              </span>
              {indexer.status.state === 'failing' && lastError && <span className="acq-card-error">{lastError}</span>}
            </SettingsCard>
          )
        })}
        <AddCard label="Add Indexer" icon={<AddIcon />} onPress={() => setOpen({})} />
      </ul>
      {open && (
        <IndexerModal
          key={open.indexer?.id ?? 'new'}
          indexer={open.indexer}
          onClose={() => setOpen(null)}
          onSaved={(message) => { setOpen(null); toast(message) }}
        />
      )}
    </>
  )
}

// --- download clients --------------------------------------------------------------

/** The Clients page: every client in one list (kownip's own downloaders first, then the other programs), then the Add
    client button. A built-in row opens the downloader's page; another program's row opens its dialog, where its path
    mappings are. */
export function ClientsPanel() {
  const toast = useToast()
  const clientsQ = useClients()
  const [open, setOpen] = useState<{ client?: DownloadClient } | null>(null)
  const [making, setMaking] = useState<{ kind: Downloader['kind']; mode: DownloaderMode }>()
  const [queue, setQueue] = useState<DownloadClient>()
  if (clientsQ.isPending) return <ClientsLoading />
  if (clientsQ.isError && !clientsQ.data) return <ErrorPanel error={clientsQ.error} title="Couldn't load the download clients" onRetry={() => void clientsQ.refetch()} />
  const all = clientsQ.data?.items ?? []
  const torrent = all.find((c) => c.kind === 'torrent')
  return (
    <div className="client-page">
      {all.length > 0
        ? <ClientList clients={all} onEdit={(client) => setOpen({ client })} onQueue={setQueue} />
        : <EmptyState className="acq-empty" fill={false}>No download clients yet. Add one to download releases.</EmptyState>}
      <button type="button" className="btn client-add" onClick={() => setOpen({})}><AddIcon /> Add Client</button>
      {open && (
        <ClientModal
          key={open.client?.id ?? 'new'}
          client={open.client}
          torrentTaken={torrent?.name}
          onClose={() => setOpen(null)}
          onSaved={(message) => { setOpen(null); toast(message) }}
          onNative={({ protocol, onDemand }) => { setOpen(null); setMaking({ kind: protocol, mode: onDemand ? 'on_demand' : 'download' }) }}
        />
      )}
      {making && <CreateDownloaderModal kind={making.kind} mode={making.mode} clients={all} onClose={() => setMaking(undefined)} />}
      {queue && <QueueModal client={queue} onClose={() => setQueue(undefined)} />}
    </div>
  )
}

/** Two grey rows while the clients load. */
function ClientsLoading() {
  return (
    <ul className="client-list" aria-label="Loading">
      {[0, 1].map((row) => (
        <li key={row} className="client-row" data-material="well">
          <span className="client-row-main">
            <SkeletonBar width={120} />
            <SkeletonBar width={200} />
          </span>
        </li>
      ))}
    </ul>
  )
}

/** One client's downloads in kownip's category, read live from the client. */
function QueueModal({ client, onClose }: { client: DownloadClient; onClose: () => void }) {
  const itemsQ = useClientItems(client.id)
  const items = itemsQ.data?.items ?? []
  return (
    <Drawer title={`Queue of ${client.name}`} onClose={onClose} variant="modal" className="acq-form-modal">
      {itemsQ.isPending ? (
        <SkeletonBar width="80%" />
      ) : itemsQ.isError ? (
        <ErrorPanel error={itemsQ.error} title="Couldn't read the client" onRetry={() => void itemsQ.refetch()} />
      ) : items.length === 0 ? (
        <EmptyState className="acq-empty">No downloads in the {client.category} category.</EmptyState>
      ) : (
        <ul className="acq-queue" aria-label="Downloads">
          {items.map((item) => (
            <li key={item.id}>
              <strong>{item.title}</strong>
              <span className="acq-queue-line">
                {item.status}{item.seeding ? ', seeding' : ''}
                {item.total_bytes ? ` · ${formatBytes(item.total_bytes)}` : ''}
                {item.remaining_bytes ? ` · ${formatBytes(item.remaining_bytes)} left` : ''}
              </span>
              {item.message && <span className="acq-queue-line">{item.message}</span>}
              {item.local_path && <span className="acq-queue-line">{item.local_path}</span>}
            </li>
          ))}
        </ul>
      )}
    </Drawer>
  )
}
