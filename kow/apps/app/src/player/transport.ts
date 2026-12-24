import { createContext } from 'react'

/** Who asked: the viewer (`user`) or the player itself (`auto`, for example the resume after the loading screen). */
export type Origin = 'user' | 'auto'

/** A Watch Party room that drives the player: it moves the element itself, and the viewer's commands go to it first. */
export interface RoomSync {
  /** Gives the room the element to drive; a getter that returns null takes it away. */
  attach(getVideo: () => HTMLVideoElement | null): void
  /** The room lets go of a player that stays open: it gives the element back paused or playing as the room had it, at the
      room's position and at normal speed. Returns whether the picture plays on, or undefined when the room never drove it. */
  release(): boolean | undefined
  /** The room's position now, in seconds, for a stream that is about to load; undefined while the room has none. */
  startsAt(): number | undefined
  userPlay(): Promise<void>
  userPause(): void
  userSeek(seconds: number): void
  /** Moves by `by` seconds, kept inside the video. Returns the new position. */
  userSkip(by: number): number
}

/** The room of this page, or null: the player plays on its own. */
export const SyncContext = createContext<RoomSync | null>(null)
