// A trailer inside the title's details. It plays in YouTube's own player, which is loaded when the person asks for it and not before:
// until then YouTube does not learn that they looked at the title.
import { useEffect, useRef } from 'react'
import { ChevronIcon, PlayIcon, type components } from '@kow/shared'
import './Trailer.css'

export type Trailer = NonNullable<components['schemas']['TitleDetails']['trailers']>[number]

export function TrailerPlayer({ trailers, playing, onPlay, onClose }: {
  trailers: readonly Trailer[]; playing: Trailer; onPlay: (trailer: Trailer) => void; onClose: () => void
}) {
  const back = useRef<HTMLButtonElement>(null)
  useEffect(() => back.current?.focus(), [])
  return (
    <section className="rqt" aria-label="Trailers">
      <div className="rqt-head"><button ref={back} type="button" className="btn" onClick={onClose}><ChevronIcon />Back to Details</button></div>
      {/* YouTube plays only for a page that says where it is: kownip's own policy tells other sites nothing. */}
      <div className="rqt-frame">
        <iframe
          key={playing.youtube_id} title={playing.name} allowFullScreen referrerPolicy="strict-origin-when-cross-origin"
          allow="autoplay; encrypted-media; fullscreen; picture-in-picture"
          src={`https://www.youtube-nocookie.com/embed/${encodeURIComponent(playing.youtube_id)}?autoplay=1&rel=0&playsinline=1`}
        />
      </div>
      {trailers.length > 1 && (
        <ul className="rqt-list">
          {trailers.map((trailer) => (
            <li key={trailer.youtube_id}>
              <button type="button" className="btn" aria-pressed={trailer === playing} onClick={() => onPlay(trailer)}><PlayIcon filled /><span>{trailer.name}</span></button>
            </li>
          ))}
        </ul>
      )}
    </section>
  )
}
