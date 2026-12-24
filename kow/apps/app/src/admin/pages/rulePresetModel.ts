/* The logic of the Presets dialog with no screen: which formats of a preset are taken, and what is stored. The choices
   for each format are those of an import (`ruleFileModel`). */
import type { Quality } from '../api/queries/qualities'
import type { RuleFileFormat, RuleImportInput } from '../api/queries/ruleFiles'
import type { RuleOrigin, RulePreset, RulePresetGroup, RulePresetKind, RulePresetReading, RulePresetSource } from '../api/queries/rulePresets'
import { importBody, plural, qualityChanges, type Choices } from './ruleFileModel'
import { dateText } from '../dates'

export const KINDS: { value: RulePresetKind; label: string }[] = [{ value: 'movies', label: 'Movies' }, { value: 'series', label: 'Series' }]

/** The presets of a kind by the guide's groups, in the order of the guide. */
export function presetGroups(items: RulePreset[], kind: RulePresetKind): { name: string; items: RulePreset[] }[] {
  const groups = new Map<string, RulePreset[]>()
  for (const item of items) if (item.kind === kind) groups.set(item.group, [...(groups.get(item.group) ?? []), item])
  return [...groups].map(([name, list]) => ({ name, items: list }))
}

const MAX_STEPS = 6
/** The steps of a preset in one line, best first. */
export const stepsText = ({ qualities }: RulePreset) =>
  qualities.length <= MAX_STEPS ? qualities.join(', ') : `${qualities.slice(0, MAX_STEPS - 1).join(', ')} and ${qualities.length - MAX_STEPS + 1} more`

/** The `ref`s of the formats that are taken. */
export type Picks = ReadonlySet<string>

/** `picks` with `refs` added. Of the formats that exclude each other, the one added last stays. */
function add(preset: RulePresetReading, picks: Picks, refs: string[]): Picks {
  const next = new Set(picks)
  for (const ref of refs) {
    for (const set of preset.exclusive) if (set.includes(ref)) for (const other of set) next.delete(other)
    next.add(ref)
  }
  return next
}

/** What the guide takes: the formats of the profile itself, and its own choice of each default group. */
export function startPicks(preset: RulePresetReading): Picks {
  const grouped = new Set(preset.groups.flatMap((group) => group.formats))
  const own = preset.reading.formats.filter((f) => !grouped.has(f.ref)).map((f) => f.ref)
  return preset.groups.filter((group) => group.default).reduce<Picks>((picks, group) => add(preset, picks, group.picked), new Set(own))
}

export const pickedOf = (group: RulePresetGroup, picks: Picks) => group.formats.filter((ref) => picks.has(ref))

/** Takes a group (the guide's choice, or all of it when the guide has none), or leaves all of it. */
export function setGroup(preset: RulePresetReading, picks: Picks, group: RulePresetGroup, on: boolean): Picks {
  if (on) return add(preset, picks, group.picked.length > 0 ? group.picked : group.formats)
  return new Set([...picks].filter((ref) => !group.formats.includes(ref)))
}

export function setFormat(preset: RulePresetReading, picks: Picks, ref: string, on: boolean): Picks {
  if (on) return add(preset, picks, [ref])
  const next = new Set(picks)
  next.delete(ref)
  return next
}

/** How much of a group is taken: "12 formats", or "1 of 2" when that is not all of it. */
export function groupCount(group: RulePresetGroup, picks: Picks): string {
  const [taken, all] = [pickedOf(group, picks).length, group.formats.length]
  return taken > 0 && taken < all ? `${taken} of ${all}` : `${all} ${all === 1 ? 'format' : 'formats'}`
}

/** The score of each format, by `ref`. */
export const presetScores = (preset: RulePresetReading): Map<string, number> =>
  new Map((preset.reading.profiles[0]?.profile?.scores ?? []).map((score) => [score.format, score.score]))

/** The formats that are taken: the ones that need a look first, then the new ones, then the ones that are here. */
export function takenFormats(preset: RulePresetReading, picks: Picks): RuleFileFormat[] {
  const order = { clash: 0, changed: 0, older: 0, left_out: 0, new: 1, same: 2 }
  const rank = (f: RuleFileFormat) => (f.needs_choice ? 0 : order[f.state])
  return preset.reading.formats.filter((f) => picks.has(f.ref)).sort((a, b) => rank(a) - rank(b))
}

/** The formats that have no score in this profile, so they do not come with it. */
export const unscored = (preset: RulePresetReading, picks: Picks) =>
  preset.groups.reduce((sum, group) => sum + (pickedOf(group, picks).length > 0 ? group.unscored : 0), preset.unscored)

/** The request that stores the preset. A format that is not taken leaves the profile's scores too. */
export function presetBody(preset: RulePresetReading, picks: Picks, choices: Choices, sizes: boolean): Required<RuleImportInput> {
  const formats = Object.fromEntries(Object.entries(choices.formats).map(([ref, choice]) => [ref, picks.has(ref) ? choice : 'skip' as const]))
  const body = importBody(preset.reading, { ...choices, formats })
  return sizes ? body : { ...body, profiles: body.profiles.map((profile) => ({ ...profile, sizes: [] })) }
}

/** The size limits of the preset that differ from the ones of the server, best quality first. A quality the profile does
    not accept has no effect, so it is not shown. */
export function presetSizes(preset: RulePresetReading, qualities: Quality[]) {
  const profile = preset.reading.profiles[0]?.profile
  const accepted = (profile?.items ?? []).filter((item) => item.allowed).flatMap((item) => item.qualities).reverse()
  return accepted.flatMap((key) => {
    const size = profile?.sizes?.find((each) => each.quality === key)
    const here = qualities.find((each) => each.key === key)
    if (!size || !here) return []
    const limits = { min: size.min, preferred: size.preferred, max: size.max }
    const changes = qualityChanges({ quality: key, name: here.name, limits, title: null, current_limits: here.limits, current_title: here.title, changed: true })
    return changes.length > 0 ? [{ key, name: here.name, changes }] : []
  })
}

/** What Save does, over the list. `here`: how many of the formats are here and used as they are. `first`: this server has
    no profile yet, and moss makes the first one its default. */
export function introText(body: Required<RuleImportInput>, here: number, first: boolean): string {
  const fresh = body.formats.length
  const added = `This adds 1 quality profile${fresh > 0 ? ` and ${plural(fresh, 'custom-formats')}` : ''}.`
  const used = here === 0 ? '' : fresh > 0 ? ` ${here} ${here === 1 ? 'is' : 'are'} already here.` : ' All its custom formats are already here.'
  return `${added}${used} Nothing is saved yet. ${first ? 'As your first profile it becomes the server default.' : 'No library uses the profile until you choose it there.'}`
}

export const presetSaveLabel = ({ formats }: Required<RuleImportInput>) =>
  formats.length > 0 ? `Add profile and ${formats.length} ${formats.length === 1 ? 'format' : 'formats'}` : 'Add profile'

/** A date with no time, so no time zone can move it. */
const dayOf = (iso: string) => dateText(`${iso}T00:00:00Z`, 'UTC')

/** The guide, and the version of it that moss has. */
export const sourceText = (source: RulePresetSource) => `${source.name}, ${dayOf(source.date)} (${source.commit.slice(0, 7)})`

/** Where a format or a profile came from, in the words of its card and its table cell. Empty: a person made it. */
export function originWords(origin: RuleOrigin | undefined): string[] {
  if (!origin) return []
  return ['TRaSH Guides', ...(origin.changed ? ['changed here'] : []), ...(origin.newer ? ['a newer version exists'] : [])]
}

export function originTip(origin: RuleOrigin | undefined): string | undefined {
  if (!origin) return undefined
  return `Added from the TRaSH Guides of ${dayOf(origin.date)}.${origin.newer ? ' kownip has a newer version now. This one stays as it is.' : ''}`
}
