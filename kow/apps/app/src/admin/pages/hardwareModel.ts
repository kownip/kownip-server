import type { TranscodeBackend, TranscodeHardware } from '../api/queries/settings'

/** The backends the probe found usable on this machine. Software is the fallback, never a choice. Two GPUs can pass with
    the same backend: kownip encodes on the first one, so only that one counts. */
export const usableBackends = (backends: TranscodeBackend[] | undefined): TranscodeBackend[] =>
  (backends ?? []).filter((b, i, all) => b.usable && b.name !== 'software' && all.findIndex((o) => o.usable && o.name === b.name) === i)

/** What the hardware encoding choice lists: the usable backends, plus the saved value when it is not among them
    (a legacy `smart`, or a backend that failed this time), so the row still shows what is set. */
export function backendChoices(backends: TranscodeBackend[] | undefined, saved: string): string[] {
  const names = usableBackends(backends).map((b) => b.name)
  return saved !== 'none' && saved !== '' && !names.includes(saved) ? [...names, saved] : names
}

/** The backend switching hardware acceleration on starts with: the fastest the probe measured, preferring the ones
    the project has verified. Undefined when nothing is usable. */
export function defaultBackend(backends: TranscodeBackend[] | undefined): string | undefined {
  const usable = usableBackends(backends)
  const pool = usable.some((b) => !b.experimental) ? usable.filter((b) => !b.experimental) : usable
  return pool.toSorted((a, b) => b.speed - a.speed)[0]?.name
}

/** Hardware acceleration is on when a backend (or the legacy `smart`) is saved. */
export const hardwareOn = (saved: string): boolean => saved !== '' && saved !== 'none'

export interface Advice {
  title: string
  text: string
}

const rate = (b: TranscodeBackend) => `${b.speed.toFixed(1)}× realtime`

/** What would serve this machine better than the saved choice, from what the probe measured. Undefined when the choice
    is already a good one (or not every encoder is tested yet). Hardware is worth it when the best verified encoder beats software
    (or, with no software figure, runs at twice realtime). */
export function advise(report: TranscodeHardware | undefined, mode: string): Advice | undefined {
  if (!report || report.backends.length === 0 || report.testing.length > 0) return undefined
  const { backends } = report
  const on = hardwareOn(mode)
  const chosen = usableBackends(backends).find((b) => b.name === mode)
  if (on && !chosen) {
    return { title: 'Not usable here', text: `${mode} did not pass its test on this machine, so new streams are encoded in software. Pick one of the encoders found below.` }
  }
  const name = defaultBackend(backends)
  const best = name ? backends.find((b) => b.name === name) : undefined
  if (!best) return undefined
  const software = backends.find((b) => b.name === 'software' && b.usable)
  const worth = software ? best.speed > software.speed : best.speed >= 2
  if (worth && !on) {
    return { title: 'Worth turning on', text: `The best hardware encoder for this machine is ${best.name}, which runs at ${rate(best)}${software ? `, against ${rate(software)} in software` : ''}. Turn hardware acceleration on to use it.` }
  }
  if (!worth && on) {
    return { title: 'Software is the better fit', text: `The best hardware encoder for this machine, ${best.name}, runs at ${rate(best)}${software ? `, while software runs at ${rate(software)}` : ''}. Turn hardware acceleration off to encode in software.` }
  }
  if (on && chosen && chosen.name !== best.name && best.speed > chosen.speed * 1.25) {
    return { title: 'A faster encoder is available', text: `The best hardware encoder for this machine is ${best.name}, which runs at ${rate(best)}, against ${rate(chosen)} for ${chosen.name}. Choose it as the Hardware Encoder.` }
  }
  return undefined
}
