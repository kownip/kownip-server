// What scheduled detection reads, on the Segments tab of the Library settings: each shows and movies library's mode and daily budget.
import { useState } from 'react'
import { ApiError, ErrorPanel, Segmented, TextInput, isCommitEnter, useErrorToast } from '@kow/shared'
import { useLibraries } from '../api/queries/libraries'
import { useSegmentScope, useSetLibraryScope, type SegmentLibraryScope } from '../../queries/segments'
import { MODE_LABEL, budgetBytes, budgetText } from './segmentsModel'
import { formatBytes } from '../../bytes'
import './Segments.css'

export function SegmentLibraryScopes() {
  const scope = useSegmentScope()
  const libraries = useLibraries()
  if (scope.isError) return <ErrorPanel error={scope.error} title="Couldn't load what detection reads" onRetry={() => void scope.refetch()} />
  if (!scope.data) return <p className="drawer-note" role="status">Loading…</p>
  if (scope.data.libraries.length === 0) return <p className="drawer-note">No shows or movies library yet.</p>
  const nameOf = (id: string) => libraries.data?.items.find((l) => l.id === id)?.name ?? 'Library'
  return (
    <ul className="seg-libraries" aria-label="Libraries">
      {scope.data.libraries.map((lib) => <LibraryScope key={lib.library_id} lib={lib} name={nameOf(lib.library_id)} />)}
    </ul>
  )
}

function LibraryScope({ lib, name }: { lib: SegmentLibraryScope; name: string }) {
  const set = useSetLibraryScope()
  const showError = useErrorToast()
  const [budget, setBudget] = useState(budgetText(lib.budget_bytes))
  const [error, setError] = useState<string>()
  // A new value from the server replaces the field.
  const [seen, setSeen] = useState(lib.budget_bytes)
  if (seen !== lib.budget_bytes) { setSeen(lib.budget_bytes); setBudget(budgetText(lib.budget_bytes)) }

  const save = (mode: SegmentLibraryScope['mode'], budget_bytes: number | null) => {
    setError(undefined)
    set.mutate({ libraryId: lib.library_id, mode, budget_bytes }, {
      onError: (err) => {
        if (err instanceof ApiError && err.code === 'invalid_segments') setError(err.message)
        else showError(err, "Couldn't change what detection reads")
      },
    })
  }
  const commitBudget = () => {
    const bytes = budgetBytes(budget)
    if (bytes === undefined) { setError('Enter a number of GB above 0, or leave the field empty for no limit.'); return }
    if (bytes === lib.budget_bytes) { setError(undefined); return }
    save(lib.mode, bytes)
  }
  const errorId = `seg-budget-${lib.library_id}`
  return (
    <li className="seg-library">
      <div className="seg-library-name">
        <b>{name}</b>
        <span className="seg-muted">{lib.kind === 'shows' ? 'Shows' : 'Movies, with a credits model only'}</span>
      </div>
      <Segmented
        label={`${name}: files that detection reads`}
        options={['off', 'new', 'all']}
        labels={MODE_LABEL}
        value={lib.mode}
        disabled={set.isPending}
        onChange={(mode) => save(mode as SegmentLibraryScope['mode'], lib.budget_bytes)}
      />
      <span className="seg-budget">
        <span aria-hidden="true">Daily budget</span>
        <TextInput
          aria-label={`${name}: daily budget in GB`}
          aria-invalid={error ? true : undefined}
          aria-describedby={error ? errorId : undefined}
          inputMode="decimal"
          placeholder="No limit"
          value={budget}
          onChange={(e) => setBudget(e.target.value)}
          onBlur={commitBudget}
          onKeyDown={(e) => { if (isCommitEnter(e)) e.currentTarget.blur() }}
        />
        <span>GB</span>
      </span>
      <span className="seg-muted seg-read">Read today: {formatBytes(lib.read_today_bytes)}</span>
      {error && <span className="form-error" id={errorId} role="alert">{error}</span>}
    </li>
  )
}
