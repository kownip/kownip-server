import { useEffect, useEffectEvent, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import { FullscreenIcon, PlayIcon, Segmented, SettingsIcon, SkipBackIcon, SkipForwardIcon, Slider, Switch, VolumeIcon, useReducedTransparency, useStored } from '@kow/shared'
import { startGlass, type Glass } from '../player/glass/engine'
import { BALANCED, PLAYER_GLASS, PRESETS, plainLook, presetOf, sameLook, setPlayerGlass, type GlassLook } from '../player/glass/settings'
import { retryGlass, useGlassLimit } from '../player/glass/support'
import { GRID, scrimAt } from '../player/scrim'
import { drawnScene } from './glassScene'
import { PreviewStage } from './preview/PreviewStage'
// The buttons' own CSS comes with the player, which is always loaded. An import here would move it before the CSS of the pages.
import './PlayerGlassSettings.css'

const useGlass = () => {
  const [settings] = useStored(PLAYER_GLASS)
  const limit = useGlassLimit()
  const solid = useReducedTransparency()
  return { settings, limit, solid, on: settings.on && !limit && !solid }
}

export function LiquidGlassControl() {
  const { settings, limit, solid } = useGlass()
  return (
    <Switch label="Liquid glass" checked={settings.on && limit !== 'unsupported'} disabled={solid || limit === 'unsupported'}
      onChange={(on) => { setPlayerGlass({ on }); if (on) retryGlass() }} />
  )
}

/** Why the player does not show the glass, or what the switch takes away. */
export function LiquidGlassNote() {
  const { settings, limit, solid } = useGlass()
  const says = solid ? 'Reduce transparency is on, so the buttons are solid.'
    : limit === 'unsupported' ? 'This browser cannot draw liquid glass, so the player shows its plain buttons.'
      : !settings.on ? 'The plain buttons take only the transparency from the settings below.'
        : limit === 'slow' ? 'Liquid glass was too slow on this device, so the player shows its plain buttons. Turn it off and on to try again.'
          : null
  return says && <span className="kow-set-meta">{says}</span>
}

/** The ready-made looks, and the way back to the default. No look is lit while the sliders are at values of their own. */
export function GlassPresetControl() {
  const { settings, solid } = useGlass()
  return (
    <div className="pf-glass-presets">
      <Segmented label="Glass preset" options={PRESETS.map((p) => p.name)} value={presetOf(settings) ?? ''} disabled={solid}
        onChange={(name) => setPlayerGlass(PRESETS.find((p) => p.name === name)!.look)} />
      <button type="button" className="btn" disabled={solid || sameLook(settings, BALANCED)} onClick={() => setPlayerGlass(BALANCED)}>Reset to default</button>
    </div>
  )
}

/** One value of the look, from 0 to 100. The plain buttons have only the transparency. */
export function GlassSlider({ label, field }: { label: string; field: keyof GlassLook }) {
  const { settings, on, solid } = useGlass()
  return (
    <div className="pf-glass-slider">
      <Slider label={label} value={settings[field]} min={0} max={100} step={1} unit="%" disabled={field === 'transparency' ? solid : !on}
        onChange={(value) => setPlayerGlass({ [field]: value })} />
    </div>
  )
}

/** The player's buttons over a drawn film, with the same glass as in the player. */
export function PlayerGlassPreview() {
  const { settings, on, solid } = useGlass()
  const root = useRef<HTMLDivElement>(null)
  const scene = useRef<HTMLCanvasElement>(null)
  const place = useRef<HTMLDivElement>(null)
  const glass = useRef<Glass>(undefined)
  const [live, setLive] = useState(false)

  const start = useEffectEvent((source: ReturnType<typeof drawnScene>) =>
    startGlass(place.current!, source, { hosts: [root.current!], fades: null }, settings, { live: setLive, limit: () => {} }))
  useEffect(() => {
    const source = drawnScene(scene.current!)
    // Without the canvas, the plain buttons are shaded from the scene as in the player.
    const shade = () => {
      if (root.current?.hasAttribute('data-glass')) return
      const small = document.createElement('canvas')
      small.width = GRID.w
      small.height = GRID.h
      const ctx = small.getContext('2d')
      if (!ctx || !root.current) return
      ctx.drawImage(scene.current!, 0, 0, GRID.w, GRID.h)
      const picture = { px: ctx.getImageData(0, 0, GRID.w, GRID.h).data, w: scene.current!.width, h: scene.current!.height }
      const box = scene.current!.getBoundingClientRect()
      for (const el of root.current.querySelectorAll<HTMLElement>('.pl-btn')) el.style.setProperty('--pl-scrim', String(scrimAt(picture, box, el.getBoundingClientRect())))
    }
    const unshade = source.watch(shade)
    if (on) glass.current = start(source)
    return () => { unshade(); glass.current?.stop(); glass.current = undefined; source.stop() }
  }, [on])
  useEffect(() => { glass.current?.setLook(settings) }, [settings])

  const plain = plainLook(settings)
  const preset = presetOf(settings)
  return (
    <PreviewStage size="tall" play={`${on} ${preset}`}
      caption={solid ? 'The player’s buttons over a film: they are solid.' : `The player’s buttons over a film, as ${on ? 'liquid glass' : 'plain glass'} with ${settings.transparency}% transparency${on && preset ? ` (${preset})` : ''}.`}>
      <div ref={root} className="pf-glass" data-live={live || undefined} style={{ '--pl-scrim-share': plain.scrim, '--pl-veil': plain.veil } as CSSProperties}>
        <canvas ref={scene} className="pf-glass-film" />
        {on && <div ref={place} className="pl-glass" />}
        <div className="pf-glass-mid">
          <DemoButton><SkipBackIcon /></DemoButton><DemoButton big><PlayIcon /></DemoButton><DemoButton><SkipForwardIcon /></DemoButton>
        </div>
        <div className="pf-glass-foot">
          <DemoButton text="1×" /><DemoButton><VolumeIcon /></DemoButton><i /><DemoButton text="Next episode" /><DemoButton><SettingsIcon /></DemoButton><DemoButton><FullscreenIcon /></DemoButton>
        </div>
      </div>
    </PreviewStage>
  )
}

/** A button of the player to look at. The stage is inert and hidden from screen readers. */
const DemoButton = ({ big, text, children }: { big?: boolean; text?: string; children?: ReactNode }) => (
  <span className={`kow-glass kow-glass--control pl-btn${text ? ' pl-text' : ''}`} data-material="control" data-big={big || undefined}>{text ?? children}</span>
)
