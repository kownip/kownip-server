// A trailer in the place of the title's pictures. It plays in YouTube's own player, which is loaded when the person asks for it and not before:
// until then YouTube does not learn that they looked at the title.
import { useEffect, useRef } from 'react'
import { BackIcon, PlayIcon, type components } from '@kow/shared'
import { SideScroll } from '../../SideScroll'
import './Trailer.css'

/** The cards of the trailers, in a row that scrolls sideways. `picture` gives a card its still. */
export function TrailerCards({ trailers, playing, picture, onPlay }: {
  trailers: readonly Trailer[]; playing?: Trailer; picture: (trailer: Trailer, index: number) => string | undefined; onPlay: (trailer: Trailer) => void
}) {
  return (
    <SideScroll name="Trailers" className="trailer-list">
      {trailers.map((trailer, i) => {
        const src = picture(trailer, i)
        return (
          <li key={trailer.youtube_id}>
            <button type="button" className="trailer-card" aria-pressed={playing && trailer === playing} onClick={() => onPlay(trailer)}>
              <span className="trailer-pic" data-material="tile">
                {src && <img src={src} alt="" loading="lazy" decoding="async" />}
                <span className="trailer-mark" aria-hidden="true">{trailer === playing ? 'Now Playing' : <PlayIcon filled />}</span>
              </span>
              <span className="trailer-name">{trailer.name}</span>
            </button>
          </li>
        )
      })}
    </SideScroll>
  )
}

export type Trailer = NonNullable<components['schemas']['TitleDetails']['trailers']>[number]

export function TrailerPlayer({ trailers, playing, onPlay, onClose }: {
  trailers: readonly Trailer[]; playing: Trailer; onPlay: (trailer: Trailer) => void; onClose: () => void
}) {
  const back = useRef<HTMLButtonElement>(null)
  useEffect(() => back.current?.focus(), [])
  return (
    <section className="trailer" aria-label="Trailers">
      <div className="trailer-head"><button ref={back} type="button" className="btn" onClick={onClose}><BackIcon />Back to Title</button></div>
      {/* YouTube plays only for a page that says where it is: kownip's own policy tells other sites nothing. */}
      <div className="trailer-frame">
        <iframe
          key={playing.youtube_id} title={playing.name} allowFullScreen referrerPolicy="strict-origin-when-cross-origin"
          allow="autoplay; encrypted-media; fullscreen; picture-in-picture"
          src={`https://www.youtube-nocookie.com/embed/${encodeURIComponent(playing.youtube_id)}?autoplay=1&rel=0&playsinline=1`}
        />
      </div>
      {/* YouTube's own stills. It already knows of the visit here: its player is open. */}
      {trailers.length > 1 && (
        <TrailerCards trailers={trailers} playing={playing} onPlay={onPlay} picture={(trailer) => `https://i.ytimg.com/vi/${encodeURIComponent(trailer.youtube_id)}/mqdefault.jpg`} />
      )}
    </section>
  )
}
