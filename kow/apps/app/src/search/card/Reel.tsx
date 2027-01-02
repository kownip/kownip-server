import { useState } from 'react'
import { getConfig, posterSrc } from '@kow/shared'
import { sceneWidth } from '../../title/titleImages'
import type { Reel } from './useReel'
import './Reel.css'

const isEnd = (name: string) => (e: { animationName: string }) => e.animationName === name

/** The scenes themselves: the one that shows, the one it fades in over, and the next one, which loads unseen. */
export function ReelScenes({ reel, paused }: { reel: Reel; paused: boolean }) {
  const { shown, under, next } = reel
  const layers = [...new Set([under, shown, next])].filter((url): url is string => !!url)
  const faded = isEnd('rqr-in')
  // One width while the window is open: a resize must not load the scenes again.
  const [width] = useState(sceneWidth)
  return (
    <div className="rqr" aria-hidden="true" data-paused={paused || undefined}>
      {layers.map((url) => (
        <img
          key={url} src={posterSrc(url, getConfig().apiBase, width)} alt="" decoding="async"
          data-scene={url === shown ? 'shown' : url === under ? 'under' : 'next'}
          onLoad={() => reel.onLoaded(url)} onError={() => reel.onFailed(url)}
          onAnimationEnd={(e) => { if (url === shown && faded(e)) reel.onFaded() }}
        />
      ))}
    </div>
  )
}

/** One small bar for each scene. It is a button: it shows its scene and keeps it. */
export function ReelBars({ reel, paused }: { reel: Reel; paused: boolean }) {
  const { scenes, shown, held } = reel
  if (scenes.length < 2) return null
  const at = scenes.indexOf(shown ?? '')
  const over = isEnd('rqr-fill')
  return (
    <div className="rqr-bars" role="group" aria-label="Scenes" data-paused={paused || undefined}>
      {scenes.map((url, i) => (
        <button key={url} type="button" aria-label={`Scene ${i + 1}`} aria-pressed={i === at} onClick={() => reel.choose(url)}>
          <i data-fill={i < at || (held && i === at) ? 'full' : i === at ? 'runs' : undefined} onAnimationEnd={(e) => { if (over(e)) reel.onOver() }} />
        </button>
      ))}
    </div>
  )
}
