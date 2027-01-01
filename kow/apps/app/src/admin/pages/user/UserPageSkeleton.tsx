import { SkeletonBar } from '@kow/shared'
import { USER_TABS } from './userTabs'

/** The page's own shape while the account loads: crumb, avatar and name lines, the tab names, the row of figures. */
export function UserPageSkeleton() {
  return (
    <div className="page-head ins-page user-page" role="status" aria-label="Loading the User" aria-busy="true">
      <div className="user-head" aria-hidden="true">
        <SkeletonBar className="crumb user-sk-crumb" />
        <div className="user-head-row">
          <span className="user-avatar"><SkeletonBar className="user-sk-avatar" /></span>
          <div className="user-head-text">
            <SkeletonBar className="user-sk-name" />
            <SkeletonBar className="user-sk-meta" />
          </div>
        </div>
      </div>
      <div className="user-sk-tabs" aria-hidden="true">
        {USER_TABS.map((t) => <SkeletonBar key={t.id} className="user-sk-tab" />)}
      </div>
      <div className="ins-kpis" data-count={5} aria-hidden="true">
        {Array.from({ length: 5 }, (_, i) => <SkeletonBar key={i} className="ins-sk-tile" />)}
      </div>
    </div>
  )
}
