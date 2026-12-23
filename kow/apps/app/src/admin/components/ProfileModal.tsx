import { useEffect, useId, useRef, useState, type FormEvent, type KeyboardEvent, type PointerEvent } from 'react'
import { Checkbox, Drawer, GroupIcon, Menu, MenuIcon, MoreIcon, Select, TextInput, useDebounced, type MenuEntry, DrawerCancel, useChanged } from '@kow/shared'
import type { CustomFormat } from '../api/queries/formats'
import { type QualityProfile, type SizeLimits, useSaveQualityProfile } from '../api/queries/qualities'
import { DeleteProfileDialog } from './DeleteProfileDialog'
import {
  applyMove, cloneDraft, fromProfile, makeGroup, moveChoices, moveItem, moveMember, moveTo, newDraft, problemWith, refusalFor, renameGroup, setAllowed, setCutoff, setLimit, sortedFormats,
  clearSize, setScore, setSize, summary, toInput, ungroup,
  type Draft, type Drop, type Place, type Problem, type ScoreLimits,
} from '../pages/acquisitionModel'
import { FormRow } from './FormRow'
import { FormGroup, FormNotice, ToggleList, ToggleRow } from './ModalForm'
import { ProfileSizeRow } from './ProfileSizeRow'
import './ListPage.css'
import './ProfileModal.css'

interface ProfileModalProps {
  /** The profile being edited; omit to add one. */
  profile?: QualityProfile
  /** A profile to copy into a new one. Ignored when `profile` is set. */
  clone?: QualityProfile
  /** Every quality key with its display name, worst first (as moss lists them), and its global size limits. */
  qualities: { key: string; name: string; limits?: SizeLimits }[]
  /** The custom formats a score can be set for. */
  formats?: CustomFormat[]
  onClose: () => void
  onSaved: (message: string) => void
}

const LIMITS: { name: keyof ScoreLimits; label: string; hint: string }[] = [
  { name: 'min', label: 'Minimum format score', hint: 'kownip refuses a release with a lower score.' },
  { name: 'cutoff', label: 'Upgrade until format score', hint: 'Once a release reaches this score, kownip stops looking for a better one. 0: never stop.' },
  { name: 'minUpgrade', label: 'Minimum format score increment', hint: 'A better release must add at least this much score to count as an upgrade. 1 or more.' },
]

/** The pixels from the top or bottom of the list at which a drag starts to scroll it, and how far it scrolls a frame. */
const SCROLL_EDGE = 48
/** How long after the last edit the score list re-sorts, in milliseconds. */
const SORT_DELAY = 1000
const SCROLL_STEP = 14

/** Add or edit a quality profile in a wide dialog. The left side holds the settings (name, upgrades, score limits
    and a score for each custom format). The right side lists the qualities, best first: tick the ones to accept and
    drag a row by its handle to rank it. In group mode, drag a quality into a group so that it ranks the same as the
    others there, or out of one. The handle also moves with the up and down keys. */
export function ProfileModal({ profile, clone, qualities, formats = [], onClose, onSaved }: ProfileModalProps) {
  const save = useSaveQualityProfile()
  const formId = useId()
  const nameId = useId()
  const cutoffId = useId()
  const [draft, setDraft] = useState<Draft>(() => (profile ? fromProfile(profile) : clone ? cloneDraft(clone) : newDraft(qualities)))
  const changed = useChanged(toInput(draft))
  const [problem, setProblem] = useState<Problem>()
  const [deleting, setDeleting] = useState(false)
  const [grouping, setGrouping] = useState(false)
  const [sizing, setSizing] = useState(false)
  const [drag, setDrag] = useState<{ from: Place; drop: Drop | null } | undefined>(undefined)
  const listRef = useRef<HTMLOListElement>(null)
  const pointer = useRef({ x: 0, y: 0 })
  const frame = useRef(0)
  const refocus = useRef<string | undefined>(undefined)
  const names = new Map(qualities.map((q) => [q.key, q.name]))
  const nameOf = (key: string) => names.get(key) ?? key
  const labelOf = (item: Draft['items'][number]) => item.name ?? nameOf(item.qualities[0] ?? '')

  const change = (next: Draft) => { setDraft(next); setProblem(undefined) }

  // The score list re-sorts a second after the last keystroke, so a row does not jump away while a score is typed.
  const settled = useDebounced(draft.scores, SORT_DELAY)

  // A move by key re-orders the DOM, which drops focus. Put it back on the handle that moved.
  useEffect(() => {
    if (!refocus.current) return
    listRef.current?.querySelector<HTMLElement>(`[data-handle="${CSS.escape(refocus.current)}"]`)?.focus()
    refocus.current = undefined
  }, [draft])

  /** Where a drop at the pointer would go. In group mode a quality over the middle of a group goes into it; over its
      top or bottom edge it goes before or after the group. */
  const dropAt = (from: Place): Drop => {
    const rows = Array.from(listRef.current?.children ?? []) as HTMLElement[]
    const { y } = pointer.current
    const canEnter = grouping && (from.member !== undefined || draft.items[from.item]?.name === undefined)
    for (let i = 0; i < rows.length; i++) {
      const rect = rows[i]!.getBoundingClientRect()
      if (y > rect.bottom) continue
      if (y < rect.top) return { kind: 'item', at: i }
      if (canEnter && draft.items[i]?.name !== undefined) {
        const edge = Math.min(24, rect.height / 4)
        if (y < rect.top + edge) return { kind: 'item', at: i }
        if (y > rect.bottom - edge) return { kind: 'item', at: i + 1 }
        const members = Array.from(rows[i]!.querySelectorAll<HTMLElement>(':scope > .quality-members > li'))
        const at = members.findIndex((m) => { const r = m.getBoundingClientRect(); return y < r.top + r.height / 2 })
        return { kind: 'group', item: i, at: at < 0 ? members.length : at }
      }
      return { kind: 'item', at: y < rect.top + rect.height / 2 ? i : i + 1 }
    }
    return { kind: 'item', at: rows.length }
  }

  const aim = (from: Place) => {
    const drop = dropAt(from)
    setDrag({ from, drop: moveTo(draft, from, drop) === draft ? null : drop })
  }

  const startDrag = (event: PointerEvent<HTMLButtonElement>, from: Place) => {
    if (event.button !== 0) return
    event.currentTarget.setPointerCapture(event.pointerId)
    pointer.current = { x: event.clientX, y: event.clientY }
    aim(from)
    // Scroll the dialog while the pointer rests near its top or bottom edge.
    const body = listRef.current?.closest<HTMLElement>('.drawer-body')
    const tick = () => {
      if (body) {
        const box = body.getBoundingClientRect()
        const { y } = pointer.current
        if (y < box.top + SCROLL_EDGE) body.scrollBy(0, -SCROLL_STEP)
        else if (y > box.bottom - SCROLL_EDGE) body.scrollBy(0, SCROLL_STEP)
      }
      frame.current = requestAnimationFrame(tick)
    }
    frame.current = requestAnimationFrame(tick)
  }

  const moveDrag = (event: PointerEvent<HTMLButtonElement>, from: Place) => {
    if (!drag) return
    pointer.current = { x: event.clientX, y: event.clientY }
    aim(from)
  }

  const endDrag = (event: PointerEvent<HTMLButtonElement>, from: Place, drop: boolean) => {
    if (!drag) return
    cancelAnimationFrame(frame.current)
    pointer.current = { x: event.clientX, y: event.clientY }
    const target = dropAt(from)
    setDrag(undefined)
    if (drop) change(moveTo(draft, from, target))
  }

  /** The up and down keys move a quality one place, as a drag does. */
  const keyMove = (event: KeyboardEvent<HTMLButtonElement>, from: Place, id: string) => {
    const delta = event.key === 'ArrowUp' ? -1 : event.key === 'ArrowDown' ? 1 : 0
    if (delta === 0) return
    event.preventDefault()
    refocus.current = id
    change(from.member === undefined ? moveItem(draft, from.item, delta) : moveMember(draft, from.item, from.member, delta))
  }

  /** The Move menu of a row, as on Sonarr: a step up or down, out of its group, or into a group. */
  const moveMenu = (label: string, from: Place): MenuEntry[] =>
    moveChoices(draft, from).map((choice) => ({
      label: choice.kind === 'up' ? `Move ${label} up`
        : choice.kind === 'down' ? `Move ${label} down`
        : choice.kind === 'out' ? `Move ${label} outside the group`
        : `Move ${label} into ${choice.name}`,
      onSelect: () => change(applyMove(draft, from, choice)),
    }))

  /** The controls of a row, for the whole item or for one quality of a group: a grip to drag, and a menu of moves. */
  const handle = (label: string, from: Place, id: string) => (
    <span className="quality-controls">
      <button
        type="button"
        className="icon-btn quality-handle"
        data-handle={id}
        aria-label={`Move ${label}`}
        onPointerDown={(e) => startDrag(e, from)}
        onPointerMove={(e) => moveDrag(e, from)}
        onPointerUp={(e) => endDrag(e, from, true)}
        onPointerCancel={(e) => endDrag(e, from, false)}
        onKeyDown={(e) => keyMove(e, from, id)}
      >
        <MenuIcon />
      </button>
      <Menu label={`Moves for ${label}`} triggerLabel={`Moves for ${label}`} triggerClassName="icon-btn quality-moves" items={moveMenu(label, from)} disabled={drag !== undefined}>
        <MoreIcon />
      </Menu>
    </span>
  )

  /** `before` or `after` for the row a drop line shows beside; the group a drop goes into. */
  const mark = (index: number, member?: number): { 'data-drop'?: 'before' | 'after'; 'data-drop-into'?: true } => {
    const drop = drag?.drop
    if (!drop) return {}
    const last = draft.items.length
    if (member === undefined) {
      if (drop.kind === 'group') return drop.item === index ? { 'data-drop-into': true } : {}
      if (drop.at === index) return { 'data-drop': 'before' }
      if (drop.at === last && index === last - 1) return { 'data-drop': 'after' }
      return {}
    }
    if (drop.kind !== 'group' || drop.item !== index) return {}
    const count = draft.items[index]?.qualities.length ?? 0
    if (drop.at === member) return { 'data-drop': 'before' }
    if (drop.at === count && member === count - 1) return { 'data-drop': 'after' }
    return {}
  }

  const submit = (event: FormEvent) => {
    event.preventDefault()
    const found = problemWith(draft)
    if (found) return setProblem(found)
    setProblem(undefined)
    save.mutate(
      { id: profile?.id, profile: toInput(draft) },
      {
        onSuccess: (saved) => onSaved(`${profile ? 'Saved' : 'Added'} ${saved.name}.`),
        onError: (error) => setProblem(refusalFor(error)),
      },
    )
  }

  const title = profile ? `Edit ${profile.name}` : 'Add quality profile'
  const nameProblem = problem?.field === 'name' ? problem.text : undefined
  const itemsProblem = problem?.field === 'items' ? problem.text : undefined
  const sizesProblem = problem?.field === 'sizes' && !problem.quality ? problem.text : undefined
  const scoresProblem = problem?.field === 'scores' ? problem.text : undefined
  const limitsProblem = problem?.field === 'limits' ? problem.text : undefined
  const formProblem = problem && !problem.field ? problem.text : undefined
  const cutoffItem = draft.items[draft.cutoff]
  const cutoffValue = cutoffItem?.allowed ? labelOf(cutoffItem) : 'None'
  const cutoffChoices = draft.items.flatMap((item, index) =>
    item.allowed ? [{ label: labelOf(item), checked: index === draft.cutoff, onSelect: () => change(setCutoff(draft, index)) }] : [],
  )

  const footer = (
    <>
      {formProblem && <FormNotice tone="negative">{formProblem}</FormNotice>}
      {profile && (
        <button className="btn danger drawer-foot-start" type="button" aria-label={`Delete ${profile.name}`} onClick={() => setDeleting(true)}>
          Delete
        </button>
      )}
      <DrawerCancel />
      <button className="btn primary" type="submit" form={formId} disabled={save.isPending}>
        {save.isPending ? 'Saving…' : profile ? 'Save' : 'Add profile'}
      </button>
    </>
  )

  return (
    <Drawer title={title} description="The qualities kownip accepts, and when it stops looking for a better file." onClose={onClose} unsaved={changed && !save.isPending} variant="modal" footer={footer}>
      <form id={formId} className="edit-form acq-form mform profile-form" onSubmit={submit} aria-label={title}>
        <div className="acq-cols">
          <div className="acq-col acq-settings">
            <FormGroup title="General">
              <FormRow stacked label="Name" htmlFor={nameId} error={nameProblem}>
                <TextInput
                  id={nameId}
                  value={draft.name}
                  onChange={(e) => change({ ...draft, name: e.target.value })}
                  maxLength={100}
                  autoComplete="off"
                  aria-invalid={nameProblem ? true : undefined}
                  data-autofocus={profile ? undefined : ''}
                />
              </FormRow>

              <FormRow stacked label="Upgrade until" id={cutoffId} hint="Once a file reaches this quality, kownip stops looking for a better quality.">
                <Select field name="Upgrade until" value={cutoffValue} items={cutoffChoices} />
              </FormRow>

              <ToggleList>
                <ToggleRow
                  label="Upgrades allowed"
                  hint="Replace a file with a better one. If off, a file is replaced only while it is below the quality in Upgrade until."
                  checked={draft.upgradeAllowed}
                  onChange={(on) => change({ ...draft, upgradeAllowed: on })}
                />
              </ToggleList>
            </FormGroup>

            <FormGroup title="Format scores" error={limitsProblem}>
              {LIMITS.map(({ name, label, hint }) => (
                <FormRow stacked key={name} label={label} htmlFor={`${formId}-${name}`} hint={hint}>
                  <TextInput
                    id={`${formId}-${name}`}
                    className="acq-number"
                    inputMode="numeric"
                    autoComplete="off"
                    value={draft.limits[name]}
                    aria-invalid={limitsProblem ? true : undefined}
                    onChange={(e) => change(setLimit(draft, name, e.target.value))}
                  />
                </FormRow>
              ))}
            </FormGroup>
          </div>

          <div className="acq-col acq-scores">
            <FormGroup
              title="Custom formats"
              columns={1}
              lead="A release gets the score of every custom format it matches. A higher score is better. Leave a score empty for no score."
              error={scoresProblem}
            >
              {formats.length === 0 ? (
                <p className="form-row-hint">There are no custom formats yet. Add one on the Formats tab.</p>
              ) : (
                <div className="score-table">
                  <div className="score-head"><span>Custom format</span><span>Score</span></div>
                  <ul>
                    {sortedFormats(formats, settled).map((format) => (
                      <li key={format.id} className="profile-score">
                        <label htmlFor={`${formId}-score-${format.id}`}>{format.name}</label>
                        <TextInput
                          id={`${formId}-score-${format.id}`}
                          className="acq-number"
                          inputMode="numeric"
                          autoComplete="off"
                          value={draft.scores[format.id] ?? ''}
                          aria-invalid={scoresProblem ? true : undefined}
                          onChange={(e) => change(setScore(draft, format.id, e.target.value))}
                        />
                      </li>
                    ))}
                  </ul>
                </div>
              )}
            </FormGroup>
          </div>

          <div className="acq-col acq-qualities">
            <FormGroup
              title="Qualities"
              columns={1}
              lead={sizing
                ? 'Set the size limits of this profile for a quality. A quality you leave alone uses the sizes from the Quality page.'
                : grouping
                  ? 'Drag a quality by its handle. Drop it in a group to rank it the same as the others there.'
                  : 'A quality higher in the list is better. Qualities in one group rank the same. kownip accepts only the ticked qualities.'}
              error={itemsProblem ?? sizesProblem}
            >
              <div className="quality-tools">
                <button type="button" className="btn primary" aria-pressed={grouping} disabled={sizing} onClick={() => setGrouping(!grouping)}>
                  {grouping ? 'Done editing groups' : 'Edit groups'}
                </button>
                <button type="button" className="btn" aria-pressed={sizing} disabled={grouping} onClick={() => setSizing(!sizing)}>
                  {sizing ? 'Done editing sizes' : 'Edit sizes'}
                </button>
              </div>
              {sizing ? (
                <ul className="psize-list" aria-label="Size limits of this profile">
                  {draft.items.flatMap((item) => item.qualities.map((key) => ({ key, allowed: item.allowed }))).flatMap(({ key, allowed }) => {
                    const global = qualities.find((q) => q.key === key)?.limits
                    if (!global) return []
                    return [(
                      <ProfileSizeRow
                        key={key}
                        name={nameOf(key)}
                        global={global}
                        own={draft.sizes[key]}
                        allowed={allowed}
                        problem={problem?.field === 'sizes' && problem.quality === key ? problem.text : undefined}
                        onChange={(limits) => change(setSize(draft, key, limits, global))}
                        onClear={() => change(clearSize(draft, key))}
                      />
                    )]
                  })}
                </ul>
              ) : (
              <ol className="quality-list" ref={listRef} data-grouping={grouping || undefined} data-dragging={drag ? '' : undefined}>
                {draft.items.map((item, index) => {
                  const label = labelOf(item)
                  const isGroup = item.name !== undefined
                  const stepId = `item:${item.qualities.join(',')}`
                  const dragging = drag?.from.item === index && drag.from.member === undefined
                  return (
                    <li
                      key={item.qualities.join(',')}
                      className="quality-row"
                      data-allowed={item.allowed || undefined}
                      data-cutoff={draft.cutoff === index || undefined}
                      data-group={isGroup || undefined}
                      data-dragging={dragging || undefined}
                      {...mark(index)}
                    >
                      <div className="quality-line">
                        {!grouping && (
                          <label className="quality-pick">
                            <Checkbox
                              aria-label={`Allow ${label}`}
                              checked={item.allowed}
                              onChange={(e) => change(setAllowed(draft, index, e.target.checked))}
                            />
                            <span className="quality-name">{label}</span>
                          </label>
                        )}
                        {grouping && !isGroup && (
                          <>
                            <button type="button" className="icon-btn quality-make" aria-label={`Make ${label} a group`} onClick={() => change(makeGroup(draft, index, nameOf))}>
                              <GroupIcon />
                            </button>
                            <span className="quality-name">{label}</span>
                          </>
                        )}
                        {grouping && isGroup && (
                          <>
                            <GroupIcon className="quality-group-mark" aria-hidden="true" />
                            <TextInput
                              className="quality-group-name"
                              aria-label={`Group name for ${item.qualities.map(nameOf).join(', ')}`}
                              value={item.name ?? ''}
                              onChange={(e) => change(renameGroup(draft, index, e.target.value))}
                            />
                            <button type="button" className="btn text quality-ungroup" aria-label={`Ungroup ${label}`} onClick={() => change(ungroup(draft, index))}>
                              Ungroup
                            </button>
                          </>
                        )}
                        {isGroup && !grouping && (
                          <span className="quality-tags">
                            {item.qualities.map((key) => <span key={key} className="acq-chip">{nameOf(key)}</span>)}
                          </span>
                        )}
                        {handle(label, { item: index }, stepId)}
                      </div>
                      {isGroup && grouping && (
                        <ul className="quality-members" aria-label={`Qualities in ${label}`}>
                          {item.qualities.map((key, member) => (
                            <li
                              key={key}
                              className="quality-member"
                              data-dragging={(drag?.from.item === index && drag.from.member === member) || undefined}
                              {...mark(index, member)}
                            >
                              <span className="quality-name">{nameOf(key)}</span>
                              {handle(nameOf(key), { item: index, member }, `member:${key}`)}
                            </li>
                          ))}
                        </ul>
                      )}
                    </li>
                  )
                })}
              </ol>
              )}
            </FormGroup>
          </div>
        </div>

        <p className="profile-summary" role="status">{summary(draft, nameOf)}</p>
      </form>

      {profile && deleting && (
        <DeleteProfileDialog profile={profile} onDeleted={onSaved} onCancel={() => setDeleting(false)} />
      )}
    </Drawer>
  )
}
