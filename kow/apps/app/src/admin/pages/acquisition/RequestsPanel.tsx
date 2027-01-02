import '../AcquisitionDownloads.css'
import { useState } from 'react'
import { ConfirmDialog, ErrorPanel, useErrorToast, useToast, EmptyState } from '@kow/shared'
import { useCancelRequest, useRequests, type RequestState, type TitleRequest } from '../../api/queries/requests'
import { useLibraries } from '../../api/queries/libraries'
import { DataTable, type DataTableColumn } from '../../components/DataTable'
import { localStorageTablePrefs, useTablePrefs } from '../../components/tablePrefs'
import { ADMIN_TABLES } from '../../storageKeys'
import { episodesLine } from '../../../title/acquisition'
import { useRequestActions } from './useRequestActions'
import { requestLabel, requestScope, requestTitle } from './requestModel'
import { rowDate } from './queueModel'
import { RequestLinks, RequestStatePill, RequestTitleLink } from './RequestCells'
import { momentText } from '../../dates'

const WAITING_TABLE = localStorageTablePrefs(ADMIN_TABLES.requestsWaiting)

const REQUESTS_TABLE = localStorageTablePrefs(ADMIN_TABLES.requestsAll)

// --- requests ----------------------------------------------------------------------

type RequestColumn = 'what' | 'asked' | 'by' | 'library' | 'state' | 'episodes' | 'reason' | 'when' | 'actions'

/** Which buttons a request's row shows, but for the links of RequestLinks. The row draws from it and actionsWidth sizes
    the column from it, so the two cannot disagree. */
const requestActions = (r: TitleRequest, waiting: boolean) => ({
  approve: r.state === 'pending',
  decline: r.state === 'pending',
  search: r.state === 'wanted',
  cancel: !waiting && (r.state === 'pending' || r.state === 'wanted' || r.state === 'grabbed'),
})

/* The Actions column's parts, in pixels: each button (.btn.sm, as Chrome sets it in Inter, with a little room for a font
   that sets it wider), the space between buttons (.acq-row-actions) and the cell's padding. */
const BUTTON = { approve: 90, decline: 82, search: 112, cancel: 78, job: 90, downloads: 146 }
const BUTTON_GAP = 6
const ACT_PADDING = 28

/** The Actions column's width for these requests: the buttons of the row that has the most, on one line. */
export function actionsWidth(requests: readonly TitleRequest[], waiting: boolean): number {
  const rows = requests.map((r) => {
    const shows = { ...requestActions(r, waiting), job: !!r.job_id, downloads: !!r.grab_id }
    const buttons = (Object.keys(BUTTON) as (keyof typeof BUTTON)[]).filter((b) => shows[b]).map((b) => BUTTON[b])
    return buttons.reduce((sum, width) => sum + width, 0) + BUTTON_GAP * Math.max(0, buttons.length - 1)
  })
  return ACT_PADDING + Math.max(0, ...rows)
}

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
    { id: 'what', header: 'Title', render: (r) => <RequestTitleLink r={r} />, cellTitle: requestTitle, sortValue: requestTitle, minWidth: 142 },
    // Its own column, so a long title never hides the season.
    { id: 'asked', header: 'Asked for', defaultWidth: 180, minWidth: 124, render: requestScope, cellTitle: requestScope, sortValue: requestScope },
    { id: 'by', header: 'Requested By', defaultWidth: 150, minWidth: 130, render: (r) => r.requested_by ?? '', sortValue: (r) => r.requested_by ?? '' },
    { id: 'library', header: 'Library', defaultWidth: 160, minWidth: 90, render: (r) => libraryName(r.library_id), cellTitle: (r) => libraryName(r.library_id), sortValue: (r) => libraryName(r.library_id) },
    ...(waiting
      ? []
      : [
          { id: 'state', header: 'State', defaultWidth: 190, minWidth: 148, render: (r: TitleRequest) => <RequestStatePill r={r} />, cellTitle: requestLabel, sortValue: requestLabel },
          { id: 'episodes', header: 'Episodes', defaultWidth: 130, minWidth: 118, render: (r: TitleRequest) => episodesLine(r).replace(/ episodes?$/, ''), cellTitle: episodesLine, sortValue: (r: TitleRequest) => r.episodes_total ?? -1 },
          // Most lists have no reason at all, and the width is then better used for the dates.
          ...(items.some((r) => r.reason) ? [{ id: 'reason', header: 'Last Result', render: (r: TitleRequest) => r.reason ?? '', cellTitle: (r: TitleRequest) => r.reason ?? '', defaultWidth: 200, minWidth: 140 } as const] : []),
        ] satisfies DataTableColumn<TitleRequest, RequestColumn>[]),
    { id: 'when', header: 'Asked', defaultWidth: 140, minWidth: 140, render: (r) => rowDate(r.created_at), cellTitle: (r) => momentText(r.created_at), sortValue: (r) => r.created_at },
    {
      id: 'actions',
      header: 'Actions',
      headerHidden: true,
      defaultWidth: actionsWidth(items, waiting),
      resizable: false,
      hideable: false,
      pinned: 'right',
      cellClassName: 'acq-act',
      render: (r) => {
        const shows = requestActions(r, waiting)
        return (
          <span className="acq-row-actions">
            {shows.approve && <button type="button" className="btn sm primary" onClick={() => actions.approve(r)}>Approve</button>}
            {shows.decline && <button type="button" className="btn sm" onClick={() => actions.decline(r)}>Decline</button>}
            {shows.search && <button type="button" className="btn sm" onClick={() => actions.search(r)}>Search Now</button>}
            {shows.cancel && <button type="button" className="btn sm" onClick={() => setCancelling(r)}>Cancel</button>}
            <RequestLinks r={r} />
          </span>
        )
      },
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
          fit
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
          confirmLabel="Cancel Request"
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
