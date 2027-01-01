// The status dialog of an episode (or a film) that is on the way: the download (its stage, what went wrong, the
// release), where it is on the way to the library, and every action on it, in one place. The status pill on the selected row opens it, as does
// Status in the row's "…" menu. On a phone it is a bottom sheet, which the status pill and the summary in the episode's
// sheet (or a film's header) open: SheetAcquisition.
import { useState, type CSSProperties, type ReactNode } from 'react'
import { useNavigate } from 'react-router'
import { ChevronIcon, DotsIcon, DownloadIcon, Drawer, ExternalIcon, FolderIcon, LibraryIcon, ReleasesIcon, RequestsIcon, SearchIcon, VerifyIcon, WarningIcon, type MenuEntry } from '@kow/shared'
import { ActivityIcon, StatusPill, grabDownloadsPath, jobOf, jobPath, statusMenu, useAcquisitionControls, type ActionGroup, type StatusAction } from './AcquisitionStatus'
import { ActionRow, LabelledAction, LabelledMenu } from './LabelledActions'
import { activityLabel, ago, barMode, detailLine, downloadedLine, etaLine, requestedLine, scopeLine, speedLine, statusSteps, statusTone, until, type AcquisitionActions, type EpisodeActivity } from './acquisition'
import './EpisodeStatus.css'

/** The icon in each stage's node. */
const STEP_ICON: Record<string, ReactNode> = {
  requested: <RequestsIcon />, searched: <SearchIcon />, grabbed: <ReleasesIcon />, downloaded: <DownloadIcon />,
  verified: <VerifyIcon />, imported: <FolderIcon />, library: <LibraryIcon />,
}

/** What went wrong, when something did: the client's or moss's own words. */
const problemOf = (a: EpisodeActivity) => (a.kind === 'failed' || a.kind === 'import_failed' || a.kind === 'stalled' || (a.kind === 'queued' && !!a.message) ? a.message : a.failure)

/** A menu entry with an action: the searches that the dialog and the menu list with the status actions. */
const actionOf = (e: MenuEntry) => (typeof e === 'object' && 'onSelect' in e ? e : null)

export function EpisodeStatusDialog({ a, title, meta, controls, extra = {}, phone = false, onClose }: {
  a: EpisodeActivity; title: string; meta?: string; controls: StatusAction[]
  /** More actions per group (an administrator's searches go under Release). */
  extra?: Partial<Record<ActionGroup, MenuEntry[]>>
  /** A bottom sheet: the stages first, with the state's words at the current one, then the release, then the actions. */
  phone?: boolean
  onClose: () => void
}) {
  const grab = a.grab
  const req = a.request
  const tone = statusTone(a.kind)
  const problem = problemOf(a)
  // The alert says one thing under the stage: what went wrong, else what moss does now.
  const line = problem ?? detailLine(a)
  const source = grab ? [grab.indexer_name, grab.client_name].filter(Boolean).join(' · ') : ''
  // Open in Downloads and View job are links: an icon at the right of the alert. The other actions are a list at the
  // right of the progress: the main one first and filled, the one that ends the download last. A phone has no tips to
  // name an icon, so there the links are in the list.
  const links = phone ? [] : controls.filter((c) => c.key === 'downloads' || c.key === 'job')
  const all = [
    ...(extra.release ?? []).flatMap((e) => { const x = actionOf(e); return x ? [{ key: x.key ?? x.label, label: x.label, icon: x.icon, run: x.onSelect, disabled: !!x.disabled, danger: false, primary: false }] : [] }),
    ...controls.filter((c) => !c.unlisted && !links.includes(c)).map((c) => ({ key: c.key, label: c.label, icon: c.icon, run: c.run, disabled: false, danger: !!c.danger, primary: !!c.primary })),
  ]
  const ordered = [...all.filter((i) => i.primary), ...all.filter((i) => !i.primary && !i.danger), ...all.filter((i) => i.danger)]
  // The node's ring turns (or fills to the progress) while moss works on the stage; a stage that waits (paused, stuck,
  // not found, approval) or failed has a full ring that pulses.
  const running = a.kind === 'searching' || a.kind === 'downloading' || a.kind === 'verifying' || a.kind === 'importing' || a.kind === 'adding'
  const steps = statusSteps(a)
  const at = steps.findIndex((s) => s.state === 'now' || s.state === 'failed')
  const here = steps[at]
  // The phone's line at the current stage also says the time left; the dialog leaves it to the pill.
  const stageLine = a.kind === 'downloading' && !problem ? [line, etaLine(a)].filter(Boolean).join(' · ') : line
  const facts = (
    <div className="acq-dlg-body">
      {grab && (
        <p className="acq-dlg-top">
          <span className="acq-dlg-rel">{grab.release_title}</span>
          {source && <span className="acq-src">{source}</span>}
        </p>
      )}
      <dl className="acq-cells">
        {grab ? (
          <>
            <Cell label="Size">{downloadedLine(a)}</Cell>
            <Cell label="Quality">{grab.quality_name ?? grab.quality ?? '—'}</Cell>
            {!phone && <Cell label="Speed">{a.kind === 'downloading' ? speedLine(a) : '—'}</Cell>}
            <Cell label="Requested">{requestedLine(a)}</Cell>
          </>
        ) : (
          <>
            <Cell label="Requested">{requestedLine(a)}</Cell>
            <Cell label="Scope">{scopeLine(a.item, a.series)}</Cell>
            <Cell label="Last Search">{req?.searched_at ? ago(req.searched_at) : 'Not yet'}</Cell>
            <Cell label="Next Search">{req?.next_search_at ? capitalise(until(req.next_search_at)) : '—'}</Cell>
          </>
        )}
      </dl>
    </div>
  )
  const progress = (
    <section className="acq-dlg-sec" aria-labelledby="acq-dlg-progress">
      <h3 id="acq-dlg-progress" className="acq-dlg-h">Progress</h3>
      <div className="acq-stages-wrap" style={{ '--n': steps.length, '--i': at } as CSSProperties}>
      {/* The panel behind the stage where the status is; it slides to the next stage when moss moves on. */}
      {here && <i className="acq-stages-hl" data-tone={here.state === 'failed' ? 'fail' : tone} aria-hidden="true" />}
      <ol className="acq-stages">
        {steps.map((s) => {
          const isHere = s === here
          const ring = !isHere ? 'full' : s.state === 'now' && running ? (a.progress !== undefined && barMode(a) === 'progress' ? 'progress' : 'spin') : 'full'
          return (
            <li key={s.key} className="acq-stage" data-state={s.state} data-tone={s.state === 'now' ? tone : undefined} data-wait={(isHere && ring === 'full') || undefined}>
              {/* A small dot, and the stage's node (its icon in a ring) that grows out of it when the status gets there.
                  Both are always there, so a change of stage can animate from one to the other. */}
              <span className="acq-stage-mark" aria-hidden="true">
                <i className="acq-stage-dot" />
                <span className="acq-stage-node" data-ring={ring}>
                  <svg className="acq-node-ring" viewBox="0 0 44 44">
                    <circle cx="22" cy="22" r="20.5" className="acq-node-track" />
                    <circle cx="22" cy="22" r="20.5" className="acq-node-fill" pathLength={100} strokeDasharray={`${ring === 'progress' ? Math.round(a.progress! * 100) : ring === 'spin' ? 25 : 100} 100`} transform="rotate(-90 22 22)" />
                  </svg>
                  {s.state === 'failed' ? <WarningIcon /> : STEP_ICON[s.key]}
                </span>
              </span>
              <b className="acq-stage-label">{phone && isHere ? activityLabel(a) : s.label}</b>
              {phone && isHere && stageLine && <span className="acq-stage-line">{stageLine}</span>}
              {/* One part of the note a line ("DrunkenSlug", "WEBDL-1080p"), with no break at a hyphen: a narrow column
                  then never splits "WEBDL-" from "1080p". */}
              {phone ? !isHere && s.at && <time className="acq-stage-at" dateTime={s.at}>{ago(s.at)}</time> : (s.note || s.at) && (
                <span className="acq-stage-more">
                  {s.note?.split(' · ').map((part) => <span key={part} className="acq-stage-note">{part.replaceAll('-', '\u2011')}</span>)}
                  {s.at && <time className="acq-stage-at" dateTime={s.at}>{ago(s.at)}</time>}
                </span>
              )}
              <span className="acq-stage-sr">{s.state === 'done' ? ', done' : s.state === 'now' ? ', now' : s.state === 'failed' ? ', failed' : ''}</span>
            </li>
          )
        })}
      </ol>
      </div>
    </section>
  )
  const acts = ordered.length > 0 && (
    <section className="acq-dlg-sec acq-dlg-acts" aria-labelledby="acq-dlg-actions">
      <h3 id="acq-dlg-actions" className="acq-dlg-h">Actions</h3>
      <div className="acq-dlg-list">
        {ordered.map((i) => (
          <button key={i.key} type="button" className={`acq-dlg-act${i.primary ? ' is-primary' : ''}${i.danger ? ' is-danger' : ''}`} disabled={i.disabled} onClick={i.run}>{i.icon}<span>{i.label}</span></button>
        ))}
      </div>
    </section>
  )
  if (phone) {
    return (
      <Drawer variant="bottom" title="Status" onClose={onClose} className="acq-dlg-panel acq-dlg-phone">
        <p className="acq-dlg-for">{title}</p>
        <p className="acq-stage-sr" role="status">{activityLabel(a)}</p>
        {progress}
        <section className="acq-dlg-card" data-material="well" aria-label={grab ? 'Release' : 'Request'}>{facts}</section>
        {acts}
      </Drawer>
    )
  }
  return (
    <Drawer variant="modal" fade title={title} description={meta} onClose={onClose} className="acq-dlg-panel">
      {/* The card: the stage as a tinted alert at its top, then the release (or the request) under it. */}
      <section className="acq-dlg-card" data-material="well" aria-label="Download">
        <div className="acq-dlg-alert" data-tone={tone} role="status">
          <p className="acq-dlg-state"><ActivityIcon a={a} /><b>{activityLabel(a)}</b></p>
          {line && <p className="acq-dlg-line">{line}</p>}
          {links.length > 0 && (
            <span className="acq-dlg-links">
              {links.map((l) => <button key={l.key} type="button" className="icon-btn" data-tip={l.label} aria-label={l.label} onClick={l.run}>{l.icon}</button>)}
            </span>
          )}
        </div>
        {facts}
      </section>
      <div className="acq-dlg-lower">
        {progress}
        {acts}
      </div>
    </Drawer>
  )
}

const capitalise = (t: string) => t.charAt(0).toUpperCase() + t.slice(1)

function Cell({ label, children }: { label: string; children: ReactNode }) {
  return <div className="acq-cell"><dt>{label}</dt><dd>{children}</dd></div>
}

/** An episode's (or a film's) status: the actions (for the row, the dialog and the "…" menu), the menu's status
    entries, and the dialogs (the status dialog and Cancel download's confirm) for the row to render. */
export function useEpisodeStatus({ a, admin, actions, onChoose, searches = [], title, meta, phone }: {
  a: EpisodeActivity | null | undefined; admin: boolean; actions: AcquisitionActions; onChoose?: () => void
  /** An administrator's searches: under Release in the dialog and the menu. */
  searches?: MenuEntry[]
  title: string; meta?: string
  /** The status opens in a bottom sheet. */
  phone?: boolean
}) {
  const [open, setOpen] = useState(false)
  const live = a ?? null
  const { controls, dialog } = useAcquisitionControls(live, admin, actions, onChoose)
  const onStatus = () => setOpen(true)
  // Search and Manual Search belong to a request with no download yet; once moss has one, Cancel download's dialog
  // offers the search for another release.
  const extra = { release: live?.grab ? [] : searches }
  const menu = live ? statusMenu(controls, onStatus, extra) : []
  const dialogs = (
    <>
      {open && live && <EpisodeStatusDialog a={live} title={title} meta={meta} controls={controls} extra={extra} phone={phone} onClose={() => setOpen(false)} />}
      {dialog}
    </>
  )
  return { active: live, controls, menu, onStatus, dialogs }
}

/* ---- the phone ---- */

/** The words of the summary: the release and its facts (or what went wrong), else what moss waits for and who asked.
    `named`: the button above is an action and does not say the state, so the summary does. */
function summaryOf(a: EpisodeActivity, named: boolean): [title: string, sub: string] {
  const grab = a.grab
  if (grab && a.upgrading) return [activityLabel(a), problemOf(a) ?? grab.release_title]
  if (grab) return [grab.release_title, problemOf(a) ?? [grab.quality_name ?? grab.quality, downloadedLine(a), grab.indexer_name].filter((t) => t && t !== '—').join(' · ')]
  if (named) return [activityLabel(a), detailLine(a)]
  const asked = `Requested ${requestedLine(a)}`
  return a.kind === 'requested' ? [asked, scopeLine(a.item, a.series)] : [a.failure ?? detailLine(a), asked]
}

/** The phone's part while something is on the way, in the episode's sheet and a film's header: the status pill across
    it (or the action moss waits for: Search now, Approve), the labelled actions (More holds an administrator's
    searches), then a short summary. The pill and the summary open the status in a sheet of its own on top. An upgrade
    shows only the summary: Play has the place of the pill. */
export function SheetAcquisition({ a, title, admin, actions, onChoose, searches = [], others }: {
  a: EpisodeActivity; /** What the status is about. */ title: string; admin: boolean; actions: AcquisitionActions; onChoose?: () => void; searches?: MenuEntry[]
  /** The title's own actions, in the same row after the download's. `links` go first in their More menu: the link to the
      download or the job, when the row has no room for it. */
  others?: (links: MenuEntry[]) => ReactNode
}) {
  const { controls, onStatus, dialogs } = useEpisodeStatus({ a, admin, actions, onChoose, searches, title, phone: true })
  const navigate = useNavigate()
  const lead = controls.find((c) => c.lead)
  const row = controls.filter((c) => c.row)
  const job = jobOf(a, admin)
  const grab = admin ? a.grab : null
  // Search and Manual Search belong to a request with no download yet; once moss has one, Cancel download's dialog
  // offers the search for another release.
  const more = a.grab ? [] : searches
  const [name, sub] = summaryOf(a, !!lead)
  const tone = statusTone(a.kind)
  const summary = (
    <button type="button" className="acq-sum" data-material="well" aria-haspopup="dialog" onClick={onStatus}>
      <span className="acq-sum-txt">
        <span className="acq-sum-title">{name}</span>
        {sub && <span className="acq-sum-sub" data-tone={problemOf(a) ? tone : undefined}>{sub}</span>}
      </span>
      <ChevronIcon className="acq-pchev" />
    </button>
  )
  if (a.upgrading && !others) return <>{summary}{dialogs}</>
  const link = grab ? { label: 'Downloads', name: 'Open in Downloads', go: () => void navigate(grabDownloadsPath(grab.id)) }
    : job ? { label: 'Job', name: 'View Job', go: () => void navigate(jobPath(job)) } : undefined
  // Five round buttons fit a phone: three of the download's and the title's two leave no room for the link.
  const tucked = !!others && row.length >= 3
  return (
    <>
      <div className="acq-sheet-main">
        {lead
          ? <button type="button" className={`btn acq-primary is-wide ${lead.busy ? 'acq-pill' : 'primary'}`} data-material={lead.busy ? 'control' : undefined} disabled={lead.busy} onClick={lead.run}>{lead.icon}{lead.label}</button>
          : <StatusPill a={a} onOpen={onStatus} wide />}
      </div>
      {(row.length > 0 || link || more.length > 0 || others) && (
        <ActionRow label={others ? 'Title Actions' : 'Download Actions'}>
          {row.map((c) => <LabelledAction key={c.key} label={c.short} name={c.label} icon={c.icon} onClick={c.run} />)}
          {link && !tucked && <LabelledAction label={link.label} name={link.name} icon={<ExternalIcon />} onClick={link.go} />}
          {more.length > 0 && <LabelledMenu label="More" menuLabel="More for This Episode" items={more} icon={<DotsIcon />} />}
          {others?.(link && tucked ? [{ label: link.name, icon: <ExternalIcon />, onSelect: link.go }] : [])}
        </ActionRow>
      )}
      {summary}
      {dialogs}
    </>
  )
}
