import { createContext, useContext } from 'react'
import type { ClientMsg, Id, Member, Room, ServerMsg } from './protocol'

type SharePrompt = Extract<ServerMsg, { t: 'share_prompt' }>

export interface WatchParty {
  room: Room | null
  members: Member[]
  /** This page's own id in the room. Use `userId` (`findMe`) to find the person. */
  memberId: Id | null
  /** This user's id in the room. */
  userId: Id | null
  /** How many times moss gave this person's place to another device. A change stops the room's player on this page. */
  takenOver: number
  /** How far this member is off the room, in ms (positive: behind). Null when no prompt is open. */
  drift: number | null
  joinPrompt: Member[] | null
  sharePrompt: SharePrompt | null
  /** Set when the room ended or removed this member. */
  closed: { kind: 'removed' | 'ended'; reason: string } | null
  mutedFallback: boolean
  /** The socket is open. False while it reconnects. */
  connected: boolean
  /** A join error before the welcome: `need_code`, `need_share`, `full`, `refused`, `rate_limited`... The socket stays closed. */
  error: string | null
  /** The last error moss sent inside the room (`no_title`, `no_file`, `not_shareable`...). `n` counts them. */
  problem: { code: string; n: number } | null
  /** Who stopped the video, when someone else cleared the room's title. Null once a title is set again, or for your own stop. */
  stoppedBy: string | null
  /** A user without access waits for the host to share the title. */
  pending: boolean
  cannotSync: boolean
  /** This device's player shows what the room shows (its position, and playing when the room plays). The player keeps
      its loading screen until then. */
  inPlace: boolean
  passOnly: boolean
  send(msg: ClientMsg): void
  answerPrompt(a: 'sync' | 'stay'): void
  dismissJoinPrompt(): void
  dismissSharePrompt(): void
  /** Call inside a tap: retries play and unmutes. */
  userGesture(): void
  reportFailure(reason: string): void
  /** Debug: the room's time, this device's time (ms), and playback rate now. Null with no player or no title. */
  syncSample(): { roomMs: number; localMs: number; rate: number } | null
  /** The moss clock now, in epoch ms (for the deadline of a gate). */
  serverNow(): number
}

export const WatchPartyContext = createContext<WatchParty | null>(null)

/** The room this page is in, or null in solo playback. */
export const useWatchParty = (): WatchParty | null => useContext(WatchPartyContext)
