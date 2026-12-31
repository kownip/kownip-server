/** The app's word that there is something to see. The opening is a script of its own in the page, so the two meet in an event. */
export const OPENING_READY = 'kow:opening-ready'

/** Lets the opening go, if there is one: Home has rows, or another page or an error is on the screen. */
export const openingReady = (): void => { document.dispatchEvent(new Event(OPENING_READY)) }
