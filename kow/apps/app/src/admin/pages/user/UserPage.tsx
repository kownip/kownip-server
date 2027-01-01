import { useState } from 'react'
import { useParams, useSearchParams } from 'react-router'
import { ApiError, EmptyState, ErrorPanel } from '@kow/shared'
import { useUser, type User } from '../../api/queries/users'
import { LineTabs, lineTabIds } from '../../components/LineTabs'
import { Link } from '../../router'
import { AccessTab } from './AccessTab'
import { ActivityTab } from './ActivityTab'
import { DownloadsTab } from './DownloadsTab'
import { OverviewTab } from './OverviewTab'
import { PreferencesTab } from './PreferencesTab'
import { ProfilesTab } from './ProfilesTab'
import { SignInTab } from './SignInTab'
import { UserHeader } from './UserHeader'
import { UserPageSkeleton } from './UserPageSkeleton'
import { USER_TABS, isUserTab, type UserTabId } from './userTabs'
import '../pages.css'
import '../insights/Insights.css'
import './UserPage.css'

/** One account (`/users/<id>`): who it is, then its tabs. It replaces the old edit dialog. */
export function UserPage() {
  const id = useParams().id ?? ''
  // Another account starts clean: no draft or dialog of the one before it.
  return <Account key={id} id={id} />
}

function Account({ id }: { id: string }) {
  const query = useUser(id)
  // A refetch that answers 404 means the account is gone, whatever the old data says.
  if (query.error instanceof ApiError && query.error.code === 'not_found') {
    return (
      <div className="page-head ins-page user-page">
        <EmptyState title="No such user" action={<Link className="btn" to="/users">All Users</Link>}>This account does not exist.</EmptyState>
      </div>
    )
  }
  if (query.isPending) return <UserPageSkeleton />
  if (!query.data) {
    return (
      <div className="page-head ins-page user-page">
        <ErrorPanel error={query.error} title="Could not load the user" onRetry={() => void query.refetch()} />
      </div>
    )
  }
  return <Loaded user={query.data} />
}

const BODY = {
  overview: OverviewTab,
  profiles: ProfilesTab,
  access: AccessTab,
  'sign-in': SignInTab,
  activity: ActivityTab,
  downloads: DownloadsTab,
  preferences: PreferencesTab,
} as const

function Loaded({ user }: { user: User }) {
  const [params, setParams] = useSearchParams()
  const asked = params.get('tab')
  const tab: UserTabId = isUserTab(asked) ? asked : 'overview'
  // Access holds drafts. Once opened it stays mounted, so a look at another tab does not lose an edit.
  const [accessOpened, setAccessOpened] = useState(tab === 'access')
  if (tab === 'access' && !accessOpened) setAccessOpened(true)

  const openTab = (next: UserTabId) => setParams((p) => {
    const q = new URLSearchParams(p)
    if (next === 'overview') q.delete('tab')
    else q.set('tab', next)
    return q
  }, { replace: true })

  return (
    <div className="page-head ins-page user-page">
      <UserHeader user={user} onOpenSignIn={() => openTab('sign-in')} />
      <LineTabs
        label="User"
        prefix="user"
        tabs={USER_TABS as unknown as { id: string; label: string }[]}
        value={tab}
        onChange={(next) => openTab(next as UserTabId)}
      />
      {USER_TABS.filter((t) => t.id === tab || (t.id === 'access' && accessOpened)).map((t) => {
        const ids = lineTabIds('user', t.id)
        const Body = BODY[t.id]
        return (
          <div key={t.id} role="tabpanel" id={ids.panel} aria-labelledby={ids.tab} hidden={t.id !== tab}>
            <Body user={user} />
          </div>
        )
      })}
    </div>
  )
}
