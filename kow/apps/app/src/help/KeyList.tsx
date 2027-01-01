import { KeyboardShortcut } from '@kow/shared'
import { useHeldKeys } from './heldKeys'
import './KeyboardTip.css'

/** Every keyboard shortcut of the client, as [keys, what it does]. */
export const KEYS: [string, string][] = [
  ['?', 'Show all keyboard shortcuts'],
  ['L', 'Open Library from a shell page'],
  ['H', 'Go Home from a shell page'],
  [',', 'Open preferences'],
  ['G then H', 'Go home'],
  ['G then L', 'Go to libraries'],
  ['G then D', 'Go to Discover'],
  ['G then C', 'Go to your calendar'],
  ['G then 1–9', 'Open a numbered side rail item'],
  ['G then ,', 'Go to preferences'],
  ['/', 'Search (on Home and in the admin portal)'],
  ['Esc', 'Close a menu, a search or this list; go back from the app shell, preferences or system'],
  ['← →', 'Move along the main navigation'],
  ['↑ ↓', 'Move through a menu'],
  ['Home End', 'Jump to the first or last menu item'],
  ['Enter Space', 'Choose the focused item'],
  ['Tab ⇧Tab', 'On Home, go between the top bar, the hero buttons, the hero icons and each row'],
  ['← →', 'On Home, move within the current part (the bar, the hero, a row)'],
  ['← →', 'In the calendar, go to the previous or next period'],
  ['T', 'In the calendar, go to today'],
  ['Tab ⇧Tab', 'In the search box, go between the field, the filters and the results'],
  ['← →', 'In the search box filters, highlight a filter'],
  ['↑ ↓', 'In the search results, highlight a result (wraps around)'],
  ['Enter', 'In the search field, open the first result'],
  ['← ↑ → ↓', 'Move the search box, with its top grip focused (Shift for bigger steps)'],
  ['Enter', 'Make the search box larger or smaller, with its top grip focused'],
  ['Home', 'Put the search box back where it was, with its top grip focused'],
]

/** The keys the person holds down sink in the list. */
export function KeyList({ keys = KEYS }: { keys?: [string, string][] }) {
  const held = useHeldKeys()
  return (
    <dl className="kb-keys">
      {keys.map(([key, what]) => (
        <div key={`${key}:${what}`}><dt><KeyboardShortcut keys={key} held={held} /></dt><dd>{what}</dd></div>
      ))}
    </dl>
  )
}
