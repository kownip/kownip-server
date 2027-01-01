import { CloseIcon } from '@kow/shared'
import type { Advice } from './hardwareModel'

/** A notice under the Hardware Acceleration heading: the panel glass with a tint over it, so it reads as a message and not as another
    card. It arrives with an animation and can be closed. */
export function HardwareAdvice({ advice, onClose }: { advice: Advice; onClose: () => void }) {
  return (
    <div className="set-notice" data-material="panel" aria-label="Suggestion">
      <div className="set-notice-body" role="status">
        <strong>{advice.title}</strong>
        <span>{advice.text}</span>
      </div>
      <button type="button" className="set-notice-close" aria-label="Dismiss Suggestion" onClick={onClose}>
        <CloseIcon />
      </button>
    </div>
  )
}
