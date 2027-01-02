import { trackNote } from './trackNote'
import { lazy, Suspense, useContext, useEffect, useEffectEvent, useId, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore, type FocusEvent, type KeyboardEvent, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { matchPath, useLocation, useNavigate } from 'react-router'
import { ApiError, type ErrorDescription } from '@kow/shared'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { readStored, writeStored, useStored, AudioIcon, BackIcon, FullscreenIcon, MiniPlayerIcon, MutedIcon, OpenPlayerIcon, PauseIcon, PlayIcon, ResizeIcon, SkipBackIcon, SkipForwardIcon, CloseIcon, ConfirmDialog, DisclosureChevronIcon, ErrorDialog, Preview, WarningIcon, QualityIcon, SettingsIcon, SubtitlesIcon, VolumeIcon, serverInfoQuery, reducedMotion, ToastProvider, HAS_POPOVER, goBack, replaceAddress, topModal, useTopModal } from '@kow/shared'
import { KeyList } from '../help/KeyList'
import { PROFILE, QUALITIES, audioPickFor, fileOfPick, reportPlayback, requestPlayback, saveProgress, stopPlayback, saveSubtitle, saveItemAudio, type AudioPick, type Quality, type SavedPick, type SubtitlePick } from '../title/playback'
import { audioChoices, heightClass, resolution, subtitleChoices, type AudioChoice } from '../title/specs'
import { OpenItemContext, PlayContext, PlayLoadingContext, type PlayFn } from './context'
import { adjacentEpisodes, nextUpOf, targetFromNext, type EpisodeTarget } from './upNext'
import { watchChanged } from '../changed'
import { BurnInPrompt } from './subtitles/BurnInPrompt'
import type { FeedFailure } from './subtitles/feed'
import { MissingNextPrompt, UpNextPrompt } from './UpNextPrompt'
import { PlayerController, type Choice } from './controller/PlayerController'
import { PlayerGlass } from './glass/PlayerGlass'
import type { PlaybackFailure } from './mediaError'
import { PREPARING_TEXT } from './preparing'
import { UNAVAILABLE } from './startFailure'
import { pickFor, readKeep, wishOf, writeKeep, type Keep } from './keep'
import { Subtitles } from './subtitles/Subtitles'
import { ManifestSubtitles } from './subtitles/ManifestSubtitles'
// libpgs loads only when a PGS track is drawn.
const PgsLayer = lazy(() => import('./subtitles/PgsLayer'))
import { nextSpeed } from './time'
import { SKIP_LABELS } from './segments'
import { SyncContext } from './transport'
import { useWatchParty } from '../watch-party/useWatchParty'
import { useWatchPartySession } from '../watch-party/session'
import { WatchPartyWidget } from '../watch-party/WatchPartyWidget'
import { canControl, findMe, isHostLike, sameId } from '../watch-party/roster'
import { PageFarewell, PageSharePrompt, PlayerWatchParty, StageUpNext } from '../watch-party/PlayerWatchParty'
import { useRoomPresence } from '../watch-party/presence'
import { episodeQuery, filesQuery, itemAudioKeys, itemAudioQuery, itemSubtitleKeys, itemSubtitleQuery, progressKeys, seriesEpisodesQuery, seriesProgressKeys, seriesQuery } from '../queries/titles'
import { serverAnswers } from '../queries/playback'
import { DEFAULT_HIDE_CONTROLS, PLAYBACK_DEFAULTS, playbackDocQuery } from '../preferences/playbackDoc'
import { PLAYER_DEBUG_INFO, PLAYER_VOLUME } from '../storageKeys'
import './PlayerHost.css'
import { enterFullscreen, useCast, useNativeFullscreen, useNowPlaying, useNowPlayingItem, useStreamSubtitles, useZoomCompensation } from './host/hooks'
import { CLOSE_MS, FADE_MS, HOLD_MS, LATE_MS, ROOM_HOLD_MAX, SHORTCUTS, SKIP, TALLY_FADE_MS, TALLY_MS, TURN_MS, isTextEntry, playerKeys } from './host/constants'
import { useMiniBox } from './host/useMiniBox'
import { useOverModal } from './host/overModal'
import { useStageBox } from './host/useStageBox'
import { StageContext, type StageSlotInfo } from './stage'
import { usePictureTap } from './host/usePictureTap'
import { Btn, CornerLine, SeekBar } from './host/controls'
import { CastButton, EpisodeNav, MidControls, SideHop, VolumeControl, type Hop } from './host/PlayerControls'
import { DebugInfo } from './host/DebugInfo'
import { PlaybackMenu, type PlaybackMenuHandle, type PlaybackTab } from './host/PlaybackMenu'

/** What is playing. The id is moss's item id; the rest is what the page says about it, and the file and tracks the
    viewer chose there. `keep` is what the viewer chose in the player, here or in an earlier episode. */
interface Session { id: string; title: string; sub: string; start?: number; fileId?: string; audio?: AudioPick; subtitle?: SubtitlePick; keep?: Keep }

interface PlayerProps {
  session: Session
  full: boolean
  /** The box on the page where the player docks (the Watch Party page's screen), or null: then it is the corner card. */
  stage: HTMLElement | null
  /** The person opened this stream. Not set for one the page opened (a reload, a room's next title). */
  asked: boolean
  /** Shrink to the corner card: leave the player page, the picture keeps playing. */
  onMinimize: () => void
  /** End the stream. */
  onStop: () => void
  /** The room's title on its player page: Back and Escape go to the Watch Party page, where the stream goes on in the
      room's screen. Unset for any other stream: Back and Escape end it. */
  onBack?: () => void
  /** Told whether this stream is waiting for its first picture. */
  onLoading: (loading: boolean) => void
  /** The viewer chose a speed or subtitles in the player. */
  onKeep: (keep: Keep) => void
  /** Go to another episode of the series, with what the viewer chose. */
  onStep: (to: { id: string; title: string; sub: string }, keep: Keep) => void
  /** Open the player page again from the corner. */
  onExpand: (atMs: number) => void
}

/** A saved subtitle choice as a pick: off, or its track while its file still has a track of that number and kind (drawn
    by the player, or burned in). */
function savedSubtitleOf(pick: SavedPick, file: Parameters<typeof subtitleChoices>[0]): SubtitlePick | undefined {
  if ('off' in pick) return { off: true }
  if (!file) return undefined
  const choices = subtitleChoices(file)
  if ('track' in pick) return choices.some((c) => !c.burn && c.number === pick.track) ? { track: pick.track, fileId: file.id } : undefined
  return choices.some((c) => c.burn && c.number === pick.burn) ? { burn: pick.burn, fileId: file.id } : undefined
}

/** One stream. Mounted for as long as something is playing, on the player page or in the corner: the video element
    never moves in the tree, so changing mode never reloads it. */
function Player({ session, full, stage, asked, onMinimize, onStop, onBack, onExpand, onLoading, onKeep, onStep }: PlayerProps) {
  const [helpOpen, setHelpOpen] = useState(false)
  const queryClient = useQueryClient()
  const video = useRef<HTMLVideoElement>(null)
  const root = useRef<HTMLDivElement>(null)
  const playbackMenu = useRef<PlaybackMenuHandle>(null)
  const idle = useRef<number>(0)
  // Before the effect that loads the stream, so the stream starts with its name. A player opened by its address has no name until moss
  // says what the item is.
  const item = useNowPlayingItem(session.id)
  const { title, sub } = session.title ? session : { title: item?.title ?? '', sub: session.sub || (item?.sub ?? '') }
  useNowPlaying(title, sub, item?.art)
  const menuUp = useRef(false) // a menu is open: the controls stay, or the button it hangs from would vanish under it
  const cast = useCast(video)
  const roomSync = useContext(SyncContext)
  const watchParty = useWatchParty()
  // The room drives only the player of its own title. Any other title plays on its own: the room's device is away, as when
  // the room's mini player is closed (the driver never attaches to this element).
  // A room the page entered by itself (a reload, a sign-in) drives no player until the person joins (`claim`), except
  // when the page loaded directly on `#/watch/:id` for the room's own title (a reload while watching).
  const roomSession = useWatchPartySession()
  const autoClaim = full && !!watchParty?.room && sameId(watchParty.room.item_id, session.id)
  const driven = !watchParty?.room || (sameId(watchParty.room.item_id, session.id) && (!roomSession.entered?.auto || autoClaim))
  const sync = driven ? roomSync : null
  const [report, setReport] = useState<ErrorDescription | null>(null) // the failure, frozen when the viewer chose Report problem
  // The failure whose technical details are open: a new failure starts with them closed.
  const [detailsFor, setDetailsFor] = useState<PlaybackFailure | null>(null)
  const detailsId = useId()
  const [toast, setToast] = useState<string>()
  // The room whose title this is: its pass opens the title for a member who has no access to the library.
  const partyRoom = driven && watchParty?.room ? roomSession.entered?.id : undefined
  const [controller] = useState(() => new PlayerController({
    startMs: session.start,
    fetch: (choice) => requestPlayback(session.id, choice),
    gone: () => queryClient.fetchQuery({ ...filesQuery(session.id), staleTime: 0 }).then(() => false, (err) => err instanceof ApiError && err.code === 'not_found'),
    kindOf: () => queryClient.fetchQuery(filesQuery(session.id)).then((f) => f.kind, () => undefined),
    onDemandOff: () => queryClient.getQueryData(serverInfoQuery().queryKey)?.acquisition === false,
    notify: setToast,
    report: reportPlayback,
    back: serverAnswers,
    stop: stopPlayback,
    save: (positionMs, durationMs) => { keepPlace(session.id, positionMs, durationMs); void saveProgress(session.id, positionMs, durationMs).then(() => {
      void queryClient.invalidateQueries({ queryKey: progressKeys.item(session.id) })
      void queryClient.invalidateQueries({ queryKey: seriesProgressKeys.all })
      watchChanged(queryClient)
    }).catch(() => {}) },
  }))
  useEffect(() => {
    controller.start(video.current!)
    return () => controller.dispose()
  }, [controller])
  // The room drives the element once it is there, also the element of a player that is already open.
  useEffect(() => (sync ? controller.attachSync(sync) : undefined), [controller, sync])
  const snap = useSyncExternalStore(controller.subscribe, controller.snapshot)
  const { playing, waiting, seeking, started, failed, muted, preparing, stream, activeAudio, subtitle, activeSub } = snap
  const detailsOpen = !!failed && detailsFor === failed
  const canRetry = failed?.retry !== false
  const canReport = full && failed?.report !== false
  // After a reload the player can ask before the room is known. The room's pass can open what was not available without it.
  const askWithPass = useEffectEvent(() => { if (failed?.message === UNAVAILABLE.message) controller.retry() })
  useEffect(() => { if (partyRoom) askWithPass() }, [partyRoom])
  // Who leaves the page of a stream that failed for good, or before its first picture, is done with it: it does not go to the
  // corner. A stream that fails while it is in the corner says so there.
  const left = useEffectEvent(() => { if (failed && !stage && (!started || !canRetry)) onStop() })
  const onPage = useRef(full)
  useLayoutEffect(() => {
    if (onPage.current && !full) left()
    onPage.current = full
  }, [full])
  const { quality, audio: audioPick } = snap.choice
  useRoomPresence(session.id, driven, asked)

  // Outside a Watch Party room an episode that ends offers the next one (in a room, moss runs Up Next).
  const solo = !(driven && watchParty?.room)
  const files = useQuery(filesQuery(session.id))
  const isEpisode = files.data?.kind === 'episode'
  const episodeDetail = useQuery({ ...episodeQuery(isEpisode ? session.id : undefined), retry: false })
  const seriesId = files.data?.seriesId ?? snap.next?.series_id ?? episodeDetail.data?.series_id
  const series = useQuery(seriesQuery(seriesId))
  const seriesEpisodes = useQuery({ ...seriesEpisodesQuery(seriesId), retry: false })
  const adjacent = useMemo(
    () => (seriesEpisodes.data?.items ? adjacentEpisodes(seriesEpisodes.data.items, session.id, series.data?.title) : {}),
    [seriesEpisodes.data, session.id, series.data],
  )
  const prevTarget = adjacent.prev
  const nextTarget = adjacent.next ?? (snap.next ? targetFromNext(snap.next, series.data?.title) : undefined)
  const showEpisodeNav = isEpisode || !!prevTarget || !!nextTarget
  const nextUp = snap.next ? nextUpOf(snap.next, series.data?.title) : undefined
  const saving = !watchParty?.passOnly
  const reportFailure = watchParty?.reportFailure
  useEffect(() => { controller.configure({ saving, reportFailure, upNext: solo, room: partyRoom }) }, [controller, saving, reportFailure, solo, partyRoom])
  const playNext = () => { if (nextUp) step(nextUp) }
  const loading = !started && !failed
  const tellLoading = useEffectEvent(onLoading)
  useEffect(() => { tellLoading(loading); return () => tellLoading(false) }, [loading])
  // Every way into the player page (a click on Play, or opening it from the corner) starts with the loading screen:
  // droplets of water orbit where the play button will be, and once the stream is ready (and they have had a moment) they
  // pour together into a ring on the button's edge and the glass button rises out of it. The picture waits behind the
  // screen and starts when it is gone.
  const [intro, setIntro] = useState(true)
  const [settled, setSettled] = useState(false) // the droplets have orbited their minimum
  // After the loading screen the page is bare: just the play button over the picture, which fades in and starts. Once the
  // picture is really playing the same button turns into Pause in place and the other controls fade in around it: from there
  // the controls are the ordinary ones (shown while the mouse moves, hidden after the idle time). `opening` is true until then.
  const [opening, setOpening] = useState(true)
  const [rollMark, setRollMark] = useState(0)
  const rolling = snap.rolls > rollMark // the picture is moving (the video's own `playing` event) since the screen began
  const [confirmExit, setConfirmExit] = useState(false) // Escape asks before it closes the player
  const [wasFull, setWasFull] = useState(full)
  const [holdOver, setHoldOver] = useState(false) // the room hold (below) ran out
  if (full !== wasFull) { setWasFull(full); if (full) { setIntro(true); setSettled(false); setOpening(true); setRollMark(snap.rolls); setHoldOver(false) } else setConfirmExit(false) }
  // In a Watch Party room the loading screen stays until the picture shows what the room shows: a joiner does not see the
  // warm-up and the seeks that bring it there. After ROOM_HOLD_MAX it ends anyway.
  const roomHold = driven && !!watchParty?.room && !watchParty.inPlace
  useEffect(() => {
    if (!roomHold || !started || !intro || holdOver) return
    const t = window.setTimeout(() => setHoldOver(true), ROOM_HOLD_MAX)
    return () => window.clearTimeout(t)
  }, [roomHold, started, intro, holdOver, full])
  const holding = roomHold && !holdOver
  const pouring = intro && started && settled && !holding
  // Until the picture shows, the controls that need a loaded stream are off. Quality, audio and subtitles stay on: they
  // choose which stream loads.
  const booting = !started || intro
  const bootOff = booting && 'Available when the video has loaded'
  // What the viewer chose in the player, while it is of this series: a room can go on to any title.
  const keep = (files.data ? files.data.seriesId === session.keep?.series : solo) ? session.keep : undefined
  const keepAlso = (more: Partial<Keep>) => onKeep({ ...keep, ...more, series: files.data ? files.data.seriesId : seriesId })
  const speed = (solo && keep?.speed) || 1 // a room plays at normal speed
  useEffect(() => { controller.setRate(speed) }, [controller, speed])
  // ...and leaves the player at it.
  const roomTakesSpeed = !solo && !!keep?.speed
  const forgetSpeed = useEffectEvent(() => keepAlso({ speed: undefined }))
  useEffect(() => { if (roomTakesSpeed) forgetSpeed() }, [roomTakesSpeed])
  const itemFiles = files.data?.files
  // The file whose tracks the menu lists: the file moss plays, from its answer. Before the first answer it is the file
  // that the request names; when the request names none, moss picks, and the menu waits for the answer.
  const listedId = stream?.fileId ?? snap.choice.fileId
  const file = useMemo(() => itemFiles?.find((f) => f.id === listedId), [itemFiles, listedId])
  const choices = subtitleChoices(file)
  // No retry, as for the files: the stream waits for both, and it starts without a saved choice.
  const savedSubtitle = useQuery({ ...itemSubtitleQuery(session.id), retry: false })
  const savedAudio = useQuery({ ...itemAudioQuery(session.id), retry: false })
  const playbackPref = useQuery({ ...playbackDocQuery(), retry: false })
  const skipSeconds = playbackPref.data?.seek_seconds ?? SKIP
  // 0 keeps the controls up.
  const hideMs = (playbackPref.data?.hide_controls_seconds ?? DEFAULT_HIDE_CONTROLS) * 1000
  const skipButtons = playbackPref.data?.skip_buttons ?? PLAYBACK_DEFAULTS.skip_buttons
  const autoplayNext = playbackPref.data?.autoplay_next_episode ?? PLAYBACK_DEFAULTS.autoplay_next_episode
  const rememberVolume = playbackPref.data?.remember_volume ?? PLAYBACK_DEFAULTS.remember_volume
  // Once, when the saved choices, the playback preference and the item's files have loaded, the first stream is asked for.
  const [initial, setInitial] = useState<Partial<Choice>>()
  const [wishWaits, setWishWaits] = useState(false) // moss picks the file, so its answer comes before the track of a kept choice
  if (!initial && !savedSubtitle.isPending && !savedAudio.isPending && !playbackPref.isPending && !files.isPending) {
    const all = itemFiles ?? []
    const fileOf = (id: string | undefined) => all.find((f) => f.id === id)
    // A saved track belongs to the file it was picked on. It applies while that file still has it, and the request then
    // names that file. moss's own pick of a file is not known before its answer.
    const saved = savedSubtitle.data
    const savedSub = saved ? savedSubtitleOf(saved.pick, fileOf(saved.fileId)) : undefined
    const savedAudioTrack = savedAudio.data?.track
    const audioFile = savedAudioTrack ? fileOf(savedAudioTrack.fileId) : undefined
    // The file to ask for: the page's choice, else the file of a saved subtitle track, else the file of a saved audio
    // track (a saved audio track on another file still gives its language), else none: moss picks.
    const named = session.fileId ?? fileOfPick(session.subtitle) ?? fileOfPick(session.audio) ?? fileOfPick(savedSub) ?? fileOfPick(audioPickFor(savedAudio.data, audioFile))
    // Subtitles chosen in the player come first, as the track of this file that is the same. Without one the usual choice decides.
    const wish = keep?.subtitle
    const wishFile = named ? fileOf(named) : all.length === 1 ? all[0] : undefined
    const kept = !wish ? undefined : 'off' in wish ? wish : wishFile && pickFor(wish, wishFile, savedSub)
    if (wish && !kept && !wishFile) setWishWaits(true)
    const fileId = named ?? fileOfPick(kept)
    const subtitle = kept ?? session.subtitle ?? savedSub
    const audio = session.audio ?? audioPickFor(savedAudio.data, fileOf(fileId))
    // A saved cap at or above the file's own height changes nothing in the picture: play the file as it is. When the
    // file is not known yet, that holds only if it holds for every file of the item.
    const pref = playbackPref.data?.quality
    const cap = QUALITIES.find((q) => q.id === pref)?.height
    const heights = (fileId ? [fileOf(fileId)] : all).map((f) => heightClass(f?.tracks.find((t) => t.type === 'video')))
    const asIs = !!cap && heights.length > 0 && heights.every((h) => h !== undefined && cap >= h)
    setInitial({ quality: asIs ? 'auto' : pref, fileId, audio, subtitle })
  }
  // With Remember volume on, the first stream starts at the volume last used on this device.
  const startVolume = useEffectEvent(() => { if (rememberVolume) controller.setVolume(readStored(PLAYER_VOLUME)) })
  useEffect(() => {
    if (!initial) return
    controller.begin(initial)
    startVolume()
  }, [controller, initial])
  const answered = wishWaits && stream ? file : undefined
  const wishAsked = useRef(false)
  const askWish = useEffectEvent((of: NonNullable<typeof file>) => {
    if (wishAsked.current) return
    wishAsked.current = true
    const pick = keep?.subtitle && pickFor(keep.subtitle, of)
    if (pick) controller.setSubtitle(pick)
  })
  useEffect(() => { if (answered) askWish(answered) }, [answered])
  /** A volume the viewer sets. With Remember volume on, this device keeps it for the next title. */
  const setVolume = (level: number) => {
    controller.setVolume(level)
    if (rememberVolume) writeStored(PLAYER_VOLUME, controller.volume)
  }
  // A new Play of this title with a file or tracks (also in the address) is the viewer's pick.
  useEffect(() => {
    const fileId = session.fileId ?? fileOfPick(session.subtitle) ?? fileOfPick(session.audio)
    if (fileId) {
      controller.setFile(fileId, { audio: session.audio, subtitle: session.subtitle })
    } else {
      if (session.subtitle) controller.setSubtitle(session.subtitle)
      if (session.audio) controller.setAudio(session.audio)
    }
  }, [controller, session.fileId, session.audio, session.subtitle])

  // One row per audio track: moss plays the track the viewer picks by its number.
  const audios = audioChoices(file)
  // Until the menu knows which file plays, its audio and subtitle tabs wait.
  const tracksPending = !initial || (!file && !stream && !failed)
  const fits = (codec: string | undefined, allowed: string[]) => !codec || allowed.includes(codec.toLowerCase())
  const videoCodec = file?.tracks.find((t) => t.type === 'video')?.codec
  const audioCodec = file?.tracks.find((t) => t.type === 'audio' && t.number === activeAudio)?.codec
  const videoWhy = stream?.reason === 'quality' ? 'lower quality chosen' : stream?.reason === 'burn_subtitle' ? 'subtitles burned in' : stream?.reason === 'codec_unsupported' && !fits(videoCodec, PROFILE.video_codecs) ? `${videoCodec!.toUpperCase()} isn't supported` : undefined
  const audioWhy = stream?.reason === 'codec_unsupported' && !fits(audioCodec, PROFILE.audio_codecs) ? `${audioCodec!.toUpperCase()} isn't supported` : undefined
  const videoNote = trackNote(stream, 'video', [videoWhy, stream?.lowered && 'lower resolution so the server keeps up'].filter(Boolean).join(', ') || undefined)
  // The first entry leaves the height of a conversion to moss. The next is the file's own picture, named by its resolution
  // ("4K"): moss keeps that height, also when it converts the file. The tag "Original" shows only while the video plays as is. A preset at or above the
  // file's height would change nothing, so it is left out. When moss refused the file as it is, only the presets stay.
  const videoTrack = file?.tracks.find((t) => t.type === 'video')
  const sourceHeight = heightClass(videoTrack)
  const forced = quality !== 'auto' && quality !== 'original'
  const videoAsIs = !forced && stream
    ? (stream.processing?.video ?? stream.mode) === 'remux'
    : fits(videoCodec, PROFILE.video_codecs)
  const presets = QUALITIES.filter((q) => q.height && (snap.noOriginal || !sourceHeight || q.height < sourceHeight))
  const qualities: { id: Quality; label: string; badge?: string }[] = snap.noOriginal ? presets : [
    { id: 'auto', label: 'Automatic' },
    { id: 'original', label: resolution(videoTrack) ?? 'Original', badge: sourceHeight && videoAsIs ? 'Original' : undefined },
    ...presets,
  ]
  const shownQuality = snap.noOriginal && !forced ? qualities[0]?.id : quality
  const audioNote = trackNote(stream, 'audio', audioWhy)
  /** The PGS track that could not be shown, by its URL, while the person has not answered the prompt. */
  const [unshown, setUnshown] = useState<string>()
  const askBurnIn = unshown !== undefined && unshown === subtitle?.segments?.segment_url && snap.phase !== 'upnext' && snap.phase !== 'missing'
  const [debugInfo, setDebugInfo] = useStored(PLAYER_DEBUG_INFO)
  const [up, setUp] = useState(true)
  // A pause brings the controls up, and so does the end of the opening (it held them up): the idle hide starts from there.
  const [seenPlaying, setSeenPlaying] = useState(playing)
  if (playing !== seenPlaying) { setSeenPlaying(playing); if (!playing) setUp(true) }
  const [seenOpening, setSeenOpening] = useState(opening)
  if (opening !== seenOpening) { setSeenOpening(opening); if (!opening) setUp(true) }
  // The room closed under this viewer (the host ended it, or they were removed): say so where they are looking. The
  // picture plays on solo.
  const farewell = useWatchPartySession().farewell
  const [shownFarewell, setShownFarewell] = useState(farewell)
  if (farewell !== shownFarewell) { setShownFarewell(farewell); if (farewell) setToast(farewell) }
  // The last skip. Taps in one direction add up. The icon replays its hop on every tap; the total shows beside the button.
  const [hop, setHop] = useState<Hop>()
  const tally = useRef(0)
  // The volume readout that the volume keys and M raise, and a press on the button a shortcut stands for.
  const [hud, setHud] = useState<{ n: number; level: number; off: boolean; done?: boolean }>()
  const hudTimer = useRef(0)
  const [late, setLate] = useState(false) // a shortcut brought the hidden controls up: its animation waits for them
  const lateTimer = useRef(0)
  const [pings, setPings] = useState<Record<string, number>>({})
  const ping = (id: string) => setPings((p) => ({ ...p, [id]: (p[id] ?? 0) + 1 }))

  // The stream lists every text subtitle track, so a native player that draws the stream's own (an AirPlay screen, Safari's
  // own full-screen player) can show whichever the viewer picks without a new stream. Neither reloads the stream.
  const nativeFull = useNativeFullscreen(video)
  const away = cast.wireless || nativeFull
  const textSubs = useMemo(() => subtitleChoices(file).filter((c) => !c.picture), [file])
  useStreamSubtitles(video, away, textSubs, subtitle ? activeSub : 0)
  useEffect(() => {
    if (!intro || settled) return
    const t = window.setTimeout(() => setSettled(true), TURN_MS)
    return () => window.clearTimeout(t)
  }, [intro, settled, full]) // the player page starts a screen of its own, also while the corner's still runs
  // The ring's pour ends the screen (onTransitionEnd on the full ring); this is the way out when no transition runs
  // (reduced motion) or one is cut short.
  useEffect(() => {
    if (!pouring) return
    const t = window.setTimeout(() => setIntro(false), reducedMotion() ? 0 : CLOSE_MS + 300)
    return () => window.clearTimeout(t)
  }, [pouring])
  // A stream that was already playing (opened from the corner) is held behind the loading screen...
  useEffect(() => { if (intro) controller.hold() }, [intro, controller, sync])
  // ...and once the screen is gone the picture fades in (`--dur-base` on .pl-video) and only then starts.
  useEffect(() => {
    if (intro || !started) return
    const ts: number[] = []
    const later = (fn: () => void, ms: number) => { ts.push(window.setTimeout(fn, reducedMotion() ? 0 : ms)) }
    // Paused when it arrived (or the user paused during the fade): there is nothing to fade out, hand over the controls.
    if (!controller.resumes) later(() => setOpening(false), 0)
    // A Watch Party room that is paused resolves the play without starting the picture: the room decides, so hand over the controls.
    later(() => controller.resume(() => setOpening(false)), FADE_MS)
    return () => ts.forEach((t) => window.clearTimeout(t))
  }, [intro, started, controller, sync])
  // The button turns into Pause only once the picture is really playing, HOLD_MS after the first frame moves.
  useEffect(() => {
    if (!opening || intro || !rolling) return
    const t = window.setTimeout(() => setOpening(false), reducedMotion() ? 0 : HOLD_MS)
    return () => window.clearTimeout(t)
  }, [opening, intro, rolling])

  useEffect(() => {
    if (!toast) return
    const t = window.setTimeout(() => setToast(undefined), 3500)
    return () => window.clearTimeout(t)
  }, [toast])

  const mode = full ? 'full' : stage ? 'stage' : 'mini'
  // The stage shows, hides and wakes its controls as the full player does.
  const large = mode !== 'mini'
  // The open modal dialog that the corner card must stay above, or null.
  const over = useTopModal(mode === 'mini')
  const overControls = useRef<HTMLDivElement>(null)
  const mini = useMiniBox(root, mode === 'mini', over)
  useOverModal(root, overControls, over)
  const [arrived, setArrived] = useState(false) // the card's entrance has run
  if (arrived && mode !== 'mini') setArrived(false)
  useStageBox(root, stage)
  // Full screen belongs to the player page. The app's own Back leaves it, but the browser's Back does not.
  useEffect(() => {
    if (!full && root.current && document.fullscreenElement === root.current) void document.exitFullscreen().catch(() => {})
  }, [full])
  // Entering the player page puts focus on the player, so the keys work without a click first.
  useEffect(() => { if (full) root.current?.focus({ preventScroll: true }) }, [full])
  // Block Safari/iOS pull-to-refresh and viewport rubber-banding (touch swipe and trackpad wheel) while allowing menus/sliders to scroll.
  useEffect(() => {
    if (!full) return
    const el = root.current
    if (!el) return
    const scrollable = '.pm-scroll, .pl-debug-scroll, .wp-glass, .wp-list, .wp-people, .preview-body, .drawer-body, input[type="range"]'
    const block = (e: Event) => {
      const target = e.target as Element | null
      if (target?.closest(scrollable)) return
      e.preventDefault()
    }
    el.addEventListener('touchmove', block, { passive: false })
    el.addEventListener('wheel', block, { passive: false })
    return () => {
      el.removeEventListener('touchmove', block)
      el.removeEventListener('wheel', block)
    }
  }, [full])
  // The panes behind the buttons follow the picture while the controls show (PlayerGlass).
  const shaded = large && up
  useZoomCompensation(root, stage)

  // Mouse, touch and keys keep the controls up and refresh the idle hide timer across loading and opening.
  // A menu reports its first state when it mounts: only a change is the viewer's.
  const menuOpen = (open: boolean) => {
    if (open === menuUp.current) return
    menuUp.current = open
    wake()
  }
  const wake = () => {
    setUp(true)
    window.clearTimeout(idle.current)
    hideLater()
  }
  const hideLater = () => {
    if (hideMs > 0) idle.current = window.setTimeout(() => { if (!menuUp.current) setUp(false) }, hideMs)
  }
  useEffect(() => () => window.clearTimeout(idle.current), [])
  // After the opening, and on each play or pause, the controls stay up for a full idle window before they fade out. A
  // paused picture hides them too, so that the viewer can see the frame.
  useEffect(() => {
    if (opening) return
    window.clearTimeout(idle.current)
    if (hideMs > 0) idle.current = window.setTimeout(() => { if (!menuUp.current) setUp(false) }, hideMs)
  }, [playing, opening, hideMs])

  // Grace period: while the loading screen and the opening play button are still at it, a click or a space cannot pause
  // the picture that has just started (a click before it starts, when the browser held it back, still starts it).
  const locked = intro || (opening && playing)
  // While a seek or a rebuffer shows the ring, the play and skip buttons stay away so they do not sit on it. A click on the picture
  // brings them back (`peek`) until the load ends. A pause then (`pauseLoading`) stays a pause when the load ends.
  const [peek, setPeek] = useState(false)
  const ringing = started && !intro && (seeking || waiting)
  const hush = ringing && !peek
  if (!ringing && peek) setPeek(false)
  const pauseLoading = () => {
    controller.pauseLoading()
    setPeek(true)
  }
  // In a room where only the host controls playback, the play, skip and seek controls are off for everyone else.
  const me = watchParty?.room ? findMe(watchParty) : undefined
  const hostOnly = driven && !!watchParty?.room && !canControl(watchParty.room, me)
  const hostOff = hostOnly && 'Only the host can do this'
  const roomStepOnly = driven && !!watchParty?.room && !isHostLike(watchParty.room, me)
  const roomStepOff = roomStepOnly && 'Only the host can do this'
  /** Another episode of this series starts at its beginning, with the speed and the subtitles that the viewer chose here. A
      choice that is saved for this episode counts too. The preferences and the language of the series are not a choice here. */
  const step = (to: { id: string; title: string; sub: string }) => {
    controller.save()
    const pick = initial?.subtitle
    const chosen = keep?.subtitle ?? (pick && wishOf(pick, itemFiles?.find((f) => f.id === fileOfPick(pick))))
    onStep({ id: to.id, title: to.title, sub: to.sub }, { series: files.data ? files.data.seriesId : seriesId, subtitle: chosen, speed: keep?.speed })
  }
  const stepEpisode = (target: EpisodeTarget | undefined) => {
    if (!target) return
    if (roomStepOff) { setToast(roomStepOff); return }
    if (driven && watchParty?.room) { watchParty.send({ t: 'set_item', item_id: target.id }); return }
    step(target)
  }
  const toggle = () => {
    if (locked) return
    if (hostOff) { setToast(hostOff); return } // a key: the button is off and says the same
    if (ringing && !controller.paused) pauseLoading()
    else controller.toggle()
  }
  const skipLabel = skipButtons && snap.segment && started && !intro && !hostOnly && snap.phase !== 'upnext' ? SKIP_LABELS[snap.segment.kind] : undefined
  const skip = (by: number) => {
    if (booting) return
    if (hostOff) { setToast(hostOff); return }
    pictureTap.cancel()
    controller.skip(by)
    const dir = by < 0 ? -1 : 1
    setHop((h) => ({ dir, n: (h?.n ?? 0) + 1, total: h && !h.done && h.dir === dir ? h.total + Math.abs(by) : Math.abs(by) }))
    window.clearTimeout(tally.current)
    tally.current = window.setTimeout(() => {
      setHop((h) => h && { ...h, done: true })
      tally.current = window.setTimeout(() => setHop(undefined), TALLY_FADE_MS)
    }, TALLY_MS)
  }
  const pictureTap = usePictureTap({
    enabled: large,
    canSeek: !booting && !locked && !hostOnly && !failed,
    up,
    onSingle: (touch, wasUp) => {
      // A mouse click on the picture does not play or pause: the buttons and Space do that.
      if (!touch) { if (hush) setPeek(true); return }
      if (wasUp) { window.clearTimeout(idle.current); setUp(false) } else wake()
    },
    onSeek: (side, wasUp) => {
      skip(side === 'left' ? -skipSeconds : skipSeconds)
      if (wasUp) wake(); else { window.clearTimeout(idle.current); setUp(false) }
    },
  })
  const showHud = (level: number, off: boolean) => {
    setHud((h) => ({ n: (h?.n ?? 0) + 1, level, off }))
    window.clearTimeout(hudTimer.current)
    hudTimer.current = window.setTimeout(() => {
      setHud((h) => h && { ...h, done: true })
      hudTimer.current = window.setTimeout(() => setHud(undefined), TALLY_FADE_MS)
    }, 1200)
  }
  const nudge = (by: number) => { if (booting) return; setVolume(controller.volume + by); if (by > 0 && muted) controller.setMuted(false); showHud(controller.volume, muted && by <= 0) }
  const mute = (fromKey?: boolean) => { if (booting) return; const off = !muted; controller.setMuted(off); ping('mute'); if (fromKey) showHud(controller.volume, off) }
  const fullscreen = () => {
    ping('full')
    if (document.fullscreenElement) void document.exitFullscreen(); else enterFullscreen(root.current, video.current) }
  const openPage = () => onExpand(controller.timeline().time * 1000)
  // The stage's Full screen opens the player page, so that is what shows when full screen ends. Both are in the one click:
  // a browser gives full screen only to a click. The player element stays, so the page opens under the full screen.
  const openPageFullscreen = () => { openPage(); enterFullscreen(root.current, video.current) }
  const stop = () => {
    controller.save()
    if (document.fullscreenElement) void document.exitFullscreen()
    onStop()
  }
  // Leave the player page. The room's title goes on playing on the Watch Party page (no question: nothing stops); a player
  // that failed ends either way.
  const back = () => {
    if (!onBack || failed) return stop()
    if (document.fullscreenElement) void document.exitFullscreen()
    onBack()
  }
  const pickQuality = (q: Quality) => {
    if (q === quality || q === shownQuality) return
    controller.setQuality(q)
  }
  // A track pick names the file that the menu lists: the track numbers are that file's.
  const pickSub = (c: { number: number; language?: string; burn: boolean } | 'off') => {
    if (c !== 'off' && !file) return
    const n = c === 'off' ? 0 : c.number
    const saved: SavedPick = c === 'off' ? { off: true } : c.burn ? { burn: c.number } : { track: c.number }
    const next: SubtitlePick = 'off' in saved || !file ? { off: true } : 'burn' in saved ? { burn: saved.burn, fileId: file.id } : { track: saved.track, fileId: file.id }
    controller.setSubtitle(next, n === activeSub ? undefined : n || undefined)
    keepAlso({ subtitle: wishOf(next, file) })
    void saveSubtitle(session.id, saved, file?.id).then(() => queryClient.invalidateQueries({ queryKey: itemSubtitleKeys.one(session.id) })).catch(() => setToast("Couldn't save subtitle choice"))
  }
  // moss can burn a PGS track that the player cannot show into the video. This is the one place that decides if it does so by
  // itself: never when that converts the video in 4K, which can slow down the whole server. Then the person chooses.
  const burnsIn4k = sourceHeight === 2160 && !forced && !snap.noOriginal
  const burnIn = () => { if (file && activeSub) controller.setSubtitle({ burn: activeSub, fileId: file.id }) }
  const pgsFailed = (why: FeedFailure) => {
    if (why === 'refused' || !file) { setToast("Couldn't load the subtitles"); return }
    if (burnsIn4k) {
      setUnshown(subtitle?.segments?.segment_url)
      if (!full) setToast('The player cannot show these subtitles')
      return
    }
    setToast("Couldn't show the subtitles. They are burned into the video instead")
    burnIn()
  }
  // A pick of the track that plays is saved, and the stream stays (unless another pick is still on its way).
  const pickAudio = (a: AudioChoice) => {
    if (!file) return
    void saveItemAudio(session.id, { track: a.number, fileId: file.id, language: a.language }).then(() => queryClient.invalidateQueries({ queryKey: itemAudioKeys.one(session.id) })).catch(() => setToast("Couldn't save audio choice"))
    const pending = audioPick && 'track' in audioPick && audioPick.track !== activeAudio
    if (a.number !== activeAudio || pending) controller.setAudio({ track: a.number, fileId: file.id })
  }
  const minimize = () => { if (document.fullscreenElement) void document.exitFullscreen(); controller.save(); onMinimize() }

  const key = (e: Pick<globalThis.KeyboardEvent, 'key' | 'ctrlKey' | 'metaKey' | 'altKey' | 'repeat' | 'target' | 'preventDefault'>) => {
    if (helpOpen) {
      if (e.key === '?') { e.preventDefault(); setHelpOpen(false) }
      return
    }
    if (e.ctrlKey || e.metaKey || e.altKey) return
    // A text field (the Watch Party invite search) keeps every key: typing is not a shortcut.
    if (isTextEntry(e.target)) return
    // Space always pauses and plays, whatever has focus; Enter still presses the focused button. (An open menu stops its own
    // keys before they get here, so Space still picks the menu's focused row.)
    if ((e.target as HTMLElement).closest('button') && e.key === 'Enter') return
    if ((e.target as HTMLElement).closest('input') && ['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(e.key)) { wake(); return } // the volume slider takes its own keys
    // A menu button opens on the arrows and closes on Escape: those keys are the menu's, not volume or Stop.
    if ((e.target as HTMLElement).closest('[aria-haspopup]') && (e.key === 'ArrowUp' || e.key === 'ArrowDown' || (e.key === 'Escape' && (e.target as HTMLElement).closest('[aria-expanded="true"]')))) { wake(); return }
    // Controls that are hidden come up first, showing the icon as it is; only then does the shortcut's animation play.
    if (!opening && !up && e.key in SHORTCUTS) {
      setLate(true)
      window.clearTimeout(lateTimer.current)
      lateTimer.current = window.setTimeout(() => setLate(false), LATE_MS)
    }
    const openTab = (tab: PlaybackTab, unavailable?: string) => {
      if (tracksPending) return // the tracks are not known yet
      if (unavailable) { setToast(unavailable); return }
      playbackMenu.current?.openTab(tab)
    }
    const map: Record<string, () => void> = {
      ' ': toggle, k: toggle, j: () => skip(-skipSeconds), l: () => skip(skipSeconds), ArrowLeft: () => skip(-skipSeconds), ArrowRight: () => skip(skipSeconds),
      ArrowUp: () => nudge(0.1), ArrowDown: () => nudge(-0.1),
      m: () => mute(true), f: fullscreen, Escape: () => { if (failed || onBack) back(); else if (!e.repeat) setConfirmExit(true) }, // in browser fullscreen, Esc only leaves fullscreen first
      '?': () => setHelpOpen(true),
      a: () => openTab('audio', audios.length === 0 ? 'No audio tracks for this title' : undefined),
      s: () => openTab('subtitles'),
      v: () => playbackMenu.current?.openTab('quality'),
      i: minimize, c: () => { if (booting) return; if (cast.can) cast.open(); else setToast('AirPlay / Cast is unavailable') },
      P: () => stepEpisode(prevTarget), N: () => stepEpisode(nextTarget),
    }
    const act = map[e.key]
    if (act) { e.preventDefault(); pictureTap.cancel(); act() }
    wake()
  }

  // A control that has the focus and goes away (Retry, Skip Intro, a button that turns off) leaves the focus on the page's body,
  // where the player hears no key. The full player is all there is on the page then: it takes the key, and the focus.
  const lostKey = useEffectEvent((e: globalThis.KeyboardEvent) => {
    if (e.target !== document.body || e.defaultPrevented || topModal()) return
    root.current?.focus({ preventScroll: true })
    key(e)
  })
  useEffect(() => {
    if (!full) return
    const listen = (e: globalThis.KeyboardEvent) => lostKey(e)
    document.addEventListener('keydown', listen)
    return () => document.removeEventListener('keydown', listen)
  }, [full])

  // The stage is a part of a page, so it takes no shortcuts: a key on one of its controls only keeps the controls up.
  const onKeyDown = full ? key : stage ? wake : undefined
  // Focus on a control shows the controls. Focus on the player itself is a click on the picture, which decides for itself.
  const onFocus = (e: FocusEvent) => { if (e.target !== e.currentTarget) wake() }

  // A button presses on the key's release; Space was already spent on pausing, so it must not press the focused button too.
  const spaceUp = (e: KeyboardEvent) => { if (e.key === ' ' && !isTextEntry(e.target) && !(e.target as HTMLElement).closest('[role="menu"], [role="dialog"], dialog')) e.preventDefault() }

  // The controls that the player page and the stage share.
  const showPause = playing && !opening
  const midEl = <MidControls disabled={hostOff} pause={showPause} seconds={skipSeconds} hop={hop} onToggle={toggle} onSkip={skip} />
  const sideHopEl = hop && !shaded && <SideHop hop={hop} />
  const castEl = <CastButton cast={cast} disabled={bootOff} />
  const volumeEl = <VolumeControl muted={muted} volume={snap.volume} disabled={bootOff} ping={pings.mute ?? 0} onMute={() => mute()}
    onVolume={(x) => { setVolume(x); if (x > 0 && muted) controller.setMuted(false) }} />
  const episodeNavEl = showEpisodeNav && <EpisodeNav prev={prevTarget} next={nextTarget} disabled={roomStepOff} onStep={stepEpisode} />
  // The menu of quality, audio and subtitles.
  const playbackMenuEl = (
    <PlaybackMenu
      ref={playbackMenu}
      container={root}
      onOpenChange={menuOpen}
      categories={[
        {
          id: 'quality',
          label: 'Video Quality',
          icon: <QualityIcon />,
          options: qualities.map((q) => ({ key: q.id ?? q.label, label: q.label, badge: q.badge, checked: q.id === shownQuality, onSelect: () => pickQuality(q.id) })),
          footer: videoNote,
        },
        {
          id: 'audio',
          label: 'Audio',
          icon: <AudioIcon />,
          // One track still opens the tab, so that its language and codec show.
          disabled: tracksPending || audios.length === 0,
          unavailableNote: tracksPending ? 'Loading Audio Tracks' : audios.length === 0 ? 'No audio tracks for this title' : undefined,
          options: audios.map((a) => ({ key: String(a.number), label: a.name, badge: a.badge, checked: a.number === activeAudio, onSelect: () => pickAudio(a) })),
          footer: audioNote,
        },
        {
          id: 'subtitles',
          label: 'Subtitles',
          icon: <SubtitlesIcon />,
          disabled: tracksPending,
          unavailableNote: tracksPending ? 'Loading Subtitles' : undefined,
          footer: choices.length === 0 ? 'No subtitles for this title' : undefined,
          options: [
            { key: 'off', label: 'Off', checked: activeSub === 0, onSelect: () => pickSub('off') },
            ...choices.map((c) => ({ key: String(c.number), label: c.burn ? `${c.name} · burned in` : c.name, badge: c.format, checked: activeSub === c.number, onSelect: () => pickSub(c) })),
          ],
        },
        {
          id: 'other',
          label: 'Other Settings',
          icon: <SettingsIcon />,
          switches: [{ key: 'debug', label: 'Debug Info', hint: 'Video specs and player stats', checked: debugInfo, onChange: setDebugInfo }],
        },
      ]}
    />
  )

  // What the styles of the player go by; the card's controls over a dialog take them too.
  const looks = {
    'data-mode': mode, 'data-up': !!failed || up || opening || undefined, 'data-opening': opening || undefined, 'data-locked': locked || undefined, 'data-hush': hush || undefined,
    'data-late': late || undefined, 'data-boot': booting ? '' : undefined, 'data-pour': pouring ? '' : undefined, 'data-failed': failed ? '' : undefined,
  }
  const cornerEl = (
    <div className="pl-corner">
      <div className="pl-corner-top">
        <Btn label={['Medium Window', 'Large Window', 'Small Window'][mini.size]!} onClick={mini.cycle} className="pl-size"><ResizeIcon level={(['small', 'medium', 'large'] as const)[mini.size]} /></Btn>
        <span className="pl-sp" />
        <Btn label="Close" onClick={stop}><CloseIcon /></Btn>
      </div>
      <div className="pl-corner-mid">
        <Btn label={`Back ${skipSeconds} seconds`} onClick={() => skip(-skipSeconds)} className="pl-more"><SkipBackIcon seconds={skipSeconds} /></Btn>
        <Btn label={showPause ? 'Pause' : 'Play'} onClick={toggle} className="pl-play">{showPause ? <PauseIcon /> : <PlayIcon />}</Btn>
        <Btn label={`Forward ${skipSeconds} seconds`} onClick={() => skip(skipSeconds)} className="pl-more"><SkipForwardIcon seconds={skipSeconds} /></Btn>
      </div>
      <div className="pl-corner-title">{title}</div>
      <div className="pl-corner-open"><Btn label="Open Player" onClick={openPage}><OpenPlayerIcon /></Btn></div>
      <CornerLine controller={controller} />
    </div>
  )
  const errorEl = failed && (
    <div className="pl-error" role="alert">
      <div className="pl-error-card">
        <span className="pl-error-mark" aria-hidden="true"><WarningIcon /></span>
        <h2>Can't play this</h2><p>{failed.message}</p>
        <div className="pl-actions">
          {canRetry && <button type="button" className="btn primary" onClick={() => controller.retry()}>Retry</button>}
          <button type="button" className={canRetry ? 'btn' : 'btn primary'} onClick={stop}>Close</button>
        </div>
        {/* The panel opens above the links, so they stay the last line. */}
        {detailsOpen && <pre className="pl-error-details" id={detailsId}>{failed.details}</pre>}
        {(failed.details || canReport) && (
          <div className="pl-error-more">
            {failed.details && (
              <button type="button" className="pl-error-link" aria-expanded={detailsOpen} aria-controls={detailsId} onClick={() => setDetailsFor(detailsOpen ? null : failed)}>
                Technical Details<DisclosureChevronIcon className="pl-error-chev" />
              </button>
            )}
            {canReport && <button type="button" className="pl-error-link" onClick={() => setReport(playbackError(failed, { id: session.id, title, sub }, controller.diagnostics()))}>Report Problem</button>}
          </div>
        )}
      </div>
    </div>
  )

  return (
    // eslint-disable-next-line jsx-a11y/no-static-element-interactions -- it holds the controls and is not one itself: the handlers wake them, take the shortcuts and drag the corner card
    <div ref={root} className="pl" {...looks} data-arrived={arrived || undefined} popover={over && HAS_POPOVER ? 'manual' : undefined}
      onAnimationEnd={(e) => { if (mode === 'mini' && e.target === e.currentTarget) setArrived(true) }}
      style={mode === 'mini' ? mini.style : undefined} onPointerDown={mode === 'mini' ? mini.start : undefined}
      onPointerMove={large ? (e) => { if (e.pointerType === 'mouse') wake() } : undefined} onFocus={large ? onFocus : undefined} onKeyDown={onKeyDown} onKeyUp={full ? spaceUp : undefined} tabIndex={-1} aria-label="Player">
      {/* eslint-disable-next-line jsx-a11y/media-has-caption -- the page draws the subtitles in its own layer */}
      <video ref={video} className="pl-video" data-press="none" playsInline preload="auto"
        // A speed from outside the page (the phone's own full screen player has a menu for it) is the viewer's choice too.
        onRateChange={(e) => { const r = e.currentTarget.playbackRate; if (solo && r > 0 && r !== speed) keepAlso({ speed: r }) }}
        onPointerDown={large ? pictureTap.onPointerDown : undefined}
        onClick={large ? pictureTap.onClick : () => { if (!mini.moved.current) openPage() }} />

      <ManifestSubtitles video={video} segments={subtitle?.format === 'vtt' ? subtitle.segments : undefined} away={away}
        onFail={() => setToast("Couldn't load the subtitles")} />
      {subtitle?.format === 'ass' && subtitle.segments && !away && (
        <Subtitles key={mode} video={video} segments={subtitle.segments}
          onFallback={() => setToast("Couldn't draw the subtitles in the file's own look")}
          onFail={() => setToast("Couldn't load the subtitles")} />
      )}
      {/* A PGS track is pictures, not text: a native player (AirPlay, Safari's own full screen) has no way to show it. */}
      {subtitle?.format === 'pgs' && subtitle.segments && !away && (
        <Suspense fallback={null}>
          <PgsLayer key={subtitle.segments.segment_url} video={video} segments={subtitle.segments} onFail={pgsFailed} />
        </Suspense>
      )}

      {/* Until the first picture: the title and a status line, so a click is answered at once. After that, only the ring, while it rebuffers or a seek loads. */}
      {!failed && (waiting || seeking || !started || intro) && (
        <div className="pl-load" role="status" aria-label="Loading">
                    <svg className="pl-ring" viewBox="0 0 48 48" aria-hidden="true" data-closing={pouring || undefined}>
            <circle className="pl-ring-track" cx="24" cy="24" r="23" pathLength="100" />
            <circle className="pl-ring-arc" cx="24" cy="24" r="23" pathLength="100"
              onTransitionEnd={(e) => { if (pouring && e.propertyName === 'stroke-dasharray') setIntro(false) }} />
          </svg>
          {full && (intro || !started) && (
            <div className="pl-load-text">
              {(title || sub) && <div className="pl-load-name">{sub && <span>{sub}</span>}{title && <b>{title}</b>}</div>}
              {!started && <p className="pl-load-note">{preparing ? PREPARING_TEXT : snap.phase !== 'idle' ? 'Buffering…' : 'Starting the stream…'}</p>}
              {started && settled && holding && <p className="pl-load-note">Getting in sync with the room…</p>}
            </div>
          )}
        </div>
      )}

      {large && <><div className="pl-fade pl-top" /><div className="pl-fade pl-bottom" /></>}
      <PlayerGlass root={root} over={overControls} overOpen={!!over} video={video} controller={controller} large={large} shaded={shaded} />

      {full ? (
        // The player is beside the pages, outside their providers: the Watch Party panel shows its toasts here.
        <ToastProvider>
          {debugInfo && (
            <DebugInfo
              video={video}
              file={file}
              stream={stream}
              audioNumber={activeAudio}
              videoNote={videoNote}
              audioNote={audioNote}
              onClose={() => setDebugInfo(false)}
            />
          )}

          <div className="pl-head">
            <Btn label="Back" tip onClick={back}><BackIcon /></Btn>
            <div className="pl-name">{title && <b>{title}</b>}{sub && <span>{sub}</span>}</div>
            <WatchPartyWidget variant="player" onOpenChange={menuOpen} />
            {castEl}
          </div>
          {driven && (
            <PlayerWatchParty
              upNextNote={snap.next && sameId(watchParty?.room?.up_next?.item_id, snap.next.id) ? nextUp?.note : undefined}
              upNextTarget={nextTarget && sameId(watchParty?.room?.up_next?.item_id, nextTarget.id) ? nextTarget : undefined}
            />
          )}
          {snap.phase === 'upnext' && nextUp && (
            <UpNextPrompt
              key={nextUp.id}
              next={nextUp}
              target={nextTarget?.id === nextUp.id ? nextTarget : undefined}
              auto={autoplayNext}
              onPlay={playNext}
              onCancel={() => controller.declineNext()}
            />
          )}
          {snap.phase === 'missing' && snap.nextMissing && <MissingNextPrompt episode={snap.nextMissing} onClose={() => controller.declineNext()} />}
          {askBurnIn && (
            <BurnInPrompt onConvert={() => { setUnshown(undefined); burnIn() }} onClose={() => setUnshown(undefined)} />
          )}
          {/* Inside an intro, recap or credits block: one button that jumps to its end. The prompts take its place.
              In a room it shows only to those who may seek, and the room seeks for everyone. */}
          {skipLabel && !askBurnIn && <Btn key={snap.segment!.start_ms} label={skipLabel} className="pl-text pl-skip" onClick={() => controller.skipSegment()}>{skipLabel}</Btn>}

          {hud && (
            <div className="kow-glass kow-glass--toast pl-hud" data-material="toast" data-done={hud.done || undefined} aria-hidden="true">
              <span className="pl-swap" data-icon={hud.off || hud.level === 0 ? 'muted' : 'volume'}><VolumeIcon /><MutedIcon /></span>
              <span className="pl-hud-bar"><i style={{ transform: `scaleX(${hud.off ? 0 : hud.level})` }} /></span>
              <b key={hud.n}>{hud.off ? 0 : Math.round(hud.level * 100)}</b>
            </div>
          )}
          {toast && <div className="kow-glass kow-glass--toast pl-toast" data-material="toast" role="status">{toast}</div>}
          {sideHopEl}

          {midEl}

          <div className="pl-foot">
            <SeekBar controller={controller} disabled={hostOff || bootOff} room={driven} />
            <div className="pl-tools">
              <Btn label="Minimise to a Small Window" onClick={minimize}><MiniPlayerIcon /></Btn>
              {/* In a Watch Party room the room owns the speed (small changes keep the devices in sync). */}
              {!(driven && watchParty?.room) && <Btn label="Playback Speed" disabled={bootOff} onClick={() => keepAlso({ speed: nextSpeed(speed) })} className="pl-text">{speed}×</Btn>}
              {volumeEl}
              <span className="pl-sp" />
              {episodeNavEl}
              {playbackMenuEl}
              <Btn label="Fullscreen" onClick={fullscreen} ping={pings.full ?? 0}><FullscreenIcon /></Btn>
            </div>
          </div>
        </ToastProvider>
      ) : stage ? (
        <>
          <div className="pl-head"><span className="pl-sp" />{castEl}</div>
          {sideHopEl}
          {midEl}
          <div className="pl-foot">
            <SeekBar controller={controller} disabled={hostOff || bootOff} room={driven} />
            <div className="pl-tools">
              {volumeEl}
              <span className="pl-sp" />
              {episodeNavEl}
              {playbackMenuEl}
              <Btn label="Fullscreen" onClick={openPageFullscreen}><FullscreenIcon /></Btn>
              <Btn label="Open Player" onClick={openPage}><OpenPlayerIcon /></Btn>
            </div>
          </div>
          {toast && <div className="kow-glass kow-glass--toast pl-toast" data-material="toast" role="status">{toast}</div>}
          {driven && <StageUpNext />}
        </>
      ) : !over && cornerEl}

      {full && helpOpen && <Preview title="Keyboard Shortcuts" className="pl-keys" container={root} onClose={() => setHelpOpen(false)}><KeyList keys={playerKeys(skipSeconds)} /></Preview>}
      {full && confirmExit && (
        <ConfirmDialog layer="page" focusConfirm title="Close the player?" confirmLabel="Close" onConfirm={stop} onCancel={() => setConfirmExit(false)}>
          <p>Playback will stop.</p>
        </ConfirmDialog>
      )}
      {report && <ErrorDialog error={report} onClose={() => setReport(null)} onDone={setToast} />}
      {!over && errorEl}
      {over && createPortal(
        // eslint-disable-next-line jsx-a11y/no-noninteractive-element-interactions, jsx-a11y/click-events-have-key-events -- the picture's click, as on the video; the keyboard has the Open player button
        <div ref={overControls} className="pl pl-over" data-press="none" popover={HAS_POPOVER ? 'manual' : undefined} role="group" aria-label="Mini Player" {...looks} style={mini.style}
          onClick={(e) => { if (e.target === e.currentTarget && !mini.moved.current) openPage() }}>
          {cornerEl}
          {errorEl}
        </div>,
        over,
      )}
    </div>
  )
}

/** A playback failure as an error the viewer can send to the admin: what failed, the title, and what the player knows. */
function playbackError(failed: PlaybackFailure, session: Pick<Session, 'id' | 'title' | 'sub'>, player: string[]): ErrorDescription {
  return {
    title: "Can't play this",
    message: failed.message,
    kind: failed.requestId ? 'api' : 'unknown',
    ...(failed.requestId ? { requestId: failed.requestId } : {}),
    at: new Date(),
    itemId: session.id,
    context: [`item: ${session.id}`, `title: ${[session.title, session.sub].filter(Boolean).join(' - ') || '(unknown)'}`, ...player],
  }
}

/** The start in the player's address, in ms; undefined when it asks for none. */
function placeOf(q: URLSearchParams): number | undefined {
  const t = Number(q.get('t') || NaN)
  return t >= 0 ? t : undefined
}

/** Keeps `t` in the address of the player page at the place of the stream, so a reload goes on there: moss does not resume
    a place near the start or the end of a title. The address only: the router has nothing to do with it. */
function keepPlace(id: string, positionMs: number, durationMs: number) {
  editAddress(id, (q) => q.set('t', String(positionMs < durationMs ? positionMs : 0))) // at the end a reload starts again
}

/** Changes the address of the player page of `id`, while that page shows. */
function editAddress(id: string, edit: (q: URLSearchParams) => void) {
  const [path, search] = window.location.hash.slice(1).split('?')
  if (matchPath('/watch/:id', path!)?.params.id !== id) return
  const q = new URLSearchParams(search)
  edit(q)
  replaceAddress(`#${path}?${q}`)
}

type Choices = Pick<Session, 'fileId' | 'audio' | 'subtitle' | 'keep'>

/** The file and tracks in the player's address: `file=<id>`, `subtitle=off|track:<n>|burn:<n>`, `audio=track:<n>|lang:<code>`.
    A track is a track of the file in `file`, and without `file` it is left out. `keep` holds the subtitles and the speed
    chosen in the player: such subtitles are newer than the ones in `subtitle`. */
function choicesOf(q: URLSearchParams): Choices {
  const fileId = q.get('file') || undefined
  const sub = /^(track|burn):(\d+)$/.exec(q.get('subtitle') ?? '')
  const audio = /^(track|lang):(.+)$/.exec(q.get('audio') ?? '')
  const n = (m: RegExpExecArray) => Number(m[2])
  const keep = readKeep(q)
  return {
    ...(keep ? { keep } : {}),
    ...(fileId ? { fileId } : {}),
    ...(keep?.subtitle ? {} : q.get('subtitle') === 'off' ? { subtitle: { off: true } as const } : sub && fileId ? { subtitle: sub[1] === 'burn' ? { burn: n(sub), fileId } : { track: n(sub), fileId } } : {}),
    ...(audio?.[1] === 'lang' ? { audio: { language: audio[2]! } } : audio && fileId && /^\d+$/.test(audio[2]!) ? { audio: { track: n(audio), fileId } } : {}),
  }
}

function writeChoices(s: Choices, params: URLSearchParams) {
  const fileId = s.fileId ?? fileOfPick(s.subtitle) ?? fileOfPick(s.audio)
  if (fileId) params.set('file', fileId)
  const sub = s.subtitle
  if (sub && 'off' in sub) params.set('subtitle', 'off')
  else if (sub && 'track' in sub) params.set('subtitle', `track:${sub.track}`)
  else if (sub && 'burn' in sub) params.set('subtitle', `burn:${sub.burn}`)
  const audio = s.audio
  if (audio && 'track' in audio) params.set('audio', `track:${audio.track}`)
  else if (audio) params.set('audio', `lang:${audio.language}`)
  writeKeep(params, s.keep)
}

/** The choices of a Play, when it has any: they replace the session's. */
const choicesIn = (item: Omit<Choices, 'keep'>): Omit<Choices, 'keep'> | undefined =>
  item.fileId || item.audio || item.subtitle ? { fileId: item.fileId, audio: item.audio, subtitle: item.subtitle } : undefined

/** The one player. It sits above the routes, so a stream outlives the page: on `#/watch/:id` it fills the window, and on
    any other page it shrinks into a corner card that keeps playing. Stop (or Back from the player page) ends it.
    `?t=` starts at a position in ms (left out: at the saved place), and `?title=` and `?sub=` say what it is. `usePlay` starts something: with a
    stream already in the corner it swaps that stream and leaves the card where it is. */
export function PlayerProvider({ children }: { children: ReactNode }) {
  const { pathname, search, key: locationKey } = useLocation()
  const navigate = useNavigate()
  const [session, setSession] = useState<Session | null>(null)
  const [stopped, setStopped] = useState<{ key: string } | null>(null) // stopped on a watch route that is still leaving
  const [asked, setAsked] = useState<string | null>(null) // the title the person opened; a title from the address is nobody's
  const [loadingId, setLoadingId] = useState<string | null>(null)
  const [slot, setSlot] = useState<StageSlotInfo | null>(null) // the Watch Party page's screen, while it is open
  const returnTo = useRef('/')
  const watchPending = useRef(false)

  const watch = matchPath('/watch/:id', pathname)
  useEffect(() => {
    watchPending.current = false
    if (!watch) returnTo.current = `${pathname}${search}`
  }, [pathname, search, watch])

  const q = new URLSearchParams(search)
  if (watch?.params.id && watch.params.id !== session?.id && !stopped) {
    setSession({ id: watch.params.id, title: q.get('title') ?? '', sub: q.get('sub') ?? '', start: placeOf(q), ...choicesOf(q) })
  } else if (session && pathname.startsWith('/login')) {
    setSession(null) // signed out
  }
  if (stopped && !watch) setStopped(null)

  // If leaving the player via history(-1) landed on another stacked /watch/* entry, replace straight to the last non-watch page.
  useEffect(() => {
    if (stopped && watch && locationKey !== stopped.key) void navigate(returnTo.current, { replace: true })
  }, [stopped, watch, locationKey, navigate])

  const open = (s: Session) => {
    const params = new URLSearchParams({ ...(s.start === undefined ? {} : { t: String(Math.round(s.start)) }), title: s.title, sub: s.sub })
    writeChoices(s, params)
    // From the player page (the next episode, a room's new title, or a concurrent open before navigation commits)
    // replace the current entry so Back and Esc always leave the player in one step.
    const replace = !!watch || watchPending.current
    watchPending.current = true
    return navigate(`/watch/${encodeURIComponent(s.id)}?${params}`, { replace })
  }
  const watchPartySession = useWatchPartySession()
  const watchParty = useWatchParty()
  // Reloading directly on `#/watch/:id` for the room's active title claims the auto-entered room so this tab stays
  // watching instead of falling back to Idle.
  const watchId = watch?.params.id
  const autoEntered = !!watchPartySession.entered?.auto
  const roomItemId = watchParty?.room?.item_id
  const claimRoom = watchPartySession.claim
  useEffect(() => {
    if (watchId && !stopped && autoEntered && sameId(roomItemId, watchId)) claimRoom()
  }, [watchId, stopped, autoEntered, roomItemId, claimRoom])

  // Each member of a room has their own subtitles: they go along when the room goes on to another episode. The player drops
  // them when the new title is not of the same series. The speed is the room's.
  const play: PlayFn = (item) => {
    const { series, subtitle } = session?.keep ?? {}
    const goesOn = watchParty?.room && sameId(watchParty.room.item_id, item.id) && series && !item.subtitle
    start(item, goesOn ? { series, subtitle } : undefined)
  }
  const start = ({ id, title, sub = '', startMs, onNavigate, page, auto, ...item }: Parameters<PlayFn>[0], keep?: Keep) => {
    setAsked(auto ? null : id)
    const picked = choicesIn(item)
    // Opening the room's title is a join: a room the page entered by itself now drives this player.
    if (watchPartySession.entered?.auto && watchParty?.room && sameId(watchParty.room.item_id, id)) watchPartySession.claim()
    // The same title again: what the viewer chose in the player stays, and picked subtitles replace it.
    const same = session?.id === id ? { ...session, ...picked, keep: picked?.subtitle ? { ...session.keep, subtitle: undefined } : session.keep } : undefined
    const next: Session = { id, title, sub, start: startMs, ...picked, keep: same ? same.keep : keep }
    // The page shows a stage for this title: the stream plays there, without the player page. Every way in docks it (Watch
    // here, Join, the room's next title); only an explicit "Open player" (`page`) goes to the player page.
    if (!page && !watch && slot?.item != null && sameId(slot.item, id)) {
      if (!same) setSession(next)
      else if (picked) setSession(same)
      onNavigate?.()
      return
    }
    // Already showing this title full-screen: keep the active player and history entry as-is.
    if (watch && same) {
      if (picked) setSession(same)
      onNavigate?.()
      return
    }
    // In the corner a different title replaces the stream there; the same one opens the page.
    if (session && !watch && !same) setSession(next)
    else {
      if (same && picked) setSession(same)
      onNavigate?.(); void open(next)
    }
  }

  const leave = () => void goBack(navigate, returnTo.current)
  // The room's title belongs to the room: closing its player page goes to the Watch Party page (in place of the player's history
  // entry, or back to it when the player was opened from there), not to the page it was opened from.
  const roomItem = watchParty?.room ? (watchParty.room.item_id === null ? null : String(watchParty.room.item_id)) : undefined
  const exit = (id: string) => {
    if (roomItem != null && sameId(roomItem, id) && returnTo.current.split('?')[0] !== '/watch-party') void navigate('/watch-party', { replace: true })
    else leave()
  }
  const stop = () => { if (!session) return; setSession(null); setAsked(null); if (watch) { setStopped({ key: locationKey }); exit(session.id) } }
  // Back from the player page of the room's title, in a room this tab takes part in: the Watch Party page, and the stream
  // goes on in its screen. Stopping it there would clear the room's title for everyone.
  const inRoom = !!watchParty?.room && !watchPartySession.entered?.auto
  const backToRoom = !!session && !!watch && inRoom && roomItem != null && sameId(roomItem, session.id)

  // A room that goes idle (its host stopped the video) closes the player of the title it had.
  const lastRoomItem = useRef(roomItem)
  const close = useEffectEvent((id: string) => { if (session?.id === id) stop() })
  useEffect(() => {
    const prev = lastRoomItem.current
    lastRoomItem.current = roomItem
    if (roomItem === null && prev) close(prev)
  }, [roomItem])

  // Another device of this person watches the room now: the room's player here closes, with its stream. WatchPartyBridge
  // tells the person.
  const takenOver = watchParty?.takenOver ?? 0
  const giveUp = useEffectEvent(() => { if (roomItem) close(roomItem); watchPartySession.release() })
  const lastTakenOver = useRef(takenOver)
  useEffect(() => {
    const prev = lastTakenOver.current
    lastTakenOver.current = takenOver
    if (takenOver > prev) giveUp()
  }, [takenOver])

  // The player docks in the page's screen when the stream is of the screen's title.
  const docked = !!session && !watch && !!slot && slot.item !== null && session.id === slot.item ? slot.el : null
  const slotItem = slot?.item ?? null
  const stageApi = useMemo(() => ({ register: setSlot, docked: !!docked, item: slotItem }), [docked, slotItem])
  return (
    <PlayContext.Provider value={play}>
      <OpenItemContext.Provider value={session?.id ?? null}>
        <StageContext.Provider value={stageApi}>
          <PlayLoadingContext.Provider value={loadingId}>{children}</PlayLoadingContext.Provider>
        </StageContext.Provider>
        {session && (
          <Player key={session.id} session={session} full={!!watch} stage={docked} asked={asked === session.id}
            onMinimize={leave}
            onLoading={(on) => setLoadingId(on ? session.id : null)}
            onStop={stop}
            onBack={backToRoom ? () => exit(session.id) : undefined}
            onKeep={(keep) => { setSession((s) => (s?.id === session.id ? { ...s, keep } : s)); editAddress(session.id, (q) => writeKeep(q, keep)) }}
            onStep={(to, keep) => start({ ...to, startMs: 0 }, keep)}
            onExpand={(at) => void open({ ...session, start: at })} />
        )}
        {!watch && <><PageSharePrompt /><PageFarewell /></>}
      </OpenItemContext.Provider>
    </PlayContext.Provider>
  )
}
