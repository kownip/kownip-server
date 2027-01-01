import { useState } from 'react'
import { downloadText, getJobReport, reportFileName, useErrorToast } from '@kow/shared'
import { Link } from '../router'

/** "Download job report" and "View in Logs" for one job: the server's report (job facts, its stored log, the server
    log rows of the job) as a text file, and the Logs page filtered to the job. */
export function JobReportActions({ jobId }: { jobId: string }) {
  const showError = useErrorToast()
  const [busy, setBusy] = useState(false)
  return (
    <div className="job-report-actions">
      <button
        type="button"
        className="btn"
        disabled={busy}
        onClick={() => {
          setBusy(true)
          getJobReport(jobId).then(
            (report) => { setBusy(false); downloadText(reportFileName(jobId), report.text) },
            (err: unknown) => { setBusy(false); showError(err, "Couldn't build the job report") },
          )
        }}
      >
        {busy ? 'Building the Report…' : 'Download Job Report'}
      </button>
      <Link className="btn" to={`/logs?job=${encodeURIComponent(jobId)}`}>View in Logs</Link>
    </div>
  )
}
