import { useEffect, useState } from 'react'
import { useNavigate } from 'react-router'
import { opensPage } from '../shell/layerHistory'
import { ConfirmDialog } from './ConfirmDialog'

const pathOf = (hash: string) => (hash.replace(/^#/, '') || '/').split('?')[0]

/** The person chose to leave: no other guard of the page asks again. A guard that opens later asks as usual. */
let leaving = false

/** Asks before the person leaves a page with changes that are not saved. Render it only while there are such changes.
    `onDiscard` drops them; then the move goes on. A reload or a closed tab gets the browser's own question.

    The app's hash router applies a move at once and has no way to hold one (`useBlocker` needs a data router), so this
    stops the browser's `navigate` event: it covers links, shortcuts and the Back button alike. A browser without the
    Navigation API (Firefox before 147, Safari before 26.2) moves without the question. */
export function LeaveGuard({ what, onDiscard }: {
  /** What was changed, as a sentence. */
  what: string
  onDiscard: () => void
}) {
  const navigate = useNavigate()
  const [go, setGo] = useState<(() => void) | null>(null)

  useEffect(() => {
    leaving = false
    const onUnload = (event: BeforeUnloadEvent) => event.preventDefault()
    window.addEventListener('beforeunload', onUnload)
    return () => window.removeEventListener('beforeunload', onUnload)
  }, [])

  useEffect(() => {
    if (!('navigation' in window)) return
    const { navigation } = window
    const onNavigate = (event: NavigateEvent) => {
      const { destination, navigationType } = event
      if (leaving || event.defaultPrevented || !event.cancelable || !destination.sameDocument) return
      const to = new URL(destination.url).hash
      if (pathOf(to) === pathOf(window.location.hash)) return // another query on this page keeps the changes
      event.preventDefault()
      const { key } = destination
      const replace = navigationType === 'replace' && !opensPage()
      setGo(() => () => {
        if (navigationType === 'traverse') navigation.traverseTo(key)
        else void navigate(to.slice(1) || '/', { replace })
      })
    }
    navigation.addEventListener('navigate', onNavigate)
    return () => navigation.removeEventListener('navigate', onNavigate)
  }, [navigate])

  if (!go) return null
  return (
    <ConfirmDialog
      layer="page"
      title="Discard your changes?"
      confirmLabel="Discard"
      cancelLabel="Keep editing"
      tone="danger"
      onCancel={() => setGo(null)}
      onConfirm={() => {
        leaving = true
        onDiscard()
        go()
      }}
    >
      {what} Leaving this page drops the changes.
    </ConfirmDialog>
  )
}
