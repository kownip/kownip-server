import '../AcquisitionDownloads.css'
import { useState } from 'react'
import { ConfirmDialog, ErrorPanel, useErrorToast, useToast, EmptyState } from '@kow/shared'
import { useCancelRequest, useRequests, type RequestState, type TitleRequest } from '../../api/queries/requests'
import { useLibraries } from '../../api/queries/libraries'
import { DataTable, type DataTableColumn } from '../../components/DataTable'
import { localStorageTablePrefs, useTablePrefs } from '../../components/tablePrefs'
import { ADMIN_TABLES } from '../../storageKeys'
import { episodesLine } from '../../../title/acquisition'
import { when } from './queueModel'
import { useRequestActions } from './useRequestActions'
import { requestLabel, requestTitle } from './requestModel'
import { RequestLinks, RequestStatePill, RequestTitleLink } from './RequestCells'

const WAITING_TABLE = localStorageTablePrefs(ADMIN_TABLES.requestsWaiting)

const REQUESTS_TABLE = localStorageTablePrefs(ADMIN_TABLES.requestsAll)

// --- requests ----------------------------------------------------------------------

type RequestColumn = 'what' | 'by' | 'library' | 'state' | 'episodes' | 'reason' | 'when' | 'actions'

/** Every request in `states` (all of them, not a page), as a table with each request's actions. The Requests page's
    "See all" opens it. The approval queue alone (`pending`) lists the oldest first and leaves out the state and result
    columns; any other list shows them, with Search now and Cancel. */
export function RequestsPanel({ states, label }: { states: readonly RequestState[]; label: string }) {
  const toast = useToast()
  const showError = useErrorToast()
  const requestsQ = useRequests({ states })
  const librariesQ = useLibraries()
  const actions = useRequestActions()
  const cancel = useCancelRequest()
  const waiting = states.length === 1 && states[0] === 'pending'
  const prefs = useTablePrefs(waiting ? WAITING_TABLE : REQUESTS_TABLE, [])
  const [cancelling, setCancelling] = useState<TitleRequest>()
  const items = requestsQ.data?.items ?? []
  const libraryName = (id: string) => librariesQ.data?.items.find((l) => l.id === id)?.name ?? ''

  const columns: DataTableColumn<TitleRequest, RequestColumn>[] = [
    { id: 'what', header: 'Title', render: (r) => <RequestTitleLink r={r} text={requestTitle(r)} />, sortValue: requestTitle, minWidth: 200 },
    { id: 'by', header: 'Requested by', defaultWidth: 150, minWidth: 110, render: (r) => r.requested_by ?? '', sortValue: (r) => r.requested_by ?? '' },
    { id: 'library', header: 'Library', defaultWidth: 160, minWidth: 110, render: (r) => libraryName(r.library_id), sortValue: (r) => libraryName(r.library_id) },
    ...(waiting
      ? []
      : [
          { id: 'state', header: 'State', defaultWidth: 150, minWidth: 120, render: (r: TitleRequest) => <RequestStatePill r={r} />, sortValue: requestLabel },
          { id: 'episodes', header: 'Episodes', defaultWidth: 130, minWidth: 100, render: (r: TitleRequest) => episodesLine(r), sortValue: (r: TitleRequest) => r.episodes_total ?? -1 },
          { id: 'reason', header: 'Last result', render: (r: TitleRequest) => r.reason ?? '', defaultWidth: 280, minWidth: 140 },
        ] satisfies DataTableColumn<TitleRequest, RequestColumn>[]),
    { id: 'when', header: 'Asked', defaultWidth: 130, minWidth: 110, render: (r) => when(r.created_at), sortValue: (r) => r.created_at },
    {
      id: 'actions',
      header: 'Actions',
      headerHidden: true,
      defaultWidth: 340,
      resizable: false,
      cellClassName: 'acq-act',
      render: (r) => (
        <span className="acq-row-actions">
          {r.state === 'pending' && <button type="button" className="btn sm primary" onClick={() => actions.approve(r)}>Approve</button>}
          {r.state === 'pending' && <button type="button" className="btn sm" onClick={() => actions.decline(r)}>Decline</button>}
          {r.state === 'wanted' && <button type="button" className="btn sm" onClick={() => actions.search(r)}>Search now</button>}
          {!waiting && (r.state === 'pending' || r.state === 'wanted' || r.state === 'grabbed') && (
            <button type="button" className="btn sm" onClick={() => setCancelling(r)}>Cancel</button>
          )}
          <RequestLinks r={r} />
        </span>
      ),
    },
  ]

  if (requestsQ.isError && !requestsQ.data) return <ErrorPanel error={requestsQ.error} title="Couldn't load the requests" onRetry={() => void requestsQ.refetch()} />
  return (
    <div className="acq-requests">
      {items.length === 0 && !requestsQ.isPending ? (
        <EmptyState className="acq-empty">{waiting ? 'No request waits for approval.' : 'No request is in this list.'}</EmptyState>
      ) : (
        <DataTable
          rows={items}
          columns={columns}
          rowKey={(r) => r.id}
          label={label}
          prefs={prefs}
          pageSize={25}
          loading={requestsQ.isPending}
          initialSort={{ id: 'when', dir: waiting ? 'asc' : 'desc' }}
        />
      )}
      {actions.dialog}
      {cancelling && (
        <ConfirmDialog
          tone="danger"
          layer="page"
          title="Cancel the request?"
          confirmLabel="Cancel request"
          pendingLabel="Cancelling…"
          pending={cancel.isPending}
          onConfirm={() => cancel.mutate(cancelling.id, {
            onSuccess: () => { setCancelling(undefined); toast('Cancelled the request.') },
            onError: (e) => { setCancelling(undefined); showError(e, "Couldn't cancel the request") },
          })}
          onCancel={() => setCancelling(undefined)}
        >
          <p>kownip stops looking for it. A download in progress stays in its client.</p>
        </ConfirmDialog>
      )}
    </div>
  )
}
