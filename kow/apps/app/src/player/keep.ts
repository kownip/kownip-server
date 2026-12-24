// What a viewer chose in the player and takes along to the next episode of the series: the subtitles by what they are
// (a track number belongs to one file) and the speed. It lives in the player's session and address, never in the preferences.
import { subtitleChoices, type SubtitleChoice } from '../title/specs'
import type { SubtitlePick } from '../title/picks'
import { languageOf } from './subtitles/streamTrack'

type VideoFile = NonNullable<Parameters<typeof subtitleChoices>[0]>

/** The subtitles the viewer wants: none, or a track of `language` ('' for a track that names none) with its kind. A track
    must have the language and be forced or not, as asked. The other fields only choose between such tracks. */
export type SubtitleWish = { off: true } | {
  language: string
  forced?: boolean
  /** For people who cannot hear the sound. moss has no field for it: the track's title says it. */
  hearing?: boolean
  picture?: boolean
  /** The viewer accepted a track that is burned into the video. Without it no track is picked that needs that. */
  burn?: boolean
  title?: string
}

export interface Keep {
  /** The series it belongs to. Unset for a movie, where it only lasts for a reload. */
  series?: string
  subtitle?: SubtitleWish
  speed?: number
}

const HEARING = /\b(sdh|cc|closed captions?|hearing|hoh)\b/i
const kindOf = (c: SubtitleChoice) => ({ forced: c.forced, hearing: HEARING.test(c.title ?? ''), picture: c.picture, title: c.title?.trim() || undefined })

/** What the viewer wants, as a pick of a track of `file` says it. */
export function wishOf(pick: SubtitlePick, file: VideoFile | undefined): SubtitleWish | undefined {
  if ('off' in pick) return { off: true }
  if ('language' in pick) return { language: pick.language }
  const number = 'burn' in pick ? pick.burn : pick.track
  const c = file && pick.fileId === file.id ? subtitleChoices(file).find((x) => x.number === number) : undefined
  return c && { language: c.language ?? '', ...kindOf(c), burn: 'burn' in pick }
}

/** The track of `file` that the wish asks for, or undefined when it has none: then the usual choice decides. `saved` is the
    track saved for this episode: it wins over another track that fits as well. */
export function pickFor(wish: SubtitleWish, file: VideoFile, saved?: SubtitlePick): SubtitlePick | undefined {
  if ('off' in wish) return { off: true }
  const savedNumber = saved && 'fileId' in saved && saved.fileId === file.id ? ('burn' in saved ? saved.burn : saved.track) : undefined
  const score = (c: SubtitleChoice) => {
    const kind = kindOf(c)
    return [
      c.number === savedNumber,
      (c.language ?? '').toLowerCase() === wish.language.toLowerCase(), // the region too: pt-BR before pt
      !c.burn,
      kind.hearing === !!wish.hearing,
      kind.title === wish.title,
      kind.picture === !!wish.picture,
    ].reduce((sum, hit) => sum * 2 + Number(hit), 0)
  }
  const fits = subtitleChoices(file).filter((c) => languageOf(c.language) === languageOf(wish.language) && c.forced === !!wish.forced && (!c.burn || !!wish.burn))
  const best = fits.reduce<SubtitleChoice | undefined>((a, b) => (!a || score(b) > score(a) ? b : a), undefined)
  return best && (best.burn ? { burn: best.number, fileId: file.id } : { track: best.number, fileId: file.id })
}

/** Writes `keep` in a player address, or removes it when nothing is kept. */
export function writeKeep(q: URLSearchParams, keep: Keep | undefined) {
  if (keep?.subtitle || keep?.speed) q.set('keep', JSON.stringify(keep))
  else q.delete('keep')
}

/** The `keep` of a player address. A person can edit an address, so only what has the right form is read. */
export function readKeep(q: URLSearchParams): Keep | undefined {
  let raw: unknown
  try { raw = JSON.parse(q.get('keep') ?? 'null') } catch { return undefined }
  if (!raw || typeof raw !== 'object') return undefined
  const { series, subtitle, speed } = raw as Record<string, unknown>
  return {
    ...(typeof series === 'string' ? { series } : {}),
    ...(typeof speed === 'number' && speed >= 0.25 && speed <= 4 ? { speed } : {}),
    ...(subtitle && typeof subtitle === 'object' ? { subtitle: readWish(subtitle as Record<string, unknown>) } : {}),
  }
}

function readWish(s: Record<string, unknown>): SubtitleWish | undefined {
  if (s.off === true) return { off: true }
  if (typeof s.language !== 'string') return undefined
  return { language: s.language, forced: s.forced === true, hearing: s.hearing === true, picture: s.picture === true, burn: s.burn === true, ...(typeof s.title === 'string' ? { title: s.title } : {}) }
}
