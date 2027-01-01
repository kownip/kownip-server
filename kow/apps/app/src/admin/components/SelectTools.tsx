import type { ReactNode, Ref } from 'react'
import { CloseIcon, SelectAllIcon, SelectModeIcon } from '@kow/shared'
import { Tip, ToolDivider, ToolGroup } from './Toolbar'
import type { RowSelection } from '../hooks/useRowSelection'

/**
 * Select mode in a `Toolbar`. One button enters the mode and, in the same place, becomes the X that
 * leaves it. While the mode is on, a group before it holds the count, the page's actions (`children`)
 * and select all. On a phone that group floats above the bottom nav and the button stays in the title row.
 */
export function SelectTools({ select, count, all, buttonRef, tipEnd, children }: {
  select: RowSelection
  /** A number of rows in words: "3 libraries". */
  count: (n: number) => string
  /** The rows' plural, for select all when no row shows: "libraries". */
  all: string
  /** The select-mode button, for a dialog whose opener leaves with the selection. */
  buttonRef?: Ref<HTMLButtonElement>
  /** The button is the last tool: its tip ends at its right edge. */
  tipEnd?: boolean
  children: ReactNode
}) {
  const { selecting, visibleCount, allVisibleSelected } = select
  const selected = select.selection.size
  const modeLabel = selecting ? 'Leave Select Mode' : 'Select Mode'
  const allLabel = visibleCount === 0 ? `Select All ${all}` : `${allVisibleSelected ? 'Deselect' : 'Select'} All ${count(visibleCount)}`
  return (
    <>
      {selecting && (
        <>
          <ToolGroup bulk float>
            <span className="sel-count">{selected} selected</span>
            {children}
            <button type="button" className="icon-btn bulk-all" aria-label={allLabel} aria-pressed={allVisibleSelected} disabled={visibleCount === 0} onClick={select.toggleAllVisible}>
              <SelectAllIcon />
              <Tip>{allLabel}</Tip>
            </button>
          </ToolGroup>
          <ToolDivider />
        </>
      )}
      <ToolGroup bulk>
        <button
          ref={buttonRef}
          type="button"
          className="icon-btn bulk-select"
          data-swap={select.used || undefined}
          aria-label={modeLabel}
          disabled={!selecting && visibleCount === 0}
          onClick={selecting ? select.leave : select.enter}
        >
          {selecting ? <CloseIcon /> : <SelectModeIcon />}
          <Tip end={tipEnd}>{modeLabel}</Tip>
        </button>
        <span className="sr" aria-live="polite">{selected > 0 ? `${count(selected)} selected` : 'Selection cleared'}</span>
      </ToolGroup>
    </>
  )
}
