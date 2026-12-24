import { useState } from 'react'
import { ChevronIcon, Menu, PauseIcon, PlayIcon, Select, Surface, WarningIcon, useErrorToast, type MenuEntry } from '@kow/shared'
import { useSaveClient } from '../../api/queries/downloadClients'
import { downloaderInput, useResume, useSetPause, type Downloader, type DownloaderLive } from '../../api/queries/downloader'
import { LIMIT_CHOICES_MB, MAX_LIMIT_MB, MAX_PAUSE_MINUTES, MIN_LIMIT_MB, PAUSE_CHOICES, count, isIdle, leftText, limitBytes, limitLabel, lowOnSpace, pausedText, rate } from './downloaderModel'
import { hasControls } from './flavours'
import { NumberDialog } from './NumberDialog'
import { MB, formatBytes } from '../../../bytes'

/** The line at the top of a downloader's page. In download mode: the pause, the speed now, the limit, and for Usenet what
    is left and the free space. On demand: the speed and, for Usenet, the streams; no pause and no limit. Usenet also
    counts its warnings. */
export function StatusStrip({ client, live }: { client: Downloader; live: DownloaderLive }) {
  const controls = hasControls(client)
  const paused = !!live.paused
  const usenet = live.kind === 'usenet' ? live : undefined
  const idle = usenet ? isIdle({ ...usenet, paused }) : live.rate_bytes_per_second === 0
  return (
    <Surface variant="panel" as="section" className="dlr-strip" aria-label="Downloader status" data-state={paused ? 'paused' : idle ? 'idle' : 'running'}>
      {controls && <PauseControl client={client} paused={paused} />}

      <div className="dlr-stat dlr-speed">
        <span className="dlr-cap">Speed</span>
        {paused ? (
          <span className="dlr-val" data-tone="warning">{pausedText(live)}</span>
        ) : idle ? (
          <span className="dlr-val" data-tone="faint">Idle</span>
        ) : (
          <span className="dlr-val">{rate(live.rate_bytes_per_second)}</span>
        )}
      </div>

      {live.kind === 'torrent' && (
        <div className="dlr-stat">
          <span className="dlr-cap">Upload</span>
          <span className="dlr-val" data-tone={live.upload_bytes_per_second > 0 ? undefined : 'faint'}>{rate(live.upload_bytes_per_second)}</span>
        </div>
      )}

      {controls && <LimitControl client={client} limit={live.speed_limit_bytes_per_second ?? null} />}

      {usenet && controls && <LeftAndFree usenet={usenet} />}

      {usenet && !controls && (
        <div className="dlr-stat">
          <span className="dlr-cap">Streams</span>
          <span className="dlr-val" data-tone={usenet.streams.length > 0 ? undefined : 'faint'}>{usenet.streams.length > 0 ? `${count(usenet.streams.length)} open` : 'None open'}</span>
        </div>
      )}

      {usenet && (
        <div className="dlr-stat" data-tone={usenet.warnings.length > 0 ? 'warning' : undefined}>
          <span className="dlr-cap">Warnings</span>
          <span className="dlr-val" data-tone={usenet.warnings.length > 0 ? undefined : 'faint'}>{usenet.warnings.length > 0 ? count(usenet.warnings.length) : 'None'}</span>
        </div>
      )}
    </Surface>
  )
}

/** The pause pill: Pause (until someone resumes) or Resume, and a menu of lengths. */
function PauseControl({ client, paused }: { client: Downloader; paused: boolean }) {
  const showError = useErrorToast()
  const setPause = useSetPause(client.id)
  const resume = useResume(client.id)
  const [asking, setAsking] = useState(false)
  const busy = setPause.isPending || resume.isPending
  const pauseFor = (minutes: number | null) => setPause.mutate(minutes, { onError: (err) => showError(err, "Couldn't pause the downloads") })
  const items: MenuEntry[] = [
    { group: 'Pause for' },
    ...PAUSE_CHOICES.map((choice) => ({ label: choice.label, onSelect: () => pauseFor(choice.minutes) })),
    { label: 'Custom…', onSelect: () => setAsking(true) },
    'separator',
    { label: 'Until I resume', onSelect: () => pauseFor(null) },
  ]
  return (
    <div className="dlr-pause" role="group" aria-label="Pause">
      {paused ? (
        <button type="button" className="btn primary dlr-pause-main" disabled={busy} onClick={() => resume.mutate(undefined, { onError: (err) => showError(err, "Couldn't resume the downloads") })}>
          <PlayIcon />Resume
        </button>
      ) : (
        <button type="button" className="btn dlr-pause-main" disabled={busy} onClick={() => pauseFor(null)}>
          <PauseIcon />Pause
        </button>
      )}
      <Menu label="Pause for" triggerLabel="Pause for…" triggerClassName="btn dlr-pause-more" items={items} disabled={busy} alignStart>
        <ChevronIcon />
      </Menu>
      {asking && (
        <NumberDialog
          title="Pause the downloads"
          label="Pause for"
          unit="minutes"
          min={1}
          max={MAX_PAUSE_MINUTES}
          step={1}
          confirm="Pause"
          tooLow="Pause for at least 1 minute."
          tooHigh="Pause for 24 hours (1440 minutes) at most. Use Until I resume for longer."
          onClose={() => setAsking(false)}
          onSubmit={(minutes) => { setAsking(false); pauseFor(Math.round(minutes)) }}
        />
      )}
    </div>
  )
}

/** The speed limit menu. A change saves the downloader with its new limit. */
function LimitControl({ client, limit }: { client: Downloader; limit: number | null }) {
  const showError = useErrorToast()
  const save = useSaveClient()
  const [asking, setAsking] = useState(false)
  const limitTo = (next: number | null) => save.mutate(
    { client: { ...downloaderInput(client), speed_limit_bytes_per_second: next }, existing: client.id },
    { onError: (err) => showError(err, "Couldn't change the speed limit") },
  )
  const preset = LIMIT_CHOICES_MB.find((mb) => mb * MB === limit)
  const items: MenuEntry[] = [
    { label: 'No limit', checked: limit == null, onSelect: () => limitTo(null) },
    ...LIMIT_CHOICES_MB.map((mb) => ({ label: `${mb} MB/s`, checked: preset === mb, onSelect: () => limitTo(mb * MB) })),
    { label: 'Custom…', checked: limit != null && preset === undefined, onSelect: () => setAsking(true) },
  ]
  return (
    <div className="dlr-stat dlr-limit">
      <span className="dlr-cap">Speed limit</span>
      <Select name="Speed limit" value={limitLabel(limit)} items={items} hideName className="dlr-limit-select" disabled={save.isPending} />
      {asking && (
        <NumberDialog
          title="Set a speed limit"
          label="Limit downloads to"
          unit="MB/s"
          initial={limit == null ? undefined : limit / MB}
          min={MIN_LIMIT_MB}
          max={MAX_LIMIT_MB}
          step={0.1}
          confirm="Set limit"
          tooLow={`Use ${MIN_LIMIT_MB} MB/s or more. For no limit, choose No limit.`}
          tooHigh="That is more than any connection gives."
          onClose={() => setAsking(false)}
          onSubmit={(mb) => { setAsking(false); limitTo(limitBytes(mb)) }}
        />
      )}
    </div>
  )
}

/** What the jobs still have to fetch, and the free space of the working folder (in the warning tone when it is short). */
function LeftAndFree({ usenet: u }: { usenet: Extract<DownloaderLive, { kind: 'usenet' }> }) {
  const left = leftText(u)
  const tight = lowOnSpace(u)
  return (
    <>
      <div className="dlr-stat">
        <span className="dlr-cap">Left</span>
        <span className="dlr-val" data-tone={left ? undefined : 'faint'}>{left ?? 'Nothing left'}</span>
      </div>
      {u.free_bytes != null && (
        <div className="dlr-stat" data-tone={tight ? 'warning' : undefined}>
          <span className="dlr-cap">Free space</span>
          <span className="dlr-val" title={tight ? `The downloads need ${formatBytes(u.remaining_bytes)} and the folder has ${formatBytes(u.free_bytes)} free.` : undefined}>
            {tight && <WarningIcon aria-hidden="true" />}
            {formatBytes(u.free_bytes)} free
          </span>
        </div>
      )}
    </>
  )
}
