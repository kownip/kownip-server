// The buttons of the hero and the quiet line under them.
import type { MouseEvent } from 'react'
import { Link } from 'react-router'
import { CheckIcon, HeroButton, HeroIconButton, PlayIcon, SlidersIcon } from '@kow/shared'
import { LibraryNamesake } from '../LibraryNamesake'
import { isRequestExists, requestRefusal } from '../requests'
import type { CardHit, TitleModel } from './useTitle'
import './Actions.css'

/** The one large button. It stays the same element from the press to "Requested", so that one grows out of the other. */
function MainButton({ title, onGranular }: { title: TitleModel; onGranular: () => void }) {
  const { main, request } = title
  const asked = main === 'requested'
  const more = main === 'more'
  const sending = request.pending && !asked
  const off = asked || main === 'checking' || request.busy
  return (
    <button
      type="button" className="btn hero-btn primary rqa-main" data-checking={main === 'checking' || undefined} data-asked={asked || undefined}
      data-sweep={(asked && request.done) || undefined} aria-disabled={off || undefined}
      onClick={off ? undefined : more || title.needsLibrary ? onGranular : request.send}
    >
      <span aria-hidden={asked}>{more ? 'Request More…' : sending ? 'Requesting…' : 'Request'}</span>
      <span aria-hidden={!asked}><CheckIcon />Requested</span>
    </button>
  )
}

export function Actions({ title, hit, trailerRef, onGranular, onTrailer, onOpen }: {
  title: TitleModel
  hit: CardHit
  trailerRef: React.Ref<HTMLDivElement>
  /** Opens the Request dialog. */
  onGranular: () => void
  /** Plays the first trailer; absent when there is none. */
  onTrailer?: () => void
  onOpen: () => void
}) {
  const { main, openId, request, cancel } = title
  // A click for a new tab or window leaves this page as it is.
  const opened = (e: MouseEvent) => { if (!e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey) onOpen() }
  const choose = title.series ? 'Choose Seasons and Quality' : 'Choose Quality'
  const unsure = main === 'checking'
  const cancels = title.groups.filter((g) => g.cancel.length > 0)
  return (
    <div className="rqa">
      <div className="rqa-row">
        {main === 'open' && <Link className="btn hero-btn primary rqa-main" to={`/title/${openId}`} onClick={opened}>Open</Link>}
        {main && main !== 'open' && <MainButton title={title} onGranular={onGranular} />}
        {/* The trailer stays second in every state, so nothing moves at the press. */}
        {onTrailer && <div ref={trailerRef} className="rqa-trailer"><HeroButton aria-label="Watch Trailer" onClick={onTrailer}><PlayIcon filled /><span>Trailer</span></HeroButton></div>}
        {title.asksMore && <div className="rqa-more"><HeroButton aria-label="Request More…" disabled={request.busy} onClick={onGranular}><SlidersIcon /><span>Request More…</span></HeroButton></div>}
        {(unsure || main === 'request') && <HeroIconButton label={choose} title={choose} data-checking={unsure || undefined} disabled={unsure || request.busy} onClick={onGranular}><SlidersIcon /></HeroIconButton>}
      </div>
      {/* "Already requested" is said by the quiet line, which the refusal reads again. */}
      {request.error && !isRequestExists(request.error) && <p className="rqa-error" role="alert">{requestRefusal(request.error)}</p>}
      {cancel.isError && <p className="rqa-error" role="alert">{requestRefusal(cancel.error)}</p>}
      <div className="rqa-note">
        <p role="status">{title.quiet.join(' ')}</p>
        {cancels.map((g) => (
          <button key={g.key} type="button" disabled={cancel.isPending} onClick={() => cancel.mutate(g.cancel)}>
            {cancel.isPending && cancel.variables === g.cancel ? 'Canceling…' : g.seasons ? `Cancel Request for ${g.seasons}` : 'Cancel Request'}
          </button>
        ))}
        {/* A title with no file can still be opened on purpose, to monitor it or to search it. */}
        {openId && main !== 'open' && !title.checking && <Link to={`/title/${openId}`} onClick={opened}>Open</Link>}
      </div>
      {!title.playable && <LibraryNamesake hit={hit} onOpen={opened} />}
    </div>
  )
}
