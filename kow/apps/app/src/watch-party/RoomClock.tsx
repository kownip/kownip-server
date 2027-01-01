import { useEffect, useState, type CSSProperties } from 'react'
import { stamp } from '../player/time'
import { HARD_SEEK, RATE_START } from './controller'
import { useWatchPartyPrefs } from './prefs'
import { useWatchParty } from './useWatchParty'
import './RoomClock.css'

const TICK_MS = 250
// Piecewise scale: ±RATE_START (±100 ms) maps to ±0.45 so small drift stays legible; ±HARD_SEEK (±2000 ms) sits at ±1.0.
const INNER_SHARE = 0.45

/** The gap as text: `+120 ms` below a second, else `+1.2 s`. Plus: this device is ahead of the room. */
export function deltaText(ms: number): string {
  const sign = ms > 0 ? '+' : ms < 0 ? '−' : '±'
  const a = Math.abs(ms)
  return a < 1000 ? `${sign}${Math.round(a)} ms` : `${sign}${(a / 1000).toFixed(1)} s`
}

export type SyncZone = 'sync' | 'nudge' | 'hard'
export type RateState = 'fast' | 'slow' | 'normal'

/** Normalises `deltaMs` (local − room; negative = behind/dragging, positive = ahead/rushing) into `[-1, 1]`. */
export function syncMeterOffset(deltaMs: number): number {
  const sign = deltaMs < 0 ? -1 : deltaMs > 0 ? 1 : 0
  const a = Math.abs(deltaMs)
  if (a <= RATE_START) return sign * (a / RATE_START) * INNER_SHARE
  const outer = Math.min(1, (a - RATE_START) / (HARD_SEEK - RATE_START))
  return sign * (INNER_SHARE + outer * (1 - INNER_SHARE))
}

/** Sync severity zone for colour coding: normal in-sync, light catch-up (pink), or hard out-of-sync (red). */
export function syncZone(deltaMs: number, rate: number): SyncZone {
  const a = Math.abs(deltaMs)
  if (a >= HARD_SEEK) return 'hard'
  if (a >= RATE_START || Math.abs(rate - 1) > 0.001) return 'nudge'
  return 'sync'
}

/** Whether playback rate is speeding up, slowing down, or at normal 1.00×. */
export function rateState(rate: number): RateState {
  if (rate > 1.001) return 'fast'
  if (rate < 0.999) return 'slow'
  return 'normal'
}

/** Compact `--●|--` sync meter showing dragging (left) vs rushing (right) relative to `±RATE_START` and `±HARD_SEEK`,
    paired with the active playback-rate badge so speed-ups and slow-downs are immediately visible. */
export function SyncMeter({ deltaMs, rate }: { deltaMs: number; rate: number }) {
  const norm = syncMeterOffset(deltaMs)
  const zone = syncZone(deltaMs, rate)
  const rState = rateState(rate)
  const dir = rState === 'fast' ? 'speeding up' : rState === 'slow' ? 'slowing down' : '1.00×'
  const where = Math.abs(deltaMs) < 15 ? 'In Sync' : deltaMs < 0 ? `Behind ${deltaText(Math.abs(deltaMs)).slice(1)}` : `Ahead ${deltaText(deltaMs).slice(1)}`
  const tip = `${where} · ${dir}${rState !== 'normal' ? ` (${rate.toFixed(2)}×)` : ''}`
  return (
    <span className="wp-sync" data-zone={zone} title={tip}>
      <span className="wp-sync-track" style={{ '--sync-x': norm } as CSSProperties}>
        <i className="wp-sync-line" />
        <i className="wp-sync-tick wp-sync-tick--l" />
        <i className="wp-sync-tick wp-sync-tick--r" />
        <i className="wp-sync-center" />
        <i className="wp-sync-fill" />
        <i className="wp-sync-dot" />
      </span>
      <span className="wp-sync-rate" data-rate={rState}>
        {rState === 'fast' ? '▲' : rState === 'slow' ? '▼' : ''}
        {rate.toFixed(2)}×
      </span>
    </span>
  )
}

/** Debug readout (opt-in on each device): the room's time, gap, and sync meter. Shows only where the device's
    Watch Party settings put it (`place`). */
export function RoomClock({ place }: { place: 'player' | 'menu' }) {
  const watchParty = useWatchParty()
  const prefs = useWatchPartyPrefs()
  const on = !!watchParty?.room && prefs.timePlace === place && (prefs.showRoomTime || prefs.showDelta || prefs.showSyncMeter)
  const [sample, setSample] = useState<{ roomMs: number; localMs: number; rate: number } | null>(null)
  useEffect(() => {
    if (!on || !watchParty) return
    const tick = () => setSample(watchParty.syncSample())
    tick()
    const t = window.setInterval(tick, TICK_MS)
    return () => window.clearInterval(t)
  }, [on, watchParty])
  if (!on || !sample) return null
  const delta = sample.localMs - sample.roomMs
  const card = place === 'player'
  return (
    <span className="wp-clock" data-material={card ? 'tip' : undefined} data-place={place} aria-hidden="true">
      {prefs.showRoomTime && <span className="wp-clock-room" title="Room time"><span className="wp-clock-label">Room</span> {stamp(sample.roomMs / 1000)}</span>}
      {prefs.showSyncMeter && <SyncMeter deltaMs={delta} rate={sample.rate} />}
      {prefs.showDelta && <span className="wp-clock-delta" title="This device against the room (+ ahead)">{deltaText(delta)}</span>}
    </span>
  )
}
