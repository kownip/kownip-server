import { useEffect, useId, useRef, useState } from 'react'
import { Checkbox, ChoiceList, Collapse, Drawer, DrawerCancel, ErrorPanel, FoldToggle, Segmented, SkeletonBar, TextInput, usePhoneLayout } from '@kow/shared'
import { FormNotice, FormSections } from './ModalForm'
import { Change, FormatItem, FormatPick, Notes, stateText } from './RuleTransfer'
import { useAcquisitionDefaults, useQualities } from '../api/queries/qualities'
import { useImportRules } from '../api/queries/ruleFiles'
import { useRulePreset, useRulePresets, type RulePreset, type RulePresetGroup, type RulePresetKind, type RulePresetReading, type RulePresets } from '../api/queries/rulePresets'
import { refusalText, startChoices, storedText, undecided, type Choices } from '../pages/ruleFileModel'
import {
  KINDS, groupCount, introText, pickedOf, presetBody, presetGroups, presetSaveLabel, presetScores, presetSizes, setFormat, setGroup, sourceText, startPicks, stepsText,
  takenFormats, unscored, type Picks,
} from '../pages/rulePresetModel'
import './ListPage.css'
import './RuleTransfer.css'
import './RulePresets.css'

/** The groups and the formats that show before "Show more". */
const FIRST_GROUPS = 5
const FIRST_FORMATS = 8

/** The choices of a person in the second step, for the reading they were made in. */
interface Draft { of: RulePresetReading; picks: Picks; choices: Choices; sizes: boolean }

const startDraft = (preset: RulePresetReading): Draft => ({ of: preset, picks: startPicks(preset), choices: startChoices(preset.reading), sizes: true })

/** The ready-made quality profiles of the TRaSH Guides: pick one, see all of it, store it with its custom formats and
    scores. The second step is the review of an import (RuleTransfer) with the guide's groups of formats to take or leave.
    Both steps are one dialog. */
export function PresetsDialog({ onClose, onSaved }: { onClose: () => void; onSaved: (message: string) => void }) {
  const phone = usePhoneLayout()
  const presets = useRulePresets()
  const [kind, setKind] = useState<RulePresetKind>('movies')
  const [picked, setPicked] = useState<string>()
  const [open, setOpen] = useState<RulePreset>()
  const reading = useRulePreset(open?.id)
  const qualities = useQualities().data?.items ?? []
  // moss makes the first profile the default of the server.
  const defaults = useAcquisitionDefaults().data
  const first = !!defaults && !defaults.profile_id
  const save = useImportRules()
  const [draft, setDraft] = useState<Draft>()
  const [edited, setEdited] = useState(false)
  const [error, setError] = useState<string>()
  const body = useRef<HTMLDivElement>(null)

  if (reading.data && draft?.of !== reading.data) setDraft(startDraft(reading.data))

  // A step starts at its top, with focus on its first control: the one that had it is gone.
  const step = open && draft ? 'review' : open ? 'loading' : 'pick'
  const shown = useRef(step)
  useEffect(() => {
    if (shown.current === step) return
    shown.current = step
    if (!body.current) return
    body.current.scrollTop = 0
    body.current.querySelector<HTMLElement>(step === 'review' ? '[data-autofocus]' : 'input:checked')?.focus()
  }, [step])

  const groups = presets.data ? presetGroups(presets.data.items, kind) : []
  const chosen = groups.flatMap((group) => group.items).find((item) => item.id === picked) ?? groups[0]?.items[0]

  const back = () => { setOpen(undefined); setDraft(undefined); setEdited(false); setError(undefined) }
  const change = (patch: Partial<Draft>) => { setDraft((now) => now && { ...now, ...patch }); setEdited(true); setError(undefined) }

  const request = open && draft ? presetBody(draft.of, draft.picks, draft.choices, draft.sizes) : undefined
  const waits = draft ? undecided(draft.of.reading, draft.choices).some((f) => draft.picks.has(f.ref)) : false
  const store = () => {
    if (!request) return
    setError(undefined)
    save.mutate(request, {
      onSuccess: (stored) => onSaved(`${storedText(stored)} ${first ? 'The profile is the server default.' : 'Choose the profile in a library to use it.'}`),
      onError: (err) => setError(refusalText(err)),
    })
  }

  return (
    <Drawer
      title={open ? `Add “${open.name}”` : 'Presets'}
      onClose={onClose}
      unsaved={edited && !save.isPending}
      variant={phone ? 'bottom' : 'modal'}
      className="rule-transfer rule-presets"
      bodyRef={body}
      back={open ? { label: 'Back to the presets', onBack: back, asks: true } : undefined}
      footer={
        <>
          {error && <FormNotice tone="negative">{error}</FormNotice>}
          {presets.data && <span className="drawer-foot-start guide-source">{sourceText(presets.data.source)}</span>}
          <DrawerCancel />
          {open
            ? <button className="btn primary" type="button" disabled={!request || save.isPending || waits || !request.profiles[0]?.name} onClick={store}>
                {save.isPending ? 'Saving…' : request ? presetSaveLabel(request) : 'Add profile'}
              </button>
            : <button className="btn primary" type="button" disabled={!chosen} onClick={() => setOpen(chosen)}>Continue</button>}
        </>
      }
    >
      {open
        ? draft && request
          ? <Review draft={draft} intro={introText(request, [...draft.picks].filter((ref) => draft.choices.formats[ref] === 'here').length, first)} sizes={presetSizes(draft.of, qualities)} onChange={change} />
          : reading.isError
            ? <ErrorPanel error={reading.error} title="Couldn't read the preset" onRetry={() => void reading.refetch()} />
            : <Loading />
        : presets.data
          ? <Picker source={presets.data.source} groups={groups} kind={kind} chosen={chosen} onKind={setKind} onPick={setPicked} />
          : presets.isError
            ? <ErrorPanel error={presets.error} title="Couldn't load the presets" onRetry={() => void presets.refetch()} />
            : <Loading />}
    </Drawer>
  )
}

const Loading = () => (
  <div className="rule-review" role="status" aria-label="Loading">
    <SkeletonBar width="80%" />
    <SkeletonBar width="60%" />
    <SkeletonBar width="70%" />
  </div>
)

function Picker({ source, groups, kind, chosen, onKind, onPick }: {
  source: RulePresets['source']
  groups: ReturnType<typeof presetGroups>
  kind: RulePresetKind
  chosen?: RulePreset
  onKind: (kind: RulePresetKind) => void
  onPick: (id: string) => void
}) {
  const id = useId()
  const section = (index: number) => `${id}-${kind}-${index}`
  return (
    <div className="guide-picker">
      <p className="drawer-note">
        Ready-made quality profiles from the <a href={source.url} target="_blank" rel="noreferrer">{source.name}</a>, with their custom formats and scores. You see all of it before anything is saved.
      </p>
      <Segmented label="Presets for" options={KINDS.map((k) => k.value)} labels={Object.fromEntries(KINDS.map((k) => [k.value, k.label]))} value={kind}
        onChange={(next) => onKind(next as RulePresetKind)} />
      <FormSections
        label="Groups of presets"
        value={section(Math.max(0, groups.findIndex((group) => group.items.some((item) => item.id === chosen?.id))))}
        // The first preset of the group is picked with it, so Continue is always about a preset that shows.
        onChange={(next) => { const group = groups.find((_, index) => section(index) === next); if (group) onPick(group.items[0]!.id) }}
        sections={groups.map((group, index) => ({
          id: section(index),
          title: group.name,
          count: group.items.length,
          content: (
            <ChoiceList stacked label={`${group.name} presets`} value={chosen?.id ?? ''} onChange={onPick}
              choices={group.items.map((item) => ({ value: item.id, label: item.name, hint: stepsText(item) }))} />
          ),
        }))}
      />
    </div>
  )
}

function Review({ draft, intro, sizes, onChange }: { draft: Draft; intro: string; sizes: ReturnType<typeof presetSizes>; onChange: (patch: Partial<Draft>) => void }) {
  const { of: preset, picks, choices } = draft
  const { reading } = preset
  const [allGroups, setAllGroups] = useState(false)
  const [allFormats, setAllFormats] = useState(false)
  const scores = presetScores(preset)
  const names = new Map(reading.formats.map((f) => [f.ref, f.name]))
  const profile = reading.profiles[0]
  const name = choices.profiles[0]?.name ?? ''
  // The groups the guide takes come first; a group that a person took stays in its place.
  const groups = [...preset.groups].sort((a, b) => Number(b.default) - Number(a.default))
  const taken = takenFormats(preset, picks)
  const left = unscored(preset, picks)
  return (
    <div className="rule-review">
      <p className="drawer-note" role="status">{intro}</p>
      {reading.notes.length > 0 && <Notes notes={reading.notes} />}

      <section aria-label="Quality profile">
        <h3>Profile</h3>
        <ul className="rule-items">
          <li className="rule-item">
            <div className="rule-item-head">
              <TextInput aria-label="Name of the profile" value={name} maxLength={100} autoComplete="off" data-autofocus="" aria-invalid={name.trim() ? undefined : true}
                onChange={(e) => onChange({ choices: { ...choices, profiles: [{ add: true, name: e.target.value }] } })} />
            </div>
            {profile && profile.notes.length > 0 && <Notes notes={profile.notes} />}
          </li>
        </ul>
      </section>

      {groups.length > 0 && (
        <section aria-label="Format groups">
          <h3>Format groups</h3>
          <ul className="rule-items">
            {(allGroups ? groups : groups.slice(0, FIRST_GROUPS)).map((group) => (
              <GroupItem key={group.name} group={group} picks={picks} names={names} scores={scores}
                onGroup={(on) => onChange({ picks: setGroup(preset, picks, group, on) })}
                onFormat={(ref, on) => onChange({ picks: setFormat(preset, picks, ref, on) })} />
            ))}
          </ul>
          <More hidden={allGroups ? 0 : groups.length - FIRST_GROUPS} what="groups" onShow={() => setAllGroups(true)} />
        </section>
      )}

      <section aria-label="Custom formats">
        <h3>Custom formats and scores</h3>
        <ul className="rule-items">
          {(allFormats ? taken : taken.slice(0, FIRST_FORMATS)).map((format) => (
            <FormatItem key={format.ref} format={format} score={scores.get(format.ref) ?? 0} state={stateText(format, choices.formats[format.ref], false)}
              control={<FormatPick kind="quality-profiles" format={format} choices={choices} onChange={(next) => onChange({ choices: next })} />} />
          ))}
        </ul>
        <More hidden={allFormats ? 0 : taken.length - FIRST_FORMATS} what="custom formats" onShow={() => setAllFormats(true)} />
        {left > 0 && <p className="guide-note">{left} {left === 1 ? 'format' : 'formats'} of the guide {left === 1 ? 'has' : 'have'} no score in this profile and {left === 1 ? 'is' : 'are'} left out.</p>}
      </section>

      {sizes.length > 0 && (
        <section aria-label="Sizes">
          <h3>Sizes in this profile</h3>
          <ul className="rule-items">
            <li className="rule-item">
              <div className="rule-item-head"><Checkbox label="Use the guide's sizes in this profile" checked={draft.sizes} onChange={(e) => onChange({ sizes: e.target.checked })} /></div>
              <p className="guide-note">The Quality page does not change. Sizes are in MB per minute.</p>
              <div className="guide-sizes" data-off={draft.sizes ? undefined : ''}>
                {sizes.map((size) => (
                  <div key={size.key} className="guide-size">
                    <span>{size.name}</span>
                    <dl className="rule-changes">{size.changes.map((each) => <Change key={each.label} {...each} />)}</dl>
                  </div>
                ))}
              </div>
            </li>
          </ul>
        </section>
      )}
    </div>
  )
}

function More({ hidden, what, onShow }: { hidden: number; what: string; onShow: () => void }) {
  return hidden > 0 ? <button type="button" className="card-more guide-more" aria-label={`Show ${hidden} more ${what}`} onClick={onShow}>Show {hidden} more</button> : null
}

/** A group of formats of the guide: take it or leave it as a whole, or unfold it and choose each format. */
function GroupItem({ group, picks, names, scores, onGroup, onFormat }: {
  group: RulePresetGroup
  picks: Picks
  names: Map<string, string>
  scores: Map<string, number>
  onGroup: (on: boolean) => void
  onFormat: (ref: string, on: boolean) => void
}) {
  const [open, setOpen] = useState(false)
  return (
    <li className="rule-item guide-group">
      <div className="rule-item-head">
        <Checkbox label={group.name} checked={pickedOf(group, picks).length > 0} onChange={(e) => onGroup(e.target.checked)} />
        <FoldToggle className="guide-fold" open={open} label={`${open ? 'Hide' : 'Show'} the formats of ${group.name}`} onToggle={() => setOpen(!open)}>
          <span className="rule-item-state">{groupCount(group, picks)}</span>
        </FoldToggle>
      </div>
      <Collapse open={open}>
        <div className="guide-formats">
          {group.description && <p className="guide-note">{group.description}</p>}
          <ul aria-label={`Formats of ${group.name}`}>
            {group.formats.map((ref) => (
              <li key={ref}>
                <Checkbox label={names.get(ref) ?? ref} checked={picks.has(ref)} onChange={(e) => onFormat(ref, e.target.checked)} />
                <span className="rule-score">{(scores.get(ref) ?? 0).toLocaleString('en-GB')}</span>
              </li>
            ))}
          </ul>
        </div>
      </Collapse>
    </li>
  )
}
