/** One part of a stored report: its heading, the server's remark about it, and the text. */
export interface ReportPart { title: string; note: string; body: string }

/** The parts of a report that moss wrote as Markdown (`Report::text`, crates/admin/src/diagnostics/report.rs): a `## ` heading,
    sometimes a remark, then the text in a fence. A heading inside a fence is text of a user or a log, not a part. A report
    that was cut at its end has no closing fence. A text without parts is one part, so nothing is ever hidden. */
export function reportParts(report: string): ReportPart[] {
  const parts: { title: string; note: string[]; body: string[] }[] = []
  let fence = ''
  for (const line of report.split('\n')) {
    const part = parts.at(-1)
    if (fence) {
      if (line === fence) fence = ''
      else part?.body.push(line)
    } else if (line.startsWith('## ')) {
      parts.push({ title: line.slice(3), note: [], body: [] })
    } else if (part) {
      fence = /^(`{3,})text$/.exec(line)?.[1] ?? ''
      if (!fence) part.note.push(line)
    }
  }
  if (parts.length === 0) return [{ title: 'Report', note: '', body: report }]
  return parts.map(({ title, note, body }) => ({ title, note: note.join('\n').trim(), body: body.join('\n') }))
}
