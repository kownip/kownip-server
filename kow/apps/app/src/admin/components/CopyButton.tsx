import { CloneIcon, CheckIcon, copyText, useBrief } from '@kow/shared'

/** Copies `value` to the clipboard. The icon form (`icon`) is for a table cell or a tight row; the other is a labelled button. */
export function CopyButton({ value, label, icon = false }: { value: string; label: string; icon?: boolean }) {
  const [done, setDone] = useBrief<true>(1500)
  const copy = async (event: { stopPropagation: () => void }) => {
    event.stopPropagation()
    setDone((await copyText(value)) || undefined)
  }
  if (icon) {
    return (
      <button type="button" className="icon-btn copy-btn" aria-label={label} title={done ? 'Copied' : label} onClick={(e) => void copy(e)}>
        {done ? <CheckIcon /> : <CloneIcon />}
      </button>
    )
  }
  return (
    <button type="button" className="btn copy-btn-text" aria-label={label} onClick={(e) => void copy(e)}>
      {done ? 'Copied' : 'Copy'}
    </button>
  )
}
