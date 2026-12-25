import { useEffect, useLayoutEffect, useMemo, useState, type RefObject } from 'react'
import { useQuery } from '@tanstack/react-query'
import { getConfig, imageWidthFor, posterSrc } from '@kow/shared'
import { episodeQuery, filesQuery, seriesQuery, titleQuery } from '../../queries/titles'
import { isStreamSubtitle, streamTrackIndex } from '../subtitles/streamTrack'
import { episodeLine } from '../upNext'
import { CONTROLS_SCALE } from './constants'

/** How much a picture of this size enlarges its controls (CONTROLS_SCALE). */
export const controlsScale = (width: number, height: number) => {
  const { width: w, height: h, max } = CONTROLS_SCALE
  return Math.min(max, Math.max(1, Math.min(width / w, height / h)))
}

/** Sets the controls' size. `--pl-zoom` keeps them the same physical size when the browser zoom changes: it is the pixel
    density the page opened with over the density now, and the controls' CSS `zoom` cancels the difference. A page that
    was already zoomed on arrival counts as its own 100%, since the browser does not say what zoom is. `--pl-window` is
    `controlsScale` of the player's box: the window, or the `stage` while the player is docked on it. The box is in the
    pixels of that 100%, so a browser zoom does not change it either. PlayerHost.css applies `--pl-window` in the full
    player and on the stage, not in the corner. */
export function useZoomCompensation(root: RefObject<HTMLDivElement | null>, stage: HTMLElement | null) {
  const [base] = useState(() => window.devicePixelRatio)
  useLayoutEffect(() => {
    const set = () => {
      const zoom = base / window.devicePixelRatio
      const box = stage?.getBoundingClientRect() ?? { width: window.innerWidth, height: window.innerHeight }
      root.current?.style.setProperty('--pl-zoom', String(zoom))
      root.current?.style.setProperty('--pl-window', String(controlsScale(box.width / zoom, box.height / zoom)))
    }
    set()
    window.addEventListener('resize', set)
    const observer = stage && typeof ResizeObserver !== 'undefined' ? new ResizeObserver(set) : undefined
    if (stage) observer?.observe(stage)
    return () => { window.removeEventListener('resize', set); observer?.disconnect() }
  }, [root, stage, base])
}

/** Whether the browser knows a screen to send this video to, and the call that opens its picker: the Remote Playback API
    (Chrome, Edge) or AirPlay (Safari). Nothing is shown until a screen is found. */
export function useCast(video: RefObject<HTMLVideoElement | null>) {
  const [can, setCan] = useState(false)
  const [wireless, setWireless] = useState(false)
  useEffect(() => {
    const el = video.current
    if (!el) return
    const apple = 'webkitShowPlaybackTargetPicker' in el
    const onApple = (e: Event) => setCan((e as Event & { availability?: string }).availability === 'available')
    const onWireless = () => setWireless(!!(el as HTMLVideoElement & { webkitCurrentPlaybackTargetIsWireless?: boolean }).webkitCurrentPlaybackTargetIsWireless)
    // Safari has both APIs and reports AirPlay screens through its own; the Remote Playback callback there can say
    // "none" after AirPlay said "available" and hide the button, so Safari listens to AirPlay alone.
    if (apple) {
      el.addEventListener('webkitplaybacktargetavailabilitychanged', onApple)
      el.addEventListener('webkitcurrentplaybacktargetiswirelesschanged', onWireless)
    }
    let id: number | undefined
    if (!apple) el.remote?.watchAvailability(setCan).then((n) => { id = n }).catch(() => {})
    return () => {
      if (apple) {
        el.removeEventListener('webkitplaybacktargetavailabilitychanged', onApple)
        el.removeEventListener('webkitcurrentplaybacktargetiswirelesschanged', onWireless)
      }
      if (id !== undefined) void el.remote?.cancelWatchAvailability(id).catch(() => {})
    }
  }, [video])
  const open = () => {
    const el = video.current as (HTMLVideoElement & { webkitShowPlaybackTargetPicker?: () => void }) | null
    if (!el) return
    if (el.webkitShowPlaybackTargetPicker) el.webkitShowPlaybackTargetPicker()
    else void el.remote?.prompt().catch(() => {})
  }
  // Safari's AirPlay picker: the button then says AirPlay.
  const airplay = typeof HTMLVideoElement !== 'undefined' && 'webkitShowPlaybackTargetPicker' in HTMLVideoElement.prototype
  return { can, open, wireless, airplay }
}

/** While the page's own subtitle layers are not on the screen, the stream's own subtitle rendition shows instead: on an
    AirPlay screen, and in Safari's own full-screen player on an iPhone (it has no element Fullscreen API). The stream lists
    every text track the server serves, so the one that matches the viewer's pick (`active`, a file track number; 0 for
    none) goes to `showing` and the rest to `disabled`. A new pick only changes which one shows; the stream is not reloaded.
    Everything goes back to `disabled` when the picture returns. Picture tracks need no help: they are burned into the
    stream whenever they are picked (vod burns in only image subtitles, never text), and are never among `text`. */
export function useStreamSubtitles(video: RefObject<HTMLVideoElement | null>, away: boolean, text: readonly { number: number; language?: string }[], active: number) {
  useEffect(() => {
    const el = video.current
    if (!el || !away) return
    const tracks = el.textTracks
    const show = () => {
      const list = Array.from(tracks)
      const at = streamTrackIndex(list, text, active)
      list.forEach((t, i) => { if (isStreamSubtitle(t)) t.mode = i === at ? 'showing' : 'disabled' })
    }
    show()
    tracks.addEventListener('addtrack', show)
    return () => {
      tracks.removeEventListener('addtrack', show)
      for (const t of Array.from(tracks)) if (isStreamSubtitle(t)) t.mode = 'disabled'
    }
  }, [video, away, text, active])
}

/** True while the video is in Safari's own full-screen player (iPhone: `webkitEnterFullscreen`). */
export function useNativeFullscreen(video: RefObject<HTMLVideoElement | null>): boolean {
  const [on, setOn] = useState(false)
  useEffect(() => {
    const el = video.current
    if (!el) return
    const begin = () => setOn(true)
    const end = () => setOn(false)
    el.addEventListener('webkitbeginfullscreen', begin)
    el.addEventListener('webkitendfullscreen', end)
    return () => { el.removeEventListener('webkitbeginfullscreen', begin); el.removeEventListener('webkitendfullscreen', end) }
  }, [video])
  return on
}

/** Full screen: the element Fullscreen API on the player (desktop, iPad, Android, with kow's controls), else Safari's
    own video player on an iPhone, which has no element Fullscreen API. Decided by the APIs, not the browser's name. */
export function enterFullscreen(root: HTMLElement | null, video: HTMLVideoElement | null): void {
  if (document.fullscreenEnabled && root && typeof root.requestFullscreen === 'function') { void root.requestFullscreen().catch(() => {}); return }
  const v = video as (HTMLVideoElement & { webkitEnterFullscreen?: () => void }) | null
  if (v && typeof v.webkitEnterFullscreen === 'function') v.webkitEnterFullscreen()
}

/** What moss says item `id` is, or null until it has loaded: its name, for an episode the line with its series, and its pictures for the
    system's Now Playing, best first (an episode's still and then its show's backdrop and poster; a film's backdrop and then its
    poster). The queries are the player's own. */
export function useNowPlayingItem(id: string): { title: string; sub: string; art: string[] } | null {
  const files = useQuery(filesQuery(id))
  const kind = files.data?.kind
  const episode = useQuery({ ...episodeQuery(kind === 'episode' ? id : undefined), retry: false })
  const movie = useQuery({ ...titleQuery(id), enabled: kind === 'movie', retry: false })
  const series = useQuery({ ...seriesQuery(episode.data?.series_id), retry: false }).data
  return useMemo(() => {
    const base = getConfig().apiBase
    const width = imageWidthFor(480) // about the widest the system draws it (the AirPlay picker, the lock screen)
    const pics = (urls: (string | undefined)[]) => urls.map((u) => posterSrc(u, base, width)).filter((u): u is string => !!u)
    const e = episode.data
    if (kind === 'episode' && e) {
      const images = `/images/series/${encodeURIComponent(e.series_id)}`
      const season = series?.seasons.find((s) => s.id === e.season_id)?.number
      return { title: e.title || `Episode ${e.number}`, sub: series && season !== undefined ? episodeLine(series.title, { season_number: season, number: e.number }) : '', art: pics([e.still_url ?? e.thumb_url, `${images}/backdrop`, `${images}/poster`]) }
    }
    const m = movie.data?.kind === 'movie' ? movie.data.movie : undefined
    if (kind === 'movie' && m) return { title: m.title, sub: '', art: pics([m.backdrop_url, m.poster_url]) }
    return null
  }, [kind, episode.data, movie.data, series])
}

/** Names what plays to the system: the media session (lock screen, media keys, Now Playing, the AirPlay picker) and the
    page's title. Safari puts these on an AirPlay screen; without them it shows the app's name. `art` is the pictures of
    what plays, best first (an episode's still, a film's backdrop): without them the AirPlay picker shows the site's icon.
    The page's title comes back when the player closes. */
export function useNowPlaying(title: string, sub: string, art: string[] = []) {
  useEffect(() => {
    if (!title) return
    const before = document.title
    document.title = sub ? `${title} · ${sub}` : title
    return () => { document.title = before }
  }, [title, sub])
  const artKey = art.join('\n')
  useEffect(() => {
    if (!title) return
    const session = 'mediaSession' in navigator && typeof MediaMetadata !== 'undefined' ? navigator.mediaSession : undefined
    if (!session) return
    const artwork = artKey ? artKey.split('\n').map((src) => ({ src })) : []
    session.metadata = new MediaMetadata({ title, artist: sub, artwork })
    return () => { session.metadata = null }
  }, [title, sub, artKey])
}
