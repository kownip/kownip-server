import { AudioIcon, ChoiceList, Segmented, useLook, useReducedTransparency, type BlurStrength, type SystemSwitch, PlayIcon, SubtitlesIcon } from '@kow/shared'
import { DrawnArt } from './preview/DrawnArt'
import { PreviewStage } from './preview/PreviewStage'
import './Effects.css'

const SURFACES = [
  { value: 'glass', label: 'Glass' },
  { value: 'flat-black', label: 'Flat black', hint: 'Coming soon', disabled: true },
  { value: 'original', label: 'Original', hint: 'Coming soon', disabled: true },
]

const SWITCH: { label: string; value: SystemSwitch }[] = [
  { label: 'Follow system', value: 'system' },
  { label: 'On', value: 'on' },
  { label: 'Off', value: 'off' },
]

/** How panels and menus look. Only Glass is built; the other two show as coming soon. */
export function SurfaceStyle() {
  const [look, setLook] = useLook()
  return (
    <ChoiceList
      label="Surface style"
      choices={SURFACES}
      value={look.theme}
      onChange={(value) => { if (value === 'glass') setLook({ theme: value }) }}
    />
  )
}

/** Follow system, On or Off. Saved in this browser and applied at once. */
function SystemSwitchControl({ label, setting }: { label: string; setting: 'reduceTransparency' | 'reduceMotion' }) {
  const [look, setLook] = useLook()
  return (
    <Segmented
      label={label}
      options={SWITCH.map((option) => option.label)}
      value={SWITCH.find((option) => option.value === look[setting])!.label}
      onChange={(next) => {
        const option = SWITCH.find((item) => item.label === next)
        if (option) setLook({ [setting]: option.value })
      }}
    />
  )
}

/** Swap glass for solid surfaces, or follow the device setting. */
export const ReduceTransparencyControl = () => <SystemSwitchControl label="Reduce transparency" setting="reduceTransparency" />

/** Swap slides and zooms for quick fades, or follow the device setting. */
export const ReduceMotionControl = () => <SystemSwitchControl label="Reduce motion" setting="reduceMotion" />

const BLURS: { label: string; value: BlurStrength }[] = [
  { label: 'Low', value: 'low' },
  { label: 'Medium', value: 'medium' },
  { label: 'High', value: 'high' },
]

/** How much glass blurs what is behind it. Solid surfaces have no blur, so it is off with them. */
export function BlurStrengthControl() {
  const [look, setLook] = useLook()
  const solid = useReducedTransparency()
  return (
    <Segmented
      label="Blur strength"
      options={BLURS.map((option) => option.label)}
      value={BLURS.find((option) => option.value === look.blur)!.label}
      disabled={solid}
      onChange={(next) => {
        const option = BLURS.find((item) => item.label === next)
        if (option) setLook({ blur: option.value })
      }}
    />
  )
}

/** Why the blur cannot be changed now, or nothing. */
export function BlurStrengthNote() {
  return useReducedTransparency() ? <span className="kow-set-meta">Reduce transparency is on, so there is no blur.</span> : null
}

const BLUR_SAYS: Record<BlurStrength, string> = {
  low: 'A menu over a picture: shapes behind the glass are soft but clear, and small buttons have no blur.',
  medium: 'A menu over a picture: the glass turns what is behind it into soft colors.',
  high: 'A menu over a picture: only a wash of color comes through the glass.',
}

/** A menu and a button over a bright, busy picture. They are the real materials, so they show the blur that is set now. */
export function BlurStrengthPreview() {
  const [look] = useLook()
  const solid = useReducedTransparency()
  return (
    <PreviewStage caption={solid ? 'A menu over a picture: it is solid, so nothing shows through.' : BLUR_SAYS[look.blur]} play={look.blur}>
      <div className="pf-blur">
        {[5, 1, 4, 2].map((scene) => <DrawnArt key={scene} scene={scene} />)}
        <div className="kow-glass kow-glass--menu pf-blur-menu" data-material="menu">
          <span><PlayIcon />Play</span><span><AudioIcon />Audio</span><span><SubtitlesIcon />Subtitles</span>
        </div>
        <div className="kow-glass kow-glass--control pf-blur-button" data-material="control"><PlayIcon /></div>
      </div>
    </PreviewStage>
  )
}
