import { useNavigate } from 'react-router'
import { useQuery } from '@tanstack/react-query'
import { PosterArt, getConfig, imageWidthFor, posterSrc, useErrorToast, useToast } from '@kow/shared'
import { cardCssWidth, useWindowCardScale } from '../../cardSize'
import { BadgeNames, PosterBadges } from '../../badges/PosterBadges'
import { useRoomPlay } from '../../watch-party/roomPlay'
import { useTitlePhone } from '../titleFrame'
import { loadSeriesProgress } from '../../queries/titleCalls'
import { moreTitlesQuery } from '../../queries/titles'

/** A row of the other titles in the movie's library, with Home's cards. */
export function MoreTitles({ libraryId, selfId, library }: { libraryId: string; selfId: string; library?: string }) {
  const navigate = useNavigate()
  const start = useRoomPlay()
  const toast = useToast()
  const showError = useErrorToast()
  const more = useQuery(moreTitlesQuery(libraryId))
  const width = cardCssWidth('medium', false, useTitlePhone(), useWindowCardScale())
  const items = (more.data ?? []).filter((t) => t.id !== selfId).slice(0, 20)
  if (!items.length) return null
  return (
    <section className="td-sec" aria-label="More From the Library">
      <h2>{library ? `More From ${library}` : 'More From This Library'}</h2>
      <div className="hm-row">
        {items.map((t) => (
          <div key={t.id} className="hm-card">
            <button type="button" className="hm-open" onKeyDown={(e) => {
              if (e.key !== 'Enter') return
              e.preventDefault()
              void (async () => {
                try {
                  const id = t.kind === 'movie' ? t.id : (await loadSeriesProgress(t.id)).next_episode_id
                  if (id) start({ id, title: t.title })
                  else toast('Nothing to play in this series yet.')
                } catch (err) { showError(err, "Couldn't start this") }
              })()
            }} onClick={() => navigate(`/title/${t.id}`)}>
              <PosterArt className="hm-art" style={t.poster ? { background: `url("${posterSrc(t.poster, getConfig().apiBase, imageWidthFor(width))}") center / cover` } : undefined}>{!t.poster && <b>{t.title}</b>}<PosterBadges facts={t.badges} /></PosterArt>
              <span className="hm-cap"><span className="hm-t">{t.title}</span><span className="hm-d">{t.year || ''}</span></span>
              <BadgeNames facts={t.badges} />
            </button>
          </div>
        ))}
      </div>
    </section>
  )
}
