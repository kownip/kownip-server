import { AREA_ICONS } from '../components/areaIcons'
import { useEffect, useMemo, useState, type ComponentType, type ReactNode } from 'react'
import { Spotlight, Switch, Panel, SettingsTabs, ErrorPanel, PageHeader, SettingsArea, SettingsEmpty, SettingsGroup, SettingsRow, SettingsSection, ConfirmDialog, useAcquisition, useBrief, useSettingSpotlight, useStored } from '@kow/shared'
import { type ServerSetting, type SettingValue, usePatchSettings, useSettings, useTranscodeHardware } from '../api/queries/settings'
import { SETTINGS_ADVANCED } from '../storageKeys'
import { useParams, useSearchParams } from 'react-router'
import { Navigate, useNavigate } from '../router'
import { LibrarySettingsToggle } from '../components/LibrarySettingsToggle'
import { SectionGear } from '../components/SectionNav'
import { NamingPanel } from '../components/NamingPanel'
import { SettingsToggle } from '../components/SettingsToggle'
import { DOWNLOAD_SETTINGS, JOBS_PATH, JOBS_SETTINGS, LIBRARY_PATH, LIBRARY_SETTINGS, NETWORK_PATH, PLAYBACK_PATH, PLAYBACK_SETTINGS, REQUESTS_SETTINGS, SECURITY_PATH } from '../components/navItems'
import { Attributions } from '../components/Attributions'
import { SegmentLibraryScopes } from './SegmentScopes'
import { SegmentSeriesRules, SegmentTitleSearch } from './Segments'
import { AREAS, areaOf, JOBS_AREAS, LIBRARY_AREAS, NETWORK_AREAS, OTHER_PAGE_AREAS, keyShownFor, PLAYBACK_AREAS, SECURITY_AREAS, type SettingArea, isAcquisitionOnly, isAdvanced, settingLabel, settingsKey } from './settingsModel'
import { SignInMethods } from './SignInMethods'
import { SignInProviders } from './SignInProviders'
import { HardwareAdvice } from './HardwareAdvice'
import { MetadataServerRow } from './MetadataServerRow'
import { HttpsStatus } from './HttpsStatus'
import { HardwareReport } from './HardwareReport'
import { StillsUsage } from './StillsUsage'
import { Sharing } from './Sharing'
import { Apps } from './Apps'
import { AccessKeys } from './AccessKeys'
import { ApiPanel, DiagnosticsPanel } from './SettingsDeveloper'
import { advise, backendChoices, defaultBackend, hardwareOn, usableBackends } from './hardwareModel'
import './pages.css'
import './Settings.css'
import { PAGE_LEADS, type PageLeadId } from '../components/PageLead'
import { isAcquisition, isApiKey, isCommunity, isDiscovery, isHardware, isHttps, isHttpsSwitch, isProvider, isProxy, isPublicUrl, isResume, isSearch, isSignInMethods, isStartup, isStills, isTracks } from './settings/matchers'
import { PROXY_ABOUT, ProxyNotice, SettingRow, refusal } from './settings/SettingRow'

const HTTPS_ABOUT = 'kownip can serve HTTPS and HTTP/2 on a port of its own. The HTTP port stays on. Use a certificate that browsers trust: passkeys and signing in to other apps need one. These settings apply after a restart; the status shows what the running server does.'

/** One area of the page and the rows it shows. */
type Section = (typeof AREAS)[number] & { rows: ServerSetting[] }

const SETTINGS_AREAS = AREAS.map((a) => a.id).filter((id) => ![PLAYBACK_AREAS, LIBRARY_AREAS, JOBS_AREAS, SECURITY_AREAS, NETWORK_AREAS, OTHER_PAGE_AREAS].some((page) => page.includes(id)))

/** The page of each area that is not on Settings, Playback, Library, Jobs, Security or Networking (`OTHER_PAGE_AREAS`). */
const OTHER_PAGE: Partial<Record<SettingArea, string>> = { requests: REQUESTS_SETTINGS, downloads: DOWNLOAD_SETTINGS }

/** The areas that draw their own body instead of the rows of moss's list, with the page description where they have
    their own. Advanced does not hide anything on them, and they show without rows. `ownData`: the panel needs nothing
    from the settings list, so it shows while the list loads, and when it fails. */
const OWN_PANELS: Partial<Record<SettingArea, { Panel: ComponentType; lead?: PageLeadId; ownData?: boolean }>> = {
  naming: { Panel: NamingPanel },
  sharing: { Panel: Sharing, lead: 'library.sharing' },
  diagnostics: { Panel: DiagnosticsPanel },
  api: { Panel: ApiPanel },
  apps: { Panel: Apps, lead: 'security.apps', ownData: true },
  keys: { Panel: AccessKeys, lead: 'security.keys', ownData: true },
}

function areaPath(area: SettingArea, params: URLSearchParams) {
  const next = new URLSearchParams(params)
  next.delete('area')
  const other = OTHER_PAGE[area]
  if (other) return other
  if (LIBRARY_AREAS.includes(area)) {
    return `${LIBRARY_SETTINGS}/${area}${next.size ? `?${next}` : ''}`
  }
  if (SECURITY_AREAS.includes(area)) {
    return `${SECURITY_PATH}/${area}${next.size ? `?${next}` : ''}`
  }
  if (NETWORK_AREAS.includes(area)) {
    return `${NETWORK_PATH}${next.size ? `?${next}` : ''}`
  }
  if (JOBS_AREAS.includes(area)) {
    return `${JOBS_SETTINGS}${next.size ? `?${next}` : ''}`
  }
  if (PLAYBACK_AREAS.includes(area)) {
    return `${PLAYBACK_SETTINGS}/${area}${next.size ? `?${next}` : ''}`
  }
  next.set('area', area)
  return `/settings?${next}`
}

export function Settings({ scope = 'server' }: { scope?: 'server' | 'library' | 'security' | 'network' }) {
  const [params] = useSearchParams()
  if (scope === 'library') return <SettingsPage title="Library" areas={LIBRARY_AREAS} library routeBase={LIBRARY_SETTINGS} titleAction={<LibrarySettingsToggle open />} />
  if (scope === 'security') return <SettingsPage title="Security" areas={SECURITY_AREAS} keepTabs routeBase={SECURITY_PATH} lead="security" />
  if (scope === 'network') return <SettingsPage title="Networking" areas={NETWORK_AREAS} lead="network" />
  const area = params.get('area')?.toLowerCase()
  if (area === 'libraries' || area === 'defaults') return <Navigate to={areaPath('defaults', params)} replace />
  // Sign-in is a tab of the Security page now, and Networking is a page.
  if (area === 'metadata' || area === 'playback' || area === 'transcoding' || area === 'tasks' || area === 'segments' || area === 'signin' || area === 'network') {
    return <Navigate to={areaPath(area, params)} replace />
  }
  return <SettingsPage title="Settings" areas={SETTINGS_AREAS} />
}

/** The environment variable of a server setting's registry name: `admin.settings.playback.link_ttl` is
    `KOWNIP_PLAYBACK_LINK_TTL`. */
export function envKeyOf(name: string): string {
  return `KOWNIP_${name.replace(/^admin\.settings\./, '').replace(/\./g, '_').toUpperCase()}`
}

export function PlaybackSettings() {
  return (
    <SettingsPage
      title="Playback"
      areas={PLAYBACK_AREAS}
      routeBase={PLAYBACK_SETTINGS}
      section={PLAYBACK_PATH}
      titleAction={<SettingsToggle open page={PLAYBACK_PATH} settings={PLAYBACK_SETTINGS} title="Playback Settings" />}
    />
  )
}

export function JobsSettings() {
  return (
    <SettingsPage
      title="Jobs"
      areas={JOBS_AREAS}
      section={JOBS_PATH}
      titleAction={<SettingsToggle open page={JOBS_PATH} settings={JOBS_SETTINGS} title="Jobs Settings" />}
    />
  )
}

function SettingsPage({ title, areas, library = false, keepTabs = false, routeBase, section, titleAction, lead: leadId = 'settings' }: {
  title: string
  areas: readonly SettingArea[]
  library?: boolean
  /** Every tab shows, also one with no visible rows (as on Library). */
  keepTabs?: boolean
  /** The page's own description. Without it the lead counts the settings that can be changed, then the Settings one. */
  lead?: PageLeadId
  /** Each tab is a route under this path (`/library/settings/naming`), so the side rail can list the tabs. Without it
      the tab is `?area=`. */
  routeBase?: string
  /** The section whose phone gear goes back to its page (`/jobs`); Library's is implied. */
  section?: string
  titleAction?: ReactNode
}) {
  const hasTabs = areas.length > 1
  const keepEmpty = library || keepTabs || !hasTabs
  const settingsQ = useSettings()
  const patch = usePatchSettings()
  const [errors, setErrors] = useState<Record<string, string>>({})
  const [savedKey, setSavedKey] = useBrief<string>()
  const [savingKey, setSavingKey] = useState<string>()
  const [params, setParams] = useSearchParams()
  const navigate = useNavigate()
  const routeArea = useParams().area
  const wanted = hasTabs ? (routeBase ? routeArea : params.get('area')) : areas[0]
  const chooseArea = (id: string) => {
    if (routeBase) navigate(`${routeBase}/${id}`, { replace: true })
    else setParams({ area: id }, { replace: true })
  }

  // Without acquisition, the settings that only it uses are not here.
  const acquisition = useAcquisition()
  const all = settingsQ.data?.items
  const items = useMemo(() => (acquisition ? all : all?.filter((s) => !isAcquisitionOnly(s))), [acquisition, all])
  const [advanced, setAdvanced] = useStored(SETTINGS_ADVANCED)
  const sections = useMemo(
    () => AREAS.filter((a) => areas.includes(a.id)).map((area) => ({
      ...area,
      rows: (items ?? []).filter((s) => settingsKey(s.key) !== 'KOWNIP_SERVER_LOG_LEVEL' && areaOf(s) === area.id && (advanced || !isAdvanced(s))),
    })).filter((area) => keepEmpty || area.id === 'general' || OWN_PANELS[area.id] || area.rows.length > 0),
    [items, advanced, areas, keepEmpty],
  )
  // A link from search names a setting (`?setting=admin.settings.playback.link_ttl`). Its tab opens, Advanced
  // goes on when the setting is one, a setting of the other page moves there, and the row is tinted for a moment.
  const targetName = params.get('setting')
  const named = targetName ? all?.find((s) => settingsKey(s.key) === envKeyOf(targetName)) : undefined
  // A link to a setting that is hidden without acquisition opens the switch that brings it back.
  const target = named && !acquisition && isAcquisitionOnly(named) ? items?.find(isAcquisition) : named
  useEffect(() => {
    if (!target) return
    const area = areaOf(target)
    if (!areas.includes(area)) {
      navigate(areaPath(area, params), { replace: true })
      return
    }
    if (isAdvanced(target) && !advanced && !OWN_PANELS[area]) setAdvanced(true)
    if (wanted !== area) navigate(areaPath(area, params), { replace: true })
  }, [target, areas, advanced, params, setAdvanced, navigate, wanted])
  const openIndex = Math.max(0, sections.findIndex((g) => g.id === wanted))
  const open = sections[openIndex]
  // Only the Transcoding tab shows the probe report, so only it asks moss for it.
  // After a hardware change the report is asked for again for a minute: a new device is probed in the background.
  const [watching, setWatching] = useState(false)
  useEffect(() => {
    if (!watching) return
    const stop = window.setTimeout(() => setWatching(false), 60_000)
    return () => window.clearTimeout(stop)
  }, [watching])
  const hardwareQ = useTranscodeHardware(open?.id === 'transcoding', watching)
  // A suggestion about the saved choice. It appears the first time the pointer enters the hardware section, once for
  // each visit to the tab, and stays until it is closed or says something new.
  const hwSetting = items?.find((s) => settingsKey(s.key) === 'KOWNIP_TRANSCODE_HWACCEL')
  const hwKey = hwSetting?.key ?? 'KOWNIP_TRANSCODE_HWACCEL'
  const advice = advise(hardwareQ.data, String(hwSetting?.value ?? 'none'))
  const [visit, setVisit] = useState({ tab: open?.id, seen: false })
  if (visit.tab !== open?.id) setVisit({ tab: open?.id, seen: false })
  const [dismissed, setDismissed] = useState<string>()
  const enterHardware = () => setVisit((v) => (v.seen ? v : { ...v, seen: true }))
  // A touch screen has no hover, so there the notice appears when the section is scrolled into view.
  const [hardwareEl, setHardwareEl] = useState<HTMLElement | null>(null)
  useEffect(() => {
    if (!hardwareEl || typeof IntersectionObserver === 'undefined' || !window.matchMedia?.('(hover: none)').matches) return
    const watch = new IntersectionObserver((entries) => { if (entries.some((e) => e.isIntersecting)) enterHardware() }, { rootMargin: '0px 0px -40% 0px' })
    watch.observe(hardwareEl)
    return () => watch.disconnect()
  }, [hardwareEl])
  const notice = advice && visit.seen && dismissed !== advice.text ? <HardwareAdvice advice={advice} onClose={() => setDismissed(advice.text)} /> : null
  // Switching Advanced off hides the tab you were on and shows the first one. The address follows, or
  // switching it on again would jump back to the tab that was hidden. Not before the settings have loaded:
  // until then only General exists, and a link to another tab must survive.
  useEffect(() => {
    if (items && wanted && open && open.id !== wanted && !target) navigate(areaPath(open.id, params), { replace: true })
  }, [items, wanted, open, navigate, params, target])
  // The settings on screen: the open tab's, not those of the whole page.
  const visibleItems = open?.rows ?? []
  const changeable = visibleItems.filter((s) => s.writable).length

  const setError = (key: string, message: string | undefined) =>
    setErrors((prev) => {
      const next = { ...prev }
      if (message) next[key] = message
      else delete next[key]
      return next
    })

  // Turning HTTPS on asks first: a certificate the browser does not trust gives warnings and no passkeys.
  const [confirmHttps, setConfirmHttps] = useState(false)
  const askSave = (key: string, value: SettingValue | null) => {
    if (isHttpsSwitch(key) && String(value) === 'true') {
      setError(key, undefined)
      setConfirmHttps(true)
      return
    }
    save(key, value)
  }

  const save = (key: string, value: SettingValue | null) => {
    setSavingKey(key)
    setError(key, undefined)
    patch.mutate({ [key]: value }, {
      onSuccess: () => {
        if (isHardware({ key })) setWatching(true)
        setSavedKey(key)
      },
      onError: (error) => setError(key, refusal(error)),
      onSettled: () => setSavingKey(undefined),
    })
  }

  const switchHardware = (next: boolean, start: string | undefined) => save(hwKey, next ? (start ?? 'none') : 'none')

  const settingRows = (rows: ServerSetting[], options?: (setting: ServerSetting) => string[] | undefined) => rows.map((setting) => (
    <SettingRow
      key={setting.key}
      setting={setting}
      advanced={isAdvanced(setting)}
      showKey={advanced}
      saving={savingKey === setting.key}
      saved={savedKey === setting.key}
      error={errors[setting.key]}
      onSave={askSave}
      onInvalid={setError}
      options={options?.(setting)}
    />
  ))

  const rowsPanel = (rows: ServerSetting[]) => <SettingsGroup>{settingRows(rows)}</SettingsGroup>

  const hardwareBlock = (rows: ServerSetting[]) => {
    const mode = String(hwSetting?.value ?? 'none')
    const on = hardwareOn(mode)
    const backends = hardwareQ.data?.backends
    const start = defaultBackend(backends)
    const nothingUsable = usableBackends(backends).length === 0
    return (
      <div className="set-stack">
        <SettingsGroup>
          <SettingsRow
            name="Hardware Acceleration"
            desc={on || start || !hardwareQ.data?.backends.length || hardwareQ.data.testing.length > 0
              ? 'Encode on the GPU instead of the CPU. Turning it on uses the fastest backend the probe found; you can change it below.'
              : 'No usable hardware was found on this machine, so streams are encoded in software.'}
          >
            <Switch
              label={on ? 'On' : 'Off'}
              checked={on}
              disabled={savingKey === hwKey || (!on && (hardwareQ.isPending || nothingUsable))}
              onChange={(next) => switchHardware(next, start)}
            />
          </SettingsRow>
        </SettingsGroup>
        <HardwareReport watching={watching} />
        <div className="set-expand" data-open={on} inert={!on}>
          <div className="set-expand-inner">
            <SettingsGroup>
              {settingRows(rows, (setting) => (setting.key === hwKey ? backendChoices(backends, mode) : undefined))}
            </SettingsGroup>
          </div>
        </div>
      </div>
    )
  }

  const untrustedProxy = settingsQ.data?.untrusted_proxy
  // Outside sign-in needs the public URL. A server that does not list the setting is not warned about.
  const publicUrl = items?.find(isPublicUrl)
  const publicUrlSet = !publicUrl || String(publicUrl.value ?? '').trim() !== ''
  const signInMethods = items?.find(isSignInMethods)
  // Only the keys of the chosen metadata server are offered; Hybrid offers both.
  const provider = String(items?.find(isProvider)?.value ?? 'tmdb')

  // One area's body. It is drawn for the area SettingsArea gives, which is the old one while it fades out.
  const areaBody = (open: Section | undefined) => {
    if (!open) return null
    const own = OWN_PANELS[open.id]
    const keyRows = open.id === 'metadata' ? open.rows.filter((r) => isApiKey(r) && keyShownFor(settingsKey(r.key), provider)) : []
    // With no other transcoding rows, the area's own intro sits beside the hardware panel.
    const hardwareOnly = open.id === 'transcoding' && !open.rows.some((r) => !isHardware(r))
    // The Spotlight points at the row once its area is drawn.
    const lit = target && areaOf(target) === open.id && (own || open.rows.includes(target)) ? target : undefined
    if (own) {
      return (
        <>
          <own.Panel />
          {lit && <SettingSpot setting={lit} />}
        </>
      )
    }
    return (
      <>
        {lit && <SettingSpot setting={lit} />}
        {keepEmpty && open.rows.length === 0 && (
          <SettingsSection title={open.title} about={open.about}>
            <SettingsEmpty>{advanced ? 'No settings here.' : 'Turn on Advanced to see more settings.'}</SettingsEmpty>
          </SettingsSection>
        )}
        {/* General and Networking have no section of their own name: their rows are in the sections below. */}
        {open.id !== 'general' && open.id !== 'network' && !(keepEmpty && open.rows.length === 0) && (open.id !== 'metadata' && open.id !== 'playback' && open.id !== 'segments' || open.rows.some((r) =>
          open.id === 'metadata' ? isProvider(r) : open.id === 'segments' ? !isCommunity(r) : !isTracks(r) && !isResume(r)
        )) && (
          <SettingsSection
            title={open.id === 'segments' ? 'Detection' : open.title}
            about={open.about}
            note={hardwareOnly && notice}
            ref={hardwareOnly ? setHardwareEl : undefined}
            onMouseEnter={hardwareOnly ? enterHardware : undefined}
          >
            {open.id === 'signin' ? (
              <div className="set-stack">
                <SignInMethods
                  setting={signInMethods}
                  saving={!!signInMethods && savingKey === signInMethods.key}
                  saved={!!signInMethods && savedKey === signInMethods.key}
                  error={signInMethods && errors[signInMethods.key]}
                  onSave={save}
                />
                {open.rows.some((r) => !isSignInMethods(r)) && rowsPanel(open.rows.filter((r) => !isSignInMethods(r)))}
              </div>
            ) : open.id === 'transcoding' ? (
              hardwareOnly
                ? open.rows.some(isHardware) && hardwareBlock(open.rows.filter(isHardware))
                : rowsPanel(open.rows.filter((r) => !isHardware(r)))
            ) : open.id === 'metadata' ? (
              <SettingsGroup>
                {open.rows.filter(isProvider).map((setting) => (
                  <MetadataServerRow
                    key={setting.key}
                    setting={setting}
                    saving={savingKey === setting.key}
                    saved={savedKey === setting.key}
                    error={errors[setting.key]}
                    onSave={save}
                  />
                ))}
              </SettingsGroup>
            ) : rowsPanel(open.rows.filter((r) =>
              !(open.id === 'playback' && (isTracks(r) || isResume(r))) && !(open.id === 'segments' && isCommunity(r))
            ))}
          </SettingsSection>
        )}
        {open.id === 'signin' && (
          <SettingsSection title="Sign-in Providers" about="People can sign in with an account at a provider of your own, such as Pocket ID, Authelia or Authentik. The buttons show on the sign-in page in this order. People link their account in Sign-in & Security while they are signed in.">
            <SignInProviders publicUrlSet={publicUrlSet} />
          </SettingsSection>
        )}
        {open.id === 'playback' && open.rows.some(isTracks) && (
          <SettingsSection title="Audio and Subtitles" about="Choose server defaults for audio and subtitle track selection.">
            {rowsPanel(open.rows.filter(isTracks))}
          </SettingsSection>
        )}
        {open.id === 'playback' && open.rows.some(isResume) && (
          <SettingsSection title="Resume and Watched" about="Choose when playback can be resumed and when a title is marked watched.">
            {rowsPanel(open.rows.filter(isResume))}
          </SettingsSection>
        )}
        {open.id === 'segments' && (
          <SettingsSection title="Libraries" about="Which files scheduled detection reads in each library, and how many bytes a day it may read. New files and Detect now are never held back by the budget. A series can have its own rule on its page.">
            <SegmentLibraryScopes />
          </SettingsSection>
        )}
        {open.id === 'segments' && (
          <SettingsSection title="Titles" about="Open a series, a movie or an episode to see what each source found and to fix a segment by hand.">
            <SegmentTitleSearch />
          </SettingsSection>
        )}
        {open.id === 'segments' && (
          <SettingsSection title="Series With Their Own Rule" about="Scheduled detection reads these series always or never, whatever their library says.">
            <SegmentSeriesRules />
          </SettingsSection>
        )}
        {open.id === 'segments' && open.rows.some(isCommunity) && (
          <SettingsSection title="Community Sources" about="Intro and credits times that other people marked. kownip uses a source only while it is on. TheIntroDB and AniSkip get the title ids of the episodes in scope, and TheIntroDB also gets each file's length, so these services know which titles you have. IntroDB is one file that kownip downloads each day; it sends nothing.">
            <div className="set-stack">
              {rowsPanel(open.rows.filter(isCommunity))}
              <Attributions />
            </div>
          </SettingsSection>
        )}
        {keyRows.length > 0 && (
          <SettingsSection title="API Keys" about="Only the keys the chosen metadata server uses are listed. kownip may come with a shared TMDB key; bring your own to avoid sharing its rate limit. TVDB needs a key of your own. A key is stored on the server and is never shown again.">
            {rowsPanel(keyRows)}
          </SettingsSection>
        )}
        {open.id === 'metadata' && open.rows.some((r) => !isProvider(r) && !isApiKey(r) && !isSearch(r) && !isStills(r)) && (
          <SettingsSection title="Language and Region" about="The language and country titles are looked up in, and how kownip talks to the metadata servers.">
            {rowsPanel(open.rows.filter((r) => !isProvider(r) && !isApiKey(r) && !isSearch(r) && !isStills(r)))}
          </SettingsSection>
        )}
        {open.id === 'metadata' && open.rows.some(isStills) && (
          <SettingsSection title="Episode Stills" about="Full-size episode stills are shown in episode details; the small ones are always kept. A full-size still that is over a limit is deleted and downloaded again when someone opens it.">
            <div className="set-stack">
              <StillsUsage />
              {rowsPanel(open.rows.filter(isStills))}
            </div>
          </SettingsSection>
        )}
        {open.id === 'metadata' && open.rows.some(isSearch) && (
          <SettingsSection title="Search" about={acquisition ? 'Control online searches, metadata retention, and which translated titles are searchable.' : 'Control metadata retention and which translated titles are searchable.'}>
            {rowsPanel(open.rows.filter(isSearch))}
          </SettingsSection>
        )}
        {open.id === 'network' && open.rows.some(isPublicUrl) && (
          <SettingsSection title="Public Address" about="The address people type to open kownip. Passkeys, sign-in providers and signing in to other apps need it. If it starts with https, the kownip apps use it away from home.">
            {rowsPanel(open.rows.filter(isPublicUrl))}
          </SettingsSection>
        )}
        {open.id === 'network' && open.rows.some(isDiscovery) && (
          <SettingsSection title="Local Network" about="kownip apps on the same network can find this server, so nobody has to type its address. They see its name; people still sign in.">
            {rowsPanel(open.rows.filter(isDiscovery))}
          </SettingsSection>
        )}
        {open.id === 'network' && open.rows.some(isHttps) && (
          <SettingsSection title="HTTPS" about={HTTPS_ABOUT}>
            <div className="set-stack">
              <HttpsStatus />
              {rowsPanel(open.rows.filter(isHttps))}
            </div>
          </SettingsSection>
        )}
        {open.id === 'network' && open.rows.some(isProxy) && (
          <SettingsSection
            title="Proxy"
            about={PROXY_ABOUT}
            note={untrustedProxy && <ProxyNotice address={untrustedProxy} />}
          >
            {rowsPanel(open.rows.filter(isProxy))}
          </SettingsSection>
        )}
        {open.id === 'general' && open.rows.some((r) => !isStartup(r) && !isAcquisition(r)) && (
          <SettingsSection title="Server" about="The server's name, where kownip keeps its data, and who may read its metrics.">
            {rowsPanel(open.rows.filter((r) => !isStartup(r) && !isAcquisition(r)))}
          </SettingsSection>
        )}
        {open.id === 'general' && open.rows.some(isAcquisition) && (
          <SettingsSection title="Acquisition" about="kownip can also find and download new media, with requests, releases and downloads. While this is off, it only serves the libraries you have. A change applies after a restart.">
            {rowsPanel(open.rows.filter(isAcquisition))}
          </SettingsSection>
        )}
        {open.id === 'general' && open.rows.some(isStartup) && (
          <SettingsSection title="Sign-in and Setup" about="Startup settings for the first-run setup and secure sign-in cookies.">
            {rowsPanel(open.rows.filter(isStartup))}
          </SettingsSection>
        )}
        {open.id === 'transcoding' && open.rows.some(isHardware) && !hardwareOnly && (
          <SettingsSection
            title="Hardware Acceleration"
            about="Encode on the GPU instead of the CPU. kownip probes this machine when it starts and fills in what works. A change applies to streams that start afterwards; ones already playing keep their encoder."
            note={notice}
            ref={setHardwareEl}
            onMouseEnter={enterHardware}
          >
            {hardwareBlock(open.rows.filter(isHardware))}
          </SettingsSection>
        )}
      </>
    )
  }

  // A tab with data of its own does not wait for the settings list.
  const ownData = !!open && !!OWN_PANELS[open.id]?.ownData
  const loading = settingsQ.isPending && !ownData
  const failed = settingsQ.isError && !settingsQ.data && !ownData
  const ownLead = (open && OWN_PANELS[open.id]?.lead) ?? (leadId === 'settings' ? undefined : leadId)
  const lead = PAGE_LEADS[ownLead ?? 'settings']

  return (
    <div className="list-page page-head settings-page kow-set-page">
      <PageHeader
        title={title}
        lead={loading || failed || ownLead || visibleItems.length === 0 ? lead.description : `${changeable} of ${visibleItems.length} settings can be changed here. ${lead.description}`}
        summary={lead.summary}
        actions={titleAction}
        phoneActions={titleAction && <SectionGear page={library ? LIBRARY_PATH : section ?? JOBS_PATH} />}
      >
        {settingsQ.data && <Switch label="Advanced" checked={advanced} onChange={setAdvanced} />}
      </PageHeader>

      {loading ? (
        <Panel aria-label="Loading Settings" className="set-loading">
          <div className="set-skeleton" />
          <div className="set-skeleton" />
          <div className="set-skeleton" />
        </Panel>
      ) : failed ? (
        <section aria-label="Settings">
          <ErrorPanel error={settingsQ.error} title="Couldn't load the settings" onRetry={() => void settingsQ.refetch()} />
        </section>
      ) : (
        <>
          {open && hasTabs && (
            <SettingsTabs label={`${title} areas`} tabs={sections.map((g) => ({ id: g.id, label: g.title, icon: AREA_ICONS[g.id] }))} tab={open.id} onChange={chooseArea}>
              {(panel) => <SettingsArea area={panel} tab={panel}>{(id) => areaBody(sections.find((g) => g.id === id))}</SettingsArea>}
            </SettingsTabs>
          )}
          {open && !hasTabs && <SettingsArea area={open.id}>{(id) => areaBody(sections.find((g) => g.id === id))}</SettingsArea>}
        </>
      )}
      {confirmHttps && (
        <ConfirmDialog
          layer="page"
          title="Turn on HTTPS?"
          confirmLabel="Turn on HTTPS"
          onCancel={() => setConfirmHttps(false)}
          onConfirm={() => {
            setConfirmHttps(false)
            const key = items?.find((s) => isHttpsSwitch(s.key))?.key ?? 'KOWNIP_SERVER_TLS'
            save(key, 'true')
          }}
        >
          If the browser does not trust the certificate, it shows a warning before it opens kownip, and passkeys do not work. Use a certificate from an authority that browsers trust, such as Let's Encrypt, or install your own authority on each device.
        </ConfirmDialog>
      )}
    </div>
  )
}

/** The Spotlight on the setting a link from search names. It is drawn with its row, so the row is there to scroll to. */
function SettingSpot({ setting }: { setting: ServerSetting }) {
  const spot = useSettingSpotlight(setting.key)
  const label = settingLabel(setting.key)
  return <Spotlight target={spot.find} label={`Setting: ${label}`} title={label} mark onClose={spot.close}>{setting.description}</Spotlight>
}
