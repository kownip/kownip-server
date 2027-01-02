// The window of a title: a film or series that no library holds (from Discover, a search result, a request), or one a library holds
// (a search result in a library, the title page's clear art and its Get Info). It should make a person want to watch the title.
// The parts are in `card/`: TitleView (the hero over its scenes, then the shelves), useTitle (what is known and what can be done),
// Actions (Request and the quiet line), Reel (the scenes), Shelves. A title of More Like This opens in the same window, and Back
// returns to the one before, step by step.
import { useLayoutEffect, useRef, useState } from 'react'
import { Drawer, usePhoneLayout, type SearchHit } from '@kow/shared'
import { RequestDialog } from './RequestDialog'
import { TitleView } from './card/TitleView'
import type { CardHit, Shown } from './card/useTitle'

/** A title that was left for a similar one: how far it was scrolled, and what was pressed in it. */
type Left = { top: number; focus: Element | null }

export function RequestCard({ hit, match, libraryItem, canOpen = true, onClose, onOpen = onClose }: {
  hit: CardHit
  match?: Shown['match']
  libraryItem?: boolean
  /** A title in a library has Open, which goes to its page. The title's own page sets this to false. */
  canOpen?: boolean
  onClose: () => void
  /** Open was pressed. The window closes, so that Back from the title leads to what is under it: on a phone that page stays
      mounted under the title. A window with an address of its own stays. */
  onOpen?: () => void
}) {
  const phone = usePhoneLayout()
  const [trail, setTrail] = useState<Shown[]>([{ hit, match, libraryItem, canOpen }])
  const [granular, setGranular] = useState<{ id: string; name: string } | null>(null)
  const body = useRef<HTMLDivElement>(null)
  const left = useRef<Left[]>([])
  const steps = useRef(trail.length)
  // Before the paint: a new title starts at its top, and the one before stands as it was left.
  useLayoutEffect(() => {
    const el = body.current
    if (!el || steps.current === trail.length) return
    const back = steps.current > trail.length
    steps.current = trail.length
    const was = back ? left.current.pop() : undefined
    el.scrollTop = was?.top ?? 0
    const focus = was?.focus instanceof HTMLElement ? was.focus : el.querySelector<HTMLElement>('.rqc:not([hidden]) h2')
    focus?.focus({ preventScroll: true })
  }, [trail])

  if (granular) return <RequestDialog metadataId={granular.id} title={granular.name} onClose={() => setGranular(null)} />

  const openSimilar = (similar: SearchHit) => {
    left.current.push({ top: body.current?.scrollTop ?? 0, focus: document.activeElement })
    setTrail([...trail, { hit: similar, libraryItem: !similar.discovery, canOpen: true }])
  }
  const goBack = () => setTrail(trail.slice(0, -1))
  const deeper = trail.length > 1

  return (
    // A title's own information (Get Info, or a click on its clear art) fades in, and out before it closes.
    <Drawer
      variant={phone ? 'bottom' : 'modal'} head="float" closeEnd title={trail.at(-1)!.hit.title} onClose={onClose} fade={libraryItem && !phone}
      back={deeper ? { label: 'Back', onBack: goBack } : undefined} onEscape={deeper ? goBack : undefined} bodyRef={body} className="td-details-panel rqc-panel"
    >
      {trail.map((shown, i) => (
        <TitleView key={`${i} ${shown.hit.id}`} shown={shown} hidden={i < trail.length - 1} onSimilar={openSimilar} onOpen={onOpen} onGranular={(id, name) => setGranular({ id, name })} />
      ))}
    </Drawer>
  )
}
