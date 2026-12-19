// The round bug button at the bottom right of every page, for admins, and the form it opens over the page.
import { useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { useLocation, useNavigate } from 'react-router'
import { BugIcon, Drawer, ToastProvider, useAuth, useOverlayRoot, usePhoneLayout, useServerInfo, useToast } from '@kow/shared'
import { useKeepTicket } from '../queries/bugReports'
import { onOpenReport, useBugButtonShown } from './openReport'
import { Composer } from './Composer'
import { draftKeeper, isEmpty, useDraft, useOpenDraft } from './draft'
import { NO_CONTEXT } from './wire'
import './BugReports.css'

/** The sign-in pages, the pages that another app's sign-in shows, the first setup, and the player. */
const ELSEWHERE = /^\/(login|authorize|authorize-error|signed-out|logout|watch|admin\/setup)(\/|$)/

/** The page of one report: its own composer is at the foot, with Send where the button would be on a phone. */
const TICKET = /^\/admin\/bug-reports\/./

/** `inSheet`: the one on a phone's title page, which is a modal sheet that covers the page with the other one. */
export default function BugButton({ inSheet = false }: { inSheet?: boolean }) {
  const { state } = useAuth()
  const { pathname } = useLocation()
  const phone = usePhoneLayout()
  if (state.status !== 'signedIn' || !state.user.is_admin || ELSEWHERE.test(pathname)) return null
  if (phone && !inSheet && /^\/title\//.test(pathname)) return null
  return <ToastProvider><Reporter key={state.user.id} userId={state.user.id} inSheet={inSheet} /></ToastProvider>
}

function Reporter({ userId, inSheet }: { userId: string; inSheet: boolean }) {
  const { pathname, search } = useLocation()
  const navigate = useNavigate()
  const toast = useToast()
  const phone = usePhoneLayout()
  const root = useOverlayRoot()
  const keepTicket = useKeepTicket()
  const version = useServerInfo().data?.version ?? ''
  const [shown] = useBugButtonShown(userId)
  const [open, setOpen] = useState(false)
  const keeper = draftKeeper(userId)
  const draft = useDraft(keeper)
  useOpenDraft(keeper)
  useEffect(() => keeper.know(version), [keeper, version])

  const start = () => {
    keeper.place({
      ...NO_CONTEXT,
      page: pathname + search,
      window: `${window.innerWidth}×${window.innerHeight}${window.devicePixelRatio === 1 ? '' : ` @${window.devicePixelRatio}x`}`,
      browser: navigator.userAgent.slice(0, 500),
    })
    setOpen(true)
  }
  const latest = useRef({ start, keepTicket, navigate, toast })
  useEffect(() => { latest.current = { start, keepTicket, navigate, toast } })
  useEffect(() => onOpenReport(() => latest.current.start()), [])
  useEffect(() => keeper.onSent((ticket) => {
    setOpen(false)
    latest.current.keepTicket(ticket)
    latest.current.toast(`Bug report #${ticket.number} sent.`, {
      lasting: true,
      action: { label: 'Open', onClick: () => void latest.current.navigate(`/admin/bug-reports/${ticket.id}`) },
    })
  }), [keeper])

  const waiting = !isEmpty(draft)
  const button = shown && !TICKET.test(pathname) && (
    <button type="button" className="icon-btn bug-btn" data-material="menu" aria-label={waiting ? 'Report a bug. You have a draft.' : 'Report a bug'} aria-haspopup="dialog" onClick={start}>
      <BugIcon />
      {waiting && <i className="bug-dot" aria-hidden="true" />}
      <span className="tip" aria-hidden="true" data-material="tip">Report a bug</span>
    </button>
  )
  return (
    <>
      {inSheet ? createPortal(button, root) : button}
      {open && (
        <Drawer variant={phone ? 'bottom' : 'modal'} title="Report a bug" className="bug-dialog" onClose={() => setOpen(false)}>
          <Composer keeper={keeper} startsFocused label="What went wrong?" sendLabel="Send" placeholder="What went wrong? You can paste screenshots here." />
          <p className="bug-note">
            It is saved as you type, also when you close this.
            {draft.page && <> The report says which page you were on: <span>{draft.page}</span></>}
          </p>
        </Drawer>
      )}
    </>
  )
}
