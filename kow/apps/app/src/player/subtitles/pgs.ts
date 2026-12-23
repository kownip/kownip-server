/** The bytes of a PGS track (`.sup`). libpgs can only load one whole document, so the segments of the feed are joined here. A
    `.sup` is a row of segments, each behind a 13-byte head: `PG`, the time and the decoding time (90 kHz), the type and the
    size. A display set is the segments up to an end segment. It changes the whole screen at the time of its composition segment:
    a picture shows until the next display set. */

const HEAD = 13
const COMPOSITION = 0x16
const END = 0x80
const TYPES = [0x14, 0x15, COMPOSITION, 0x17, END]
const CLOCK = 90_000
/** The latest time that libpgs can read: it takes the four bytes as a signed number. */
const LAST = 0x7fff_ffff

/** Whole display sets, and the time of each one in 90 kHz ticks. */
export interface PgsPiece {
  bytes: Uint8Array
  times: number[]
}

/** The display sets of a feed segment, up to the first byte that is not `.sup`: libpgs refuses a whole document for one bad byte,
    so a damaged end costs only its own pictures. */
export function readSup(bytes: Uint8Array): PgsPiece {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  const times: number[] = []
  let good = 0
  let time: number | undefined
  for (let at = 0; at + HEAD <= bytes.length;) {
    const type = view.getUint8(at + 10)
    const next = at + HEAD + view.getUint16(at + 11)
    if (view.getUint16(at) !== 0x5047 || !TYPES.includes(type) || next > bytes.length) break
    if (type === COMPOSITION) time = view.getUint32(at + 2)
    if (type === END) {
      if (time === undefined) break
      times.push(time)
      time = undefined
      good = next
    }
    at = next
  }
  return { bytes: bytes.subarray(0, good), times }
}

/** A display set without a picture. It clears the screen, and as an epoch start it ends the search of libpgs for the palettes and
    objects of older sets. */
function blank(time: number): PgsPiece {
  const bytes = new Uint8Array(HEAD + 11 + HEAD)
  const view = new DataView(bytes.buffer)
  const head = (at: number, type: number, size: number) => {
    view.setUint16(at, 0x5047)
    view.setUint32(at + 2, time)
    view.setUint8(at + 10, type)
    view.setUint16(at + 11, size)
  }
  head(0, COMPOSITION, 11)
  view.setUint8(HEAD + 7, 0x80) // the composition state "epoch start"
  head(HEAD + 11, END, 0)
  return { bytes, times: [time] }
}

/** A feed segment that is held: its position in the playlist, and where it ends, in seconds on the clock of the file. */
export interface HeldPiece extends PgsPiece {
  position: number
  end: number
}

export interface PgsDocument {
  buffer: ArrayBuffer
  /** The time of each display set in it. */
  times: number[]
}

/** One document of the held segments, with `lead` (one or more) blanks before them and one at the end of time, because libpgs
    never shows the last display set. Where the next segment is not held, the screen is cleared at the border: the display set
    that ends the picture is not known. */
export function joinPieces(held: Iterable<HeldPiece>, lead: number): PgsDocument {
  const row = [...held].sort((a, b) => a.position - b.position)
  const parts: PgsPiece[] = Array.from({ length: lead }, () => blank(0))
  row.forEach((piece, i) => {
    parts.push(piece)
    if (row[i + 1]?.position !== piece.position + 1) parts.push(blank(Math.round(piece.end * CLOCK)))
  })
  parts.push(blank(LAST))
  const bytes = new Uint8Array(parts.reduce((sum, p) => sum + p.bytes.length, 0))
  let at = 0
  for (const p of parts) { bytes.set(p.bytes, at); at += p.bytes.length }
  return { buffer: bytes.buffer, times: parts.flatMap((p) => p.times) }
}

/** The display set that libpgs shows at `seconds`, by its own rule (`getIndexFromTimestamps`). */
export function indexAt(times: number[], seconds: number): number {
  const time = seconds * CLOCK
  return times.findIndex((t) => t > time) - 1
}
