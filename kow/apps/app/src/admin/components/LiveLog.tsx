import { useEffect, useRef, useState } from 'react'
import { CloseIcon, Panel, Select } from '@kow/shared'
import { useLogStream, type LogStreamStatus, type LogTarget, type LiveLine } from '../api/queries/logStream'
import { clockSeconds } from '../dates'
import { taskKindName } from '../pages/taskWords'
import './LiveLog.css'

const LEVEL_WORD: Record<string, string> = { debug: 'Debug', info: 'Info', warn: 'Warn', error: 'Error' }
const RANK: Record<string, number> = { debug: 0, info: 1, warn: 2, error: 3 }
const LEVELS = ['debug', 'info', 'warn', 'error'] as const
export type LogLevel = (typeof LEVELS)[number]

/** The lowest level the log shows, as its filter says it. */
const andUp = (level: LogLevel) => `${LEVEL_WORD[level]} and up`

const fieldText = (v: unknown): string => (typeof v === 'string' ? v : JSON.stringify(v))

const STATUS_WORD: Record<LogStreamStatus, string> = {
  connecting: 'Connecting…',
  live: 'Live',
  reconnecting: 'Reconnecting…',
  ended: 'Ended',
  failed: "Couldn't open the stream",
}

function Line({ line, showTask }: { line: LiveLine; showTask: boolean }) {
  const fields = line.fields && Object.keys(line.fields).length > 0 ? Object.entries(line.fields) : []
  return (
    <li data-level={line.level}>
      <time dateTime={line.time}>{line.time ? clockSeconds(line.time) : ''}</time>
      <span className="lvl">{LEVEL_WORD[line.level] ?? line.level}</span>
      <span className="msg">
        {showTask && line.kind && <><span className="task">{taskKindName(line.kind)}</span>{' '}</>}
        {line.message}
        {fields.length > 0 && (
          <span className="fields">
            {fields.map(([k, v]) => (
              <span className="log-field" key={k}><span className="k">{k}</span>=<span className="v">{fieldText(v)}</span></span>
            ))}
          </span>
        )}
      </span>
    </li>
  )
}

/** The live log of running tasks, read from moss's event stream: everything running, one job or one task, or a
    job's stored log. It pins to the newest line unless the reader scrolls up, filters by level in the browser,
    and shows the connection state; a dropped connection reconnects by itself. */
export function LiveLogPanel({
  title,
  target,
  onClose,
  retryMs,
  scope,
  flat = false,
  bare = false,
}: {
  title: string
  /** A plain titled section instead of a panel, for pages that keep their content off cards. */
  flat?: boolean
  /** The log alone, for a place that has its own heading and box. */
  bare?: boolean
  target: LogTarget
  onClose?: () => void
  retryMs?: readonly number[]
  scope?: { label: string; onShowAll?: () => void; showAllLabel?: string }
}) {
  const stream = useLogStream(target, retryMs)
  const [level, setLevel] = useState<LogLevel>('info')
  const [cleared, setCleared] = useState(-1)
  const list = useRef<HTMLOListElement>(null)
  const stick = useRef(true)
  const lines = stream.lines.filter((l) => l.n > cleared && (RANK[l.level] ?? 0) >= RANK[level]!)
  const lastLine = lines.at(-1)?.n

  useEffect(() => {
    const el = list.current
    if (el && stick.current) el.scrollTop = el.scrollHeight
  }, [lines.length, lastLine])

  const status = stream.status === 'ended' && stream.endState ? `Ended (${stream.endState})` : STATUS_WORD[stream.status]
  const statusLabel = <span className="live-log-status" role="status" data-status={stream.status}>{status}</span>
  const body = (
    <>
      <div className="live-log-bar">
        {scope ? <strong className="live-log-scope" aria-live="polite">{scope.label}</strong> : statusLabel}
        {scope?.onShowAll && <button type="button" className="btn" onClick={scope.onShowAll}>{scope.showAllLabel ?? 'Show all task logs'}</button>}
        <Select
          name="Lowest level"
          hideName
          value={andUp(level)}
          items={LEVELS.map((l) => ({ label: andUp(l), checked: l === level, onSelect: () => setLevel(l) }))}
        />
        <button type="button" className="btn" onClick={() => setCleared(stream.lines.at(-1)?.n ?? -1)}>Clear</button>
        {onClose && (
          <button type="button" className="icon-btn" aria-label="Close live log" onClick={onClose}><CloseIcon /></button>
        )}
      </div>
      {stream.dropped > 0 && <p className="drawer-note">{stream.dropped.toLocaleString('en-GB')} older lines were trimmed before this stream began.</p>}
      {lines.length === 0 ? (
        <p className="drawer-note">{stream.status === 'failed' ? 'kownip refused the stream.' : 'No lines yet. Running tasks write here as they work.'}</p>
      ) : (
        <ol
          ref={list}
          className="job-log"
          aria-label="Live log"
          onScroll={() => {
            const el = list.current
            if (el) stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 24
          }}
        >
          {lines.map((line) => <Line key={line.n} line={line} showTask={target.type === 'all' || target.type === 'job-live'} />)}
        </ol>
      )}
    </>
  )
  if (bare) return <div className="live-log">{body}</div>
  return flat ? (
    <section className="live-log job-section" aria-label={title}>
      {scope ? <div className="live-log-heading"><h2>{title}</h2>{statusLabel}</div> : <h2>{title}</h2>}
      {body}
    </section>
  ) : (
    <Panel title={title} className="live-log">{scope && statusLabel}{body}</Panel>
  )
}
