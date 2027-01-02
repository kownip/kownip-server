import type { ReactNode } from 'react'
import { Avatar } from '@kow/shared'
import { AppLink, Link } from '../router'
import { userPath } from '../pages/user/userTabs'
import './PersonTitleLinks.css'

/* The person and the title of a row that says who watched what (Now playing, Recent activity). Each is its own link,
   side by side, never one inside the other. A person or a title that no longer exists is plain text. */

/** The part of a stream or watch item that decides where it links. `series_id` is the show of an episode. */
export interface LinkedItem {
  id: string
  kind: 'movie' | 'episode'
  series_id?: string
}

/** The title's page in the app: a movie at its id, an episode on its show's page at that episode (the hero folded, as
    other links to an episode do). Null for an episode whose show is not known. */
export function itemHref(item: LinkedItem): { to: string } | null {
  if (item.kind === 'movie') return { to: `/title/${encodeURIComponent(item.id)}` }
  if (!item.series_id) return null
  return { to: `/title/${encodeURIComponent(item.series_id)}?episode=${encodeURIComponent(item.id)}` }
}

/** A user the server no longer has comes back named by its id (`StreamUser.name`). */
export const isGoneUser = (user: { id: string; name: string }) => user.name === user.id

/** The person's round picture as a link to their page. Its name is the person's. */
export function PersonAvatarLink({ user }: { user: { id: string; name: string } }) {
  if (isGoneUser(user)) return <Avatar name={user.name} />
  return (
    <Link className="ptl-avatar" to={userPath(user.id)} aria-label={user.name}>
      <Avatar name={user.name} />
    </Link>
  )
}

/** The person's name as a link to their page. */
export function PersonNameLink({ user, children }: { user: { id: string; name: string }; children?: ReactNode }) {
  if (isGoneUser(user)) return <>{children ?? user.name}</>
  return <Link className="ins-link ptl-link" to={userPath(user.id)}>{children ?? user.name}</Link>
}

/** The title as a link to its page in the app. */
export function ItemLink({ item, children }: { item: LinkedItem; children: ReactNode }) {
  const href = itemHref(item)
  if (!href) return <>{children}</>
  return <AppLink className="ins-link ptl-link" to={href.to}>{children}</AppLink>
}
