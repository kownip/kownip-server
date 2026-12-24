import { ErrorPanel, Surface } from '@kow/shared'
import { useImageUsage } from '../api/queries/settings'
import { formatBytes } from '../../bytes'

/** What the full-size episode stills use on disk, above the settings that decide how many are kept. */
export function StillsUsage() {
  const q = useImageUsage()
  if (q.isError && !q.data) return <ErrorPanel error={q.error} title="Couldn't read the space the stills use" onRetry={() => void q.refetch()} />
  const stills = q.data?.kinds.find((k) => k.kind === 'still')
  let text = 'Checking the space the stills use…'
  if (q.data) {
    if (!stills || stills.files === 0) text = 'No full-size episode stills are stored.'
    else {
      const files = `${stills.files.toLocaleString('en-US')} ${stills.files === 1 ? 'file' : 'files'}`
      text = stills.bytes > 0
        ? `Full-size episode stills use ${formatBytes(stills.bytes)} in ${files}.`
        : `${files} of full-size episode stills are stored. Their size was not recorded when they were saved.`
    }
  }
  return (
    <Surface variant="panel" className="set-usage" aria-label="Space used by episode stills">
      <p role="status">{text}</p>
    </Surface>
  )
}
