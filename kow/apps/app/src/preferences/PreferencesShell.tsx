import type { ReactNode } from 'react'
import { useNavigate } from 'react-router'
import { loadAdmin } from '../adminChunk'
import { PhoneChrome } from '../phone/PhoneChrome'
import { AccountMenu, Shell, originLabel, originPath, originTarget, goToOrigin, revealFrom, slideTo, useAuth, type ShellItem } from '@kow/shared'

/** The preferences shell: Back to app (the page you came from), then the preference sections. The way into the system pages is the account
    menu's System item (an admin only). */
export function PreferencesShell({ sections, children }: { sections: ShellItem[]; children: ReactNode }) {
  const navigate = useNavigate()
  const { state } = useAuth()
  const admin = state.status === 'signedIn' && state.user.is_admin
  return (
    <>
      <Shell
        groups={[sections]}
        exit={{ href: `#${originPath()}`, label: originLabel(), onSelect: (source) => {
          const target = originTarget()
          if (source === 'keyboard') void goToOrigin(navigate, target)
          else void slideTo(navigate, target, 'fade')
        } }}
        exitOnEscape
        brandHref="#/"
        brandLabel={originLabel()}
        // On a phone the preference pages are one step in from More → Preferences: Back slides there.
        phone={(hidden) => <PhoneChrome hidden={hidden} onBack={() => revealFrom(navigate, '/more/preferences', 'close')} />}
        account={<AccountMenu navigate={(to) => void slideTo(navigate, to, 'fade')} onSettings={admin ? () => void slideTo(navigate, '/admin/dashboard', 'fade', loadAdmin) : undefined} />}
      >
        {children}
      </Shell>
    </>
  )
}
