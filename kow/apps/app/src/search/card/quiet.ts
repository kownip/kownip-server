// The one quiet line under the buttons: what happens next. It says only what is known to be true.
import type { RequestGroup } from '../requests'

/** The one large button: `checking` holds its place unseen; null is none. */
export type Main = 'open' | 'request' | 'more' | 'requested' | 'checking' | null

export function quietLines({ playable, checking, groups, others, noLibrary, asks, needsApproval }: {
  playable: boolean
  checking: boolean
  groups: RequestGroup[]
  /** What other users asked for, in words. */
  others: string | null
  /** Why no library can take the title. */
  noLibrary: string | null
  /** The server takes requests for the title. */
  asks: boolean
  /** Whether a request of this user waits for an administrator; undefined while the server has not said. */
  needsApproval: boolean | undefined
}): string[] {
  const said = (lines: (string | null)[]) => lines.filter((line): line is string => !!line)
  if (playable) return said(['In your library.', ...groups.map((g) => g.text), others])
  // The button says "Requested" already.
  if (groups.length > 0) return said([...groups.map((g) => g.text.replace(/^Requested\. /, '')), others])
  if (checking) return ['Checking your library…']
  if (!asks) return ['Not in your library.']
  const why = noLibrary ?? others
  if (why) return [why]
  if (needsApproval === undefined) return ['Not in your library yet.']
  return [needsApproval ? 'Once an administrator approves it, it joins your library as soon as it is found.' : 'It joins your library as soon as it is found.']
}
