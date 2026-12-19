import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { defineKey } from '@kow/shared'
import { RuleList, type RuleListView } from './RuleList'
import { SettingsCard } from './SettingsCard'
import { localStorageTablePrefs } from './tablePrefs'
import type { DataTableColumn } from './DataTable'

beforeEach(() => localStorage.clear())
afterEach(cleanup)

interface Rule { id: string; name: string }
const RULES: Rule[] = [{ id: '2', name: 'Beta' }, { id: '1', name: 'Alpha' }, { id: '3', name: 'Gamma' }]
const VIEW = defineKey<RuleListView>('test.rules.view', 'cards', (raw) => (raw === 'cards' || raw === 'table' ? raw : undefined))
const TABLE = localStorageTablePrefs('test.rules.table')
const COLUMNS: DataTableColumn<Rule, 'name'>[] = [{ id: 'name', header: 'Name', hideable: false, sortValue: (r) => r.name, render: (r) => r.name }]

function page(props: { onOpen?: (id: string) => void; onAdd?: () => void; onExport?: (names: string[]) => void } = {}) {
  const { onOpen = () => {}, onAdd = () => {}, onExport } = props
  return render(
    <RuleList
      one="rule" many="rules" label="Rules" rows={RULES} loading={false} onRetry={() => {}}
      view={VIEW} columns={COLUMNS} table={TABLE} initialSort={{ id: 'name', dir: 'asc' }}
      addLabel="Add rule" onAdd={onAdd} onOpen={onOpen}
      tools={<button type="button">Import</button>}
      bulk={onExport && ((rows, leave) => <button type="button" onClick={() => { onExport(rows.map((r) => r.name)); leave() }}>Export selected</button>)}
      card={(rule, selection) => <SettingsCard key={rule.id} name={rule.name} openLabel={`Edit ${rule.name}`} onOpen={() => onOpen(rule.id)} selection={selection} />}
    />,
  )
}

const button = (name: string) => screen.getByRole('button', { name })
/** The switch shows the choice first and the view follows after a frame. */
const show = async (name: 'Cards' | 'Table') => {
  fireEvent.click(screen.getByRole('radio', { name }))
  await screen.findByRole(name === 'Cards' ? 'list' : 'table', { name: 'Rules' })
}

test('cards are the default, in the order of the names, and the choice is remembered', async () => {
  const first = page()
  expect(within(screen.getByRole('list', { name: 'Rules' })).getAllByRole('button').map((b) => b.textContent?.trim())).toEqual(['Alpha', 'Beta', 'Gamma', 'Add rule'])
  expect(screen.queryByRole('table')).not.toBeInTheDocument()
  await show('Table')
  expect(screen.getByRole('table', { name: 'Rules' })).toBeInTheDocument()
  first.unmount()
  page()
  expect(screen.getByRole('table', { name: 'Rules' })).toBeInTheDocument()
  expect(screen.queryByRole('list', { name: 'Rules' })).not.toBeInTheDocument()
})

test('both views open an item, add one and have the tools of the page', async () => {
  const onOpen = vi.fn()
  const onAdd = vi.fn()
  page({ onOpen, onAdd })
  fireEvent.click(button('Edit Beta'))
  fireEvent.click(button('Add rule'))
  expect(button('Import')).toBeInTheDocument()
  await show('Table')
  fireEvent.click(screen.getByRole('cell', { name: 'Beta' }))
  fireEvent.click(button('Add rule'))
  expect(button('Import')).toBeInTheDocument()
  expect(onOpen.mock.calls).toEqual([['2'], ['2']])
  expect(onAdd).toHaveBeenCalledTimes(2)
})

test('select mode gives the selected items of either view to the page, and opens nothing', async () => {
  const onOpen = vi.fn()
  const onExport = vi.fn()
  page({ onOpen, onExport })
  fireEvent.click(button('Select mode'))
  expect(screen.queryByRole('button', { name: 'Edit Beta' })).not.toBeInTheDocument()
  fireEvent.click(button('Select Beta'))
  expect(button('Select Beta')).toHaveAttribute('aria-pressed', 'true')
  // A shift-click takes the cards between the last one and this one.
  fireEvent.click(button('Select Gamma'), { shiftKey: true })
  fireEvent.click(button('Export selected'))
  expect(onExport).toHaveBeenLastCalledWith(['Beta', 'Gamma'])
  expect(button('Edit Beta')).toBeInTheDocument()

  await show('Table')
  fireEvent.click(button('Select mode'))
  fireEvent.click(screen.getByRole('cell', { name: /Alpha/ }))
  // The other view keeps what is selected.
  await show('Cards')
  expect(button('Select Alpha')).toHaveAttribute('aria-pressed', 'true')
  fireEvent.click(button('Export selected'))
  expect(onExport).toHaveBeenLastCalledWith(['Alpha'])
  expect(onOpen).not.toHaveBeenCalled()
})

test('a window too narrow for a table has only the cards, and the choice is kept for a wide one', async () => {
  const first = page()
  await show('Table')
  first.unmount()
  vi.stubGlobal('matchMedia', () => ({ matches: false, addEventListener: () => {}, removeEventListener: () => {} }))
  const narrow = page()
  expect(screen.getByRole('list', { name: 'Rules' })).toBeInTheDocument()
  expect(screen.queryByRole('radio', { name: 'Table' })).not.toBeInTheDocument()
  narrow.unmount()
  vi.unstubAllGlobals()
  page()
  expect(screen.getByRole('table', { name: 'Rules' })).toBeInTheDocument()
})

test('without an action for the selected items there is no select mode', () => {
  page()
  expect(screen.queryByRole('button', { name: 'Select mode' })).not.toBeInTheDocument()
})

test('the view switch is the last tool in both views, so it does not move when the view changes', async () => {
  page()
  const last = () => [...screen.getByRole('toolbar', { name: 'Actions for rules' }).querySelectorAll('button, input')].at(-1)
  expect(last()).toBe(screen.getByRole('radio', { name: 'Table' }))
  await show('Table')
  expect(last()).toBe(screen.getByRole('radio', { name: 'Table' }))
})
