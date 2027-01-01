import { useState } from 'react'
import { ConfirmDialog, DownloadIcon, ErrorPanel, ResetIcon, SkeletonBar, Surface, UploadIcon, useErrorToast, useToast } from '@kow/shared'
import { useQualities, useResetQualityLimits } from '../../api/queries/qualities'
import { ExportDialog, ImportDialog } from '../../components/RuleTransfer'
import { SizeRow } from '../../components/SizeRow'
import { Tip, Toolbar, ToolDivider, ToolGroup } from '../../components/Toolbar'

/** The quality definitions: the title and the size limits of every quality, one row each. */
export function QualityPanel() {
  const toast = useToast()
  const showError = useErrorToast()
  const qualitiesQ = useQualities()
  const reset = useResetQualityLimits()
  const [resettingAll, setResettingAll] = useState(false)
  const [transfer, setTransfer] = useState<'import' | 'export'>()
  const qualities = qualitiesQ.data?.items ?? []
  const customized = qualities.filter((q) => q.customized)
  const resetAll = async () => {
    try {
      for (const quality of customized) await reset.mutateAsync(quality.key)
      toast('Reset every size to its default.')
    } catch (err) {
      showError(err, "Couldn't reset every size")
    }
    setResettingAll(false)
  }

  if (qualitiesQ.isError && !qualitiesQ.data) return <ErrorPanel error={qualitiesQ.error} title="Couldn't load the qualities" onRetry={() => void qualitiesQ.refetch()} />
  return (
    <>
      <Toolbar label="Quality Actions" lead={<span className="count">{qualitiesQ.isPending ? '' : `${qualities.length} qualities${customized.length ? ` · ${customized.length} changed` : ''}`}</span>}>
        <ToolGroup>
          <button type="button" className="icon-btn" aria-label="Import" onClick={() => setTransfer('import')}>
            <UploadIcon />
            <Tip>Import</Tip>
          </button>
          <button type="button" className="icon-btn" aria-label="Export" onClick={() => setTransfer('export')}>
            <DownloadIcon />
            <Tip>Export</Tip>
          </button>
        </ToolGroup>
        <ToolDivider />
        <ToolGroup>
          <button type="button" className="icon-btn" aria-label="Reset All" disabled={customized.length === 0} onClick={() => setResettingAll(true)}>
            <ResetIcon />
            <Tip end>{customized.length === 0 ? 'Every Size Is the Default' : 'Reset All Sizes'}</Tip>
          </button>
        </ToolGroup>
      </Toolbar>
      <Surface variant="panel" className="acq-sizes-panel">
        <div className="size-head" aria-hidden="true">
          <span>Quality and Title</span>
          <span>Size per Minute of Runtime</span>
          <span>Minimum</span>
          <span>Preferred</span>
          <span>Maximum</span>
          <span />
        </div>
        <ul className="acq-sizes" aria-label={qualitiesQ.isPending ? 'Loading' : 'File Size Limits'}>
          {qualitiesQ.isPending
            ? [0, 1, 2, 3].map((row) => <li key={row} className="size-row"><SkeletonBar width="60%" /></li>)
            : qualities.toReversed().map((quality) => <SizeRow key={quality.key} quality={quality} onSaved={toast} />)}
        </ul>
      </Surface>
      <p className="acq-sizes-help">Each limit is for one minute. kownip multiplies it by the runtime of the movie or episode.</p>
      <p className="acq-sizes-help">A title is the name of the quality in file names, for the {'{Quality Title}'} and {'{Quality Full}'} tokens.</p>

      {transfer === 'export' && <ExportDialog kind="quality-definitions" name="quality definitions" onClose={() => setTransfer(undefined)} onCopied={toast} />}
      {transfer === 'import' && <ImportDialog kind="quality-definitions" onClose={() => setTransfer(undefined)} onSaved={(message) => { setTransfer(undefined); toast(message) }} />}
      {resettingAll && (
        <ConfirmDialog
          tone="danger"
          layer="page"
          title="Reset every size?"
          confirmLabel="Reset All"
          pendingLabel="Resetting…"
          pending={reset.isPending}
          onConfirm={() => void resetAll()}
          onCancel={() => setResettingAll(false)}
        >
          <p>Every size you changed goes back to its default. This cannot be undone.</p>
        </ConfirmDialog>
      )}
    </>
  )
}
