type Mode = 'direct' | 'remux' | 'transcode'
type Stream = { mode: Mode; processing?: { video?: Mode; audio?: Mode } }

const LABEL: Record<Exclude<Mode, 'transcode'>, string> = { direct: 'Direct Play', remux: 'Direct Stream' }

// Older servers report only the overall mode, so avoid attributing a transcode to either track.
export function trackNote(stream: Stream | undefined, track: 'video' | 'audio', why?: string): string | undefined {
  if (!stream) return undefined
  const mode = stream.processing?.[track]
  if (!mode) return stream.mode === 'transcode' ? 'Transcoding' : LABEL[stream.mode]
  return mode === 'transcode' ? `Transcoding ${track}${why ? ` · ${why}` : ''}` : LABEL[mode]
}
