// The pieces that every calendar view draws a release from.
import { CheckIcon, PosterArt, SeriesIcon, getConfig, imageWidthFor, posterSrc } from '@kow/shared'
import { releaseState, type Release } from './model'

/** A poster (or a still, with `wide`) drawn `width` CSS pixels wide. It says nothing: the title is always beside it. */
export function Art({ url, width, wide }: { url: string | undefined; width: number; wide?: boolean }) {
  const src = posterSrc(url, getConfig().apiBase, imageWidthFor(width))
  return (
    <PosterArt className={`cal-art${wide ? ' cal-art--wide' : ''}`}>
      {src ? <img src={src} alt="" loading="lazy" decoding="async" /> : <SeriesIcon />}
    </PosterArt>
  )
}

/** The quiet mark after a code: a check for watched, a dot for a file in the library, half a dot for a part of them. The name
    of the release says the same in words. */
export function StateMark({ release }: { release: Release }) {
  const state = releaseState(release)
  if (state === 'none') return null
  return <span className="cal-mark" data-state={state} aria-hidden="true">{state === 'watched' && <CheckIcon />}</span>
}
