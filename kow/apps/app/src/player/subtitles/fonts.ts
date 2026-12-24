/** The fonts a Matroska file carries, for libass. vod serves each attachment at `attachment-<N>` (0-based) beside the
    subtitle and the manifest: ask for the next number until the server says there is none. (`subtitle.segments.fonts` of a
    start lists the fonts too; kow does not read it yet.) */

const MAX_ATTACHMENTS = 64

/** Whether the bytes open like a font file: TrueType, OpenType, a collection, or WOFF. The attachments' own media types are
    not trusted (a file may leave it empty, and an image or a text file can be an attachment too). */
function isFont(b: Uint8Array): boolean {
  if (b.length < 4) return false
  const tag = String.fromCharCode(b[0]!, b[1]!, b[2]!, b[3]!)
  return tag === 'OTTO' || tag === 'true' || tag === 'ttcf' || tag === 'wOFF' || tag === '\u0000\u0001\u0000\u0000'
}

/** How many attachments are fetched at once: they share the connection with the video, which comes first. */
export const FONT_FETCHES = 2

/** Fetch the fonts in `base` (the signed folder the subtitle sits in, no trailing slash) and hand each to `onFont` as it
    arrives, in no set order. At most `limit` requests run at once; the next number is asked for as one ends, until the server
    says an attachment is not there (or a request fails), so the search asks for at most `limit - 1` numbers past the last
    attachment. A failed request ends the search with what was found, so a flaky network costs a font, never the subtitles.
    Settles when every request has. */
export async function streamAttachmentFonts(
  base: string,
  signal: AbortSignal,
  onFont: (font: Uint8Array) => void,
  limit = FONT_FETCHES,
): Promise<void> {
  // The first number known not to be there: no request at or past it is started.
  let end = MAX_ATTACHMENTS
  let next = 0
  const fetchOne = async (n: number): Promise<void> => {
    try {
      const res = await fetch(`${base}/attachment-${n}`, { signal })
      // A server that answers every path with its page (a dev server) has no attachment here either.
      if (!res.ok || res.headers.get('content-type')?.startsWith('text/html')) { end = Math.min(end, n); return }
      const bytes = new Uint8Array(await res.arrayBuffer())
      if (isFont(bytes) && !signal.aborted) onFont(bytes)
    } catch {
      end = Math.min(end, n)
    }
  }
  const worker = async () => {
    while (next < end && !signal.aborted) await fetchOne(next++)
  }
  await Promise.all(Array.from({ length: Math.max(1, limit) }, worker))
}

/** The folder of a URL: everything before the last slash of its path, without the query. */
export function folderOf(url: string): string {
  const u = new URL(url, document.baseURI)
  u.search = ''
  u.hash = ''
  return u.href.slice(0, u.href.lastIndexOf('/'))
}
