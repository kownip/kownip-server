import { GearIcon, Menu, type MenuEntry } from '@kow/shared'
import type { DataTableColumn } from './DataTable'
import type { TablePrefsController } from './tablePrefs'

/** The toolbar's gear for a table: which columns show. The dot and the name say when some are hidden. */
export function TableSettingsMenu<Row, Id extends string>({ columns, prefs }: { columns: DataTableColumn<Row, Id>[]; prefs: TablePrefsController }) {
  const choices = columns.filter((column) => column.hideable !== false)
  const hidden = choices.filter((column) => prefs.isHidden(column.id)).length
  const label = hidden === 0 ? 'Table Settings' : `Table Settings: ${hidden} of ${choices.length} columns hidden`
  const items: MenuEntry[] = [
    { group: 'Columns' },
    ...choices.map((column) => ({ label: column.header, checked: !prefs.isHidden(column.id), onSelect: () => prefs.toggle(column.id) })),
    'separator',
    { label: 'Show All Columns', onSelect: prefs.showAll },
  ]
  return (
    <Menu label="Table Settings" triggerClassName={`icon-btn table-settings-btn${hidden === 0 ? '' : ' on'}`} triggerLabel={label} triggerTip={label}
      triggerTipEnd selection="multiple" items={items} closeOnSelect={false}>
      <GearIcon />
    </Menu>
  )
}
