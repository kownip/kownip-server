import { useEffect, useState, type RefObject } from 'react'
import { CloseIcon } from '@kow/shared'
import { hlsStats } from '../engine'
import { debugSections, type DebugSource, type PlayerStats } from './debugSections'

const REFRESH_MS = 1000

function measure(video: HTMLVideoElement): PlayerStats {
  const { buffered, currentTime } = video
  let bufferAhead = 0
  for (let i = 0; i < buffered.length; i++) {
    if (buffered.start(i) <= currentTime && currentTime <= buffered.end(i)) bufferAhead = buffered.end(i) - currentTime
  }
  // Older browsers do not have it.
  const quality = (video as Partial<HTMLVideoElement>).getVideoPlaybackQuality?.call(video)
  return {
    hls: hlsStats(video),
    playerWidth: video.clientWidth,
    playerHeight: video.clientHeight,
    videoWidth: video.videoWidth,
    videoHeight: video.videoHeight,
    bufferAhead,
    frames: quality && { dropped: quality.droppedVideoFrames, total: quality.totalVideoFrames },
  }
}

/** Video specs and player stats over the picture, measured again each second. Not a dialog: the player's keys keep working. */
export function DebugInfo({ video, onClose, ...source }: Omit<DebugSource, 'stats'> & { video: RefObject<HTMLVideoElement | null>; onClose: () => void }) {
  const [stats, setStats] = useState<PlayerStats>()
  useEffect(() => {
    const read = () => { if (video.current) setStats(measure(video.current)) }
    read()
    const timer = window.setInterval(read, REFRESH_MS)
    return () => window.clearInterval(timer)
  }, [video])
  if (!stats) return null
  return (
    <section className="kow-glass kow-glass--menu pl-debug" data-material="menu" aria-label="Debug Info">
      <div className="pl-debug-head">
        Debug Info
        <button type="button" className="pl-debug-close" aria-label="Close Debug Info" onClick={onClose}><CloseIcon /></button>
      </div>
      <div className="pl-debug-scroll">
        {debugSections({ stats, ...source }).map(({ title, rows }) => (
          <section key={title} aria-label={title}>
            <h3>{title}</h3>
            <dl>{rows.map(([label, value]) => <div key={label}><dt>{label}</dt><dd>{value}</dd></div>)}</dl>
          </section>
        ))}
      </div>
    </section>
  )
}
