import { createContext, useContext, useId, useMemo, useState, type ReactNode } from 'react'
import {
  AngleDial, CheckIcon, ColorField, Preview, Select, Segmented, Slider, SubtitleCue, SUBTITLE_EDGES, SUBTITLE_FONTS, SUBTITLE_LIMITS,
  SUBTITLE_PRESETS, SUBTITLE_PRESET_TABLE, hasCustomLook, localSubtitleStyleStore, useSubtitleStyle, useToast, type SubtitleEdge, type SubtitleStyleLayers,
  type SubtitleStyleStore, type UseSubtitleStyle,
} from '@kow/shared'

/** The designer edits a draft; Save writes it to the real store, which the player reads. */
interface DesignState extends UseSubtitleStyle { dirty: boolean; /** True from a Save until the next edit. */ justSaved: boolean; save(): void }
const Design = createContext<DesignState | null>(null)

function useDesign(): DesignState {
  const d = useContext(Design)
  if (!d) throw new Error('Subtitle controls need a SubtitleDesignProvider')
  return d
}

/** One shared style for the preview and every control under it. */
export function SubtitleDesignProvider({ children }: { children: ReactNode }) {
  const [justSaved, setJustSaved] = useState(false)
  const [saved, setSaved] = useState<SubtitleStyleLayers>(() => localSubtitleStyleStore.get() as SubtitleStyleLayers)
  // The draft starts from what was saved when the designer opened, and a Save does not start it again.
  const [draftStore] = useState<SubtitleStyleStore>(() => ({ get: () => saved, put: () => undefined }))
  const design = useSubtitleStyle(draftStore, SUBTITLE_PRESET_TABLE)
  const state = useMemo<DesignState>(() => ({
    ...design,
    dirty: JSON.stringify(design.layers) !== JSON.stringify(saved),
    justSaved,
    save: () => { void localSubtitleStyleStore.put(design.layers); setSaved(design.layers); setJustSaved(true) },
  }), [design, saved, justSaved])
  return <Design.Provider value={state}>{children}</Design.Provider>
}

const SCENES = [
  { id: 'bright', label: 'Bright' },
  { id: 'dark', label: 'Dark' },
  { id: 'busy', label: 'Busy' },
] as const

const CUES = [
  { id: 'one', label: 'One line', text: 'I told you we should have taken the other road.', align: 'bottom' },
  { id: 'two', label: 'Two lines', text: 'Where were you last night?\n<i>Out. Thinking.</i>', align: 'bottom' },
  { id: 'long', label: 'Long', text: 'If you keep running from the thing you are afraid of, one day you will realise that it was never behind you at all.', align: 'bottom' },
  { id: 'top', label: 'Top', text: '<b>MARSEILLE, 1974</b>', align: 'top' },
] as const

/** A pretend player: a 16:9 frame with a sample picture and a sample cue, drawn by the real renderer. */
export function SubtitlePreview() {
  const { style } = useDesign()
  const [scene, setScene] = useState<(typeof SCENES)[number]['id']>('bright')
  const [cueId, setCueId] = useState<(typeof CUES)[number]['id']>('two')
  const cue = CUES.find((c) => c.id === cueId)!
  return (
    <div className="pf-preview">
      <div className="pf-preview-frame" data-scene={scene} role="img" aria-label="Preview of how subtitles will look">
        <SubtitleCue text={cue.text} style={style} align={cue.align} />
      </div>
      <div className="pf-preview-picks">
        <Field label="Background">
          <Segmented label="Preview background" options={SCENES.map((s) => s.label)} value={SCENES.find((s) => s.id === scene)!.label}
            onChange={(v) => setScene(SCENES.find((s) => s.label === v)!.id)} />
        </Field>
        <Field label="Sample text">
          <Segmented label="Preview sample text" options={CUES.map((c) => c.label)} value={cue.label}
            onChange={(v) => setCueId(CUES.find((c) => c.label === v)!.id)} />
        </Field>
      </div>
    </div>
  )
}

const EDGE_LABELS: Record<SubtitleEdge, string> = { none: 'None', outline: 'Outline', 'outline-shadow': 'Outline + shadow', shadow: 'Shadow', raised: 'Raised' }
const SWATCHES = ['#ffffff', '#ffe066', '#7ee0ff', '#9dff9d']
const EDGE_SWATCHES = ['#000000', '#1a1a2e', '#3a2a00', '#ffffff']
const BOX_SWATCHES = ['#000000', '#1a1a2e', '#2d1b00']
const pct = (v: number) => `${Math.round(v * 100)}%`

/** A form field: a visible label above its control. A named group, since the control may be a menu or swatches. */
function Field({ label, children }: { label: string; children: ReactNode }) {
  const id = useId()
  return (
    <div className="pf-fld" role="group" aria-labelledby={id}>
      <span id={id} className="pf-fld-label">{label}</span>
      {children}
    </div>
  )
}

/** The first choice: a ready-made look, or Custom to design one. Picking a preset shows it as designed and hides the
    editor; picking Custom keeps the current look as the starting point and opens the editor. */
export function PresetControl({ custom, onCustom }: { custom: boolean; onCustom: (on: boolean) => void }) {
  const { layers, setPreset } = useDesign()
  const current = SUBTITLE_PRESETS.find((p) => p.id === layers.preset) ?? SUBTITLE_PRESETS[0]!
  return (
    <Field label="Style">
      <Select field name="Style" value={custom ? 'Custom' : current.label}
        items={[
          ...SUBTITLE_PRESETS.map((p) => ({ label: p.label, checked: !custom && p.id === current.id, onSelect: () => { setPreset(p.id); onCustom(false) } })),
          'separator' as const,
          { label: 'Custom', checked: custom, onSelect: () => onCustom(true) },
        ]} />
      <p className="pf-help">{custom ? `Starting from ${current.label}. Change anything below.` : current.note}</p>
    </Field>
  )
}
export function SizeControl() {
  const { style, setAccount } = useDesign()
  return <Slider label="Size" value={style.size} min={SUBTITLE_LIMITS.size.min} max={SUBTITLE_LIMITS.size.max} step={0.25}
    format={(v) => `${v}%`} onChange={(size) => setAccount({ size })} />
}
export function FontControl() {
  const { style, setAccount } = useDesign()
  return <Field label="Font"><Select field name="Font" value={SUBTITLE_FONTS.find((f) => f.id === style.font)?.label ?? style.font}
    items={SUBTITLE_FONTS.map((f) => ({ label: f.label, checked: f.id === style.font, onSelect: () => setAccount({ font: f.id as typeof style.font }) }))} /></Field>
}
export function ColorControl() {
  const { style, setAccount } = useDesign()
  return <Field label="Text color"><ColorField label="Text color" value={style.color} swatches={SWATCHES} onChange={(color) => setAccount({ color })} /></Field>
}
export function BoxColorControl() {
  const { style, setAccount } = useDesign()
  return <Field label="Box color"><ColorField label="Box color" value={style.background.color} swatches={BOX_SWATCHES} onChange={(color) => setAccount({ background: { color } })} /></Field>
}
export function BoxOpacityControl() {
  const { style, setAccount } = useDesign()
  return <Slider label="Box opacity" value={style.background.opacity} min={SUBTITLE_LIMITS.opacity.min} max={SUBTITLE_LIMITS.opacity.max}
    step={0.05} format={pct} onChange={(opacity) => setAccount({ background: { opacity } })} />
}
export function BoxPaddingControl() {
  const { style, setAccount } = useDesign()
  return <Slider label="Box padding" value={style.background.padding} min={SUBTITLE_LIMITS.padding.min} max={SUBTITLE_LIMITS.padding.max}
    step={0.05} format={pct} onChange={(padding) => setAccount({ background: { padding } })} />
}
export function EdgeControl() {
  const { style, setAccount } = useDesign()
  return <Field label="Edge style"><Select field name="Edge style" value={EDGE_LABELS[style.edge]}
    items={SUBTITLE_EDGES.map((e) => ({ label: EDGE_LABELS[e], checked: e === style.edge, onSelect: () => setAccount({ edge: e }) }))} /></Field>
}
export function EdgeSizeControl() {
  const { style, setAccount } = useDesign()
  return <Slider label="Edge size" value={style.edgeSize} min={SUBTITLE_LIMITS.edgeSize.min} max={SUBTITLE_LIMITS.edgeSize.max}
    step={0.05} format={(v) => `${Math.round(v * 100)}%`} onChange={(edgeSize) => setAccount({ edgeSize })} />
}
export function EdgeAngleControl() {
  const { style, setAccount } = useDesign()
  const falls = style.edge === 'outline' // an outline is the same all the way round, so it has no direction
  return <Field label="Edge angle"><AngleDial label="Edge angle" value={style.edgeAngle} disabled={falls} onChange={(edgeAngle) => setAccount({ edgeAngle })} /></Field>
}
export function EdgeColorControl() {
  const { style, setAccount } = useDesign()
  return <Field label="Edge color"><ColorField label="Edge color" value={style.edgeColor} swatches={EDGE_SWATCHES} onChange={(edgeColor) => setAccount({ edgeColor })} /></Field>
}
export function PositionControl() {
  const { style, setAccount } = useDesign()
  return <Slider label="Height from bottom" value={style.position} min={SUBTITLE_LIMITS.position.min} max={SUBTITLE_LIMITS.position.max}
    format={(v) => `${v}%`} onChange={(position) => setAccount({ position })} />
}

/** The editor's parts, picked from one sliding tab strip so only one group of fields shows at a time. */
const PARTS = [
  { id: 'text', label: 'Text', controls: () => <><FontControl /><SizeControl /><ColorControl /><EdgeControl /></> },
  { id: 'edge', label: 'Edge', controls: () => <><EdgeSizeControl /><EdgeAngleControl /><EdgeColorControl /></> },
  { id: 'box', label: 'Box', controls: () => <><BoxOpacityControl /><BoxColorControl /><BoxPaddingControl /></> },
  { id: 'position', label: 'Position', controls: () => <PositionControl /> },
] as const

/** The whole designer: the pretend player with its controls. The preview is sticky only inside its scroller, so
    it never covers other settings. */
export function SubtitleDesignBox() {
  const { layers, reset, save: commit, dirty, justSaved } = useDesign()
  const toast = useToast()
  const save = () => { commit(); toast('Subtitle style saved') }
  const [custom, setCustom] = useState(() => hasCustomLook(layers.account)) // a saved custom look opens in the editor
  const [partId, setPartId] = useState<(typeof PARTS)[number]['id']>('text')
  const { style } = useDesign()
  const noEdge = style.edge === 'none' // an edge of None has nothing to tune
  const part = PARTS.find((x) => x.id === partId && !(noEdge && x.id === 'edge')) ?? PARTS[0]!
  return (
    <div className="pf-design">
      <div className="pf-design-body">
        <div className="pf-design-stage" data-material="sheet"><SubtitlePreview /></div>
        <form className="pf-design-controls" onSubmit={(e) => { e.preventDefault(); if (dirty) save() }} onReset={(e) => { e.preventDefault(); reset(); setCustom(false) }}>
          <PresetControl custom={custom} onCustom={setCustom} />
          {custom && (
            <div className="pf-editor">
              <Segmented label="Design section" options={PARTS.map((x) => x.label)} value={part.label} disabledOptions={noEdge ? ['Edge'] : undefined}
                onChange={(v) => setPartId(PARTS.find((x) => x.label === v)!.id)} />
              <div className="pf-sect" role="group" aria-label={part.label}>{part.controls()}</div>
            </div>
          )}
          <div className="pf-design-actions">
            <button type="reset" className="btn">Reset</button>
            <button type="submit" className="btn primary" disabled={!dirty}>{justSaved && !dirty ? <><CheckIcon />Saved</> : 'Save'}</button>
          </div>
        </form>
      </div>
    </div>
  )
}

/** The designer in its panel, which asks before it drops a design that is not saved. */
function SubtitleDesignPreview({ onClose }: { onClose: () => void }) {
  const { dirty } = useDesign()
  return <Preview title="Subtitle style" className="pf-preview-panel" unsaved={dirty} onClose={onClose}><SubtitleDesignBox /></Preview>
}

/** The Subtitles tab's one entry to the designer: what is saved now, and a button that opens the builder in a drawer.
    The builder starts from what is saved each time it opens. */
export function SubtitleStyleControl() {
  const [open, setOpen] = useState(false)
  const layers = localSubtitleStyleStore.get() as SubtitleStyleLayers // re-read on each render; closing the drawer re-renders
  const custom = hasCustomLook(layers.account)
  const preset = SUBTITLE_PRESETS.find((p) => p.id === layers.preset) ?? SUBTITLE_PRESETS[0]!
  return (
    <>
      <span className="pf-style-now">{custom ? 'Custom' : preset.label}</span>
      <button type="button" className="btn" aria-haspopup="dialog" onClick={() => setOpen(true)}>Preview & edit</button>
      {open && (
        <SubtitleDesignProvider><SubtitleDesignPreview onClose={() => setOpen(false)} /></SubtitleDesignProvider>
      )}
    </>
  )
}
