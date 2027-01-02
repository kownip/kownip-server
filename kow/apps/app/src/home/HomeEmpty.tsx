import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from 'react-router'
import { AddIcon, EmptyState, ErrorPanel, JobsIcon, MovieIcon, PlayIcon, SeriesIcon, librariesQuery, useAuth } from '@kow/shared'
import { titleCount } from '../libraries/model'
import { continueQuery } from '../queries/titles'
import { homeCollectionsQuery } from '../queries/rows'
import { deferredRowKey, type DeferredRow } from './useHomeRows'
import './HomeEmpty.css'

const ART = (
  <span className="hm-empty-art">
    <span className="hm-empty-poster" data-material="tile"><MovieIcon /></span>
    <span className="hm-empty-poster" data-material="tile"><PlayIcon /></span>
    <span className="hm-empty-poster" data-material="tile"><SeriesIcon /></span>
  </span>
)

const CHOOSE = <Link className="btn primary" to="/preferences/layout?tab=home">Choose Rows</Link>

/** Home with no titles: what the person can do about it. `order` is the rows of Home that are on. Nothing when there are titles and a
    shelf of a library or a collection is on: that shelf shows them. */
export function HomeEmpty({ order }: { order?: readonly DeferredRow[] }) {
  const { state } = useAuth()
  const libraries = useQuery({ ...librariesQuery(), staleTime: 60_000 })
  // Home with nothing on it because its rows could not be asked for is not an empty Home. Home asks for the list, if it
  // shows it: this only looks at the answer.
  const continuing = useQuery({ ...continueQuery(), enabled: false })
  const collections = useQuery({ ...homeCollectionsQuery(), enabled: false })
  const client = useQueryClient()
  const problem = (error: unknown, title = "Couldn't load Home") => <ErrorPanel error={error} title={title} onRetry={() => void client.refetchQueries({ type: 'active' })} />
  if (libraries.isPending) return null
  if (!libraries.data) return problem(libraries.error, "Couldn't load the libraries")
  if (continuing.isLoadingError) return problem(continuing.error)
  // A collection that is on has no row here until moss names it.
  if (order?.length === 0 && collections.isLoadingError) return problem(collections.error)
  if (order?.length === 0) return collections.isPending ? null : (
    <EmptyState fill={false} className="hm-empty" icon={ART} title="Every Row Is Off" action={CHOOSE}>
      You turned off all the rows of Home. Turn on the ones you want to see here.
    </EmptyState>
  )
  const libs = libraries.data.items
  const fixed = order?.every((row) => row.kind === 'row') ? order : undefined
  const lost = fixed?.map((row) => client.getQueryState(deferredRowKey('', row))).find((row) => row?.status === 'error')
  if (lost) return problem(lost.error)
  if (libs.some((lib) => titleCount(lib) !== 0)) return !fixed ? null : (
    <EmptyState fill={false} className="hm-empty" icon={ART} title="Nothing in These Rows Yet" action={CHOOSE}>
      The rows that are on have no titles now. Turn on more rows to see your libraries here.
    </EmptyState>
  )
  if (!(state.status === 'signedIn' && state.user.is_admin)) return (
    <EmptyState fill={false} className="hm-empty" icon={ART} title="Nothing to watch yet">
      Titles appear here when an admin adds them. Ask your admin if you expected to see some.
    </EmptyState>
  )
  if (libs.length > 0) return (
    <EmptyState fill={false} className="hm-empty" icon={ART} title="No titles yet" action={<Link className="btn primary" to="/admin/jobs"><JobsIcon />View Scans</Link>}>
      Movies and series appear here when a scan finds them in your libraries.
    </EmptyState>
  )
  return (
    <EmptyState fill={false} className="hm-empty" icon={ART} title="Add Your First Library" action={<Link className="btn primary" to="/admin/library?add"><AddIcon />Add a Library</Link>}>
      Choose a folder of movies or series on your server. kownip finds the artwork and details.
    </EmptyState>
  )
}
