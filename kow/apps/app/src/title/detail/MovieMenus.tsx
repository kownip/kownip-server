import { AudioIcon, DotsIcon, HeroSelector, Menu, SubtitlesIcon, type MenuEntry } from '@kow/shared'
import { LabelledMenu } from '../LabelledActions'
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
export const subtitleItems = (choices: SubtitleChoice[], current: number | undefined, onPick: (n: number | undefined) => void): MenuEntry[] => [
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

/** Video (which file), Audio (which track) and Subtitles, for a movie. A choice with nothing to choose between is left out. */
export function MovieSelectors({ movie, fileId, onFile, audio, onAudio, subtitle, onSubtitle }: {
  movie: Movie; fileId?: string; onFile: (id: string | undefined) => void; audio?: SavedAudio | null; onAudio: (a: AudioChoice, file: VideoFile) => void
  subtitle?: number; onSubtitle: (n: number | undefined, choices: SubtitleChoice[]) => void
}) {
  const files = movie.files
  const file = files.find((f) => f.id === fileId) ?? mainFile(movie.files)
  const audios = audioChoices(file)
  const subs = subtitleChoices(file)
  const playing = activeAudio(audios, file, audio)
  const activeSub = subs.find((s) => s.number === subtitle)
  return (
    <div className="hero-sels">
      <HeroSelector name="Video" value={videoLabel(file)} items={files.map((f) => ({ label: [videoLabel(f), f.edition].filter(Boolean).join(' · '), checked: f.id === file?.id, onSelect: () => { onFile(f.id); onSubtitle(undefined, subs) } }))} />
      {audios.length > 0 && <HeroSelector name="Audio" value={playing?.short ?? ''} items={audioItems(audios, playing, file, onAudio)} />}
      {subs.length > 0 && <HeroSelector name="Subtitles" value={activeSub?.label ?? 'Off'} items={[{ label: 'Off', checked: !activeSub, onSelect: () => onSubtitle(undefined, subs) }, ...subs.map((s) => ({ label: s.label, checked: s.number === subtitle, onSelect: () => onSubtitle(s.number, subs) }))]} />}
    </div>
  )
}

/** A movie's choices as labelled phone actions: Subtitles and Audio (when there is more than one), and More, which also
    lists the video files when there are several. */
export function MovieMenus({ movie, fileId, onFile, audio, onAudio, subtitle, onSubtitle, more }: {
  movie: Movie; fileId?: string; onFile: (id: string | undefined) => void; audio?: SavedAudio | null; onAudio: (a: AudioChoice, file: VideoFile) => void
  subtitle?: number; onSubtitle: (n: number | undefined, choices: SubtitleChoice[]) => void; more: MenuEntry[]
}) {
  const files = movie.files
  const file = files.find((f) => f.id === fileId) ?? mainFile(movie.files)
  const audios = audioChoices(file)
  const subs = subtitleChoices(file)
  const playing = activeAudio(audios, file, audio)
  const activeSub = subs.find((s) => s.number === subtitle)
  const video: MenuEntry[] = files.length > 1
    ? [{ group: 'Video' }, ...files.map((f) => ({ label: [videoLabel(f), f.edition].filter(Boolean).join(' · '), checked: f.id === file?.id, onSelect: () => { onFile(f.id); onSubtitle(undefined, subs) } })), 'separator' as const]
    : []
  return (
    <>
      {subs.length > 0 && <LabelledMenu label="Subtitles" selection="single" triggerLabel={`Subtitles: ${activeSub?.label ?? 'Off'}`} icon={<SubtitlesIcon />}
        items={[{ label: 'Off', checked: !activeSub, onSelect: () => onSubtitle(undefined, subs) }, ...subs.map((s) => ({ label: s.label, checked: s.number === subtitle, onSelect: () => onSubtitle(s.number, subs) }))]} />}
      {audios.length > 1 && <LabelledMenu label="Audio" selection="single" triggerLabel={`Audio: ${playing?.label ?? ''}`} icon={<AudioIcon />}
        items={audioItems(audios, playing, file, onAudio)} />}
      <LabelledMenu label="More" menuLabel="More Actions" items={[...video, ...more]} icon={<DotsIcon />} />
    </>
  )
}
