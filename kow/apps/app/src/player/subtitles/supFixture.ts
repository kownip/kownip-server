/** Test data: a `.sup` document made of display sets, and a reader of one. The picture of a set is a number, in its palette. */

const segment = (time: number, type: number, body: number[]) => {
  const ticks = Math.round(time * 90_000)
  return [0x50, 0x47, ticks >>> 24, (ticks >>> 16) & 255, (ticks >>> 8) & 255, ticks & 255, 0, 0, 0, 0, type, body.length >> 8, body.length & 255, ...body]
}

/** One display set at `time` (seconds). No `picture`: it clears the screen. */
export const set = (time: number, picture?: number): number[] => [
  ...segment(time, 0x16, [0, 0, 0, 0, 0, 0, 0, 0x80, 0, 0, picture === undefined ? 0 : 1]),
  ...(picture === undefined ? [] : segment(time, 0x14, [picture, 0])),
  ...segment(time, 0x80, []),
]
export const sup = (...sets: number[][]) => new Uint8Array(sets.flat())

/** The sets of a document, as libpgs reads them. */
export function readSets(buffer: ArrayBuffer): { ticks: number; picture?: number }[] {
  const view = new DataView(buffer)
  const out: { ticks: number; picture?: number }[] = []
  let now: { ticks: number; picture?: number } = { ticks: 0 }
  for (let at = 0; at < view.byteLength; at += 13 + view.getUint16(at + 11)) {
    if (view.getUint16(at) !== 0x5047) throw new Error('Invalid magic number!')
    const type = view.getUint8(at + 10)
    if (type === 0x16) now = { ticks: view.getInt32(at + 2) } // signed, as libpgs reads it
    if (type === 0x14) now.picture = view.getUint8(at + 13)
    if (type === 0x80) out.push(now)
  }
  return out
}
