// What is known of a title, as a quiet table at the end of its page, with the file's own facts for a film that is here.
import type { Movie } from '../detail/model'
import { activeAudio } from '../detail/MovieMenus'
import type { SavedAudio } from '../playback'
import { audioChoices, subtitleChoices, videoLabel } from '../specs'
import { mainFile } from '../titleMore'
import { languageName, longDate, titleFacts, titleLinks } from './facts'
import type { TitleModel } from './useTitle'

/** How many names of tracks and keywords the table lists. */
const MAX_SUBTITLES = 6
const MAX_KEYWORDS = 8

/** moss has the spoken languages by name, in small letters. */
const spokenName = (name: string) => { const known = languageName(name) ?? name; return known.charAt(0).toUpperCase() + known.slice(1) }

type Row = [string, string]

/** What the library knows of a film: it stands for the provider's answer where that has none. */
function movieRows(movie: Movie, fileId: string | undefined, audio: SavedAudio | null | undefined): Row[] {
  const file = movie.files.find((f) => f.id === fileId) ?? mainFile(movie.files)
  const subtitles = [...new Set(subtitleChoices(file).map((c) => c.label))]
  return ([
    ['Released', longDate(movie.release_date)],
    ['Original Language', languageName(movie.original_language)],
    ['Spoken', movie.spoken_languages.map(spokenName).join(', ')],
    [movie.production_companies.length > 1 ? 'Studios' : 'Studio', movie.production_companies.join(', ')],
    ['Countries', movie.production_countries.join(', ')],
    ['Original Title', movie.original_title === movie.title ? '' : movie.original_title],
    ['Collection', movie.collection_name],
    ['Tagline', movie.tagline],
    ['Keywords', movie.keywords.slice(0, MAX_KEYWORDS).join(', ')],
    ['Video', file && videoLabel(file)],
    ['Audio', activeAudio(audioChoices(file), file, audio)?.label],
    ['Subtitles', subtitles.length > MAX_SUBTITLES ? `${subtitles.slice(0, MAX_SUBTITLES).join(', ')} and ${subtitles.length - MAX_SUBTITLES} more` : subtitles.join(', ')],
  ] as [string, string | undefined][]).filter((row): row is Row => !!row[1])
}

export function FactsSection({ title, fileId, audio }: { title: TitleModel; fileId?: string; audio?: SavedAudio | null }) {
  const { row, details, loaded } = title
  const known = row ? titleFacts(row, details) : []
  const names = new Set(known.map(([name]) => name.replace(/s$/, '')))
  const own = loaded?.kind === 'movie' ? movieRows(loaded.movie, fileId, audio).filter(([name]) => !names.has(name.replace(/s$/, ''))) : []
  const facts = [...known, ...own]
  const links = titleLinks(row, details)
  if (facts.length === 0 && links.length === 0) return null
  return (
    <section className="tt-facts" aria-label="Details">
      <h3>Details</h3>
      <dl>{facts.map(([name, text]) => <div key={name}><dt>{name}</dt><dd>{text}</dd></div>)}</dl>
      {links.length > 0 && <p className="ef-links">{links.map((l) => <a key={l.label} href={l.href} target="_blank" rel="noreferrer">{l.label} <span aria-hidden="true">↗</span></a>)}</p>}
    </section>
  )
}
