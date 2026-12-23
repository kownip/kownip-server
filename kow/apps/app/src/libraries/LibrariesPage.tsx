import { useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { Navigate, useNavigate, useSearchParams } from 'react-router'
import { EmptyState, DotsIcon, ErrorPanel, Menu, Select, SkeletonBar, Surface, useAuth, useToast, type MenuEntry } from '@kow/shared'
import { AppShell } from '../AppShell'
import { jobsChanged } from '../changed'
import { refreshLibraryMetadata, scanLibrary } from '../queries/libraries'
import { LibraryShelves, type ShelvesProps } from './LibraryShelves'
import { LibraryInfo } from './LibraryInfo'
import { scopeGroups, scopePath, useLibraryList, usePins, useServers, type Library, type Server } from './model'
import { libraryArrowNavigation } from './libraryArrowNavigation'
import { PhoneLibraries } from './PhoneLibraries'
import { usePhoneLayout } from '../phone/PhoneChrome'
import './Libraries.css'

/** `#/library?scope=`: every library the person can browse, by server, pinned or one server's, as shelves. */
export function LibrariesPage() {
  const scope = useSearchParams()[0].get('scope') ?? 'all'
  const navigate = useNavigate()
  const list = useLibraryList()
  const { state } = useAuth()
  const toast = useToast()
  const queryClient = useQueryClient()
  const [working, setWorking] = useState(false)
  const servers = useServers()
  const phone = usePhoneLayout()
  const { pins, isPinned, toggle } = usePins()
  const [info, setInfo] = useState<{ lib: Library; server: Server }>()
  const libs = list.data ?? []
  const { title, groups } = scopeGroups(scope, servers, libs, pins)
  const known = scope === 'all' || scope === 'pinned' || servers.some((s) => s.id === scope)
  const all = groups.flatMap((g) => g.libs)
  const v: ShelvesProps = {
    groups, isPinned,
    onPin: toggle,
    onInfo: (lib, server) => setInfo({ lib, server }),
    serverOf: () => servers[0]!,
  }
  const scopes: MenuEntry[] = [
    { label: 'Pinned', checked: scope === 'pinned', onSelect: () => navigate(scopePath('pinned')) },
    { label: 'All libraries', checked: scope === 'all', onSelect: () => navigate(scopePath('all')) },
    ...servers.map((s) => ({ label: s.name, checked: scope === s.id, onSelect: () => navigate(scopePath(s.id)) })),
  ]
  const runAll = async (action: 'scan' | 'metadata/refresh') => {
    setWorking(true)
    const results = await Promise.allSettled(libs.map((lib) => (action === 'scan' ? scanLibrary(lib.id) : refreshLibraryMetadata(lib.id))))
    const failed = results.filter((result) => result.status === 'rejected').length
    toast(failed ? `Couldn't start ${action === 'scan' ? 'scans' : 'metadata refresh'} for ${failed} of ${libs.length} libraries.` : action === 'scan' ? 'Scanning all libraries.' : 'Refreshing metadata for all libraries.')
    setWorking(false)
    jobsChanged(queryClient)
    void list.refetch()
  }
  const body = list.isLoadingError ? <ErrorPanel error={list.error} title="Couldn't load the libraries" onRetry={() => void list.refetch()} />
    : list.isPending ? <Surface className="lb-skeleton" aria-hidden="true">{[70, 55, 62, 48].map((w) => <SkeletonBar key={w} width={`${w}%`} />)}</Surface>
    : all.length === 0 ? <EmptyState>{scope === 'pinned' ? 'Nothing is pinned. Pin a library to keep it in this list.' : 'No libraries yet.'}</EmptyState>
    : <LibraryShelves v={v} />
  if (!known) return <Navigate to={scopePath('all')} replace />
  // A phone gets only the list: no intro and no shelves.
  if (phone) return (
    <AppShell>
      {list.isLoadingError ? <ErrorPanel error={list.error} title="Couldn't load the libraries" onRetry={() => void list.refetch()} />
        : list.isPending ? <Surface className="lb-skeleton" aria-hidden="true">{[70, 55, 62, 48].map((w) => <SkeletonBar key={w} width={`${w}%`} />)}</Surface>
        : <PhoneLibraries servers={servers} libs={libs} serverId={scope === 'all' || scope === 'pinned' ? undefined : scope} isPinned={isPinned} onPin={toggle} onInfo={(lib, server) => setInfo({ lib, server })} />}
      {info && <LibraryInfo lib={info.lib} server={info.server} onClose={() => setInfo(undefined)} />}
    </AppShell>
  )
  return (
    <AppShell>
      <div className="lb-page" role="presentation" onKeyDown={libraryArrowNavigation}>
        <header className="lb-top">
          <h1>{title}</h1>
          <div className="lb-tools">
            <span className="lb-scope"><Select name="Show" value={title} items={scopes} navigateOnArrows /></span>
            {scope === 'all' && state.status === 'signedIn' && state.user.is_admin && (
              <Menu label="Library actions" triggerLabel="Library actions" triggerClassName="icon-btn" alignStart={false} navigateOnArrows disabled={working || libs.length === 0} items={[
                { label: 'Refresh all libraries', onSelect: () => void runAll('metadata/refresh') },
                { label: 'Scan all libraries', onSelect: () => void runAll('scan') },
              ]}><DotsIcon /></Menu>
            )}
          </div>
        </header>
        <p className="lb-lead">Libraries on {servers.length === 1 ? servers[0]!.name : `${servers.length} servers`}.</p>
        <div className="lb-body" data-rail-entry key={scope}>{body}</div>
        {info && <LibraryInfo lib={info.lib} server={info.server} onClose={() => setInfo(undefined)} />}
      </div>
    </AppShell>
  )
}
