import { createContext, useContext } from 'react'
import type { AudioPick, SubtitlePick } from '../title/playback'

/** Start playing something. With a stream already in the corner it swaps that stream and stays in the corner; with
    nothing playing (or the player page open) it opens the player page. `startMs` is where to
    begin: 0 is the beginning, and left out it is the place that moss has saved for the person. While the page shows a
    stage for this title (the Watch Party page's screen), it plays there and the player page does not open, unless `page` asks
    for the player page. `fileId`, `audio` and `subtitle` are the viewer's choices on the page: the file to play and its
    tracks (a track pick names its file). Left out, the player uses the saved choices, and moss picks the file. `auto`: the
    page starts it, not the person (a room's next title): it does not take the person's place from another device. */
export type PlayFn = (item: { id: string; title: string; sub?: string; startMs?: number; fileId?: string; audio?: AudioPick; subtitle?: SubtitlePick; onNavigate?: () => void; page?: boolean; auto?: boolean }) => void

export const PlayContext = createContext<PlayFn>(() => {})

/** The plain play function: opens the player for the item. Only the room's own player (WatchPartyBridge, "Open player")
    uses it directly; pages use `usePlay` from `watch-party/roomPlay`, which sends a host's choice to the room. */
export const useRawPlay = () => useContext(PlayContext)

/** The id of the stream the corner player is still loading (before its first picture), else null. Lets the button
    that started it show the same ring the player shows. */
export const PlayLoadingContext = createContext<string | null>(null)

export const useLoadingId = () => useContext(PlayLoadingContext)

/** The id of the stream that is open (on the player page or in the corner), else null. The room's bridge reads it to
    know if this device already shows the room's player. */
export const OpenItemContext = createContext<string | null>(null)

export const useOpenItem = () => useContext(OpenItemContext)
