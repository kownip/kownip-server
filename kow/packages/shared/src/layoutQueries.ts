/** The screens of the app's layouts, in one place. The hooks read them here, and the style sheets by name: `@media (--phone)`
    (layoutMedia.ts puts the query in when Vite reads the sheet). */

/** A touch tablet, upright and on its side. The height keeps a phone on its side out. A tablet with a trackpad has a pointer that hovers: it gets the wide layout. */
export const TABLET_QUERY = '(hover: none) and (pointer: coarse) and (min-width: 761px) and (min-height: 600px)'
/** The phone layout (the phone top bar, the client's tab bar, More): a narrow window, or a touch tablet. */
export const PHONE_QUERY = `(max-width: 760px), ${TABLET_QUERY}`
/** Where the side rail is a bottom bar (Shell.css), which lists the main pages only. */
export const RAIL_BAR_QUERY = `(max-width: 860px), ${TABLET_QUERY}`
/** The phone layout, or a touch screen with no fine pointer (a phone on its side too). */
export const TOUCH_QUERY = '(max-width: 760px), (hover: none) and (pointer: coarse)'

/** Where the wide admin tables are cards. A touch tablet has the cards at any width, as the rest of its layout is the phone's. */
export const CARDS_QUERY = `(max-width: 1320px), ${TABLET_QUERY}`

const above = (width: number) => `(min-width: ${width}px) and (hover: hover), (min-width: ${width}px) and (not (pointer: coarse)), (min-width: ${width}px) and (max-height: 599.98px)`

/** The opposites of `PHONE_QUERY`, `RAIL_BAR_QUERY` and `CARDS_QUERY`. */
export const WIDE_QUERY = above(761)
export const RAIL_QUERY = above(861)
export const COLUMNS_QUERY = above(1321)

/** Room for a picture beside its words: a window wider than high, a tablet on its side too. */
export const BESIDE_QUERY = '(min-width: 761px) and (orientation: landscape)'

/** The names for `@media`. */
export const LAYOUT_MEDIA: Record<string, string> = {
  '--phone': PHONE_QUERY,
  '--wide': WIDE_QUERY,
  '--tablet': TABLET_QUERY,
  '--rail-bar': RAIL_BAR_QUERY,
  '--rail': RAIL_QUERY,
  '--cards': CARDS_QUERY,
  '--columns': COLUMNS_QUERY,
  '--beside': BESIDE_QUERY,
}
