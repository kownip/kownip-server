import { useEffect, useEffectEvent, useRef, useState, type RefObject } from 'react'
import { useReducedTransparency, useStored } from '@kow/shared'
import type { PlayerController } from '../controller/PlayerController'
import { startGlass, type Glass } from './engine'
import { PLAYER_GLASS, plainLook } from './settings'
import { videoSource } from './sources'
import { anotherFilm, setGlassLimit, useGlassLimit } from './support'
import './glass.css'

/** The fades under the controls: `.pl-fade`, `.pl-top` and `.pl-bottom` in PlayerHost.css. */
const FADES = { height: 0.32, top: 0.65, bottom: 0.72 }

/** The liquid glass of the player's buttons: one canvas over the picture and under the buttons. It draws nothing and the buttons keep
    their CSS glass when the viewer turned it off, with Reduce transparency, and on a device that cannot do it.
    `over` holds the corner card's controls while a dialog is open. `shaded`: the CSS glass follows the picture (scrimSampler). */
export function PlayerGlass({ root, over, overOpen, video, controller, large, shaded }: {
  root: RefObject<HTMLDivElement | null>
  over: RefObject<HTMLDivElement | null>
  overOpen: boolean
  video: RefObject<HTMLVideoElement | null>
  controller: PlayerController
  large: boolean
  shaded: boolean
}) {
  const [settings] = useStored(PLAYER_GLASS)
  const limit = useGlassLimit()
  const solid = useReducedTransparency()
  const place = useRef<HTMLDivElement>(null)
  const glass = useRef<Glass>(undefined)
  const [live, setLive] = useState(false)
  const on = settings.on && !limit && !solid

  const parts = useEffectEvent(() => ({ hosts: [root.current, over.current].filter((el) => el !== null), fades: large ? FADES : null }))
  // Not a chunk of its own: a lazy module that reaches @kow/shared makes Vite split the shared CSS off, and that then loads
  // before controls.css (see main.tsx).
  const start = useEffectEvent(() => startGlass(place.current!, videoSource(video.current!), parts(), settings, { live: setLive, limit: setGlassLimit }))
  useEffect(() => {
    if (!on) return
    const started = glass.current = start()
    return () => { started.stop(); glass.current = undefined }
  }, [on])
  useEffect(() => {
    if (limit !== 'slow') return
    const film = video.current!
    film.addEventListener('loadstart', anotherFilm)
    return () => film.removeEventListener('loadstart', anotherFilm)
  }, [limit, video])
  useEffect(() => { glass.current?.setLook(settings) }, [settings])
  useEffect(() => { glass.current?.setHosts(parts()) }, [large, overOpen])

  // The panes of the CSS glass follow the picture while the controls show.
  useEffect(() => { controller.scrim(shaded && !live ? root.current : null) }, [controller, root, shaded, live])
  const { scrim, veil } = plainLook(settings)
  useEffect(() => {
    for (const el of [root.current, over.current]) {
      el?.style.setProperty('--pl-scrim-share', String(scrim))
      el?.style.setProperty('--pl-veil', String(veil))
    }
  }, [root, over, overOpen, scrim, veil])

  return on ? <div ref={place} className="pl-glass" aria-hidden="true" /> : null
}
