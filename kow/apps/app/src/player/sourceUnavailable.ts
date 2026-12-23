import { ApiError } from '@kow/shared'

/** What the player is playing, for the words of a message. Unknown: "file". */
export type ItemKind = 'movie' | 'episode' | undefined

const nounOf = (kind: ItemKind) => (kind === 'episode' ? 'episode' : kind === 'movie' ? 'movie' : 'file')

/** The text for moss's 503 `source_unavailable` by `details.reason`. An unknown reason shows moss's own message.
    The player does not retry this answer by itself: the source stays away until someone acts (unlike `preparing`).
    `onDemandOff`: the server has no acquisition, so no engine streams the file. */
export function sourceUnavailableText(err: ApiError, kind: ItemKind, onDemandOff = false): string {
  const reason = (err.details as { reason?: unknown } | undefined)?.reason
  const noun = nounOf(kind)
  if (onDemandOff) return `This ${noun} streams on demand, which is turned off on this server.`
  switch (reason) {
    case 'provider_removed':
      return `This ${noun} streams from a Usenet provider that's no longer set up. An admin can add it back under Clients in Download, or download it again.`
    case 'torrent_removed':
      return `This ${noun} streamed from a torrent that's no longer in kownip's torrent client. Download it again to play it.`
    case 'engine_stopped':
      return `The download engine that streams this ${noun} isn't running. Try again after kownip restarts.`
    case 'provider_unreachable':
      return `The provider for this ${noun} can't be reached right now. Try again in a few minutes.`
    default:
      return err.message
  }
}
