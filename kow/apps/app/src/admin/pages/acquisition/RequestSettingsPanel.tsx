/* The General tab of the Requests settings view: approval, the defaults a request uses when it names nothing, and the
   quality profile of each library. Every row saves at once and shows "Saved" under its control, as on the other settings
   pages. Every default is a stored id: a rename moves none. */
import { ErrorPanel, Select, SettingsEmpty, SettingsGroup, SettingsRow, SettingsSection, Switch, type MenuEntry } from '@kow/shared'
import { useAcquisitionDefaults, useLibraryProfiles, useSetAcquisitionDefaults, useSetLibraryProfile, useQualityProfiles } from '../../api/queries/qualities'
import { useSettings } from '../../api/queries/settings'
import { useLibraries } from '../../api/queries/libraries'
import { byName } from '../acquisitionModel'
import { settingsKey } from '../settingsModel'
import { useRowSaver } from '../useRowSaver'
import { useSettingSaver } from '../useSettingSaver'

/** The server setting that makes a user's request wait for an administrator. */
const APPROVAL_KEY = 'KOWNIP_ACQUISITION_REQUIRE_APPROVAL'

export function RequestSettingsPanel() {
  const settingsQ = useSettings()
  const approvalSaver = useSettingSaver()
  const librariesQ = useLibraries()
  const profilesQ = useQualityProfiles()
  const defaultsQ = useLibraryProfiles()
  const setDefault = useSetLibraryProfile()
  const serverQ = useAcquisitionDefaults()
  const setServer = useSetAcquisitionDefaults()
  const rows = useRowSaver()
  const approval = settingsQ.data?.items.find((s) => settingsKey(s.key) === APPROVAL_KEY)
  const libraries = byName(librariesQ.data?.items ?? [])
  const profiles = byName(profilesQ.data?.items ?? [])
  const defaultOf = (library: string) => defaultsQ.data?.items.find((d) => d.library_id === library)?.profile_id ?? ''
  const server = serverQ.data
  const serverProfile = profiles.find((p) => p.id === server?.profile_id)
  const saveServer = (row: string, body: Parameters<typeof setServer.mutateAsync>[0]) => rows.save(row, () => setServer.mutateAsync(body))

  const failed = (settingsQ.isError && !settingsQ.data) || (librariesQ.isError && !librariesQ.data)
  if (failed) {
    return <ErrorPanel error={settingsQ.error ?? librariesQ.error} title="Couldn't load the request settings" onRetry={() => { void settingsQ.refetch(); void librariesQ.refetch() }} />
  }

  const on = approval ? String(approval.value ?? approval.default ?? 'true') === 'true' : false
  const libraryDefault = (kind: 'movies' | 'shows', label: string) => {
    const field = kind === 'movies' ? 'movies_library_id' : 'shows_library_id'
    const row = `library-${kind}`
    const chosen = libraries.find((l) => l.id === server?.[field])
    const items: MenuEntry[] = [
      { label: 'None', checked: !chosen, onSelect: () => { if (server?.[field]) saveServer(row, { [field]: null }) } },
      ...libraries.filter((l) => l.kind === kind).map((l) => ({
        label: l.name, checked: l.id === chosen?.id, onSelect: () => { if (l.id !== chosen?.id) saveServer(row, { [field]: l.id }) },
      })),
    ]
    return (
      <SettingsRow name={`Default Library for ${label}`} desc={`Where a request for ${kind} goes when it names no library.`} error={rows.errors[row]} saved={rows.saved === row}>
        <Select field name={`Default Library for ${label}`} value={chosen?.name ?? 'None'} items={items} disabled={!server || rows.saving !== undefined} className="set-select" />
      </SettingsRow>
    )
  }

  return (
    <>
      <SettingsSection title="Approval" about="Whether a request from a user waits for an administrator before kownip searches for it.">
        {approval ? (
          <SettingsGroup>
            <SettingsRow
              id={approval.key}
              name="Requests Need Approval"
              desc="When this is off, kownip searches for a request as soon as it is made. A request from an administrator never waits."
              error={approvalSaver.errors[approval.key]}
              saved={approvalSaver.savedKey === approval.key}
            >
              <Switch
                label={on ? 'On' : 'Off'}
                checked={on}
                disabled={approvalSaver.saving || approval.writable === false}
                onChange={(next) => approvalSaver.save(approval.key, next ? 'true' : 'false')}
              />
            </SettingsRow>
          </SettingsGroup>
        ) : (
          <SettingsEmpty>{settingsQ.isPending ? 'Loading…' : 'This version of kownip has no approval setting.'}</SettingsEmpty>
        )}
      </SettingsSection>

      <SettingsSection title="Defaults" about="What a request uses when it names nothing. With no default library, a request uses the only library of its kind that the user can see, or the user must choose one.">
        <SettingsGroup>
          <SettingsRow name="Default Quality Profile" desc="The profile of a request when its library has no profile of its own." error={rows.errors.profile} saved={rows.saved === 'profile'}>
            <Select
              field
              name="Default Profile"
              value={serverProfile?.name ?? (serverQ.isPending ? 'Loading…' : 'No profile yet')}
              items={profiles.map((p) => ({ label: p.name, checked: p.id === server?.profile_id, onSelect: () => { if (p.id !== server?.profile_id) saveServer('profile', { profile_id: p.id }) } }))}
              disabled={!server || profiles.length === 0 || rows.saving !== undefined}
              className="set-select"
            />
          </SettingsRow>
          {libraryDefault('movies', 'Movies')}
          {libraryDefault('shows', 'Shows')}
        </SettingsGroup>
      </SettingsSection>

      <SettingsSection title="Library Profiles" about="The quality profile that requests for each library use. A library with no profile of its own uses the default profile.">
        {libraries.length === 0 ? (
          <SettingsEmpty>{librariesQ.isPending ? 'Loading…' : 'Add a library first.'}</SettingsEmpty>
        ) : (
          <SettingsGroup label="Library Profiles">
            {libraries.map((library) => {
              const row = `library-profile-${library.id}`
              const current = profiles.find((p) => p.id === defaultOf(library.id))
              const fallback = serverProfile ? `The default (${serverProfile.name})` : 'The Default Profile'
              const items: MenuEntry[] = [
                { label: fallback, checked: !current, onSelect: () => { if (current) rows.save(row, () => setDefault.mutateAsync({ library: library.id, profile: null })) } },
                ...profiles.map((p) => ({
                  label: p.name, checked: p.id === current?.id,
                  onSelect: () => { if (p.id !== current?.id) rows.save(row, () => setDefault.mutateAsync({ library: library.id, profile: p.id })) },
                })),
              ]
              return (
                <SettingsRow key={library.id} name={library.name} desc={library.kind === 'movies' ? 'Movies' : 'Shows'} error={rows.errors[row]} saved={rows.saved === row}>
                  <Select field name={`Profile for ${library.name}`} value={current?.name ?? fallback} items={items} disabled={rows.saving !== undefined} className="set-select" />
                </SettingsRow>
              )
            })}
          </SettingsGroup>
        )}
      </SettingsSection>
    </>
  )
}
