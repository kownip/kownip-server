import { type ReactNode } from 'react'
import { CloseIcon } from '@kow/shared'

export interface SelectionAction { key: string; label: string; icon: ReactNode; onSelect: () => void; disabled?: boolean }

/** The strip that floats at the foot of the window while episodes are marked: the count with a cross after it, which is also the button that
    clears the marks, and an icon for each action that applies to the marked episodes. */
export function EpisodeSelectionBar({ count, actions, onClear }: { count: number; actions: SelectionAction[]; onClear: () => void }) {
  return (
    <div className="td-bar" role="toolbar" aria-label="Actions for the Selected Episodes" data-material="sheet">
      <button type="button" className="td-ibtn td-bar-clear quiet" data-tip="Clear Selection" data-tip-side="top" aria-label="Clear Selection" onClick={onClear}>
        <span className="td-bar-count" role="status">{count} selected</span>
        <CloseIcon />
      </button>
      {actions.length > 0 && <span className="td-bar-div" aria-hidden="true" />}
      {actions.map((a) => (
        <button key={a.key} type="button" className="td-ibtn quiet" data-tip={a.label} data-tip-side="top" aria-label={a.label} disabled={a.disabled} onClick={a.onSelect}>{a.icon}</button>
      ))}
    </div>
  )
}
