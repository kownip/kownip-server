// The title page's download and request status (AcquisitionStatus.tsx, not Acquisition.tsx: macOS file names ignore case, so
// it would clash with acquisition.ts): the lane on an episode row, the progress button and the actions of a
// selected row, the details card, the season chips' counts and the phone row's pieces. The
// data and the words are in acquisition.ts. The status dialog and the phone sheet's part are in EpisodeStatus.tsx.
import { useId, useState, type CSSProperties, type ReactNode } from 'react'
import { Link, useNavigate } from 'react-router'
import {
  CheckIcon, ChevronIcon, ChoiceList, ClockIcon, CloseIcon, ConfirmDialog, ExternalIcon, HeroIconButton, InfoIcon, PauseIcon, PlayIcon, RefreshIcon, SearchIcon, Spinner, StopIcon, SwapIcon, UserIcon, WarningIcon,
  type MenuEntry,
} from '@kow/shared'
import {
  activityLabel, ago, barMode, detailLine, downloadedLine, episodesLine, etaLine, laneText, notFoundLine, percent, requestedLine, scopeLine, speedLine, statusTone, duration, until,
  type AcquisitionActions, type EpisodeActivity,
} from './acquisition'
import { retryImportLabel, type GrabRemoval } from '../queries/downloads'
import './AcquisitionStatus.css'

/** The admin portal's download queue. */
export const DOWNLOADS_PATH = '/admin/download'
/** The admin portal's Download page with this grab highlighted, among the other downloads of its request. */
export const grabDownloadsPath = (grabId: string) => `${DOWNLOADS_PATH}?grab=${encodeURIComponent(grabId)}`
/** The admin portal's page of one job. */
export const jobPath = (jobId: string) => `/admin/jobs/${encodeURIComponent(jobId)}`
/** The request's search job, for an administrator while no download shows: the Downloads link has the place then. */
export const jobOf = (a: EpisodeActivity, admin: boolean) => (admin && !a.grab ? a.request?.job_id ?? null : null)

/* ---- small marks ---- */

/** How far a download is, as a ring that fills clockwise. */
function Ring({ value }: { value: number }) {
  return (
    <svg className="acq-ring" viewBox="0 0 20 20" aria-hidden="true">
      <circle cx="10" cy="10" r="7" className="acq-ring-track" />
      <circle cx="10" cy="10" r="7" className="acq-ring-fill" pathLength={100} strokeDasharray={`${Math.round(value * 100)} 100`} transform="rotate(-90 10 10)" />
    </svg>
  )
}

/** The mark before a status: a ring while bytes arrive or the check runs, a turning arc while moss works, a clock while
    it waits, a triangle when something is wrong. */
export function ActivityIcon({ a }: { a: EpisodeActivity }) {
  if (a.kind === 'stalled' || a.kind === 'failed' || a.kind === 'import_failed') return <WarningIcon className="acq-icon" />
  if (a.kind === 'requested' || a.kind === 'not_found' || a.turnWait || (a.kind === 'queued' && a.progress === undefined)) return <ClockIcon className="acq-icon" />
  if (a.progress !== undefined && barMode(a) !== 'indeterminate') return <Ring value={a.progress} />
  return <Spinner />
}

/** How full the bar or the progress pill is: the progress, all of it (hatched) while moss works, else nothing. */
const fillOf = (a: EpisodeActivity) => {
  const mode = barMode(a)
  return mode === 'indeterminate' ? 1 : mode === 'progress' ? a.progress! : 0
}

/** A 4px bar: white to the progress, hatched while moss works with no end to show. */
function Bar({ a, className }: { a: EpisodeActivity; className?: string }) {
  return <BarMark kind={a.kind} mode={barMode(a)} fill={fillOf(a)} className={className} />
}

function BarMark({ kind, mode, fill, className = 'acq-bar' }: { kind: string; mode: string; fill: number; className?: string }) {
  return <i className={className} data-kind={kind} data-bar={mode} aria-hidden="true"><i style={{ width: `${fill * 100}%` }} /></i>
}

/* ---- an episode's Search while it runs ---- */

/* An administrator's Search for one episode runs in the request: moss answers when it has searched (and grabbed). Until
   then the row shows it as moss's own searching stage looks, a turning arc and a hatched bar. */

/** The lane of a row whose Search runs. */
export function SearchingLane() {
  return (
    <span className="acq-lane" data-kind="searching" role="status">
      <span className="acq-lane-top"><Spinner /><b>Searching</b></span>
      <BarMark kind="searching" mode="indeterminate" fill={1} />
      <span className="acq-sub">Searching indexers…</span>
    </span>
  )
}

/** The Search button of a selected row while its Search runs: the turning arc and "Searching" in the place of the
    magnifier and "Search", over a hatched bar. It stands in for the lane, which the selected row does not show. */
export function SearchingButton() {
  return (
    <button type="button" className="td-ibtn td-details quiet acq-searching" data-material="control" disabled title="Searching indexers…">
      <Spinner /><span>Searching</span>
      <BarMark kind="searching" mode="indeterminate" fill={1} className="acq-bar acq-sbar" />
    </button>
  )
}

/** A phone row's status line while its Search runs. */
export function SearchingPhoneStatus() {
  return (
    <span className="acq-pstatus" data-kind="searching" role="status">
      <span className="acq-pstatus-t">Searching</span>
      <BarMark kind="searching" mode="indeterminate" fill={1} className="acq-pbar" />
    </span>
  )
}

/** The turning arc on a phone row's still while its Search runs. */
export function SearchingStillRing() {
  return <span className="acq-still" aria-hidden="true"><Spinner /></span>
}

/* ---- the row's lane ---- */

/** The status column of an unselected row: the mark, the label and the faint text at the right, a bar, then a faint
    line. */
export function StatusLane({ a }: { a: EpisodeActivity }) {
  const { label, side, sub } = laneText(a)
  return (
    <span className="acq-lane" data-kind={a.kind}>
      <span className="acq-lane-top"><ActivityIcon a={a} /><b>{label}</b>{side && <span className="acq-side">{side}</span>}</span>
      {barMode(a) !== 'none' && <Bar a={a} />}
      {sub && <span className="acq-sub">{sub}</span>}
    </span>
  )
}

/* ---- the selected row's main control ---- */

/** The progress of a download in the place of Play: a glass pill whose white fill grows with the download. An
    administrator can pause it (or resume it) when the client can; anyone else sees a progress bar. */
export function ProgressButton({ a, admin, actions }: { a: EpisodeActivity; admin: boolean; actions: AcquisitionActions }) {
  const grab = a.grab
  const pausable = admin && !!grab?.can_pause && (a.kind === 'downloading' || a.kind === 'queued')
  const resumable = admin && !!grab?.can_pause && a.kind === 'paused'
  const label = activityLabel(a)
  const left = a.kind === 'downloading' || a.kind === 'verifying' ? etaLine(a) : ''
  const fill = fillOf(a)
  const style = { '--acq-fill': `${fill * 100}%` } as CSSProperties
  const described = useId()
  const inner = (
    <>
      <span className="acq-pfill" aria-hidden="true" />
      <span className="acq-picon" aria-hidden="true">
        {resumable ? <PlayIcon filled /> : <ActivityIcon a={a} />}
        {pausable && <PauseIcon className="acq-pause" />}
      </span>
      <span id={described} className="acq-ptext"><span className="acq-plabel">{label}</span>
      {left && <span className="acq-pleft">{left}</span>}</span>
    </>
  )
  if (grab && (pausable || resumable)) {
    return (
      <button type="button" className="acq-pbtn" data-material="control" data-kind={a.kind} data-bar={barMode(a)} style={style}
        aria-label={resumable ? 'Resume Download' : 'Pause Download'} aria-describedby={described}
        onClick={() => void (resumable ? actions.resume(grab.id) : actions.pause(grab.id))}>
        {inner}
      </button>
    )
  }
  const known = barMode(a) === 'progress'
  return (
    <div className="acq-pbtn" data-material="control" data-kind={a.kind} data-bar={barMode(a)} style={style} role="progressbar" aria-label={label}
      aria-valuemin={known ? 0 : undefined} aria-valuemax={known ? 100 : undefined} aria-valuenow={known ? Math.floor(a.progress! * 100) : undefined}
      aria-valuetext={known ? `${percent(a.progress!)}${left ? `, ${left}` : ''}` : undefined}>
      {inner}
    </div>
  )
}

/** The film hero's main control while the episode is not here yet: the download's progress, Search now or Approve
    for an administrator, or a pill that says what moss waits for. */
export function AcquisitionPrimary({ a, admin, actions, search }: { a: EpisodeActivity; admin: boolean; actions: AcquisitionActions; /** The Search now action (`useAcquisitionControls`). */ search?: StatusAction }) {
  const req = a.request
  const cls = 'btn acq-primary'
  if (a.kind === 'searching' || search?.busy) return <button type="button" className={`${cls} acq-pill`} data-material="control" disabled><Spinner />Searching<BarMark kind="searching" mode="indeterminate" fill={1} className="acq-bar acq-sbar" /></button>
  if (a.kind === 'not_found') {
    return search
      ? <button type="button" className={`${cls} primary`} onClick={search.run}>{search.icon}{search.label}</button>
      : <button type="button" className={`${cls} acq-pill`} data-material="control" disabled><ClockIcon />Not Found Yet</button>
  }
  if (a.kind === 'requested') {
    return admin && req
      ? <button type="button" className={`${cls} primary`} onClick={() => void actions.approve(req.id)}><CheckIcon />Approve</button>
      : <button type="button" className={`${cls} acq-pill`} data-material="control" disabled><ClockIcon />Waiting for Approval</button>
  }
  return <ProgressButton a={a} admin={admin} actions={actions} />
}

/* ---- the status pill ---- */

/** The status on a selected row and in the phone's sheet: a glass pill tinted with the stage's tone (`statusTone`), with the mark, the label, the time
    left and a chevron. Its fill grows with the download, and is hatched while moss works with no end to show. It opens
    the status dialog. */
export function StatusPill({ a, onOpen, compact, wide }: { a: EpisodeActivity; onOpen: () => void; /** A smaller pill, beside Play on an owned row. */ compact?: boolean; /** Across the phone's sheet. */ wide?: boolean }) {
  const label = activityLabel(a)
  const left = a.kind === 'downloading' || a.kind === 'verifying' ? etaLine(a) : ''
  const style = { '--acq-fill': `${fillOf(a) * 100}%` } as CSSProperties
  return (
    <button type="button" className={`acq-pbtn acq-status${compact ? ' is-compact' : ''}${wide ? ' is-wide' : ''}`} data-material="control" data-kind={a.kind} data-tone={statusTone(a.kind)} data-bar={barMode(a)} style={style}
      aria-haspopup="dialog" aria-label={`Status: ${label}${left ? `, ${left}` : ''}`} onClick={onOpen}>
      <span className="acq-pfill" aria-hidden="true" />
      <span className="acq-picon" aria-hidden="true"><ActivityIcon a={a} /></span>
      <span className="acq-ptext" aria-hidden="true"><span className="acq-plabel">{label}</span>{left && !compact && <span className="acq-pleft">{left}</span>}</span>
      <ChevronIcon className="acq-pchev" />
    </button>
  )
}

/* ---- the actions ---- */

/** Where an action shows in the status dialog and the "…" menu. */
export type ActionGroup = 'release' | 'request' | 'download'
export const ACTION_GROUPS: { key: ActionGroup; name: string }[] = [
  { key: 'release', name: 'Release' }, { key: 'request', name: 'Request' }, { key: 'download', name: 'Download' },
]

export interface StatusAction {
  key: string; label: string; short: string; icon: ReactNode; group: ActionGroup; danger?: boolean
  /** A round button on the selected row, the film's hero and the phone sheet. */
  row?: boolean
  /** A labelled button after the status pill on the selected row (Search now, Approve). */
  lead?: boolean
  /** The action that most likely moves the download on: the filled button of the status dialog. */
  primary?: boolean
  /** Left out of the dialog and the menu, which have the same action under another name (Choose a release is Manual
      Search). */
  unlisted?: boolean
  /** It runs: its button says so and cannot be pressed. */
  busy?: boolean
  run: () => void
}

/** Every action on a request or a download, and the confirm dialog of Cancel download (which the caller renders). The
    row, the film's hero and the phone sheet show the `row` ones; the status dialog and the "…" menu show all of them. */
export function useAcquisitionControls(a: EpisodeActivity | null, admin: boolean, actions: AcquisitionActions, onChoose?: () => void) {
  const [confirm, setConfirm] = useState(false)
  /** The request whose Search now was pressed and that moss has not answered: every button of it says so at once, as an episode's Search does. */
  const [asked, setAsked] = useState<string>()
  const searchNow = (id: string) => { setAsked(id); void actions.searchNow(id).finally(() => setAsked(undefined)) }
  const navigate = useNavigate()
  const controls: StatusAction[] = []
  const grab = a?.grab
  const req = a?.request
  if (a && admin && grab) {
    // The actions follow the stage. A failed download or import gets Try another release first; every stage moss can
    // still stop gets Cancel download, whose dialog also offers a search for another release. An import that runs has
    // none: moss refuses to remove it (grab_closed).
    const failed = a.kind === 'failed' || a.kind === 'import_failed'
    if (failed) controls.push({ key: 'retry', label: 'Try Another Release', short: 'Other Release', icon: <SwapIcon />, group: 'release', row: true, primary: true, run: () => void actions.retry(grab.id) })
    if (a.kind === 'import_failed') controls.push({ key: 'retry-import', label: retryImportLabel(grab.other_title), short: retryImportLabel(grab.other_title), icon: <RefreshIcon />, group: 'release', row: true, run: () => void actions.retryImport(grab.id, grab.other_title) })
    if (grab.can_pause && (a.kind === 'downloading' || a.kind === 'queued' || a.kind === 'stalled')) controls.push({ key: 'pause', label: 'Pause Download', short: 'Pause', icon: <PauseIcon />, group: 'download', row: true, run: () => void actions.pause(grab.id) })
    if (grab.can_pause && a.kind === 'paused') controls.push({ key: 'resume', label: 'Resume Download', short: 'Resume', icon: <PlayIcon />, group: 'download', row: true, run: () => void actions.resume(grab.id) })
    controls.push({ key: 'downloads', label: 'Open in Downloads', short: 'Downloads', icon: <ExternalIcon />, group: 'download', run: () => void navigate(grabDownloadsPath(grab.id)) })
    if (a.kind !== 'importing' && a.kind !== 'adding') controls.push({ key: 'cancel', label: 'Cancel Download…', short: 'Cancel', icon: <CloseIcon />, group: 'download', danger: true, row: true, run: () => setConfirm(true) })
  } else if (a && admin && req && (a.kind === 'searching' || a.kind === 'not_found')) {
    const busy = asked === req.id
    if (a.kind === 'not_found') controls.push({ key: 'search-now', label: busy ? 'Searching' : 'Search Now', short: busy ? 'Searching' : 'Search Now', icon: busy ? <Spinner /> : <SearchIcon />, group: 'release', lead: true, primary: true, busy, run: () => searchNow(req.id) })
    if (onChoose) controls.push({ key: 'choose', label: 'Choose a Release', short: 'Choose Release', icon: <UserIcon />, group: 'release', row: true, unlisted: true, run: onChoose })
    controls.push({ key: 'stop', label: 'Stop Searching', short: 'Stop', icon: <StopIcon />, group: 'request', row: true, run: () => void actions.cancelRequest(req.id, 'Search Stopped') })
  } else if (a && admin && req && a.kind === 'requested') {
    controls.push(
      { key: 'approve', label: 'Approve', short: 'Approve', icon: <CheckIcon />, group: 'request', lead: true, primary: true, run: () => void actions.approve(req.id) },
      { key: 'decline', label: 'Decline', short: 'Decline', icon: <CloseIcon />, group: 'request', danger: true, row: true, run: () => void actions.decline(req.id) },
    )
  } else if (a && !admin && req?.mine) {
    controls.push({ key: 'cancel-request', label: 'Cancel Request', short: 'Cancel Request', icon: <CloseIcon />, group: 'request', row: true, run: () => void actions.cancelRequest(req.id) })
  }
  const job = a ? jobOf(a, admin) : null
  if (job) controls.push({ key: 'job', label: 'View Job', short: 'Job', icon: <ExternalIcon />, group: 'request', run: () => void navigate(jobPath(job)) })
  const dialog = confirm && a && grab && (
    <CancelDownloadDialog a={a} onClose={() => setConfirm(false)}
      onConfirm={(how) => { setConfirm(false); void actions.cancelDownload(grab.id, how) }} />
  )
  return { controls, dialog }
}

/** Cancel download's question, as Sonarr asks it: what happens in the client (remove the download and its files, or
    leave them there) and what follows (no blocklist and the request is cancelled; blocklist and search now; blocklist
    only, and the request waits for the next scheduled search). A download that went wrong starts on Blocklist and
    search. */
function CancelDownloadDialog({ a, onClose, onConfirm }: {
  a: EpisodeActivity; onClose: () => void; onConfirm: (how: Required<GrabRemoval>) => void
}) {
  const grab = a.grab!
  const client = grab.client_name
  const wrong = a.kind === 'failed' || a.kind === 'import_failed' || a.kind === 'stalled'
  const [removal, setRemoval] = useState<Removal>('remove')
  const [blocklist, setBlocklist] = useState<Blocklist>(wrong ? 'search' : 'none')
  return (
    <ConfirmDialog title="Cancel this download?" confirmLabel="Cancel Download" cancelLabel="Keep" tone="danger" layer="page"
      onCancel={onClose} onConfirm={() => onConfirm({ removal, blocklist })}>
      <div className="acq-cancel">
        <p className="acq-cancel-rel">{grab.release_title}</p>
        <div className="acq-cancel-sec">
          <p className="acq-cancel-h">In {client}</p>
          <ChoiceList label={`In ${client}`} stacked value={removal} onChange={(v) => setRemoval(v as Removal)} choices={[
            { value: 'remove', label: `Remove from ${client}`, hint: 'Deletes the download and its files.' },
            { value: 'ignore', label: `Leave in ${client}`, hint: 'kownip stops following the download. The files stay.' },
          ]} />
        </div>
        <div className="acq-cancel-sec">
          <p className="acq-cancel-h">Blocklist</p>
          <ChoiceList label="Blocklist" stacked value={blocklist} onChange={(v) => setBlocklist(v as Blocklist)} choices={[
            { value: 'none', label: 'Do Not Blocklist', hint: a.request ? 'Cancels the request.' : 'kownip does not search again.' },
            { value: 'search', label: 'Blocklist and Search', hint: 'Blocks this release and searches for the next one now.' },
            { value: 'only', label: 'Blocklist Only', hint: a.request ? 'Blocks this release. The request waits for the next scheduled search.' : 'Blocks this release. kownip does not search now.' },
          ]} />
        </div>
      </div>
    </ConfirmDialog>
  )
}

type Removal = Required<GrabRemoval>['removal']
type Blocklist = Required<GrabRemoval>['blocklist']

/** The selected row's acts while something is on the way: the status pill (it opens the status dialog), the labelled
    lead action (Search now, Approve), the round actions, then Open in Downloads or View job for an administrator. */
export function RowAcquisition({ a, admin, controls, onStatus }: { a: EpisodeActivity; admin: boolean; controls: StatusAction[]; onStatus: () => void }) {
  const job = jobOf(a, admin)
  return (
    <div className="td-acts">
      <StatusPill a={a} onOpen={onStatus} />
      <span className="td-grp">
        {controls.filter((c) => c.lead).map((c) => c.busy ? <SearchingButton key={c.key} /> : (
          <button key={c.key} type="button" className="td-ibtn td-details quiet" data-material="control" onClick={c.run}>{c.icon}<span>{c.label}</span></button>
        ))}
        {controls.filter((c) => c.row).map((c) => (
          <button key={c.key} type="button" className={`td-ibtn quiet${c.danger ? ' acq-danger' : ''}`} data-material="control" data-tip={c.label} aria-label={c.label} onClick={c.run}>{c.icon}</button>
        ))}
      </span>
      {admin && a.grab && (
        <span className="td-end">
          <Link to={grabDownloadsPath(a.grab.id)} className="td-ibtn quiet" data-material="control" data-tip="Open in Downloads" aria-label="Open in Downloads"><ExternalIcon /></Link>
        </span>
      )}
      {job && (
        <span className="td-end">
          <Link to={jobPath(job)} className="td-ibtn quiet" data-material="control" data-tip="View Job" aria-label="View Job"><ExternalIcon /></Link>
        </span>
      )}
    </div>
  )
}

/** The status entries of an episode's "…" menu: Status first, then every action, under its group's name. */
export function statusMenu(controls: StatusAction[], onStatus: () => void, extra: Partial<Record<ActionGroup, MenuEntry[]>> = {}): MenuEntry[] {
  const out: MenuEntry[] = [{ label: 'Status', icon: <InfoIcon />, onSelect: onStatus }]
  for (const g of ACTION_GROUPS) {
    const items: MenuEntry[] = [
      ...(extra[g.key] ?? []),
      ...controls.filter((c) => c.group === g.key && !c.unlisted).map((c): MenuEntry => ({ label: c.label, icon: c.icon, onSelect: c.run, disabled: c.busy })),
    ]
    if (items.length) out.push({ group: g.name }, ...items)
  }
  return out
}

/* ---- a film ---- */

/** A film's status in the hero, in the place of Play while the film is not here yet: the main control, then the
    actions as round buttons. */
export function FilmAcquisition({ a, admin, actions }: { a: EpisodeActivity; admin: boolean; actions: AcquisitionActions }) {
  const { controls, dialog } = useAcquisitionControls(a, admin, actions)
  return (
    <>
      <AcquisitionPrimary a={a} admin={admin} actions={actions} search={controls.find((c) => c.key === 'search-now')} />
      {controls.filter((c) => c.row).map((c) => <HeroIconButton key={c.key} label={c.label} tip onClick={c.run}>{c.icon}</HeroIconButton>)}
      {dialog}
    </>
  )
}

/** A film's download card, under the hero: what moss does for the film now. */
export function FilmAcquisitionCard({ a }: { a: EpisodeActivity }) {
  return (
    <section className="td-sec acq-film" aria-label="Download Status">
      <AcquisitionCard a={a} header={activityLabel(a)} />
    </section>
  )
}

/* ---- the card ---- */

/** The facts of a film's request or download, in a well under the hero: the release and where it comes from, then
    small labelled cells. The percent is on the button only. `header` names it on an owned row ("Upgrading 42%"). */
export function AcquisitionCard({ a, header }: { a: EpisodeActivity; header?: string }) {
  const req = a.request
  if (!a.grab && a.kind === 'searching') {
    return (
      <div className="acq-card" data-material="well">
        <p className="acq-card-top"><b className="acq-card-title">Searching</b><span className="acq-src">{detailLine(a)}</span></p>
        {a.failure && <p className="acq-card-note" data-kind="failed">{a.failure}</p>}
        <dl className="acq-cells">
          <Cell label="Requested">{requestedLine(a)}</Cell>
          <Cell label="Last Search">{a.failure ? 'Just now' : req?.searched_at ? ago(req.searched_at) : 'Not yet'}</Cell>
        </dl>
      </div>
    )
  }
  if (!a.grab && a.kind === 'not_found') {
    return (
      <div className="acq-card" data-material="well">
        <p className="acq-card-top"><b className="acq-card-title">Not Found Yet</b>{episodesLine(req) && <span className="acq-src">{episodesLine(req)}</span>}</p>
        <p className="acq-card-note" data-kind={a.kind}>{notFoundLine(req)}</p>
        <dl className="acq-cells">
          <Cell label="Requested">{requestedLine(a)}</Cell>
          <Cell label="Last Search">{req?.searched_at ? ago(req.searched_at) : 'Not yet'}</Cell>
          <Cell label="Next Search">{req?.next_search_at ? capitalise(until(req.next_search_at)) : '—'}</Cell>
        </dl>
      </div>
    )
  }
  if (!a.grab && a.kind === 'requested') {
    return (
      <div className="acq-card" data-material="well">
        <p className="acq-card-top"><b className="acq-card-title">Waiting for Approval</b></p>
        <dl className="acq-cells">
          <Cell label="Requested By">{req ? `${req.mine ? 'You' : req.requested_by ?? 'Someone'} · ${ago(req.created_at)}` : '—'}</Cell>
          <Cell label="Scope">{scopeLine(a.item, a.series)}</Cell>
          {episodesLine(req) && <Cell label="Episodes">{episodesLine(req)}</Cell>}
        </dl>
      </div>
    )
  }
  const grab = a.grab
  const source = grab ? [grab.indexer_name, grab.client_name].filter(Boolean).join(' · ') : ''
  return (
    <div className="acq-card" data-material="well">
      {header && <p className="acq-card-head">{header}</p>}
      <p className="acq-card-top">
        <span className="acq-rel" title={grab?.release_title}>{grab?.release_title ?? activityLabel(a)}</span>
        {source && <span className="acq-src">{source}</span>}
      </p>
      {(a.kind === 'stalled' || a.kind === 'failed' || a.kind === 'import_failed' || (a.kind === 'queued' && a.message)) && a.message && <p className="acq-card-note" data-kind={a.kind}>{a.message}</p>}
      {(a.kind === 'verifying' || a.kind === 'importing' || a.kind === 'adding') && <p className="acq-card-note" data-kind={a.kind}>{detailLine(a)}</p>}
      <dl className="acq-cells">
        <Cell label="Downloaded">{downloadedLine(a)}</Cell>
        <Cell label="Speed">{a.kind === 'downloading' ? speedLine(a) : '—'}</Cell>
        <Cell label="Quality">{grab?.quality_name ?? grab?.quality ?? '—'}</Cell>
        <Cell label="Requested">{requestedLine(a)}</Cell>
      </dl>
    </div>
  )
}

const capitalise = (t: string) => t.charAt(0).toUpperCase() + t.slice(1)

function Cell({ label, children }: { label: string; children: ReactNode }) {
  return <div className="acq-cell"><dt>{label}</dt><dd>{children}</dd></div>
}

/* ---- season chips ---- */

/** Episodes of a season: held, all (not counting unaired ones), and on the way. */
export interface SeasonCount { owned: number; total: number; coming: number }

/** A chip's count ("2/24") and its bar (green: held, white: on the way), or a check when the season is complete. */
export function ChipCount({ count }: { count: SeasonCount }) {
  const complete = count.total > 0 && count.owned >= count.total
  if (complete) return <span className="acq-count is-done" aria-hidden="true"><CheckIcon /></span>
  return (
    <>
      <span className="acq-count" aria-hidden="true">{count.owned}/{count.total}</span>
      {count.total > 0 && (
        <i className="acq-chipbar" aria-hidden="true">
          <i className="acq-chip-owned" style={{ width: `${(count.owned / count.total) * 100}%` }} />
          <i className="acq-chip-coming" style={{ width: `${(Math.min(count.coming, count.total - count.owned) / count.total) * 100}%` }} />
        </i>
      )}
    </>
  )
}

/* ---- the phone ---- */

/** The phone row's status: the stage, then its short facts. "Downloading · 42% · 4 min", "Verifying · 60%",
    "Not found yet · Tries again in 5 h", "Waiting for approval"… */
export function phoneStatus(a: EpisodeActivity): string {
  const pc = a.progress !== undefined ? percent(a.progress) : ''
  switch (a.kind) {
    case 'downloading': return [a.upgrading ? 'Upgrading' : 'Downloading', pc, a.etaSeconds ? duration(a.etaSeconds) : ''].filter(Boolean).join(' · ')
    case 'verifying': return [activityLabel(a), a.providerWait ? etaLine(a) : pc].filter(Boolean).join(' · ')
    case 'not_found': return a.request?.next_search_at ? `Not found yet · Tries again ${until(a.request.next_search_at)}` : 'Not Found Yet'
    default: return activityLabel(a)
  }
}

/** The phone row's status line, with a 3px bar for a status that shows one. */
export function PhoneStatus({ a }: { a: EpisodeActivity }) {
  return (
    <span className="acq-pstatus" data-kind={a.kind}>
      <span className="acq-pstatus-t">{phoneStatus(a)}</span>
      {barMode(a) !== 'none' && <Bar a={a} className="acq-pbar" />}
    </span>
  )
}

/** Whether a phone row's still shows the ring: while something moves (a bar shows). */
export const showsStillRing = (a: EpisodeActivity) => barMode(a) !== 'none'

/** The ring on a phone row's still while the episode downloads, or a turning arc while moss works on it. */
export function StillRing({ a }: { a: EpisodeActivity }) {
  return <span className="acq-still" aria-hidden="true">{barMode(a) === 'progress' ? <Ring value={a.progress!} /> : <Spinner />}</span>
}
