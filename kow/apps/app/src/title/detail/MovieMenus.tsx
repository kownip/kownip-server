import { AudioIcon, Menu, MovieIcon, SubtitlesIcon, type MenuEntry } from '@kow/shared'
import { audioPickFor, type SavedAudio } from '../playback'
import { audioChoices, subtitleChoices, videoLabel, type AudioChoice, type SubtitleChoice } from '../specs'
import { mainFile } from '../titleMore'
import { type Movie } from './model'

type VideoFile = Movie['files'][number]

/** The audio track that plays for `file`: the saved track of this file, else the first track in the saved language, else
    the file's default track, else its first. */
export function activeAudio(audios: AudioChoice[], file: VideoFile | undefined, saved: SavedAudio | null | undefined): AudioChoice | undefined {
  const pick = audioPickFor(saved, file)
  const picked = pick && ('track' in pick ? audios.find((a) => a.number === pick.track) : audios.find((a) => a.language === pick.language))
  const fallback = file?.tracks.find((t) => t.type === 'audio' && t.default)?.number
  return picked ?? audios.find((a) => a.number === fallback) ?? audios[0]
}

/** One row per audio track, the track that plays checked. */
const audioItems = (audios: AudioChoice[], active: AudioChoice | undefined, file: VideoFile | undefined, onAudio: (a: AudioChoice, file: VideoFile) => void): MenuEntry[] =>
  audios.map((a) => ({ label: a.label, checked: a.number === active?.number, onSelect: () => { if (file) onAudio(a, file) } }))

/** The subtitle choices as menu rows: Off, then each track, the current one checked. */
const subtitleItems = (choices: SubtitleChoice[], current: number | undefined, onPick: (n: number | undefined) => void): MenuEntry[] => [
  { label: 'Off', checked: current === undefined, onSelect: () => onPick(undefined) },
  ...choices.map((c) => ({ label: c.label, checked: current === c.number, onSelect: () => onPick(c.number) })),
]

export function SubtitleMenu({ choices, current, onPick }: { choices: SubtitleChoice[]; current?: number; onPick: (n: number | undefined) => void }) {
  const items = subtitleItems(choices, current, onPick)
  const active = choices.find((c) => c.number === current)
  return (
    <Menu label="Subtitles" selection="single" items={items} triggerClassName="td-ibtn td-subs quiet" triggerMaterial="control" triggerLabel={`Subtitles: ${active?.label ?? 'Off'}`}>
      <SubtitlesIcon /><span>{active?.code ?? 'Off'}</span>
    </Menu>
  )
}

/** A film's choices for its "…": Video (which file), Audio (which track) and Subtitles, each with a list of its own. A choice with nothing to
    choose between is left out. */
export function movieChoices({ movie, fileId, onFile, audio, onAudio, subtitle, onSubtitle }: {
  movie: Movie; fileId?: string; onFile: (id: string | undefined) => void; audio?: SavedAudio | null; onAudio: (a: AudioChoice, file: VideoFile) => void
  subtitle?: number; onSubtitle: (n: number | undefined, choices: SubtitleChoice[]) => void
}): MenuEntry[] {
  const files = movie.files
  const file = files.find((f) => f.id === fileId) ?? mainFile(movie.files)
  const audios = audioChoices(file)
  const subs = subtitleChoices(file)
  const playing = activeAudio(audios, file, audio)
  return [
    ...(files.length > 1 ? [{ label: 'Video', value: videoLabel(file), icon: <MovieIcon />, items: files.map((f) => ({ key: f.id, label: [videoLabel(f), f.edition].filter(Boolean).join(' · '), checked: f.id === file?.id, onSelect: () => { onFile(f.id); onSubtitle(undefined, subs) } })) }] : []),
    ...(audios.length > 1 ? [{ label: 'Audio', value: playing?.short ?? '', icon: <AudioIcon />, items: audioItems(audios, playing, file, onAudio) }] : []),
    ...(subs.length > 0 ? [subtitleChoice(subs, subtitle, (n) => onSubtitle(n, subs))] : []),
  ]
}

/** Subtitles in a "…", with the list of them. */
export const subtitleChoice = (choices: SubtitleChoice[], current: number | undefined, onPick: (n: number | undefined) => void): MenuEntry =>
  ({ label: 'Subtitles', value: choices.find((c) => c.number === current)?.label ?? 'Off', icon: <SubtitlesIcon />, items: subtitleItems(choices, current, onPick) })
