# Building a page in KOW

This is the recipe for admin pages (`apps/app/src/admin`). The client (`apps/app`) will get its own once its
browse screens exist; it shares the tokens, materials and components in `@kow/shared`.

The Libraries page is the reference, and Jobs (`apps/app/src/admin/pages/Jobs.tsx`) is the second page
built the same way, so read both. Read `apps/app/src/admin/pages/Libraries.tsx` and
`TOKENS.md` before starting a page. The rules below are what carried over from it.

**Page width.** The page's frame sets the widest body, centred; a page does not write its own. An admin page:
`--admin-page-w`. A client page: `--page-w`, from the Shell or from `.hm`'s `--page-x`. Only a library's own grid
(`/library/:id`) uses the full width. Artwork and the header bar keep the window's width. See Content width in `TOKENS.md`.

## Shape of a page

1. **Title row**: `<div className="kow-page-title"><h1>…</h1></div>`, or `PageHeader` (shared) for a page with a lead
   and no toolbar. The page root takes `page-head` so the phone layout puts the toolbar's icons beside the title.
2. **Toolbar** (`components/Toolbar`): the count and a one-line note as the lead; icon-only
   tools at the right. Order of tool groups: `SelectTools` (below), create, then view tools
   (filter, table settings) and the page's `⋯` menu. A divider sits between two groups only when both have content.
   **Select mode** is one part for every page: `useRowSelection` keeps the selection and the mode, and
   `components/SelectTools` draws it. The select-mode button becomes the X that leaves the mode, in the same place, so the
   pointer and the focus stay on it. While the mode is on, a group before it holds the count, the page's
   actions and, last, select all. On a phone that group floats above the bottom nav and the X stays in the title row.
   A long press on a row enters the mode too; Escape leaves it.
3. **Table** (`components/DataTable`): the content sits on the page, not in a card.
   Sortable and resizable columns, column visibility through `useTablePrefs`. One column, the main one, has no
   `defaultWidth`: it takes the room that the others leave. Give every other column a `defaultWidth`, and a `minWidth`
   at which its content is still whole. When the box is too narrow, the sized columns shrink to their minimums before the
   table scrolls (`columnWidths.ts`), so the sum of the minimums must fit at 1400px. A width that a person drags is saved
   with the width of the box: it stays in that box, and gives room back in a narrower one. `fit` lets a dragged width
   shrink in its own box too. Outside select mode a
   click opens the row at any width; inside it a click selects instead, and shift and cmd/ctrl
   extend the selection. The last column is the pinned **action column**: a row `⋯`
   menu, no fill, the other cells fade out behind it.
4. **Panels** (`Panel`, `Surface`) for anything below the table. Content is a quiet surface,
   never glass.

A new page opens at its top, and Back or Forward returns to where it was left. One rule does this for every page
(`apps/app/src/routeScroll.tsx`), for the window and for the Shell's canvas: a page does not scroll itself to the top.
A change of the query alone stays where it is, unless its link says `state={{ fromTop: true }}`.

## Form pages (Settings)

`apps/app/src/admin/pages/Settings.tsx` is the reference for a page that edits values instead of listing rows. It
is not a table page, so it has no toolbar: `PageHeader`, then `SettingsTabs` (`components/SettingsTabs`, below), one
tab per area, kept in the `?area=` query so a reload keeps it.

**Shared parts.** Preferences (`apps/app/src/preferences`) and the admin settings pages (Settings, Developer, the Library
settings Sharing tab) use one set of parts from `packages/shared/src/components/Settings.tsx`
(classes `kow-set-*`) and `PageHeader.tsx` (classes `kow-page-*`). A page adds only its own pieces around them.

- `PageHeader {title, lead?, summary?, actions?, phoneActions?, children?}`: the title row, then the lead. `lead` shows
  on a wide screen and `summary` (one short sentence) on a phone. `actions` sit at the right of the title. `children`
  (Settings' Advanced switch) sit at the right of the lead on a wide screen and move to the title row on a phone,
  before `phoneActions`. The admin leads are data in `PAGE_LEADS` (`components/PageLead.tsx`, `pageLead(id)`);
  Preferences keeps its leads with its sections.
- `SettingsTabs {label, tabs, tab, sub?, onChange(tab, sub?), end?, children?(panel)}`: the tab bar of
  every settings page (Preferences Appearance and Player, admin Settings, Security, Developer, Logs, the Library and
  Playback settings). It is controlled: the page keeps the open tab, mostly in the address with
  `useQueryTabs(key, subKey?)` (writes with replace, keeps other params, drops the sub key when a main tab is chosen).
  A tab with `sub` has sub tabs and no body of its own. `children` draws the body for a tab panel id (the open
  tab's); put a `SettingsArea` in it. `end` sits at the far right of the bar. The bar and body are one block (`.kow-set-tabs`,
  `min-width: 0`) so a grid page sees one item; the body starts 12px under the bar on every page.
  - Wide screen: one glass strip; a tab with sub tabs opens them after a divider and the strip widens.
  - Phone (760px and below): with two levels, the main tabs take the full width in equal shares and the open tab's
    sub tabs are a sticky row of `Chips` under them (a tab without sub tabs has no row). With one level the open tab
    and its body are one outlined shape, a folder (`FolderTabs`): up to three tabs show labels; four or five show icons,
    with a label on the open one only (each tab needs an `icon`, in admin `AREA_ICONS`). Panels in a folder have no box
    of their own, and a section title that repeats a tab's label is hidden. The tabs scroll with the page. The open tab
    slides along the panel to a new choice. A label that needs more than its equal share gets it, and closed icon tabs
    shrink to 44px on a small phone, so a label is not cut at 320px. More tabs, or tabs without icons, are the sticky chips. Folders are
    for settings on a phone only: pages of data (Insights) keep `LineTabs`.
  - The body has one place in the tree at every width (`FolderTabs` with `off` on a wide screen, also in `FormSections`), so a
    turn of the phone keeps typed text and open dialogs. Do not return two trees by a width hook around content with state.
  - Keys (`Tabs` and `Chips`, everywhere): arrow keys, Home and End move the focus and do not choose; Enter or Space
    chooses. At the ends there is no wrap: Arrow Left at the first tab goes to the current side rail item, Arrow Right
    at the last main tab goes on to the sub tabs, and Arrow Down goes to the nearest control in the tab panel.
- `SettingsArea {area, tab?}`: one tab's body. When `area` changes the old body fades out over `--dur-fast`, the new
  one is drawn while the area is clear, and it fades in with a 4px rise. A newer choice restarts the wait; reduced
  motion swaps at once. With `tab` it is that tab's `tabpanel`.
- `SettingsSection {title, about, lead?, note?}`: a label column (title and a short line, sticky on desktop) beside
  the content; at 1100px and below the label stacks above it. Each label sticks only within its own section. `lead`
  spans both columns above them (the subtitle preview); `note` sits under the label (the hardware notice).
- `SettingsGroup {title?, label?}`: an optional heading over one `Surface` panel of rows.
- `SettingsRow`: an optional `icon` before the text (a person's `Avatar`; it keeps its column at every width), the name, the description, more lines (`details`), a faint `meta` line (moss's key and where the
  value comes from), the error, and the control on the right (under the text at 860px and below). `id` marks the row
  (`data-setting`) for a link from search; `useSettingSpotlight` scrolls to it and a `Spotlight` points at it. `tag`
  is a small label after the name; `tone="planned"` (a setting not built yet, tagged "Coming soon") mutes the name and
  `tone="advanced"` makes it small, italic and `--faint`. `saved` reserves the "Saved" stamp; `extra` spans the row
  under the text and the control.
- `SettingsEmpty` is the line in place of a section's rows; `MarkedText` turns `**bold**` and `_italic_` in text
  written in the app into `strong` and `em`.
- **Previews of settings** (`apps/app/src/preferences/preview/`): a setting that changes how something looks or moves has a picture of it.
  Give the row `preview: <PreviewStage caption="..." play={value}>...</PreviewStage>` (`plan.tsx`). The row draws it under its text
  and control, always, and also for a row that is not built yet.
  - It is live DOM, CSS or SVG with our tokens, drawn from the setting's value: never a recorded GIF, and never a real poster or
    title. Use `PreviewScreen` (a miniature window, sized in `cqw`), `DrawnArt` (six drawn scenes), or the real
    component with made-up data. A poster in a row of posters has `flex: none`, and the ones that do not fit are cut off by the stage.
  - A change of the setting moves the picture to its new state with CSS transitions. A scene that needs more has its `animation` under
    `[data-playing]`. It plays once in view, once after a change (`play`), and when the pointer enters it or a finger taps it. It never
    loops, takes less than 5 seconds, and ends in the state that is drawn without `[data-playing]`. Reduce motion shows only that state,
    so the options must differ in it.
  - Previews in view together play one after another. A scene stops when it leaves the view or the browser tab is hidden.
  - `caption` says in one sentence what the picture shows now, for screen readers. The art is `aria-hidden` and `inert`.
  - One preview for a whole section goes in `demo` of its group (`plan.tsx`): the first row of the section. **Glass buttons** (Player, Video)
    has one for its seven rows. It stays at the top while the rows scroll under it, in a window of 700px or taller. It is drawn by the
    player's own renderer over a drawn film (`glassScene.ts`), and the film moves only under `[data-playing]`, as in each other preview.
- **Home settings** (`apps/app/src/preferences/home/`): Hero Banner and Home Rows are the preference document `home`. `useHomeLayout`
  (`home/layout.ts`) is the one way to read and change it.
  - A row has an id of its kind: `row:continue`, `row:just_added`, `row:top_rated`, `collection:<id>` or `library:<id>`. The id never holds a name.
  - **Place and visibility are two facts.** `customOrder` says where a row is, and `shownRows` whether it shows. A tick never writes the order, and a move never
    writes a tick. So a row that is off keeps its place.
  - `isRowShown` (`home/rowOrder.ts`) is the one place that decides if a row shows. `shownRows` names only the rows that differ from their default, which is on for
    every row there is today. A later kind of row can be off by default: give it its default there.
  - `orderRows` puts the rows in order. A row that the saved order does not have goes directly after the row that
    precedes it in the default order. Home skips a saved id that the person has no row for, but the document keeps it.
  - The first three places are drawn in the first frame and load at once. Each lower row loads when it comes near the window. So a custom
    order adds at most one request at the start: the Continue Watching list, which the banner needs when that row is far down.
  - A row that is off asks for nothing, except for the banner. The banner takes its titles from Continue Watching, else from Just Added, else from Top Rated,
    whatever rows are on. Hero Banner off: Home draws no banner (`Billboard`, `PhoneHero`) and asks for nothing that only the banner needs.
  - With nothing to draw, `HomeEmpty` says why: every row is off, or the rows that are on have no titles now. Both lead to Home Rows.
  - Home draws no banner and no row until the layout is known. That takes one answer from moss, and only at the first sign-in of a person in a
    browser. When the answer takes more than 300 ms, `LayoutWaits` shows rows of blocks with no names.
  - `HomeRowList` shows below the setting (`below` in `plan.tsx`), with every row that Home can show. It is a `SortableList`, the one list for rows that a person
    ticks and orders; Layout, Bottom Bar has it too. In each row: the tick box, the icon and the name are one target, and the handle is at the right edge. A row that is
    off is muted. The control of the setting counts the ticks (`PickCount`). Each row of Home has a note, so that a tick does not change its height.
  - Drag a row by its handle, or use the Up and Down arrow keys on the handle. A screen reader also finds a Move up and a Move down button, because a phone has no such
    keys. They are not drawn, and Tab does not stop on them. A status line says the new place. A button at an end is `aria-disabled`, so it keeps the focus.
  - Reset puts back the order and the ticks. It shows only when something differs.
  - A save that moss refuses is taken back, and the message shows at its own setting (`SaveProblem`).
  - `HomePicture` is the one drawing in the previews of both settings.
- **Choices that change the first frame** (the Home layout, the badges): keep them in one local key as `oneKey` in `follow/docs.ts`, an exact
  document, and read them with `useFollowed`. Draw nothing that depends on them until `known` is true. The key holds only what the person
  chose, so a default can change later. Put a `SaveProblem` in the setting. When the shape of the document changes, give the local key a new
  name: an old value must not decide the first frame.
- **Drag by a handle**: use the shared `useHandleDrag` (`packages/shared/src/gesture/handleDrag.ts`). It works for mouse, pen and finger, scrolls
  the page near an edge, and gives up on Escape. The handle has `touch-action: none`, so a finger beside it scrolls the page. Always
  give a way without a drag too. The `SortableList` and the quality profile use it, and the admin Dashboard uses its scroll at the edge.
- **A setting with many choices and one picture** (the badges on posters, `preferences/Badges.tsx`): one row has the main switch, the
  picture and the choices. The picture is sticky, beside the choices or above them, so a change is always in view. An order is changed
  with a Move up and a Move down button in each line: they keep the focus, are `aria-disabled` at the ends, and one `role="status"`
  text says the new place.
- **A control stays under the finger that uses it.** Nothing may appear above a control, or change the height of what is above it, because
  the control was used. A line about the state of a setting (`note` in `plan.tsx`) and a `SaveProblem` are below the control, or lie over
  something. A row that a switch turns on or off keeps its place and its room (`BadgeList`). In the list of the badges, which has move
  buttons, a run of clicks on one spot moves one row (`useClickRun`). The journey `settings-still` checks each new setting.
- **Where a setting is saved**: a text says it with `savedText(KEY)` (`preferences/follow/saved.ts`), which reads the list that decides
  it. Do not write "on this device" by hand; a test fails on it.
- Preferences: General is one area of sections (a list, so a new section is one more entry). Appearance and Player
  are tabs of sections. Shortcuts and Security are pages of panels at a reading width (`narrow`, 720px).

- The page reads moss's list and only decides where a key is shown (`settingsModel.ts`), so a new
  setting appears without a release; an unknown key lands in Maintenance with a label made from its
  name. Log level is managed on Developer under Diagnostics, so it is omitted here.
- Related rows can have their own label column and panel within a tab, as with Search in Metadata and
  Sign-in and setup in Server. Each label sticks only within its own section.
- One save model: every control saves itself (a text field on blur or Enter, a `Segmented` choice on
  pick), the row shows a quiet "Saved" that hangs under the control without moving it, and the reset icon
  (not shown for a choice with one option) sends `null` for a value set in KOW. moss's refusal
  reason shows under the row; a `loopback_only` refusal becomes a banner.
- **Hardware Acceleration** (Transcoding): its own label column, then three panels: the On/Off switch, "Encoders
  Found" (what the probe measured), and the hardware rows, which expand when the switch is on. Everything saves
  at once and applies to new streams. A notice (panel glass tinted with `--notice-tint`, closable) sits under the
  label when the saved choice is not the best one for this machine. It shows once per visit to the tab: the first
  time the pointer enters the section, or on a touch screen when the section scrolls into view.
- **A limit the server can choose itself** (Video Conversions at Once) is a `Segmented` with Automatic, No limit and
  Number (`LimitInput`). Automatic shows the number it comes to on this server. Number opens a field beside the choice.
- Controls come from `components/Fields` (`TextInput`, `Segmented`, `Switch`, `ChoiceList`). Read-only
  and secret rows show the value or "Configured" and have no control.
- **Settings** has **General** and **Maintenance** (and Logs, Diagnostics and API). General holds
  server settings. **Networking** (below) is a page of its own, without tabs. **Security** has **Sign-in**, **Apps** and **Access keys** (below), with routes under `/security/`. **Playback** has **Playback** and **Transcoding**. **Library settings** has
  **General**, **Metadata**, **Segments** (below), **Naming** (the naming form, not setting rows) and **Sharing** (the .strm
  export, WebDAV, Local mount, Jellyfin apps and SABnzbd apps), with routes under `/library/settings/`. Library keeps all five tabs visible.
  **Requests settings** (`/requests/settings`, below) has no tabs. Library and Security keep all their tabs; Settings and Playback hide tabs with no visible rows. `settingsModel.ts` assigns keys
  to tabs. Unknown keys go to Maintenance and count as advanced. `ACQUISITION_` keys are shown on Requests
  settings, except the four release settings (minimum age, retention, maximum size, RSS sync interval), which are on
  **Downloads settings** (`/download/settings`, below, no tabs). The **Tasks** area lives at `/jobs/settings`, without a tab strip. Open it from the Settings
  button on the Jobs title row or from the Settings link under Jobs in the side rail.
- A tab in `OWN_PANELS` with `ownData` (Security's Apps and Access keys) reads its own data: it shows while the
  settings list loads, and when the list fails.
- **Advanced switch:** at the far right of the lead (on the title row on a phone), saved per browser.
  Off, only basic rows show. On, all rows show, and each advanced row is marked: its label in the small size, italic, in `--faint`, with a
  small "Advanced" tag so the signal is not colour alone. moss's own `advanced` flag decides (built in
  moss, `GET /admin/config` items carry `advanced`); until the pin includes it, `settingsModel.ts` holds the list of basic keys.
- **Theme** is a single-select row in General, Appearance. It sets `data-theme` on `<html>`. Only Glass
  exists, so other themes are listed as "Coming soon" and disabled.
- **Reduce transparency** sets `data-reduce-transparency` on `<html>`: "Follow system" removes the
  attribute and leaves the device setting in charge, "On" and "Off" override it.
- **Refresh interval** is how often the lists and the dashboard ask moss again. It is a small menu on the Dashboard's
  Refresh button (`dashboard/RefreshControl`), not a settings row. It does not touch a
  running job's log, which keeps its own faster poll, or the settings list.
- These preferences live in this browser only: `localStorage` under `kow.prefs`, handled by
  `apps/app/src/admin/prefs.ts`; the Advanced switch is under `kow.settings.advanced`.

### Sign-in providers (Security → Sign-in)

The Sign-in tab ends with a **Sign-in providers** section (`pages/SignInProviders.tsx`): the outside OpenID Connect
providers (Pocket ID, Authelia, Authentik) as `SettingsCard`s in a `ul.settings-cards` grid, in button order, then an
`AddCard`. A card shows On or Off, the issuer host, the new-account rule, the linked accounts, the accounts that wait
for approval, and the last check failure in plain words. With no public URL a warning links to that setting.

- The dialog (`components/SignInProviderModal.tsx`) is a centred `Drawer variant="modal"` with `ModalForm` groups:
  Provider (label, issuer, On), Client (redirect URI with Copy, client ID, write-only client secret, scopes), New
  accounts (Refuse, Wait for approval, Allow all, and roles for the accounts it makes), Connection security (Allow
  plain http with its warning, CA certificate). A new provider is saved off first. The dialog then stays open on it,
  so the redirect URI can be copied. Test connection uses the saved settings.
- Refusals: `invalid_provider_field` on `details.field`, `provider_label_taken` on the label, `issuer_taken` and
  `issuer_has_links` on the issuer, `public_url_required` and `signin_provider_unreachable` (with `details.class` in
  words, `unreachableText`) above the buttons. Delete answers 409 `provider_has_dependents`: a second confirm offers
  "Remove links too" (`?dependents=remove`).
- Pure logic is in `signInProvidersModel.ts`.

### Time and schedule inputs

- A `duration` setting uses `DurationInput` (a whole number and a unit). A `schedule` setting, and a
  library's scan schedule, use `ScheduleInput` (`components/`): a preset menu, or custom text that is a
  duration (`6h`), a 5-field cron line or an alias (`@daily`).
- `ScheduleInput` sends each text to `POST /api/v1/admin/schedules/check`. A bad text shows moss's
  message under the field and is not saved; a good cron text shows the next runs in the server time
  zone. Pass `allowManual` where `manual` (no automatic run) is an answer. In a settings row it is 280px wide (the whole
  row under 860px), so a long note does not take the room of the name.

### Settings that need a restart

- A row whose `restart_required` is true says "Restart needed" under its value. The portal also shows
  `RestartPrompt` (`components/`, mounted in `SystemShell`) on every page while any row waits: "N settings need a
  restart to apply." with **Later** and **Restart now**. It sits bottom right on wide screens and above the
  tab bar on a phone, clear of the help button, in the `toast` material. Toasts are at the top.
- Restart now calls `useRestartServer` (`POST /api/v1/admin/server/restart`), then asks the dashboard until
  `server.started_at` changes, and reads every answer again. It shows "Restarting the server…" meanwhile, then the
  toast "The server restarted". A failure is an error toast with Details.
- Later hides the prompt until the set of waiting settings changes or the page loads again.
- When `can_restart` is false (an ephemeral server) the prompt only says to restart kownip yourself.

## Requests and Downloads

Two pages that find and fetch releases. They exist only on a server with acquisition on (`useAcquisition()` in
`@kow/shared`, from `GET /server`; the switch is in Settings, General, Acquisition). Every menu, route, button and
query that needs it asks that hook. Without acquisition the app shows no title, season or episode that the server does not
hold (search, `useSeriesGuide`), and Settings hides what only acquisition uses (`isAcquisitionOnly`). A side rail page says so with `acquisition: true` on its `NavItem` (`systemNav.ts`).

Requests and Downloads keep a **Settings** button on the title row, as Library does (`components/SettingsToggle.tsx`; the button is
lit on the settings view and goes back). The rules that pick a release (**Profiles**, **Formats** and **Quality**) are
pages of Requests beside Issues, not settings: `REQUEST_VIEWS` in `navItems.ts`. The things Downloads manages (indexers, clients) are pages of their own, not settings.
While you are on one of these pages (or Library, Jobs, Security), a list unfolds under its side rail item
(`components/SettingsNav.tsx`): first the page's other pages, then Settings when the page has one. The side rail
item itself opens the page (the request sections; the queue). Jobs lists Activity (`PulseIcon`), Scheduled (`CalendarIcon`) and Settings.
Security is a settings page with nothing else: its rail item has the shield (`VerifyIcon`) and lists its tabs as its
pages (Sign-in `LockIcon`, Apps `AppsIcon`, Access keys `KeyIcon`). Every item has an icon, sized from the label's text (0.95em; the chevron 0.85em): the other pages
(Issues `IssuesIcon`, `HistoryIcon`, `BlocklistIcon`, Indexers `RadarIcon`, Clients `ServerIcon`), Settings (`SlidersIcon`, its chevron at
the end) and each settings tab (General `SettingsIcon`, Metadata `MetadataIcon`, Naming `PencilIcon`, Profiles
`LayersIcon`, Formats `RosetteIcon`, Quality `RulerIcon`). No two icons in the side rail are the same or look alike. The settings tabs line up under Settings' label. While its tabs are unfolded, Settings takes the current page's colour (`--accent`). Settings
opens the settings view, and its tabs unfold under it (a chevron turns down, `Collapse`) while the view is open; a page
tab folds them again. A settings view's tabs (`settingsPrefixes`, Security's tabs too) and the pages that share a tab strip (History ·
Blocklist · Indexers · Clients, and Profiles · Formats · Quality, `tabGroups`) count as one page in `SystemShell`, so the strip stays and its glass fades
from tab to tab. At 860px and below, where the side rail is a bottom bar with no sub pages, the tab strip is hidden and the
page selector under the title (`SectionNav`) lists every page of the section. Both read `usePhone()` (`RAIL_BAR_QUERY`).
The old `/acquisition?area=…` links open the page that has the tab now, and the old `/download/settings/<tab>` links
open the matching page. The Releases page is gone (its release search too; a title page has its own): `/releases`
opens Profiles, and `/releases/profiles|formats|sizes`, `/releases/settings/<tab>` and the older `/requests/settings/profiles|formats|sizes`
open the matching page (`/requests/profiles|formats|quality`) with their query; `/requests/settings/general` opens
`/requests/settings`.

- **Requests** (`pages/Requests.tsx`, `/requests`): four sections, each a heading with its count (the list's
  `total`) and **See all**; one query per section, refetched every 30 s. **Waiting for approval**: backdrop cards (logo
  or title on the art, scope, who asked) with Approve and Decline (a dialog with an optional reason the user sees).
  **In progress** (`wanted`, `grabbed`): rows with the poster, an episode `ProgressBar`, the stage, Search now,
  Downloads and Job. **Recently added**: a `PosterStrip`. **Closed** (declined, cancelled): one line that unfolds the
  newest. An empty In progress (or Waiting) is one quiet line; with both empty, one "All caught up" panel takes their
  place; with no request at all, the page's empty state. See all opens the full table for those states at
  `/requests?state=…` (the chip × goes back); **Asked for** (`requestScope`) is a column of its own there, so a long title never hides the season; the old `?tab=all` opens the sections. The side rail shows the waiting
  count as a badge (the same query as Waiting). Its other page is **Issues** (`/requests/issues`, see Issues).
  A request's cells that more than one place shows are in `pages/acquisition/RequestCells.tsx`: the stage pill
  (`RequestStatePill`, tone from `requestTone`), the title linked to its page when a library holds it
  (else to the page of a title that no library holds; `RequestTitleLink`, by `title_id`) and View job / View downloads (`RequestLinks`).
- **Requests settings** (`pages/RequestSettings.tsx`, `/requests/settings`): one settings page without tabs, as Jobs
  settings. `pages/acquisition/RequestSettingsPanel.tsx` is three `SettingsSection`s of `SettingsRow`s: Approval
  (the "Requests need approval" switch, the server setting `KOWNIP_ACQUISITION_REQUIRE_APPROVAL`, kept off the
  Settings page), Defaults (the quality profile, and the library for films and for shows, of a request that names
  none) and Library profiles (a profile for each library). The choices are `Select` menus; each row saves at once and
  shows "Saved" or moss's refusal.
- **Profiles**, **Formats** and **Quality** (`pages/ReleaseRules.tsx`, `/requests/profiles|formats|quality`): the rules
  moss uses to pick a release (below), three pages of Requests under one tab strip (`LineTabs`; at 860px and below the page
  selector). Their titles are Sonarr's: "Quality Profiles", "Custom Formats" and "Quality Definitions". Each has the
  Settings button of Requests, a toolbar, then its cards or its table.
- **Built-in downloaders** (`pages/downloader/`, `/download/clients/<id>`): each of kownip's own downloaders has a
  page under Clients; the old `/download/downloader` address opens Clients. Its kind and mode (`flavours.ts`: Usenet
  download, Usenet on demand, Torrent download, Torrent on demand) decide its widgets and settings sections; the kind
  cannot change. Clients lists them first (see Clients below). The page (`DownloaderPage`) has a crumb back to Clients over the name, the Settings button at the right of the title row (`SettingsButton`, on a
  phone the gear), a strip of facts
  (`StatusStrip`, from `GET .../live` every 2 seconds: in download mode the pause pill with its lengths and the
  limit; the speed; what is left and free space, or the streams playing; the count of warnings) and, with no tabs, a grid of the Dashboard's widgets (`dashboard/Widget`). Usenet: **Warnings** (only while there are
  any), **Speed** (the last 5 minutes, `SpeedChart`) beside **Article cache** (`StorageFacts`: in memory, and on
  disk with why it is off; in download mode also the working folder), then what it works on, then **Accounts**. Download mode works on the **Queue** (a `dl-table`, a row opens to its detail;
  `?job=<id>` opens it, scrolls to it and lights it once; a download another app added, through the SABnzbd API or the
  WebDAV share, says so there and has **Remove**, `useJobRemove`), **Accounts** (a card for each account in priority order,
  Primary, Fallback 1…, with "Shares load with" at equal priority). On demand: **Streams**, then **Checks** while there are any; no pause
  and no limit. Torrent: **Torrents** only. The **Settings** button opens
  the downloader's settings dialog (`pages/downloader/settings/`, `?settings=general|accounts|downloads|streaming|routing`,
  `&account=<id|new>`; state lives in the address, `useSettingsLink`): a centred `FormSections` dialog whose sections
  each save on their own (`useSettingsForm`: the whole client input with the section's fields; a refusal shows under
  its field). A field that is not for the mode is not shown. Accounts lists the accounts and edits one
  (`AccountEditor`; a save sends the whole list), with a hint when another downloader uses the same host and user
  ("Also used by <name> with <n> connections. Your provider's plan must cover both."). The Save/Cancel of the shown
  section are in the dialog's footer through a portal (`SectionFooter`); sections stay mounted so each keeps its
  edits, and closing with edits asks first. Add client offers the built-in kinds under **NATIVE** (Torrent is
  off with a note while a torrent downloader exists); Next opens `CreateDownloaderModal` (a name, and the primary
  account for Usenet), then the new downloader's page. A Downloads queue row of a built-in client has a Details icon
  link to its page with `?job=`.
- **Downloads settings** (`pages/DownloadSettings.tsx`, `/download/settings`): one settings page without tabs, opened by
  the Settings button of Downloads and by Settings under Downloads in the side rail. `pages/acquisition/DownloadSettingsPanel.tsx`
  is three `SettingsSection`s. **Releases** has four server settings: minimum age, retention, maximum size (0 is no limit)
  and the RSS sync interval (0 is off). **Delay** has the default delay profile (`/admin/delay-profiles`): the protocol as
  one choice (`delayModel.ts`), a delay for Usenet and for torrents, and the two ways to skip it; the score shows only
  while its switch is on. **Playing from Usenet** has the disk space for what plays from Usenet (a size, 0 is off). Each
  row saves at once and shows "Saved" or the refusal.
- **Downloads** (`pages/Download.tsx`, `/download`): the queue, with no tab strip, polled every 10 seconds. A summary
  line (`6 in the queue · 2 downloading · 1 needs you · 9.6 GB left`) is over a `dt-flat` table (`dl-table`, rows of
  `--row-h-dense`, one line each as in sonarr; a cell's hover text has what it cuts): Title (the title, with a film's
  year; the release name is its hover text; a link to the title page when the grab names its
  title row), Episode (`3x12 (60) · the episode's title`, `2x01–10 · 10 episodes`, or `Film`; a link to the title page, on the first episode), Quality (a
  neutral pill), Formats (the custom formats the release matched, each with its score, then its languages), Status (the word in its tone,
  then the sizes and time left, the check's step, or the error, then the percent, over a thin bar while the percent
  is known),
  and the actions: Retry import on a failed import, Pause or Resume where the client can pause, Remove (asks first and
  can add the release to the blocklist). With a pointer at table width the icon buttons show on the hovered row.
  Each list of this page (the queue and the waiting releases), and the Blocklist, starts with 10 rows (`firstRows` of `DataTable`), and
  Show More says how many are left, so the settings under the list stay in reach.
  Below 1320px the rows are cards, the title two lines at most. `?request=` and `?grab=` show those downloads in the same columns plus Grabbed,
  under a chip back to the whole queue. While a release waits before its download, a second table **Waiting releases**
  (`pages/acquisition/HeldReleases.tsx`, `held` of the queue's answer) is under the queue, in the same columns under its
  own summary line. Status says until when, then why ("Waiting until 14:05", "For a better release"), or
  "Trying again at 14:05" with moss's reason after a download that did not start (`heldModel.ts`). Its actions are Download now
  and Remove (asks first, can add the release to the blocklist). **History** (`/download/history`: imported, failed, lost and removed
  downloads, newest first, in the same Title, Episode, Quality and Formats columns, then Result (a pill, then the reason) and
  Grabbed (a short date; the client is its hover text), under a summary line of the loaded rows; "Show older downloads" loads the
  next page), **Blocklist** (`/download/blocklist`: the same one-line rows, newest first: Release (the title as the indexer
  sent it), Reason (why, without the file name), Added, and a Remove icon button; a toolbar over the table has the summary
  line and select mode as on Jobs. Every removal, of one entry or of the selected ones, asks first with one `ConfirmDialog`), **Indexers** (`/download/indexers`) and
  **Clients** (`/download/clients`) are pages of their own, under one tab strip. Clients is one list
  (`pages/acquisition/ClientList.tsx`, `Download clients`) with no headings: kownip's own downloaders first, then the
  other programs, each group by name. Every row has the same shape (a `well`): the name, the engine under it
  ("kownip downloader · Usenet download", "SABnzbd"), then the facts as `card-chip`s (protocol, Priority n, Category,
  host:port, "n path mappings" when there are any, "n accounts" for Usenet). At the right are a state `Pill` and, for a
  built-in downloader, its live facts (speed, queue or streams, connections), then a chevron. The pill is Disabled
  (neutral) when the client is off. A saved password or key that does not open (`secret_problem`) is a warning pill
  ("Can't read password") with what to do under the row. Otherwise a built-in downloader shows its state from
  `GET /admin/downloaders` every 2 seconds (Downloading, Streaming, Idle, Paused, Can't work, with its `error` under
  the row in red); another program shows Enabled, because kownip keeps no connection result for it. An enabled Usenet
  downloader also reads `GET .../live` for warning chips: "n warnings" and "n accounts can't connect". The name is the
  control that opens the client, and it covers the row: a built-in row is a link to its page ("Open <name>"), another
  row opens `ClientModal` ("Edit <name>") and has a Queue icon button. **Add client** (a plain `btn`) is centred under
  the list; with no client, an empty message is above it. On a phone the state and live facts go to a line under the
  name and the button takes the full width.
  When moss knows a release's page on its indexer (`info_url`), the release name in History, the Blocklist and the
  download details is a link to that page, in a new tab. Only the text is the link, not the cell, and a click on it does not
  select the row. On a phone, History and the Blocklist are short rows (`phoneColumns`): a tap opens the details in a
  bottom sheet, which has the links, and for a blocked release the Remove button. A tab's own toolbar keeps its own row on a phone (`AcquisitionDownloads.css`).
  Add and edit open a centred dialog (`IndexerModal`, `ClientModal`; `Drawer variant="modal"`,
  `--modal-w-form` wide) with Delete at the left of the footer and Test, Cancel and Save at the right. The form is
  titled groups (`ModalForm`). The indexer has Connection, Search (an on/off list) and Limits (folded). The client
  dialog has two steps. First, choose Torrent or Usenet. Select an engine under **NATIVE**, **EXTERNAL TORRENT
  ENGINES** or **EXTERNAL USENET ENGINES**. The details show its icon, features, setup requirements and website when
  available. The icon and heading link to the client's homepage. Users install and run external clients themselves.
  The details scroll inside the dialog. Next opens the first settings section. The Engine
  card stays above the section list. Its gear returns to engine selection. The name field uses the engine name
  as its default and placeholder. A custom name stays when the engine changes. Edit opens on the settings.
  The settings list (`FormSections`) selects one section: Connection (Folders for a blackhole), Path mappings
  (not for a blackhole), Downloads or Cleanup. Below 720px of body width, the list becomes a row of tabs. Path
  mappings belong to the client: an inset list like the on/off lists (`acq-paths`), one row a mapping (remote folder →
  local folder, in the monospace font) with a trash icon button, then Remote path, Local path and "Add mapping"
  (Enter in a field adds too). The tab shows how many there are. Save and Test send the list as it is in the form.
  The dialog has a fixed size (880 by 940px, limited by the window), and the body scrolls when needed. A refusal
  opens the section with the field error. A test result shows above the footer buttons. A client's queue opens
  the same kind of dialog.
- A page's other pages are only in the side rail (and the phone selector), not on the title row. Old `?tab=` links
  open the page.

The release rules (Profiles, Formats, Quality) follow Sonarr and Radarr. Profiles and Formats are a `RuleList`
(`components/RuleList.tsx`): a toolbar with the count, the page's buttons (`tools`), the shared `ViewSwitch` (also on the
episode list and the search page) and, for the table, add and the table settings; then cards or a `DataTable`. Cards are
the default, as on Sonarr; each page keeps its own choice (`RULE_PAGE_VIEW`). Both views open the same editor and have
the same actions: buttons on a card, the row menu in the table. With `bulk`, the actions for the selected items, the list
has select mode: a card shows a check mark and the whole card selects. A window too narrow for a table (1320px and
less, so every phone) has only the cards and no switch: the table's rows would be cards too there.

Export and import are the same two centred dialogs on all three pages (`components/RuleTransfer.tsx`; logic in
`ruleFileModel.ts`). Profiles and Formats export one item from its card or row menu, and the selected ones in select mode, in
both views; Quality exports its whole table. Import is a page button.

- `ExportDialog` shows the file as JSON with Copy and Download (`components/FileText.tsx`, which the Dashboard's layouts use too). The file says what it holds and its version. A profile's file
  carries the custom formats it scores.
- `ImportDialog` takes pasted text or a file of kownip, Sonarr, Radarr or the TRaSH Guides. moss reads it
  (`POST /admin/rule-file-readings`) and stores nothing. When Sonarr and Radarr would read the same text differently, the
  dialog asks which app it is from. Then it lists what the file holds, each change and each thing left out with the reason. One
  button stores all of it or nothing (`POST /admin/rule-file-imports`).
  - One custom format opens in `FormatModal`, filled in. It shows the list first only when there is something to say.
  - A format with the name of another one here: use the one here, or add it under a free name. A format that cannot mean
    the same here (`needs_choice`) has no default: pick before you can save.
  - A profile gets a name field, with a free name when its own is taken. An import never changes a profile that is here.
  - Quality shows old → new for each value that changes. A quality that the file does not name keeps its values.
- `PresetsDialog` (`components/RulePresets.tsx`; logic in `rulePresetModel.ts`) adds a ready-made quality profile of the TRaSH
  Guides. It is a button of the Profiles page, and the way to a first profile when there is none. moss has the guide inside it
  and fetches nothing; the footer shows the date and the commit of it. Both steps are one dialog of one width, and only its body scrolls.
  - Step one: Movies or Series, a group of the guide, one preset. One that shows is always picked.
  - Step two is the review of an import: the name, the guide's groups of formats (take one, or unfold it and take single formats;
    of formats that exclude each other only the last one taken stays), each format with its score, and the size limits, which go
    on this profile only. A format with the name of another one here is added under a free name unless a person picks the one
    here. One that came from the guide before and was changed here is used as it is.
  - Save uses the same request as an import. No library uses the profile until a person picks it there.
- A format or a profile that came from a guide says "TRaSH Guides", "changed here" and "a newer version exists" at the end of its
  card's status line and in the From column of the table (`originWords`). Nothing is updated by itself.

- **Profiles**: a grid of `SettingsCard`s (`components/SettingsCard.tsx`), A to Z by name, then a dashed "Add profile"
  card (`AddCard`). A card shows the name, Clone and Export buttons, a status line (a dot, "Upgrades on" or "Upgrades
  off", "Cutoff <quality>") and the allowed qualities as chips. The cutoff chip is filled. A group chip shows `+N`; on
  hover or focus a tip (`TipChip`, `data-material="tip"`) lists its members. A card shows 6 chips, then "Show N more".
  The whole card opens `ProfileModal` (the name button stretches over the card; Clone and the chips sit above it). Clone
  opens the same dialog as a new profile named "<name> - Copy".
  `ProfileModal` (`components/ProfileModal.tsx`) is a wide centred dialog (`Drawer variant="modal"`) with Cancel and Save pinned under
  it, and Delete at the left when you edit. Its form is titled groups (`ModalForm`: General, Format scores, then the
  formats and the qualities) of stacked `FormRow`s (`components/FormRow.tsx`, label above the control), with Upgrades
  allowed as a `ToggleRow`. **Left column:** Name; Upgrades allowed (a
  switch); Upgrade until (a `Select` of the allowed qualities, the cutoff); Minimum format score; Upgrade until format
  score (0: never stop); Minimum format score increment (1 or more); then Custom formats (a table of Custom format and Score,
  one number field for each format, empty: no score; the list re-sorts by score a second after you stop typing).
  **Right column:** Qualities, best first: a bordered row for each
  with a tick box, the name, the members of a group as tags, and at the right a drag handle and a "more" menu. Drag a row by its handle
  to move it (a line shows where it lands); the handle also takes the Up and Down arrow keys. The menu does the same
  without a drag: move up, move down, move out of the group, move into a group (`moveChoices()` and `applyMove()`).
  "Edit groups" swaps the
  tick boxes for group tools (as in Radarr): a single quality gets a "make group" button (`GroupIcon`); a group shows
  its icon, a name field, an Ungroup button, and its qualities as dashed rows with their own handles. Drop a quality on
  the middle of a group to put it in the group; drop it near the top or bottom edge of a group to put it before or after
  the group. A group that becomes empty goes away. "Done editing groups" brings the tick boxes back. The cutoff is
  always an allowed row; refusing the cutoff row moves it to the nearest allowed one. The pointer part is the shared `useHandleDrag`, and the drag logic is in
  `moveTo()` and `moveMember()` in `acquisitionModel.ts`. A plain line from `summary()` in
  `acquisitionModel.ts` sits under the columns. "Edit sizes" (next to "Edit groups"; the two exclude each other) swaps the
  list for one `ProfileSizeRow` per quality, in item order: the name, "Default" or "Custom for this profile", a "Use the
  default sizes" button, the size slider and three number fields. The profile keeps its own limits for a quality only when they
  differ from the global ones (`setSize()`, `clearSize()`); they save with the profile, and a refusal from moss shows under
  the row of the quality it names. Under 1000px the columns stack: settings, qualities, then the scores.
  Deleting asks first and names the profile.
- **Formats**: a grid of `SettingsCard`s, A to Z by name, then an "Add format" card. A card shows the name, Clone and
  Export buttons, a status line (a dot, "N conditions") and a chip for each condition (its name, else its value, from
  `conditionTitle()`; the full sentence from `describe()` is its tooltip). A required condition is green and a negated
  one is red. The card opens `FormatModal` (`components/FormatModal.tsx`), the same kind of dialog. Clone opens it as a new
  format named "<name> - Copy". **Left:** Name, then Conditions as cards: the condition's name (else its value) as the card name,
  chips for the type, the value when a name is set, Negated and Required, a Clone button, then an "Add condition" card. "Add condition" opens a list of types, then
  `ConditionEditor`. The format's own form is two groups (General, with the rename switch; Conditions, with the rule line as its lead). Both views are inside the same dialog, not a second layer: the view replaces the dialog's body
  and footer, a back arrow before its title (or Cancel, or Escape) returns to the format, and focus goes back to the
  card that opened it. The editor has an optional Name (up to 100 characters; it changes no match), the type, the value (text or pattern, where
  look-around and back-references work, a pick, a number or a From/To range, by
  type; a language is a pick from `releaseLanguages.ts`, the original language of the title first), Required and Negated. It changes the format only on Add or Save; Delete shows when you edit. A new format has
  Import at the left of the footer: the same `ImportDialog` as on the page, and the format it reads replaces the name and
  conditions. A rule line says how the conditions combine: conditions of one type are
  alternatives, and every type must hold. A refusal from moss names its condition above the list.
  **Right:** "Try a release": moss parses a release name and says whether the unsaved format matches. With a language condition
  in the format, the original language of the title can be picked for the try. Deleting asks
  first and says the format's score leaves every profile.
- **Quality**: a table in one panel. A header row (Quality and title, Size per minute of runtime, Minimum, Preferred,
  Maximum) sits over one `SizeRow` (`components/SizeRow.tsx`) for each quality, best first, in the same columns, in MB
  per minute. The toolbar has Import, Export and "Reset all". "Reset all" (after a confirm) puts every changed quality back to its default. A line under the
  table says each limit is per minute; a second line says a quality title is what the `{Quality Title}` and
  `{Quality Full}` naming tokens show. Under each quality name is a Title field (the name is its placeholder; it saves
  when focus leaves it; empty goes back to the name). The row's reset icon and "Reset all" change sizes only, never titles. Under each name are the size ranges for a 45-minute episode and a 110-minute film. A slider
  (`SizeSlider`, `components/SizeSlider.tsx`) has three thumbs on one track, 0 to 2000 MB per minute, as on Radarr: Minimum,
  Preferred and Maximum. The track is a curve, as on Radarr: a size sits at its value to the power 1/1.1, and sizes
  round to 0.1. The thumbs keep their order. A Preferred or Maximum thumb at the end of the track means no
  limit. Each thumb takes the arrow keys (one step along the track), Page Up and Down, Home and End. The three number fields show the same values and
  work as before: a drag fills them, and typing moves the thumbs. Under each field a size per hour ("1.8 GB/h", or
  "Unlimited") has a tip with the size at 60, 90 and 120 minutes. A drag saves when you let go; typing saves when focus
  leaves the row. A quiet "Saved" shows; the reset icon is on when the row differs from its default. A wrong value stays
  in its field with the reason, and nothing is sent. The table follows its own width (a container query on
  `.acq-sizes-panel`, not the window): under 1000px the slider moves to its own line under the name and fields, and the
  slider column leaves the header; under 720px the header goes and each field shows its own label.
- **Naming** is a tab of the Library settings view (`/library/settings/naming`; Sonarr and Radarr keep it under Settings → Media Management): the moss file naming settings (`GET` and `PUT /admin/naming`) as one form with a `SaveBar` (its buttons are off until something changes). `components/NamingPanel.tsx`. Four `FormSection`s, each a `Surface` panel of
  `FormRow`s: Characters (Replace illegal characters; Colon replacement, a `Select` with Sonarr's six choices, Custom adds
  a text field), Movies (Standard movie format, Movie folder format), Episodes (standard, daily and anime episode formats,
  Multi-episode style with an example, series, season and specials folder formats) and Release group (the text a bare
  `{Release Group}` shows when a file has none). Format fields are monospace. Under a format, "Example" shows the name it
  makes: 400 ms after the last change the unsaved config goes to `POST /admin/naming/test`. A refusal from the test or from
  Save (`invalid_naming`) shows Sonarr's or Radarr's message under the field it names. A "Tokens" disclosure under a format
  lists the tokens moss accepts for it (`tokens` in the settings); a chip puts `{token}` at the caret. The daily and anime
  formats say they are kept for an import: kownip has no series types yet. Pure logic in `namingModel.ts`.
- The profile list runs best first on screen and worst first on the wire; `acquisitionModel.ts` does the
  reversing and the other pure logic (moves, groups, checks that repeat moss's, size reading, scores as typed).
  `formatModel.ts` holds the same for custom formats (and clone), and `ruleFileModel.ts` for export and import.

## Networking

How people and devices reach the server: `/networking` (`Settings scope="network"`, `NETWORK_AREAS`), an item of its own in
the side rail (`GlobeIcon`). Sections: Public address, HTTPS (`HttpsStatus` and the certificate rows) and Proxy. Later
network features go here. A text elsewhere that needs the public URL links to it with `PUBLIC_URL_LINK`.

## Security

A settings page (`Settings scope="security"`, `SettingsPage` with `SECURITY_AREAS`) next to Users, with one route per
tab: `/security/signin`, `/security/apps` and `/security/keys`; `/security` opens Sign-in. The lead is the page's own
(`security`), or the tab's (`security.apps`, `security.keys`). No Settings button and no gear: the whole page is settings.
On a phone the tabs are a folder. Old addresses keep their query: `/apps` opens Apps, `/apps/keys` Access keys, any other
`/apps/<x>` Apps (`/apps/strm|webdav|mount` open Library settings, Sharing); `/settings/signin` and
`/settings?area=signin` open Sign-in. A link from search to a sign-in setting moves from Settings to the Sign-in tab.

- **Sign-in**: `SignInMethods` first: a switch for Passkeys and one for Passwords, which both write the one sign-in
  methods setting (the last one on is locked; a pill shows when moss reports something else than the switch says), and
  the state of signing in to other apps. Then Sign-in artwork and Sign-in providers (below). The accounts that wait for approval stay on Users (`SignInApprovals`).
- **Apps** and **Access keys**: each one `SettingsSection` (title and intro at the left) with the toolbar and the table at
  the right. On a phone a toolbar in a settings section keeps its own row
  (`.page-head .kow-set-body > .toolbar` in `Toolbar.css`); only a page's own toolbar joins the title row.

### Apps

`apps/app/src/admin/pages/Apps.tsx` (the Apps tab) manages the apps that sign in through moss's OpenID Connect
provider: toolbar (add, then refresh, rotate signing key, table settings), `AppsTable`, and `AppDrawer` for add and edit.

- Off state: when `/api/v1/server` says `oidc_provider: false` (or the list answers 404 resource `oidc`) the tab shows one
  panel that says the public URL must be https or localhost, with a link to the Networking page. No table.
- Drawer form: name, redirect addresses (one per line), sign-out addresses, switches (Public app, Require PKCE, Skip the
  consent screen, Allow plain http), two lifetimes (number and unit, sent as seconds) and allowed roles (none: everyone). A
  public app forces PKCE on. `invalid_client_field` shows under the field `error.details.field` names. Below the form, for an
  edit: Secrets (confidential apps), Claims preview, Setup help, Delete.
- A secret is shown once, in `AppSecret` (a dialog with copy buttons), and only in the state of the opener. Lists show the
  `prefix` only.
- `components/CopyButton` copies a value (icon form for tables, labelled form for panels). Pure logic is in `appsModel.ts`.

### Apps that read the library

Access keys are a tab of Security (`/security/keys`, `AccessKeys.tsx`). The .strm export, WebDAV, Local mount, Jellyfin apps and SABnzbd apps are sections of one tab of the Library settings view, Sharing
(`/library/settings/sharing`, `Sharing.tsx`; `OWN_PANELS` in `Settings.tsx`). The old `/apps/strm`, `/apps/webdav` and
`/apps/mount` links go there. Pure
logic is in `otherAppsModel.ts`.

- Access keys (`AccessKeys.tsx`): a list on `/api/v1/admin/access-keys`. Columns name, user ("Acts as" on a card),
  created, last used ("never") and a revoked pill. Create is a drawer form (name and a user picker from `useUserList`,
  one request); `invalid_name` shows under the name. The secret shows once, in a dialog with a copy button. Revoke goes
  through `ConfirmDialog`; a revoked key stays listed, greyed, with no menu. Revoking also refreshes the export status.
- .strm export (`StrmExport.tsx`), WebDAV (`WebDav.tsx`) and Local mount (`LocalMount.tsx`) are setting rows on the
  Settings layout. The shared rows are in `settingRows.tsx`: `OptionRow`, `TextSetting` (saves on blur or Enter; empty
  resets the setting) and `AccessKeyRow`. The Advanced switch hides nothing on them. `useSettingSaver` PATCHes one
  key at a time; a 400 `invalid_value` with `{key, reason}` shows the reason under the field moss names (`refusedField`,
  with setting names turned into words by `plainReason`).
- The key picker (`AccessKeyRow`) shows keys by name and stores the id. It lists keys that are not revoked and always
  has "No key"; with no usable key it says "No access keys yet". A revoked key that is still set stays in the
  list, marked revoked, with a note to choose another. A link goes to Access keys. The base URL's placeholder is the
  public URL.
- The last run shows the state, when, the message and the counts (written, removed, errors; hidden when the export is
  off), and Rebuild now (202; a 409 shows its reason). Rebuild is off while the export is off.
- WebDAV: the address is the public URL, or this page's origin, plus `/dav/library/`, with a copy button and a break
  chance after each slash. A note warns when the address is not https. While acquisition is on, a note says that an
  administrator's key also opens the Usenet downloads (`content`, and `nzbs`, which takes uploads).
- Local mount: the access key, "Mount the library at" (an absolute path; empty means not mounted), a plain-text setup
  note (no URL yet), and the NFS export (switch with the listener pill, and the port). The API does not say which
  platform the server runs on, so the NFS block shows everywhere and says that only macOS needs it. A refusal for a key
  with no field on the page shows under the folder. The State block shows the mount state (Off, Mounting, Mounted,
  Error, Not supported), since when, the folder, the error or note, and the last error after a recovery.
- Jellyfin apps (`JellyfinApps.tsx`): the switch with the listener pill, and the port. "Connect a Jellyfin app"
  shows the address (the host of the public URL, or of this page, plus the port) with a copy button, a note that the
  apps send the password as plain text, and a note when moss listens only on this computer
  (`KOWNIP_SERVER_HTTP_ADDR` is a loopback address; it cannot be changed on the page). The listener pill
  (`ListenerPill.tsx`) is shared with the NFS export.
- SABnzbd apps (`SabnzbdApps.tsx`, only while acquisition is on): the switch and the categories. "Connect a SABnzbd app"
  lists what Sonarr and Radarr ask for (host, port, SSL, URL base, API key, category; `sabnzbdServer` takes them from the
  public URL, or from this page's origin), says that they need a client that downloads, and warns when the address is not
  https. The page's lead does not name these apps, because it also shows without acquisition.
- Status of the .strm export comes from the schedule list (`useSchedule('export.strm')` in `api/otherApps.ts`). The NFS
  export, the library mount and the Jellyfin listener run no timed work, so they are not schedules: their state is
  `GET /api/v1/admin/services` (`useService('nfs' | 'mount' | 'jellyfin')`). It polls every 10 s, every 2 s while a
  mount is in progress; a saved setting of these refetches it.

## A library's own page

The Library page uses accordion cards. Each card shows a chevron, a library icon, the name,
an item count, and the scan state. Only one card opens at a time.

On a wide screen (above 860px) outside select mode, the card's header has three click targets, each its full height
(`data-zones` on the card, `pages/LibraryCards.tsx`):

- **Chevron strip** (left, 56px; 44px in a card under 600px): the toggle. A click, Enter or Space unfolds or folds the
  details (`aria-expanded`, `aria-controls`).
- **Middle** (icon, name, progress line, count and state): one link to the library's page. The name link's `::after`
  stretches over everything between the strips, so its accessible name stays the library name; the count and state are
  its description (`aria-describedby`). The name underlines while the pointer is over the middle.
- **Menu strip** (right, the same width as the chevron strip): the row menu's trigger. A click anywhere in it opens the menu.

One highlight (`.library-card-hl`, the `--glass-row-hover` pane) moves between them: over the middle it covers the whole
header; over a strip it shrinks and slides to that strip (`clip-path`, `--dur-base`, `--ease-elastic`); it fades out
when the pointer leaves the row. Keyboard focus moves it the same way, and an open menu holds it on the menu strip. Under
reduced motion it swaps without a slide. Each target has its own focus ring, in the shape of its zone. A double-click
does nothing here (Edit library is in the menu).

At 860px and below, and in select mode, the whole header is one target (the toggle's `::after`) and the highlight covers
all of it. In select mode a click selects (below). At 860px and below outside select mode, a click unfolds the details
(from 761 to 860px, where the name is still a link) or opens the bottom sheet (760px and below), a double-click opens Edit
library, and a long press selects. On a wide screen in select mode a double-click also opens Edit library.

While a job runs, the card shows its progress in three places and no extra row (so a running card is as tall as an
idle one). A subtitle under the name gives the counts ("346 of 3,640", then "· 1 failed" in the negative colour; with
no total yet, the scan walk's words). The state pill shows the share ("Detecting segments 10%") with a determinate
ring; with no total it keeps the running icon and no number. A 2px progress line on the header's lower edge is the real
`progressbar` (the card's bottom rim when folded, clipped to its corners; the divider above the details when open);
with no total it is indeterminate (a sweep, no ARIA value). On a phone the pill has no room for the share, so the
subtitle is a third line and ends with it. The state column is wide enough for the longest label and "100%", and a pill
never leaves its cell.

The unfolded details show, top to bottom: the number strip; a "Needs attention" list (never scanned, failed files with
a View files link to the last scan's job page, counts unavailable, titles with no metadata match, files not probed, and
queued or paused jobs; a running job adds no row; the list is not drawn when empty); a read-only facts strip (Folder with
the storage type, Scan schedule with the next planned run, Last scan, Metadata lookup); then the actions Scan library,
Refresh metadata, Open library and Edit library. The schedule and metadata lookup are changed in Edit library, not in the
details. The phone sheet has the same list on its Overview tab, and read-only schedule rows on its Schedule tab.
In select mode, a row click toggles selection, and shift and cmd/ctrl extend it; it does not open the library.

The row menu also has **Rename files** (`components/RenameDialog.tsx`, a `Drawer variant="modal"`). It asks moss for a
rename preview (`POST /admin/libraries/{id}/rename-preview`) and lists each file that would change: a status tag (green
Rename; amber Name taken, Too long, No name or Unsafe path, each with a tip), the path now and the new path in monospace
with the folder faint, and the subtitle and `.nfo` files that move with it. Renames come first. A summary line counts
renames and kept files. A tick box moves files into the folders the naming settings make (a new preview). "Rename N
files" applies the plan; nothing changes before it. On success the dialog closes with a toast. If a file changed or
failed, the dialog stays and lists those files with the reason. A busy library (409) or unwritable folder (403) shows the
reason; an old plan (404) is previewed again.

Open library in the details or row menu goes to the app's library page (`/library/:id`). Dashboard
and job-page library links go there too. The old `/admin/libraries/:id` address redirects there.
Use `AppLink` and `libraryPath` from `router.tsx` for these links.

## Job pages

`apps/app/src/admin/pages/JobPage.tsx` (route `/jobs/:id`) is the page for one job, replacing the old `JobDrawer`
side drawer. Opening a job from the Jobs page (a click on a row, Enter, or the row menu's "Open job")
navigates here.

- Shape: a `Crumb` (`components/Crumb.tsx`, the way back from any page that lies under another) to Jobs above the `h1`
  (the job's kind · library), in the title row's `title-stack`; where the room left of a centred page is wide enough it
  stands there, level with the title. Then `Panel`/`Surface`
  sections — quiet surfaces, never glass — for the details, the running progress, the result and the
  log.
- The header shows the job state, duration and actions. A queued job can show “Run now”. A running
  job has a “Cancel job” action. An unknown job ID shows a link back to Jobs.
- Active jobs show the current phase, progress bar when available, and task counts. Finished jobs show
  scan or metadata results and the task counts. Warnings, failed tasks and files, and tasks waiting
  for a retry appear below the summary.
- Job details stay visible beside the summary on desktop and below it on narrow screens. The details
  include the library link, root path, priority, creator, timestamps and job ID.
- Running now lists the active tasks for this job. “Task log” selects one task's stream.
  “Show job task logs” returns to the job-wide stream.
- Active jobs open on the live task log and can switch to the saved job log. Finished jobs show the
  saved log. The saved log includes severity, timestamps, structured fields and a note when old
  lines have been dropped. Per-task lines are available in the live stream.
- The cards and the log are the `data` surface, as on Activity. The log's whole look is in `components/LiveLog.css`: a page
  sets only its height.
- A task's page (`pages/TaskPage.tsx`, `/tasks/:id`) has the file's name as its title and the path under it. Its kind and its job are in words.

The **Activity** page (`pages/activity/Activity.tsx`, `/jobs/activity`; `/queue` goes there) says what kownip works on.
Its cards are the Insights `Card` (the `data` surface), in this order:

- One sentence of state in place of a lead ("3 tasks running, 46 waiting. One kind of work is on hold.").
- **Running now**: a row per job, or per task without a job: what it does and on what, then its progress, or its time when
  the job has one task. The head has "3 of 4 at once" and a `Meter`. With nothing running, the card says when work starts.
- **By kind of work**: moss's `work`, every kind always, with its colour, running and limit, waiting and state. A kind on
  hold says why and until when. The state is an icon and words, never a colour alone. Under 600px the column heads are
  for screen readers only, the figures name their units, and the state has its own line.
- **Finished in the last 24 hours**: a `ColumnChart` per hour, stacked by kind, failures marked over the column. It reads
  the job history: tasks, in the hour their job ended. "3 failed" opens Jobs at `?show=failed`. So a job counts in the hour it ended, and a task without a job (the first check of a download) is not in it.
- **Up next**: the next five tasks with "Asked for", "Automatic" or "When idle" (`PRIORITY_LABEL`). With nothing
  waiting it shows the next timers.
- **Downloads** (acquisition only): downloading and what is left, waiting to import, needs attention; a link to the queue.
- **Live log**, folded. The stream opens with it.

`WORK_COLOR` (`activityModel.ts`) gives each kind one chart hue, used in its row, the chart and the running rows. No
page prints a code of moss (`segments.extract`): the words of every job and task kind are in `pages/taskWords.ts`, used
by Activity, a job's Running now and the live log. A new kind of task gets a line there. The names of the kinds of work
are moss's (`crates/jobs/src/tasks/lanes.rs`). Tests: `pages/activity/Activity.test.tsx`.

The Jobs page shows the running jobs, the Activity card and the jobs table, nothing else. Its other pages are Activity and **Scheduled**
(`pages/ScheduledJobs.tsx`, `/jobs/scheduled`): the Jobs title, its lead (`jobs.scheduled`) and the timers kownip runs
by itself, as a flat list with column names (what, how often, last and next run, and a Run now icon button for a timer
that makes a job, with a link to the job). On a phone a row is three short lines (name, how often, times) with the button beside them. How
often is in words for every form moss sends ("Every day" for `24h0m0s`, "Every day at 3:00 AM", "Manual only";
`describeSchedule` in `scheduleModel.ts`). Where moss names the setting that holds a schedule (`setting` on the
schedule), or the schedule is a library's own scan, the interval is a button (its words and a pencil). It opens a centred
"Change schedule" dialog (`ScheduledJobsEdit.tsx`, with `ScheduleInput`) that saves the same setting as the settings
page, or the library's own `scan_schedule`; a database snapshot has no "Manual only" choice, a library scan has. After
the save the list is read again, so the row shows the new interval and next run. A refusal closes the dialog and shows on
the row. The RSS sync's setting is a number of minutes, so its dialog (`RssIntervalModal.tsx`) has a number field and
shows a refusal under it. A schedule with no setting (missing and cutoff searches, download queue refresh, log purge, request retries) is
plain text. It is not a settings page: no tab strip. On a phone Jobs, Activity and Scheduled are line tabs (`SectionNav`) and the gear opens Jobs
settings. A job's page (`/jobs/<id>`) sits below Jobs; Back goes to Jobs.

The Jobs page pairs a running-jobs card (`pages/RunningJobs.tsx`) with the Activity card
(`pages/ActivityCard.tsx`): the sentence of state, the meter of tasks at once, and each kind of work on hold with its
reason. The whole card opens the Activity page.

The row menu for a finished job can show “Re-run job” (`useRerunJob`). Scans and metadata jobs
run against the original library when it still exists. Reindex jobs run against the search index.

Select mode is the shared one (`SelectTools`), as on Libraries and the Blocklist.

## Users

`apps/app/src/admin/pages/Users.tsx` is a table page: title row, toolbar, `DataTable`. It answers one question,
who can sign in and what can they see, and states one finding in the toolbar's lead line: moss denies by
default, so a new user sees nothing until allowed at least one library ("6 users · 2 admins · 1 sees nothing yet").
The same people carry a warning "No access" pill (`.pill.warn`, in `ListPage.css`).

- **Toolbar:** add (+), then filter (All, Admins, Disabled, No access) and table settings. There is no select
  mode: no bulk action is defined yet, and a select mode with nothing to do is noise. Add it with the first one.
- **Columns:** User (display name over `@username` in mono; "You" marks the signed-in row), Access (Admin, up
  to two library names then +n, or No access), Status (a Disabled pill, nothing when active), Last seen,
  Created (a date), then the pinned row menu. Disabled rows stay but read as switched off (muted name).
- **Opening a user:** a click on a row, and Open in the row menu, go to the user's page (below). The row menu also has
  Reset password (`ResetPasswordDialog`), Make or Remove admin, Disable or Enable. Disabling asks first and names the
  consequence; so does removing your own admin access. Enabling and making someone admin do not ask.
- **Add user (`AddUserModal.tsx`):** a centred dialog (`Drawer variant="modal"`) with `FormSections`: Account and
  Library access. It only adds; a user is edited on their page, which opens after the add. moss's refusals
  (`username_taken`, `invalid_user`) show beside the field via `refusalFor` in `usersModel.ts`.
- **Accounts waiting for approval** (`SignInApprovals.tsx`): a provider set to "Wait for approval" makes a locked
  account at a first outside sign-in. A panel above the table lists them, oldest first, with Approve and Refuse.
  Refuse deletes the account (it was never used) after a confirm. The panel is absent when nobody waits. The Users
  item in the side rail shows the count as a badge (`badge: 'approvals'`, the same query: asked once, and every 30 s only while the server info lists a provider).
- **Phone:** the shared card layout, four lines: name and menu, username, last seen, access and status.
  Created leaves the card and stays in table settings.
- **Data:** real admin routes (`/api/v1/admin/users`, whose `AdminUser` payload already carries `library_ids`,
  and `PUT /api/v1/admin/users/{id}/libraries`). Create and update save the user record and update library access.
  "Last seen" shows a dash until the server reports it (`MOSS-REQUESTS.md` item 15).

### One user (`/users/<id>`)

`pages/user/UserPage.tsx`, modelled on the Silo media server's account page. The header (`UserHeader.tsx`) says who the
account is: the picture, name, Admin and Active or Disabled pills, then username, email, joined, last active and ways to
sign in, with Reset password and a `⋯` menu (Create sign-in link, Disable or Enable). Under it `LineTabs`, kept in
`?tab=` (Overview has no parameter). `userPath(id, tab)` in `userTabs.ts` makes the address; every link to a user uses it.

- The page is an `.ins-page` (the Insights size container and `--admin-page-w`) and its cards are Insights' `Card`: a
  content surface, never glass. Only the menu, the dialogs and the shell are glass.
- **Overview:** five figures (streams, transcodes, libraries, requests, watched in the last 30 days), Recently watched,
  Access and Details. **Activity:** the watch history with a range, the devices in it, and every address
  (`GET /admin/users/{id}/addresses`). **Sign-in:** password, sign-in link, passkeys, linked accounts.
- **Access & limits:** Profile, Permissions and Libraries are a form each, with their own draft; Discard and Save show
  while the draft differs, and Save sends only what changed. The tab stays mounted once opened, so a look at another
  tab loses no edit.
- **Preferences** is read-only (`GET /admin/users/{id}/preferences`; `preferencesModel.ts` puts each saved field in
  words). moss never sends the user's recent searches.
- **Downloads** is what the user asked kownip to download: four figures (requests, with the declined and cancelled
  count; waiting for approval; in progress, with how many download; added), then a table of every request of the user
  (`GET /requests?all=true&user_id=`), the newest change first, with `PageSizeMenu`. Columns: the title (a link to its
  page when a library holds it), what was asked (`requestScope`), the stage pill with moss's last reason, asked, last
  change (`rowDate`), and View job / View downloads. With no request, one line says so; with acquisition off, the tab
  says requests are off and asks moss for nothing.
- **Profiles** says that kownip does not have profiles, and so does the Limits card. Do not draw a control for a
  feature that does not exist.

## Errors on any page

An address that names no page shows "There is no such page." with a link to Home (`NotFoundPage.tsx`; the portal has its own,
`admin/pages/NotFound.tsx`). Home is only `/`.

- A page that cannot load shows `ErrorPanel` (`@kow/shared`) with the react-query `error`, a title such as
  "Couldn't load the jobs", and `onRetry`. It shows moss's message (or "Can't reach the server" for a network
  failure, or "The server did not answer in time" after the request timeout), Retry and Details. An admin also
  sees the code and the request id. `retryLabel` and `message` change the button label and the shown text.
- A render error does not leave a blank page. `ErrorBoundary` (`@kow/shared`) wraps the app and the routes, and
  shows `CrashPanel`: "This screen stopped working" with Reload and Details. The route boundary clears when the
  route changes. A page needs no boundary of its own.
- A failed action shows `useErrorToast()(err, "Couldn't save …")`: a toast with a "Details" button. The toast
  stays while the pointer or focus is on it. Every toast is at the top (under the header, or the phone's Back button) and has an X that
  closes it, also a sticky one.
- Work that is still running (a search job) shows `toast(text, { sticky: true })`: the toast stays until the next
  toast replaces it, so the result toast must always follow.
- Details opens `ErrorDialog`: code, status, request id (click to copy), time, "View report" (a preview with
  Copy and Download; an admin's report adds the server log for the request) and "Send to admin" ("Save as
  issue" for an admin). Send is off when the error has no request id.
- Branch on `error.code`, never on the message. `describeError` turns any thrown value into the title and text.

## Segments

`apps/app/src/admin/pages/Segments*.tsx` are the **Segments** tab of the Library settings view
(`/library/settings/segments`) and the pages under it (`series/:id`, `items/:id`, `files/:id`). They show and fix the intro, recap and credits times the player's
skip buttons use. moss resolves the times; this page only shows them and sends hand edits.

- **Tab:** the detection switch and timing, each library's mode and daily budget, a search for a series, movie or
  episode, the series that have their own rule, and the community sources with the data licence line moss sends in
  `ServerInfo.attributions`. Old `/segments` links go to the same place here.
- **Series:** the scheduled-detection rule (As the library, Always, Never), "Detect now", and per season a
  bar per episode with a block per segment, chips per kind, and "Detect season".
- **File:** a panel per kind with the spans in use, the source and how sure it is, and "What each source
  found". Edit opens a modal (bottom drawer on a phone); saving locks the kind. Lock keeps the current times.
  Reset drops the hand edit and the lock. "Resolve again" asks moss to choose again; locked kinds stay.
- **Colours:** fixed status hues per kind, never `--accent` (it follows the theme). Preview is hollow.
- **Header actions:** text buttons on a title row go in `.kow-page-actions` (shared `PageHeader.css`): at the right
  on a wide screen, on their own line under the title on a phone. Icon controls stay on the title line.

## Issues

`apps/app/src/admin/pages/Issues.tsx` (route `/requests/issues`) lists the errors people sent to the admin. It is a
table page: title row, toolbar (filter Open, Resolved, All; table settings), `DataTable`.

- **Place:** with acquisition on, Issues is a page of Requests: listed under Requests in the side rail (`REQUEST_VIEWS`)
  and in the phone's line tabs under the title (with the Requests gear), not an item of its own. With acquisition off there
  is no Requests, and Issues is its own side rail item (Diagnostics) at the same address (`acquisition: false` in
  `systemNav.ts`), as people report problems with titles then too. The old `/issues…` links open `/requests/issues…`
  with their query.
- **Badge:** the open count, asked for every minute and on each page change. It sits on the Issues sub item (a count at
  its end, `.lib-sub-badge`); while Requests is folded, the Requests item shows the waiting requests and the open
  issues as one summed count (the side rail has one badge for each item), and its label names both ("2 waiting, 3 open
  issues"). Without acquisition it is on the Issues item. The badge is the only notification.
- **Columns:** Status (Open is a warning pill), Error (the title over the code in mono), Sent by, Sent, and
  Request id (hidden by default), then the row menu (Open issue, Resolve or Reopen, Delete).
- **Modal (`IssueModal.tsx`):** a centred `Drawer variant="modal"` of a fixed height, and a bottom sheet on a phone. The
  facts in a row with "Open Title", "View in Logs" (filtered by the request id) and "Open Job", the sender's note in a
  well, then the stored report: `LineTabs` with one tab for each part of it (`issueReport.ts`), and Copy and Download of
  the whole report at the end of the bar. The report is a snapshot: it stays after the log rows are purged. Resolve or
  Reopen in the footer; Delete asks first.

## Logs

`apps/app/src/admin/pages/Logs.tsx` (route `/logs`) is the server log, as Sonarr and Radarr show theirs.

- A status panel: disk use of the cap, how long each kind of line is kept, the last clean-up, rows not
  stored. While debug logging is on, a banner says until when and has Stop.
- `SettingsTabs` (`?tab=files`): **Log** and **Files**.
- **Log:** the toolbar filter (level, time range) and table settings; a find row (text, request id, job).
  The filters live in the query (`?request_id=`, `?job=`, `?level=`, `?since=`, `?q=`), so an issue or a job
  links here filtered. A text search without a range looks at the last 24 hours (moss needs a window). The
  table shows time, level, the message over its fields, and the request id; a row opens a drawer with the
  whole row and "Show this request". Pages are newest first with Previous and Next (cursor pages).
- **Files:** `moss.log` and its rotated files, with View (the last 1000 lines) and Download.
- Retention and debug logging are settings: Settings has a **Logs** tab for the `KOWNIP_LOGS_*` keys, and
  Developer, Diagnostics has "Debug logging" (1 hour, 24 hours, Stop).
- The job and task pages have "Download job report" and "View in Logs" (`components/JobReportActions`).

## Pre-app screens (Login, Setup, Admins only)

Screens shown before there is a signed-in person are not pages in the recipe above: no header, side rail, toolbar
or title row. `AuthCard` (`components/AuthCard.tsx`) draws them as a split screen over the `Backdrop`:

- Left column: the kownip tile (`KownipMark` in a 76px `--radius-card` surface tile), a display title
  (`--font-display`, `--fs-display`), one lead line, then the form (max 400px, centred text, fields aligned to the
  start). An optional `footer` sits at the bottom of the column: one quiet `.auth-link` button or a hint line.
- Right, from 960px: `SigninArt`, a picture panel inset `--inset-art` from the window, `--radius-art`, sticky at full
  height. It shows the forest photo (`assets/signin/forest.webp`, CC BY 3.0, credit in that folder's README) or, with the
  Sign-in artwork setting on backdrops, 3 to 5 library backdrops in strips slanted 10 degrees off vertical, fading in
  one after another as they load. A backdrop that fails puts the forest back. Below 960px there is no panel.

Fields are `AuthField` (a `TextInput` under a visible label, with an optional hint line); the one error is a single
`role="alert"` line; the action is a full-width `.btn.primary`.

Login follows moss's `signin.methods` (`GET /api/v1/server`): with passkeys and passwords it shows a chooser (passkey
button, password button), and the password form has "Other ways to sign in" in the footer to go back. Passwords only:
the form at once. Passkeys only: the passkey button and "No passkey? Ask your admin for a sign-in link." Passkeys only
in a browser with no passkeys: a message and no button. The title is "Sign in to <server name>"; with no name it ends in the logo's "kownip." (`KownipName`). Passkey
autofill runs on the password form only. Outside sign-in providers (`signin.providers`) add one "Sign in with <label>"
button each, in a group under the other ways to sign in, after a hairline (`.auth-providers`). A passkey-only server
in a browser with no passkeys still shows them. A refused outside sign-in (`?signin_error=`) is the page's one error
line. The behaviour contract (gate, `next`, 401 handling) is in `AUTH.md`.

## Dashboard

`apps/app/src/admin/pages/Dashboard.tsx` (route `/dashboard`) is a grid of widgets that each person chooses, sizes and
arranges. Under the page header is an optional "Needs attention" band, then the grid, then the licence lines
(`Attributions`). The band and the licence lines are not widgets, so nobody can remove them. The page is a size container
(`.dash-page`, at most `--admin-page-w`, centred), so the grid follows the page width.

- **Grid** (`Dashboard.css`, `.dash-grid`): equal cells, each row `--widget-row` high; 2 columns, 4 from 720px, 6 from 1400px.
  The layout is an ordered list of widget and size, with no columns in it. `grid-auto-flow: dense` packs it: a small
  widget goes back up into a free place.
- **Sizes** are cells, columns by rows: `small` 1 × 1, `medium` 2 × 1, `tall` 1 × 2, `large` 2 × 2, `extra-large` 3 × 2 and
  `wide`, a full row (1 or 2 high; on two columns it is higher). On two columns 3 × 2 is the same as 2 × 2. A larger size shows
  more: 1 × 1 is one figure (`Figure`), the others add the chart or the list. A widget has only the sizes that look right for it;
  many have one or two. `spanOf` in `layout.ts` and the spans in `Dashboard.css` say the same thing: change both.
- **One figure, one widget** (`Figures.tsx`): the 12 figures of the server are 1 × 1 widgets, each with its own loading, error and
  "could not be read". Two that need the same answer share one query. Active streams and Egress now draw the last 24 hours only
  while a chart on the page has read them anyway.
- A widget fills its cell (`data-cell`); its height never follows its content. A list shows whole rows only, and the head
  links to the page with all of them. `useCutRows.ts` makes the hidden rows `inert`. A cell is a size container
  (`widget`): a low or narrow one leaves out the range picker, the figures in the head or the second lines. Five ranked
  entries or five two-line rows fit a Large cell; keep that when you change the padding. In a one-row cell Now playing scrolls
  sideways instead of cutting, so every stream can be reached.
- **One registry** (`pages/dashboard/catalog.ts`): name, gallery text, group, icon, sizes, start size, range, and whether it needs
  acquisition. `bodies.tsx` draws each one. A new widget is an entry in both; the compiler asks for both. A widget is
  mounted, and reads its data, only while it is on the page. The pure rules (first layout, packing, moves) are in `layout.ts`.
- **Edit mode** (`WidgetGrid.tsx`): **Edit** in the header, or press and hold a widget on a touch screen; the same press then
  holds the widget. The content steps back (a veil over it, once) and is `inert`. Each widget has a grip (drag, or the arrow
  keys, Home and End), a size button (a drawing of its cells; its menu has the sizes), a "..." menu (Range, Move earlier, Move
  later) and Remove. The corner is dragged to a size, with the measure on it. A widget with one size has no corner and no size
  button. The widgets wiggle a little (`useWiggle.ts`, `MOTION.md`); their buttons stay still. A sticky bar has **Add widget**
  (Add on a phone), a "..." menu (Share this layout, Use a shared layout, Reset to default), **Cancel** and **Done**, in one row. The bar and the controls of a widget use the solid fill of the `menu` role, because they lie
  over text. The changes are a copy until Done. Each change is said in a live region; after Remove the focus goes to the next widget.
- **Sharing a layout** (`LayoutTransfer.tsx`, `layoutFile.ts`) needs no server: a small JSON text with `kownip`, `version` and the
  id, size and range of each widget, and nothing about the person, the server or the libraries. Copy or download it. To use one,
  paste it or choose the file. The text is not trusted: it is at most 64 kB and 60 widgets, a widget this version does not know is left
  out, and a size that a widget does not have becomes the nearest one. The dialog says what changed, without repeating the text, and
  shows a drawing. **Use this layout** puts it into edit mode, so nothing is saved until Done and Cancel brings the old one back.
- **Moving** (`useWidgetDrag.ts`) is as on a phone's home screen. The held widget follows the pointer; its cell stays in the grid
  as the place it would land in. After it rests over a place for `PAUSE_MS`, the others make room on the `travel` spring
  (`MOTION.md`), the near ones first. `makeRoom` (`layout.ts`) chooses the order: the widget lands as near as it can to where it
  is held, and pushes as few others as it can. It counts from the page as it was when the widget was taken, so the way of the
  pointer does not matter, and the order on screen has a small lead, so a pointer on a border does not make it flicker. Escape puts
  the widget back. A new size is laid out at once and uncovered, so its text is never stretched. The portal is zoomed in a very
  wide window: distances of the pointer are divided by that zoom. A widget body is drawn again only for its own data or size.
- **Leaving with changes** (`LeaveGuard`, shared; a dialog does it itself, see Forms, and so does the `SaveBar` of a page's form): a page renders it only while there are changes that are not saved. Two at once ask one question. It asks
  "Discard your changes?" for links, shortcuts and the Back button; a reload or a closed tab gets the browser's own question. It
  needs the Navigation API: Firefox before 147 and Safari before 26.2 leave without the question.
- **Add widget** (`Gallery.tsx`) is one dialog with two steps, a centred modal and a bottom sheet on a phone. First the widgets in
  groups, with a search; the figures are short rows. Then the sizes of the chosen one (`SizeCarousel.tsx`): one to a page, swiped,
  dragged, or moved with the arrow keys, the buttons or the dots, with one **Add widget** button. A preview is the widget itself with
  the data that the browser already has (`Preview.tsx`; it never asks the server), or a drawn sketch. Back and Escape return
  to the card. After Add the dialog closes, and the new widget scrolls into view and has the focus. Only a widget with a range can
  be added twice.
- **Saved** per user on the server: `dashboard` in the preference `admin-portal` (`portalPrefs.ts`), a list of
  `{ id, size, option? }`, at most 60. Nothing is saved until the person changes something. A range picked in a widget is
  saved at once. A widget this version does not know, or one that needs acquisition while it is off, is not shown and stays
  in the list. When two tabs edit, the last Done wins. Cards pinned before (`kow.admin.dashboard.pins` in the browser)
  show at the end, and the first save moves them into the layout. An older layout changes in the same way (`layoutOf`): At a glance and
  Server health become their figures in their place, and a size that a widget no longer has reads as the nearest one. The server
  checks only the form of the names, so a new widget or size needs no change there. One layout follows the person to every
  device, so a phone starts with the same widgets.
- Header: `PageHeader` "Dashboard", "Updated <age>" (hidden on a phone), **Refresh** (reads everything on the page
  again), **Edit** and **Scan all libraries**.
- **Needs attention** (`AttentionBand`, over the grid, only with problems): one row per problem, linking to where it is
  fixed, with a Failed or Check pill. Rows come from `attentionOf` (failed jobs and scan files, unprobed and unmatched
  items, unreadable roots, providers that the chosen metadata server uses and that have no key (to the Metadata tab of the Library settings), an unhealthy database, each section moss could not build).
- A widget (`Widget`) is a `data` surface. Its head has a small bold title with the range in it ("Playback
  activity · last 24 h"); at the right the figures, a link to its page and the range picker (`PresetGroup`). Where the
  picker shows, the range is in the title for a screen reader only, and the figures need a cell wider than 640px. Its body
  loads by itself (`QueryBody`): flat bars, then the chart, or an error with Retry in that widget only. A chart with two or more colours
  has a line of keys over it (`ChartKeys`), because a `compact` chart keeps its legend for screen readers.
- The widgets (S 1 × 1, M 2 × 1, T 1 × 2, L 2 × 2, XL 3 × 2, W full row; the size in bold is the one it starts with; * is on the
  first layout, in this order: the 12 figures, Now playing, Playback activity, Egress, Top titles, Most active people, Libraries,
  Users, Recent activity):

| Widget | Sizes | Source |
| --- | --- | --- |
| Active streams*, Egress now*, People* (last 24 h), Problems* | **S** | dashboard `streams`; metrics (newest sample); insights people; `attentionOf` |
| Total movies*, Total shows*, Storage*, Data disk free* | **S** | dashboard `library_counts`, `resources` |
| Uptime*, Database*, Metadata providers*, Version* | **S** | dashboard `server`, `health`, `metadata_providers` |
| Activity: what runs and waits, tasks finished per hour by kind of work; 2 × 2 adds the kinds at work | S M **L** | `GET /admin/queue` (`activity/activityModel.ts`) |
| Scheduled: the next runs | S **M** L | `GET /admin/schedules` |
| Errors in the log, last 24 h | S **M** L | `GET /admin/logs` |
| Open issues | **S** M T L | issues summary (S), issues |
| Requests waiting (acquisition only) | **S** M L | requests, state `pending` |
| Downloads (acquisition only) | S **M** L | the download queue |
| Now playing* | M L **W** | dashboard `streams` |
| Playback activity*, 1h / 24h / 7d / 30d, not transcoded against transcoded | M **L** XL W | 1h, 24h: `GET /admin/metrics` (`streams`, `transcodes`, peak per minute or hour); 7d, 30d: insights playback (`direct_plays`, `direct_stream_plays`, `transcode_plays` per day: three series, Direct stream added). The live 1h and 24h charts stay two series: the metrics sample has no direct-stream count |
| Egress*, 1h / 24h / 7d / 30d, a line in Mbps; total and peak in the head | M **L** XL W | 1h, 24h: metrics `net.out_bytes_per_s`; 7d, 30d: insights bandwidth (`peak_bytes_per_s` per day; summary for the head) |
| Top titles*, 7d / 30d / 90d / 1y / All | M T **L** | insights titles (movies and shows merged by plays, top 5) |
| Most active people*, same ranges | M T **L** | insights people (top 5 by watch time) |
| Libraries* | **L** XL | dashboard `libraries`, `library_counts` |
| Users* | S **L** | `GET /admin/users` |
| Recent activity*: recently watched and recent jobs | L XL **W** | dashboard `watching`, `jobs` |
| Viewing time, from Insights | **L** XL W | insights playback, last 30 days |
| Plays by content rating, by genre, from Insights | M T **L** | insights library, last 30 days |
| Time to first play, Plays by release decade, Coverage, from Insights | **L** | insights library, last 30 days |
| Person and title links (Now playing, Recently watched) | | `components/PersonTitleLinks.tsx`: the picture and the name each link to `/users/<id>`, the title to its page in the app (an episode: its show at that episode, hero folded); a deleted user (name = id) or a title with no known show is plain text |

- A widget from Insights (`dashboard/Cards.tsx`) draws the same body as its card (`insights/cardBodies.tsx`) over the Insights
  default range (30 days, the browser's time zone). The pin button of the card adds and removes it.
- Health has no database latency (moss does not report it).
- States: a skeleton of the person's own grid before the first answer (`role="status"`); one `ErrorPanel` with Retry if the dashboard fails; a
  failed widget shows its own error while the rest stays; with no widgets, a line that says how to add one.
- Page CSS: `Dashboard.css`. The rows and charts come from the Insights page's styles (`Insights.css`,
  `components/charts/`). A downloader's page uses `Widget` outside a cell: there it is as high as its content.

## Insights

`apps/app/src/admin/pages/insights/Insights.tsx` (route `/insights`, after Dashboard in the side rail and the phone's
More list) shows what people watched and how the server delivered it over a range, modelled on the Silo media
server's admin Insights page. moss records one playback history row per session and a daily record of peaks; the
`InsightsRange` schema in `api/openapi.yaml` defines a play, watch time and completion. The hooks are in
`admin/api/queries/insights.ts` (`GET /api/v1/admin/insights/<tab>`).

It is a page of data, not a settings page: no `SettingsTabs`, no `SettingsSection`, no `.kow-set-page`. The layout
follows Silo's Insights page. The page (`.ins-page`) caps at `--admin-page-w` and is a size container, so its grids
follow the page's width.

- Header: `PageHeader` "Insights" with the `insights` lead. At the right: **Reset** (`.btn.ghost`, only while a filter
  differs from its default; it clears the range, its days, the time zone, the library and the user, and keeps the tab;
  not shown on Live) and **Refresh** (outlined `.btn`; it says "Refreshing…" and turns its arrow while it reads again;
  on Live it reads the sessions and the metrics again). A **Play history** button opens the Playback page. The
  buttons of this header and of Playback's are one component, `ViewActions` in `InsightsFilterBar.tsx`.
- Header on a phone: one row of icon buttons (`.icon-btn`, the `control` material) at the right of the title, in this
  order: the range, **Filters**, **Refresh**, then the page's own (**Play history** here, the settings button on
  Playback). The range is the calendar and a short form (`rangeShort`): 24h, 7d, 30d, 90d, 1y, All, and for a Custom
  range its number of days (12d; from 1,000 days the years, 3y). Its name still says the range and the time zone in
  full. The number of filters set is on the corner of the Filters button and in its name ("Filters, 2 set"). Reset is in
  the Filters sheet (**Reset range and filters**), so the row fits beside the title at 360px. Refresh turns its arrow
  and is named "Refreshing…" while it reads again.
- Tabs: `LineTabs` (`components/LineTabs.tsx`), real `tab` and `tabpanel` roles: **Live** (first, the default),
  **Playback**, **Titles**, **Library**, **People**, **Devices**, **Bandwidth**, **Problems**. On a narrow page the bar
  scrolls sideways. `?tab=` with no value, or no `tab`, opens Live; the other tabs keep their ids (`?tab=playback`).
- Range (not shown on Live: live data has no range): a **range menu** in the header (`RangeMenu` in
  `InsightsFilterBar.tsx`, a shared `Menu` on an outlined `.btn` with `CalendarIcon`, the range in words and a chevron;
  its name says the range and the time zone). Rows: Last 24 hours, Last 7 days, Last 30 days (default), Last 90 days,
  Last 12 months, All time, Custom range…; then a **Time zone** group (This browser (zone), UTC, the zone in use, Other
  time zone…). The footer gives the dates in words ("Nov 15, 2026 to now, New York time"). Last 24 hours starts 23 hours
  before the current whole hour and the charts use hour buckets. Custom range and Other time zone show `RangeDetails`
  under the header at the right: the First day and Last day fields, and the full **Time zone** `Select` (UTC, common
  zones, then every zone the browser lists). A range starts at midnight in that zone, so the request stays the same all
  day. A Custom range ends at the end of its last day; while that day has not ended, `to` is left out and moss ends the
  range now.
- Filters: on the tab line (`.ins-tabline`: the tabs at the left, the filters pushed right, one hairline under both;
  the filters go to a second line when the row is full). **Library** and **User** (`ScopeFilters`, `Select`), and on
  Devices, Bandwidth and Problems **Minimum sessions** (Any, At least 2, 5, 10, 25). On a phone the filters move to a
  bottom `Drawer` titled "Filters", which the header's Filters button opens.
- Under the tab line, one quiet muted line (`.ins-note`, no box) says since when kownip records playback.
- The address holds the view: `?tab=titles&range=custom&from=2026-11-01&to=2026-11-30&tz=UTC&library=…&user=…&sort=watch`. The People tab also keeps `q` and `page`; its `sort` is one of `watch`, `plays`, `last_seen`, `name`.
  A value at its default is left out; `tz` is left out while it is the browser's zone.
- Each tab: first a row of figures (`Kpis`, shared `Tile`s; a region named "Overview", with a line under it that says
  what the figures count): four go two across, and four across from 960px; three share the row from 560px. Then cards
  (`Card`: a `Surface` panel and a region named by its title; title and description at the top left, the card's
  toggles at the top right, the chart or list under them). Two lists in one card each go in a `CardPart`, with a small
  heading. A table (`ins-table`) at 1320px or less is a list of cards: the first cell on its own line, then each value
  under its name. `Pair` puts two cards side by side from 960px:
  - Live (`LiveTab.tsx`, `liveModel.ts`, hooks in `api/queries/liveActivity.ts`): the open sessions from
    `GET /api/v1/admin/streams`, read every 5 seconds while the tab is open (the event stream has no kind for sessions,
    so it polls), and the 24 hour metrics from `GET /api/v1/admin/metrics` (5 minute buckets, every 30 seconds).
    Figures: Send speed (the listed sessions' rates added up), Streams, Not transcoding, Transcoding, Idle (five across
    from 960px). **Open sessions** is a `DataTable` in the session-table cells (see Playback): User (with the
    initials disc), Title (show or movie with its year over the episode), Playback (over its reason), Client, Bitrate (an
    Idle pill while idle), Started, Last request; the Title takes the width the others leave; it becomes cards on a
    narrow page) with a search box (user, title or client) and a Group toggle (No
    grouping, By user, By title; each group is its own table under a heading, all sharing the one sort, which the
    table takes as the `sort` and `onSortChange` props). A click or Enter on a row opens a `Drawer` (side; bottom sheet
    on a phone): session, source video and audio, output, protocol and packager, times and id. If the session closes
    while the drawer is open, the drawer keeps its last details and says so. Under the table: Send speed and Open
    streams over the last 24 hours. The name of a delivery is moss's `play_method` in every place (this tab, the history,
    the Dashboard): a stream that converts only the audio is Direct stream, and "transcoding" means that the video is re-encoded.
  - Playback: Plays over time (Measure and Split toggles; By method splits into Direct play, Direct stream and Transcode, in `--chart-1`, `--chart-3`, `--chart-2`; By type in `--chart-4`, `--chart-5`); Viewing time (plays by hour of the day and by day of the
    week, side by side, from `by_hour` and `by_weekday`, which moss cuts in the chosen time zone); When people watch | Peak streams
    (View toggle: Lines is streams and transcodes, Stacked is the streams that are not transcoded plus transcodes as columns, Total is one
    line); Active people.
  - Titles: the "Rank the lists by" toggle at the right; Movies | Shows; Libraries | Often left unfinished.
  - Library: Coverage; Plays by genre | Titles added; Time to first play | Plays by content rating (`first_play`,
    `ratings`: lists of name and count; the five `first_play` names are shown as "Within 1 day" to "Not played in this
    range" with their share of the titles added); Plays by release decade (`decades`, oldest first); Newest unplayed.
  - People: People, a `DataTable` (Person, Plays, Watch time, Not transcoded, Finished, Watched most, Last seen) with a name
    search and a pager of 25. moss does all three: `q`, `sort` (`watch`, `plays`, `last_seen`, `name`), `limit` and `offset`,
    and `total` counts the matches. Only Person, Plays, Watch time and Last seen sort (the table shows moss's order and does
    not reorder rows: `sortedByServer`); each order has one direction (names A to Z, the rest most first). The search waits
    300 ms after the last key. The address keeps `q`, `sort` and `page` (1-based) and drops them when the tab changes;
    `peopleModel.ts` maps columns, orders and pages to the call.
- **Pin to dashboard**: a card with a twin on the Dashboard (`Card`'s `pin` prop) has a small icon button at the top right
  of its head: a toggle named "Pin <card> to the dashboard" with `aria-pressed`, lit in the accent colour while pinned.
  The cards that can be pinned are the ones in `PIN_CARDS` (`insights/pins.ts`): Viewing time, Time to first play, Plays by
  content rating, Plays by release decade, Plays by genre and Coverage. A pin adds the card's widget at the end of the
  Dashboard's layout, which follows the person. A new pinnable card needs an entry there, a body in `cardBodies.tsx`, and a
  widget in `dashboard/catalog.ts` and `dashboard/bodies.tsx`.
  - Devices (`DevicesTab.tsx`): four figures (Sessions, Direct play, Direct stream, Transcode, each a share of the
    sessions); **Play method by client** (a `MiniTable`, the direct-play matrix: a row per client, a column per
    method, and the share that did not transcode); Clients | Client versions (`client_versions`: "Safari 18.2"); Transcode
    reasons; Resolution | Video codec. Every list says its method split ("1 direct play · 3 direct stream · 2
    transcode").
  - Bandwidth (`BandwidthTab.tsx`): Per day (Measure toggle); Video encoder (hardware or software encoder, and the
    encoder name) | Tone mapping (tone mapped or not, among the transcodes); Subtitle burn-ins (how subtitles reached
    the player, and the formats burned in) | Delivered resolution (what the transcodes sent); Audio (sent as it is or
    converted) | Remote and local players (sessions and bytes); Data per person. moss does not record which sessions
    are downloads, so there is no playback-versus-downloads split.
  - Problems (`ProblemsTab.tsx`): four figures (Issues reported, Open issues, Failed starts, Refused starts); Over
    time; How sessions ended (`end_reasons`, in words: "No request for 5 minutes") | Why streams transcoded. The words of every reason are in
    `deliveryModel.ts`; its test fails for a code of the spec without words;
    **Refused starts** (a Group by toggle: Reason, Client, Person; a `MiniTable` of the groups, then the 10 newest
    refusals; the toggle sends `group_by`); **Player reports** (reports received, reports that never showed a picture,
    the median time to the first picture, stalls; the error codes; the 10 newest reports); Issues by code; Recent
    issues (with "All issues"); Recent failed starts.
  - **Minimum sessions** (`?min=5`): a menu next to Library and User on Devices, Bandwidth and Problems only (Any
    number, At least 2, 5, 10, 25). It sends `min_sessions`, which leaves out of the lists the rows with fewer
    sessions (a client, a version, a resolution, a codec, a reason, a person); the figures at the top still count
    every session. Reset clears it. The other tabs have no such menu.
  Lists of rows use `Rows` (`components/Rows.tsx`) inside the card.
- One file per tab (`PlaybackTab.tsx` …); shared parts (figures row, card, pair, list row, history notes, the error
  panel with Retry, the skeleton) are in `InsightsParts.tsx`; formats, ranges, days, zones and the tab list in
  `insightsModel.ts`.
- Recorded history: with `history_since` null a tab says nothing has been recorded yet; when the range starts earlier it says
  when history starts, and history charts drop the buckets before it. Peaks and bandwidth days are UTC days and the
  page says so (moss keeps the daily record in UTC).
- States: a skeleton per tab on first load (the figures row, a card, two cards); a new range keeps the old figures,
  dimmed, until the answer comes; each tab has its own error panel.
- Phone: the actions are icon buttons beside the title, the filters are in a sheet,
  the tab bar scrolls, and every card is full width.

### Playback (the play history) and the detail sheets

**Playback** (`pages/insights/History.tsx`, route `/playback`; lead `history`) is the play history. Like Jobs and
Library, it keeps its settings behind a **Settings** button on the title row (`SettingsToggle`; the gear on a phone). The
settings view is `/playback/settings/<tab>` (`playback`, `transcoding`). In the side rail, Playback unfolds to list
**Settings** and its tabs while you are on it (`PlaybackSettingsNav`, as `LibrarySettingsNav`). The old `/history` and
`/playback?area=<tab>` links redirect there. The page is laid out as Silo's History page: one row per playback session that started in the
range, newest first, from `GET /api/v1/admin/insights/history`. A session is not a play (see the spec): Watch time and
Completion are the session's own.

- Header like Insights: **Reset** (only while a filter differs from its default), the range menu, **Refresh** and
  **Settings**; on a phone the same row of icon buttons. There is no link to Insights: it is in the side rail and the
  phone's Server Settings list. Under the header, `RangeDetails` and the `ScopeFilters` (**Library**, **User**), plus **Method** (Direct play, Direct stream, Transcode: `play_method`), **Result** (Sent media, Never sent media: `failed_start`) and
  **Client** (the clients of the Devices figures). All of them are in the address (`?range=…&user=…&library=…&tz=…
  &method=direct_stream&result=failed&client=Apple%20TV&title_kind=movie&title_id=…`). `useInsightsView` reads the shared
  part; Insights and Playback both use it. A title narrowing (from a sheet's "Play history") shows a note with
  **Show every title**.
- The table (`DataTable` with `fit`, no column sort: moss sorts by start; the columns are `historyColumns` in
  `SessionCells.tsx`, which a user's Watch history uses too, without Person). Each cell is a main line and a muted line
  under it:
  - Person (150px): the initials on a small disc, then the name, a link to the user's page.
  - Title (the width the others leave, at least 240px): the show or movie with its year (opens its sheet); an episode's
    code and name under it, a link to the episode on its show's page in the app (`/title/<show>?episode=<episode>`).
  - Started (120px): the day (Today, Yesterday, or the date) over the time, in the page's time zone; the hover text
    has the whole start and the last request.
  - Watched (170px): the watch time over "in a 1 h 28 min session" (start to end, or to the last request when the
    session did not close).
  - Method (170px): Direct play, Direct stream or Transcode, over the reason in words (`transcodeReasonText` in
    `deliveryModel.ts`, which Live uses too: "Codec not supported").
  - Client (180px): the brand mark, the browser or app, over the rest of the name and the version
    ("Safari" over "kownip Web · 0.0.0"; another name over "Version 1.4"; `clientLines`).
  - Completion (190px): a `Pill` (Finished, Not finished, or Watching now while the session is open), over why the
    session closed.
  Column widths and visibility are kept per browser. On a narrow page the table becomes cards, as on People.
- The session tables (this one, a user's Watch history and Live's Open sessions; class `ins-sessions`) share their cells
  (`SessionCells.tsx`: `Lines`, `PersonCell`, `PlayedCell`, `ClientCell`). While they are tables, every row has the flat
  table's one height (60px), every header and cell is left-aligned and centred in the row, the main line is `--fs-sm`
  (weight 500) and the second line `--fs-xs` muted, as in the Download tables, and times and durations use tabular
  digits. No line wraps: a line that is too long ends in "…", and its hover text has it whole. With `fit`, the sized
  columns give up width down to their minimums before the table scrolls. The client's mark comes from
  `clientBrand` (`clientBrand.ts`): moss records only the name and version the player sends, so the brand comes from
  words in the name ("kownip Web (Safari)", "Infuse-Direct", "Jellyfin Android"); a name with no brand that has a mark
  gets the generic screen (`SeriesIcon`).
- Paging is by cursor: **Previous** and **Next** with "Page n". moss gives no total, so there is no "of m". A new filter
  starts again at page 1. The API has no search parameter, so there is no search box.

**Title and person sheets** (`TitleSheet.tsx`, `PersonSheet.tsx`, mounted by `DetailHost` in `InsightsDetail.tsx`) open
over Insights and Playback: a side `Drawer` on a wide page, a bottom sheet on a phone. The address says which is open:
`?title=movie:<id>`, `?title=series:<id>` or `?person=<id>`; a link pushes a history entry, so Back closes the sheet.
`TitleLink` (and, on People, a click on a row) opens a sheet wherever `DetailHost` is mounted; on the Dashboard, which
has none, `TitleLink` still goes to the title's page in the app (`detailContext.tsx`). The sheets use the page's range,
time zone and Library filter. The title sheet also uses the User filter (and says so); the person sheet does not,
because it names the person.

- Title sheet: Plays (with the direct-play share), Viewers, Watch time, Finished; Plays over time (Plays or Watch time
  toggle, `DetailParts.tsx`); Who watched (people, each opening their sheet, with how far they got and the last episode
  of a show); for a show, Episodes played. Buttons: **Title page**, **Play history** (Playback, same
  range, narrowed to the title).
- Person sheet: Plays (sessions and titles), Watch time, Finished, Not transcoded; Plays over time; Watched most (titles,
  each opening its sheet); Clients used. Buttons: **Play history** (Playback, narrowed to the person); a "Watching now" pill.
- Both use `TabBody`, so they show the skeleton, the error panel with Retry and the history notes. The figures row
  goes two across at every width (the sheet is outside the page's size container).

### Charts

`apps/app/src/admin/components/charts/` holds the admin's charts: `ColumnChart` (columns, stacked when given two
series or more), `LineChart`, `Heatmap` (the 7 × 24 hour-of-week grid), `BarList` (a ranked list) and `Meter` (a part of a
whole, such as tasks against their limit; for work that has an end use `ProgressBar`). Use these for a new chart; do not add
a chart library, and do not draw a chart in a page. They draw in SVG or CSS and share `ChartFrame`: a named `figure`, a
legend for two series or more, a plot that takes the focus and moves its pick with the arrow keys (read out through a live
line), a tooltip, and "Show the numbers", a scrolling table of every value.

- **Surface:** a chart or a figure sits on the `data` surface (`<Surface variant="data">`; the shared `Tile` has it).
- **Colour:** one series, or a total, is `accent`. Kinds of things take `CHART_COLOR` (`chartColors.ts`), so direct play,
  direct stream, transcode, movies and shows have the same colour on every page. Add a meaning there, not in a page.
  Good and bad are never a series colour. Text never takes a chart colour; put a `ChartKey` beside it.
- **Failed work:** `failed` on a column draws a diamond over it, and adds "Failed" to the legend, the tooltip and the table.
  It is no part of the column's height or total.
- **No record:** a category whose figures are unknown has `values: null`. It keeps its place on the axis: a line breaks there,
  a column is not drawn, and the tooltip, the live line and the table say "No record". A recorded 0 is still drawn and read
  as 0. The charts of the daily record get their days from `everyUtcDay` (`insightsModel.ts`), because moss sends no entry
  for a day on which the server never ran.
- **Axis:** pass `ticks` for a unit that is not decimal, so its labels are round: `byteTicks` (bytes), `durationTicks` (hours).
- **Many columns:** when a column has less than 4px, the columns touch (a day in 5 minute steps), so no stripes show.
- **Ranked list:** under 36rem the bar is under the name; from there the name, the bar and the figure share a line. The
  unfilled part of a bar shows only when `max` is given (a share of a whole).
- **Small box** (`compact`, on every part): the chart fills the height of its box (from about 100px), with fewer axis labels
  and no "Show the numbers"; the legend and the table are there for screen readers only, so say in the widget's title what is
  split, or give the widget the normal size. The box must have a height.

## Jobs wording

A job is never shown with generic text ("No result yet", a bare dash, "Removed library" for a job that has no
library). `apps/app/src/admin/pages/jobsModel.ts` holds the words, and the Jobs table, the job page and the
Dashboard all use it:

- Title: `KIND_WORD · jobTarget`. The target is moss's `subject` (a title, a request, a detect-now target), the
  library, or for a kind without either what it works on (`KIND_TARGET`: "Enabled indexers", "Usenet streams").
- `jobState`: a job that finished with failed tasks is "Partly failed", never "Succeeded". The filter "Failed or partly failed"
  (`?show=failed`) has it too, and `jobResult` adds "2 tasks failed", so the counts of Activity can be found on Jobs.
- `resultSummary`: every kind's `result` in words ("12 files checked · 9 with segments · 21 segments found").
- `jobDescription`: progress while it runs, the error when it failed, the result, else `KIND_ABOUT` (what this kind
  of job does), prefixed "Nothing to do." when it finished without a result.
- A new job kind needs an entry in `KIND_WORD`, `KIND_ABOUT` and (when its key is not a library) `KIND_TARGET`,
  and its result a case in `resultSummary`. If moss does not report what a job did, add that to moss.

## Side rail, tab bars and the chosen item

A bar of items is the side rail, the phone tab bar, the top nav of Home, `Tabs`, `LineTabs`, `Segmented` or `Swatches`.
They all show the chosen item in the same way:

- **Each item has its own glass.** It is a `::before` under the icon and label (`isolation: isolate` on the item,
  `z-index: -1` on the glass). In `Tabs` it is the tab's own background, in `LineTabs` a line under the tab, in
  `Swatches` a ring. Nothing measures the items, and no glass moves from one item to another. The exception is a `Segmented`
  with icons (the list and table switch): one glass jumps between its items (MOTION.md).
- **Two slide:** the line of `LineTabs` and the open tab of a phone folder (`FolderTabs`) go to the new choice on the `travel`
  spring (MOTION.md). At rest the line is still the tab's own, placed by CSS; only the slide measures. It also slides when the
  tab opens another page that draws the bar again (`SectionNav`). There the bar stays on the screen
  (`useArrival`) and only the rest of the page fades in. Under reduced motion they are in their place at once.
- **The state decides, in CSS.** `aria-current="page"` (links), `aria-selected` (tabs) or `:checked` (radios) sets the
  opacity of the glass to 1; the others have 0. Do not keep a second "chosen" state in a script.
- **After a click** the new glass fades in and the old one fades out (`--dur-base`, `--ease-soft`; a ring at
  `--dur-fast`). It is the same under reduced motion. On the first load the glass is just there.
- **A bar that the next page draws again** (the top nav, the phone tab bar) has no old glass to fade from.
  `useArrival(bar, item)` (`apps/app/src/useArrival.ts`) says that it took the place of one with another chosen item; put
  the answer on the bar as `data-arrived`, and the glass fades in there (`glass-in`, `Shell.css`).
- A drag along a bar does nothing: it selects no text and drags no link.
- **One lit item in the side rail.** While the list under a destination shows and has the current page in it, the
  destination keeps only its colour, and the page in the list has the glass. When the list folds or the side rail is narrow,
  the destination has the glass. The rule is in `Shell.css`.
- **One lit item in the top nav.** While the search is open its button has the glass, not the current page's.
- A bar that scrolls (a low side rail, the library tree, `LineTabs`, `Chips`) brings the chosen item into view.

**The side rail.** On a wide screen the glass of the current page is as wide as its link, so it follows the side
rail as it widens. The side rail is wide by default and does not react to the pointer. The
icon-only double-chevron toggle at the bottom collapses it to icons and expands it again: the chevrons point
left while it is wide and turn half a turn to point right when it is narrow, and hovering it names the action: "Collapse" fades in beside the icon while the side rail is wide, an "Expand sidebar"
tooltip shows while it is narrow (persisted as `kow.rail`). While it is narrow, hovering or focusing an item shows its name in one
fixed tip beside the list (`RailTip.tsx`, `data-rail-tip` on the item), because the rail and its scrolling list clip what leaves them.

## Reuse, do not rebuild

- Menus: `Menu`. The row menu on a multi-selection offers only what applies to every
  selected row, with the selection count as its heading.
- Tooltips: `Tip` inside an `icon-btn`.
- A panel beside a button in a box that cuts what leaves it: `Popover` with `anchor="float"` and a `label`
  (`apps/app/src/home/Popover.tsx`). It is a dialog that takes the focus and stays inside the window.
- Icons: `packages/shared/src/icons/`, one file per icon re-exported from its `index.ts`, drawn in the shared
  `Icon` frame (20px viewBox, stroke 1.5, round caps and joins, no fill); pill state shapes use
  `Shape`. Add a new icon there; a new icon next to the select-all or scan icons should
  look like it was drawn by the same hand (same corner radius, same weight).
- Pills, progress, rows, tiles: the components in `components/`.
- Loading bars: `SkeletonBar` (`components/Skeleton.tsx`, styled by `Skeleton.css`). A page's loading
  state keeps its real layout and puts one `SkeletonBar` per value or line; it does not add its own grey bar.
- Waiting with no end to show: the shared `Spinner`, beside words that say what is awaited. One indicator for one wait:
  the Add library wizard's folder check shows it in the line over the folders, and its Next button only waits.
- Quality profile editor, custom format editor, editor row, size row and settings card: `ProfileModal`, `ProfileSizeRow`, `FormatModal`, `FormRow`, `SizeRow`, `SettingsCard` (`components/`), used by Acquisition.
- Form page sections: `FormSection` (`components/FormSection.tsx`), a title and a short line beside the content; the
  settings pages draw the same layout with the shared `SettingsSection`.
- Dialog forms: `ModalForm` (`components/ModalForm.tsx`; put `className="mform"` on the form). `FormGroup` is a
  fieldset with its title as the legend, a hairline between groups, an optional `lead` line, `fold` to hide settings
  most people leave alone, and a grid of `columns` (2 by default) that drops to one column when the group is under
  480px wide (a container query). `Field` puts the label above the control and ties the hint and error to it
  (`aria-describedby`, `aria-invalid`); `wide` spans every column. `ToggleList` and `ToggleRow` are on/off settings as one
  inset list (`Switch` with its `hint`). A `textarea` in a `Field` gets the field box; `data-mono` sets it in the monospace font (a PEM certificate). `FactList` and `FactRow` show values that cannot change in the dialog (a kind or
  root path fixed at creation) as the same inset list, a `dl` with the name before each value. Use them in place of a
  read-only input. `path` sets a file path in the monospace font, and it wraps only after a slash. `FormNotice` is a status line (positive, negative, warning); in the footer it
  takes a row above the buttons. `FormBack` is the way back from an editor inside a section to its list. The space in a
  dialog with sections is the layout's own: 8px from a title to its line, 24px between fields, 40px between groups; a
  section adds no margin. A `FormRow` with `stacked` (label above) fits in a group and gets the same field box;
  `wide` spans every column.
- Forms with sections on a phone: the dialog is a bottom sheet (`variant={phone ? 'bottom' : 'modal'}`) and `FormSections` is a folder
  (`FolderTabs`) with one tab per section, marked when a field in it is wrong. Edit library, Add user, the download client, the rule presets and
  the downloader settings have it. Their Cancel is `DrawerCancel`, so the sheet slides out.
- A form that holds changes asks "Discard your changes?" before it closes. Give its `Drawer` or `Preview` `unsaved={changed && !save.isPending}`,
  with `changed` from `useChanged(values)` (a change that is taken back is no change), and use `DrawerCancel` for Cancel. The X, Cancel,
  Escape, the backdrop, a drag down, a link and a reload then all ask; an untouched form closes at once. The buttons go in `footer`,
  never in the scrolling body.
- Back closes the top layer first: a dialog, a sheet or a panel, then the page. `ModalLayer` does it for all of them
  (`shared/src/shell/layerHistory.ts`): each open layer has a history entry with the address of its page. Give `addressed` to a
  `Drawer` that a link opens by its address (`?title=` in Insights), because it has an entry already. For a layer that is not
  a `ModalLayer`, call `useLayerEntry`. A menu or popover calls `useMenuEntry`: on a phone and on a touch screen (`TOUCH_QUERY`)
  Back closes it first. With a mouse it has no entry and Back leaves the page: each entry would delete the pages that Forward
  leads to, and a press outside or Escape closes a menu there. Go back with `navigate(-1)`, never with `history.back()`: the router steps over the
  layers' entries. Read `pageIndex()`, not `history.state.idx`.
- Drawers and confirmations: `Drawer` (`variant="modal"` makes it a wide centred dialog; `description` is a line under the `h1` title; `footer` pins buttons under the body; `back` puts a back arrow before the title in place of the close button). Admin forms use the centred dialog, not the side drawer, on the Requests, Downloads and Libraries (Edit library) pages, The Edit library dialog (`LibraryEditModal.tsx`) is a `FormSections` form like silo's: General (name, scan schedule), Folders (kind and root folder, read-only), Metadata and Sharing. Each tab has an icon, and Folders shows its count; a name or schedule error opens General. `ConfirmDialog` (page- or drawer-level; `tone="danger"` for a destructive confirm).
- Changes that need a recent sign-in: moss answers 403 `recent_sign_in_required` and writes nothing. In admin, make
  the mutation with `useGuardedMutation` (`admin/api/recentSignIn.tsx`), not `useMutation`. It shows the shared
  `ConfirmItsYou` dialog, and after a confirm it sends the same request once more. If the person cancels, the mutation
  goes back to idle and no callback runs, so the form keeps its values. Users, sign-in links, access keys, settings,
  apps and their secrets, sign-in providers, approving and refusing a waiting account, and an admin unlink use it.
- **Dates and times:** only `admin/dates.ts` writes them (eslint refuses another formatter): in the time zone of the browser, with
  the 12 or 24-hour clock of its language. `when` near now ("Today 8:20 PM"), `momentText` for the whole moment, `dateText` for a day.
  Insights gives its chosen zone. The download tables keep Sonarr's order (`rowDate`), with the same clock.
- **Sizes and speeds:** `formatBytes` (`apps/app/src/bytes.ts`), in units of 1024 as the settings and moss, in every app page.
- **Forms of a page:** `SaveBar` (`components/`) has Discard, Save, the refusal and the question on leaving.
- **Names:** a text that people read says kownip, never moss or vod.
- A list page's root takes `list-page`; its shared rules (states, banner, drawer facts and
  stats, pills, progress cells) live in `components/ListPage.css`, so a new page imports
  nothing from `Libraries.css`.
- Pages of a table that moss cuts (Jobs, Logs) are in the address: `usePageParams` keeps `?page=` and `?size=`, so Back, a reload and a
  shared link show the same rows. `useLastPage` goes to the last page when the asked one is past it.
- Tables: pass `className="dt-flat"` to `DataTable` for the flat table with hairline rows and
  the card list at 1320px and below; page-specific cell rules go in the page's own CSS.
- Phone table: for a long list that people scan (the download History and Blocklist), pass `phoneColumns` to `DataTable`.
  On a phone the table then stays a table, not cards: a short header that sorts and 56px rows of two lines (`PhoneCell`)
  with the date at the right. The whole row is the tap target (`onRowOpen` with `plainClickOpens`) and opens the details,
  which hold what the row leaves out: the links, the other facts and the row's actions.
- Phone rows: `DataTable` takes `onRowLongPress` (press and hold reports a row), `selecting` (the page is
  in select mode) and `plainClickOpens` (a click opens the row at any width unless select mode is on,
  when it toggles). Select mode is page state, entered by a long press or the toolbar's select-mode
  button and left by the close/× control or Escape, so deselecting the last row does not leave it.
  Library cards stack their count and state below the name and path on a phone. The
  `ToolGroup float` selection actions sit above the bottom navigation.
- Browse (`apps/app/src/libraries/`): `AppShell` is the client frame (Back to app, Search, Browse with its
  library tree in `ShellItem.sub`, wide side rail only). A fold is `FoldToggle`, a state word is `Pill`, a row of
  recent titles is `PosterStrip` (use `focusable` for keyboard navigation), and `PosterArt` is the shared
  tile frame also used by Home. A per-browser setting (view, folds, pins) is `useStored`.
- Badges on posters (`apps/app/src/badges/`): a card that draws a movie or a series from a list of moss gives `PosterBadges` the title's
  `badges` and `content_rating`, last in the poster's frame, and puts `BadgeNames` in its link or button after the title
  (`badges` and `badgeNames` of a `PosterItem`). The user chooses which badges, their order, corner and look
  (`BADGE_SETTINGS`). The star rating has a switch of its own for Discover and for Home: give `place`. There is no badge on a wide card (Continue watching), on an online search hit, or on an admin list.
  - A poster has two lines of badges at most, sized by its own width (`@container`). What does not fit is not drawn, so the
    order is what matters. The badges are flat: no blur and no shadow, because a library draws hundreds of them.
  - The bottom right corner is not offered: the ⋯ menu is there. A new thing on a poster goes to a free place and moves the badges in
    `badges.css`.
  - moss says the facts (`TitleBadges` in `api/openapi.yaml`, rules in `crates/catalog/src/badges.rs`). A saved change of what the user
    watched calls
    `watchChanged` (`changed.ts`), which makes the lists with posters old. A mark as watched calls `markedWatched`, which also
    loads the lists on show again.
- A one-time tip on an element: `Spotlight` (`components/Spotlight.tsx`). It takes a stable `target` finder, a title and a
  body, and calls `onClose` (`mark` also gives the target the keyboard-focus outline). On a
  phone it scrolls the page so the card does not lie over the target, and gives a short page more room until it closes. Keep the "seen" flag in the caller (see `home/SlashTip.tsx`).
- Hooks: `useRowSelection` (click, shift range, prune on filter), `useNow` (a ticking clock).

## Tokens, not values

Colours, radii, font sizes, glass recipes and the control height come from
`packages/shared/src/tokens/kow.css` and the material roles in `MATERIALS.md`. No raw hex colours, no new radii, no
new font sizes, and no fill or blur of your own: name a material role and let the recipe paint it.
If a page needs a value that is not a token, add the token and document it in `TOKENS.md`.

## Behaviour that must match

- Phone (≤860px): the table becomes cards (or, with `phoneColumns`, short rows at 760px and below), the toolbar's tools join the title row, tooltips
  and dividers are gone, every label stays in the accessible name.
- Wide (≥1321px): columns can outgrow the table, which scrolls sideways inside itself.
- Menus open in a portal and flip upward near the bottom edge.
- Keyboard: toolbar buttons, menus (arrows, Home, End, Escape) and rows all work.
- Every icon-only control has an accessible name.

## What Play starts, and what the next episode keeps

- **Play goes on.** A Play that gives no `startMs` starts at the place that moss has saved, and moss decides what counts as
  partly watched. A series card plays the next episode to watch, at its own saved place. The title page has "Play from
  beginning" next to Play while there is a saved place (a film's, or that of the series' next episode): an icon button on a wide
  page, "From start" in the phone's icon row. Only it and the step to another episode in the player give 0. In a Watch Party the host's Play sends the place to the room.
- **A replay keeps the watched mark.** moss has the one rule for every client: only Set Unwatched takes the mark away. While a
  watched title is played again its progress has `replay`, and it counts as partly watched (Resume, From start, the bar). It is in
  Continue watching from 5% on (or the resume minimum of the settings). The episode to watch next stays where it was.
- **Continue watching has the next episode too.** moss lists one card per title, and a card with `position_ms` 0 is an episode that
  was not started: the card says "Next episode" and has no bar, and the hero says Play, not Resume (`playVerb`).
- **Remove from Continue watching** takes the whole title off (`useRemoveFromContinue`) and keeps every place and watched mark; the
  toast has Undo, and playing the title brings it back. It is in the ⋯ menu of the card and of the title's page.
- **A series opens on the season that Play goes on in** (`SeasonList`): the season in the address, else that of the episode in
  Continue watching, else of the next one to watch, else the first season with a file. Only a series with no file opens on
  its first season. When the season in the address has no file, Play still starts the episode to go on with.
- **No Play has a reason.** A film without a file, and a series with no episode to play, say so where Play is (`.td-noplay`).
  Continue watching leaves out what has no file, and the saved place stays.
- **The next episode keeps the subtitles and the speed** (`player/keep.ts`), by Up Next, the buttons and the keys. The
  subtitles go along by language and kind (forced or not, then for people who cannot hear, title, format), never by track
  number. "Off" stays off. An episode without such a track uses the usual choice, and the one after it gets the wish again.
  Only what the viewer chose goes along: a pick in the player, or a pick saved for that episode. It lives in the player's
  session and in its address (`keep=`), not in the preferences. Another Play starts with its own defaults at normal speed. In
  a room the subtitles go along and the speed is always normal.

**The address of the player.** `t` is the place, and stays current while the film plays (`replaceAddress` in `shell/layerHistory.ts`
also reaches the page's entry under an open dialog). A place past the end starts at the saved place, else at the start. A player
opened by its address has no name until moss has said what it is. No layer over the player (the error, a prompt) may take the
clicks of Back or Close.

## The calendar

`#/calendar` (`apps/app/src/calendar/`) shows when the series a person follows air. `model.ts` has the data and the rules: a
`Day` is a plain `YYYY-MM-DD` with no time zone (never parse an `air_date` with `new Date(text)`), a `Release` is what one series
airs in one season on one day, and `VIEWS` says for each view its range, its step and its title. Pages read it; they add no date
arithmetic of their own.

- **Wide**: one header row (`‹ Today ›`, the period, `Month | Week | List`, Add shows, the menu). The view is in `kow.calendar.view`.
  The month fills the window and shows the releases that fit in a day; `+n more` opens the day (`Popover` with
  `anchor="float"`). From a 1500px body (a container query) Up next stands beside the month and the week.
- **Phone**: a small month with up to three dots a day, and under it the releases from the picked day on. A swipe turns the month.
- **State of a release**: no mark (not in the library), a ring (some episodes), a dot (all), a check (watched). What is over is dimmed.
- **Add shows** (`AddShowsDialog`): a series goes in or out with one press, at once (`useSetInCalendar` puts it back if moss
  refuses). The title page has the same action (`useSeriesCalendar`).
- **No series library** for the account: no Add shows. With no library at all the page is `HomeEmpty`; with movie
  libraries only it says why, in the words of the title's page (`noLibraryText`).
- **Accent**: today, and the chosen view. Nothing else on the page takes it.
- **Off** (Preferences, Calendar): `useCalendarEnabled` hides the header button, the phone tab, the `g c` key with its help line,
  and the title page's action. `CalendarGate` then shows at `#/calendar` how to turn it on.

## My Requests

`#/requests` (`apps/app/src/requests/`) lists what the signed-in person asked for. It shows only their own requests, for an
administrator too (never `all=true`): the portal's Requests page has everybody's. It sits in the frame of the library pages.

- **Ways in**: My Requests in the account menu (in the portal too) and in the app's side rail. In both it is after Browse (Library in
  the rail, below its libraries), in the same group. On a phone it is on More. It has no item in the top bar or the tab bar, and no
  key of its own. The rail's first frame goes by what the server said last (`ACQUISITION_SEEN`), so the item does not come in late.
- **Two lists**: In progress (waiting, searched, downloading), then Finished (added, declined, cancelled), each with the newest change
  first. `model.ts` makes the rows. The open requests of a title are joined as on its page; finished seasons are joined only
  when they were asked for together and ended for one reason.
- **Words**: the state is that of the title's page (`requestGroups` in `search/requests.ts`), so a state has one name. Under it: what
  the last search found and when the next one is, or the server's reason, unchanged.
- **A row** opens the title's page. Cancel (waiting or searched) asks first and takes every
  season of the row. Request again (declined or cancelled, with no later request in its place) opens the Request dialog.
- **Live**: the event stream makes the list old when a request, what others asked for (`asked`) or a library changes. The page does not poll.
- **Without acquisition** there is no way in, and the route opens Home.

## Discover

`#/discover` (`discover/DiscoverPage.tsx`): one band of tiles (`Band.tsx`) for each row that moss makes. For You has what the
person likes to watch and then what is popular on streaming services. Movies and Shows have a band for each genre, and Anime and
Cartoons are genres of both.

- **Genre first:** the first button under the tabs is a menu of all genres with a search. A chosen genre shows only itself, in every
  view, with rows such as Most Popular, Highest Rated and Hidden Gems. Anime and Cartoons have a row for each genre inside them. The
  button names such an inner genre ("Adventure Anime"), and the menu marks Anime. The language menu has a search too when it is long.
- **Studios:** between the rows of a genre are up to six rows of a studio (or, for live-action shows, mostly a network), and others the
  next day. The name opens the titles of that studio only (`&studio=mappa`). The Studio menu beside Genre is there when a genre is
  chosen: All Studios leads back to the whole genre. Another genre keeps the studio when it has the same studios (`sameStudios`). The
  table of studios is on moss (`crates/search/src/discover/studio.rs`); `studioName` in `topics.ts` has the names before moss answers,
  and `topics.test.ts` compares the two.
- **The order** is made by moss (`order.rs`): eight of the first ten titles of a row and six of the next ten are from its better rated
  part, in a random order that changes each day. Service rows are in order of popularity. The web app does not sort them again, except
  to choose who gets a large tile.
- **The name of a row** is a link to its genre or studio (`topic` of the row) and keeps the language and years. It opens at the top of the
  page (`state.fromTop`, which `routeScroll.tsx` reads), and Back returns to where the person was. Service rows and the rows of a
  chosen genre have no page of their own.
- **More Filters** opens the years and the language. It is open at the start when one is set, and says how many are set while it
  is closed.
- **The address** has the topic (`?type=shows&genre=noir&language=fr`). `topics.ts` reads it, and turns an address or a pin of an
  older kownip into the same topic (`series`, `films`, `anime`, `cartoons`).
- **Pin** makes a tab of a topic (the `discover` preference on moss). Movies and Shows are tabs already and cannot be pinned.
- **Two views** (`ViewSwitch`, saved with the account as `view` of the `discover` preference): Bands is the default, and Shelves has a
  line for each row that scrolls sideways. Both draw a title with `Tile.tsx`. An older kownip had a third view, Wall: who chose it
  gets Bands, and the next save removes the old value.
- **A shelf has no scroll bar** (`SideScroll.tsx`, also for the rows of a title's details). A mouse that cannot scroll sideways gets a
  button at each end that has more, while it is over the shelf. The keyboard reaches the same buttons.
- **Width:** on an ultrawide window the page takes 90% of the room beside the rail (`wide="most"` of the Shell).
- **Tiles:** the patterns are in `patterns.ts`, made by `scripts/dev/discover-tiles.py`, and `tiling.test.ts` checks them: no
  straight line cuts a band and no four corners meet. There is one set for phone, tablet and desktop, chosen by the width of the
  band and not of the window. On an ultrawide window two bands stand beside each other.
- **Who gets a large tile:** four of the five largest go to the best rated titles, and one to a title of the lower half.
- **The best rated title** of a band (`best`, from moss) has a golden shimmer, on a tile that is neither the largest nor small. Its glow is a
  shadow around the tile. Do not put a gold box behind the picture: Safari sometimes painted one over it.
- **A wide tile** has the wide picture with the logo, a tall one the poster. A tag says Requested or In Library.
- A click opens the title's page, and going back leads to the same place: the page keeps its scroll by history entry (`routeScroll.tsx`, which also
  gives the focus back to the link or the `data-place` that was pressed), and so does each row that moves sideways (`SideScroll.tsx`). Nothing happens on hover.
- While moss makes a page there is a line of text over empty tiles, and the query asks again; later the old rows stay while new
  ones are made. A page with service rows must credit TMDB and JustWatch.
- On a phone it is on More, and a person can put it in the bottom bar. `#/discover/:id` is another page: that of a title by its metadata id.
- The star rating is on here until the person turns it off (Badges has a switch for Discover and one for Home).

## The Watch Party widget

`WatchPartyWidget` sits in the Shell `actions` slot (and the Home top bar). Not in a room it lists rooms (a locked room asks for
its code in place), takes a code, and says "Start a room from a title's page." On a phone the panel is a bottom sheet
(`Drawer variant="bottom"`) in the player; where the side rail is a bottom bar the header button opens the Watch Party page instead. Each view hands its title, Back and Settings to the sheet's header (`SheetHeadContext`).
**The room in the phone drawer and in the player's dropdown** (`RoomSheet` in `WatchPartyViews.tsx`, `views/RoomHome.tsx`) is one view.
The dropdown (the player's button on a wide window) is the drawer in small: its own header (`.wp-pop-head`: Close or Back on the left,
the room's name in the middle, Settings on the right) and a body that scrolls under it. From the top: the members on a panel, then the
"+ Invite" chip centred under it (not in the panel); what plays; the room clock; the queue at the foot.
- *What plays.* On a phone it is the first card of the queue: its state, the episode and a line for how much has played. A tap opens the player.
  While a title waits for this person the card is wider and holds Join, and a tap anywhere on it joins. The dropdown shows a Now Playing card in its place. With no title, the
  note "No title yet" and who stopped the video, centred in the free space (the dropdown has no free space: it shows only "<name> stopped
  the video"). Over the player, while the player already shows the room's title, there is no Now Playing card: the person is watching
  it. The queue then starts with that title as its first card, "Now playing" (`QueueBar` `now`).
- *The queue.* On a phone (`compact`): one row of small cards, 48px high, the title over one line; the next card shows cut under a fade. In the
  dropdown: whole cards, never cut: tiles (the picture over the text), two to a row, three where the row is 640px wide or more. The row
  stops on a card's edge (`scroll-snap`), has no fade, and shows its scrollbar (`--control`) only while it scrolls (`useScrollMark`).
  With a mouse, two arrows in the queue's head move the row when there is more than fits. A card with a menu (the host's own cards)
  sits in the Menu's wrapper, so the CSS gives that wrapper the tile's size (`.menu-wrap` in `QueueBar.css`).
Settings opens a list laid out as More (`SettingsList`, `MoreGroup`): a row for each section, then Leave Room in
the danger colour. A row opens a page with that section alone. Back and Escape go up one page (`Drawer` `onEscape`; in the dropdown the
same through `escape` in the widget); the X, the backdrop and a drag down close the drawer, and Escape on the first page closes the
dropdown. Going in puts the focus at the start of the page, going back puts it on the row or button
that opened the page. A page comes in from the right, and from the left on the way back.
**Leave Room** (`views/Exit.tsx`) is the one way out of a room, on every screen: the settings list (the phone drawer, the player's
dropdown and the phone page) and the wide page's rail. It opens one dialog. The host reads who becomes the host and chooses Leave or End room; everyone else, the acting host
too, gets Leave and Cancel. Enter means Leave, never End room.
Tests: `WatchPartyWidget.test.tsx`.
On a wide window the header menu is information and one way to the Watch Party page (`views/Launcher.tsx`). Out of a room: up to three
open rooms to read, then Open Watch Party. In a room: the host, what plays, who is here and who needs attention, then Open room. It
does no room work: Create room, Join, Invite, Leave and the settings are in the player's dropdown, the phone drawer and the Watch Party page.

### The Watch Party page on a wide window

`#/watch-party` is `watch-party/desk/WatchPartyDesk.tsx` (the phone keeps `WatchPartyPage`). Out of a room: a screen panel (Create room, Join with a
code) and the rooms as tiles. In a room: the head (Back, the room's name and pills, Settings), the room's screen with the queue under it,
and a rail at their right, the full height. The screen is the one player docked in the page (`player/stage.tsx`:
`StageSlot` registers a box, the player draws itself over it with `data-mode="stage"`; leaving the page puts it back in the corner).
The room's title loads there by itself (`desk/Stage.tsx`): when the page opens, and when the room starts a title. Only a title the
person stopped on the page shows its still with Watch here and Open player.
The page is one window high and the body never scrolls. Under the head, `.dk-body` is the box that the sizes come from (CSS only, container
units, `WatchPartyDesk.css`): the screen is the widest 16:9 (`--w`) that leaves the rail 300px and the queue 130px (its head, one row of cards and the
scrollbar's room); the rail takes the rest of the width, up to 460px. The screen with the queue sets the height, and the rail spans both
rows, so it is as high as the screen and the queue together. In a window taller (or narrower) than that, the three stay together and
centre vertically in the space under the head. The rail shows the people
(`desk/People.tsx`: a row each with name and status, the host's actions on a row, then Invite) or, while Room settings is on (a
toggle button, `aria-pressed`; the rail's close button turns it off), the room's settings in tabs (`desk/RoomPanel.tsx`): Room (the
code, the name, Joining) and Playback (the playback rules, Waiting) for the host and the acting host, and Device (Smooth Catch-Up,
Debug) for everyone. A member gets no setting they cannot change: they see Device alone, with no tabs. Leave Room
stays at the rail's foot. The Watch Party page's setting labels and headers are Title Case ("Who Can Join", "Room
Settings", "Queue"), not uppercase: an exception to the sentence case rule in `TOKENS.md`. **The queue** is a slim horizontal bar (`desk/QueueBar.tsx`) under the screen on the wide page, and at the foot of the room view
(drawer, dropdown and phone page: see the widget section above). On the wide page the cards share the row's width so that part of one more card
shows past the last whole one, and the row fades out at its right edge: both say it scrolls, so the scrollbar stays hidden until the row scrolls (then it shows in `--control`). The title that plays comes first, marked "Now playing" (the room view's own Now Playing card, or the player behind it, shows it there). Then queued titles (the first marked "Next"), a divider, then up to five dimmer suggestions with a reason
("Next episode", "Continue watching", "Pick for you"...); "Nothing queued." when empty. The host's card menu: Play now, Move earlier,
Move later, Remove; a member removes only their own. A suggestion adds to the queue (host, or the room's "anyone" rule) or asks the
host (rule "ask"); under "host" it is not clickable. The host's "Requests · N" menu accepts or declines requests; a member sees "Waiting
for the host". Play on a title other than the room's own opens a prompt (`useRoomPlay` in `roomPlay.tsx`, drawn by `SetItemAnswers`):
host Play now / Play next / Add to queue; member Add to queue, Ask the host, or "Only the host can add titles." (setting "Who can add
titles", `queue_adds`); an idle room's host sets the title directly. The host's Play starts the room at the place that moss has saved for
the host, and at the beginning when that read fails; "Play from beginning" starts at 0. Tests: `desk/WatchPartyDesk.test.tsx`, `views/Launcher.test.tsx`, the stage in `player/PlayerHost.test.tsx`.
Queue tests: `desk/QueueBar.test.tsx`, `roomPlay.test.tsx`.

In a room the header button grows into a pill (the same button; it opens the panel). It holds the round still (the
episode still, else the show's backdrop or poster), the status (three moving bars while playing, a pause mark otherwise,
nothing with no title), the short title (`SPY x FAMILY · S1 E4`, or the room name with no title) and up to two avatars,
then "+N" (an amber ring on Can't play or Being waited for). It is at most 300px wide. Longer text scrolls slowly to its end
and back with faded edges; under reduced motion it is cut with an ellipsis and the full text is the tooltip. A phone
shows the still and the status only. The full player keeps the plain icon button out of a room. In a room its chip shows the faces and
one mark (`RoomStateIcon.tsx`): play while the room plays, pause while it does not (the bars pulse while the room waits for a member,
and are dim with no title or after the end). The two halves of the triangle become the two bars. The chip's name says the state. It
opens the panel and is not a play button; while the panel is open it is lit.

When the room starts a title that this device does not show, a join notice drops down from the pill: "<host> started
<Title>", Join and Not now (`WatchPartyBridge`). The pill then has an amber edge, the same text and a Join button, until the
person joins or the title changes. The player opens or switches by itself only for the host or acting host, for a device
that already shows the room's player, for the first title after a join or a resume, and on the wide Watch Party page (its screen).

The room view's parts, in the drawer, the player's dropdown and the phone page. The Now Playing card: the still, "Now playing · Paused", the show,
"S1 · E4 · <episode title>", a progress bar with the time played and the time left, and Open player (the whole card
opens it; over the player it only shows). With no title: an empty frame, "No title yet", and "<host> picks what to watch." (the host reads "Play any
title to watch it here."), with "<name> stopped the video" after a stop. The members (a status dot on the avatar:
green in sync, grey idle or offline, amber for attention; the mark on the right). For the host and the acting host
each member they may act on is one button that opens a menu: Make host (the host), Make acting host (the acting host,
not for the host) and Remove from room (danger colour, asks first; the acting host cannot remove the host). Other
people's rows do nothing. Invite is a chip under the members' panel; Settings (the shared `SlidersIcon`, as every settings
button) is in the header, and Leave Room is the last row of the settings list. Room settings is a grouped list
(`SettingGroup`, `SettingValueRow`, `SettingSwitchRow`, `SettingStepperRow` in shared) in three sections: Room (the name,
then Joining: Who Can Join, Member Limit as a stepper, 2 to 16), Playback (Who Controls Playback, When Someone Stalls, Play
the next episode, Who Can Add Titles, then Waiting: Wait for Slow Members, 3, 5, 10, 20 or 30 s) and Device (Smooth
catch-up, then Debug), each group with a one-line footer that says what the choice does. Room and Playback are only for the
host and the acting host; another member gets Device only (`editableSettingsTabs`). No Members section. Every icon button has a tooltip and an accessible name. Invite holds "Copy invite link" (the
absolute `#/watch-party/<code>` address), the code with its own copy button, and, for the host or acting host, the people to
invite. There are no playback buttons in the panel.

In the player (`PlayerWatchParty.tsx`): a member strip in the head (four faces, "+N", a dot for a mark), short notices, one prompt at a
time (share, join, then drift; the drift prompt counts down from 5 s and answers sync), a waiting screen that names who the room waits
for ("Resume now" for the host; before the first title starts it lists who is Ready and Not ready, also for a person the
room waits for, with "Play now" for everyone who may press Play), and play, skip and seek off for guests when control is host-only. A room is started only
from the Watch Party drawer or dropdown and the Watch Party page ("Start a room": a name, then create). It starts with
no title; the host's next Play sets it (`useRoomPlay`, `set_item`). A host who is in the middle of the title is asked "From
40:12" or "From the beginning" first; nobody else is. The first title plays by itself when everybody in the room is ready.
A person whom the host removed can join again only after an invite. A title page has no Watch Party action. `#/watch-party/:code`
previews a room and joins on one tap (`JoinPage`). The first title after a join (a code, an invite link, a room
in the list) opens by itself; a room entered by itself never opens one. Invite lists people from `/watch-party/rooms/{id}/invitable` (no access is marked; sharing asks first). A member of a room is
in it: when the page loads or the user signs in and `/watch-party/rooms/current` names a room, the page enters it by itself
(`WatchPartyRoot`), connected as not watching, with no Resume step. Such a room drives no player and opens none: the join
notice asks, and a player already open stays the person's own until they join (Join, Open player, or a Play of the
room's title). After Leave or End the page does not enter that room again by itself. Notices name who paused, resumed or skipped (`changed_by`), and stay silent for your own change. The Edit library dialog has the switch "Allow sharing in Watch Party" (`watch_party_sharing`, sent only when changed).

## Phone layout (760px and below, and touch tablets)

At 760px and below, and on a touch tablet held either way, every client page has the phone chrome
(`apps/app/src/phone/PhoneChrome.tsx`). Desktop does not change. The admin portal keeps its own frame.

- **Which layout** (`packages/shared/src/layoutQueries.ts`, the one place with the widths). CSS writes the names, which the build
  expands (`layoutMedia.ts`): `@media (--phone)`, `(--wide)` (its opposite), `(--tablet)`, `(--rail-bar)` (the side rail is a
  bottom bar: also 761 to 860px) and `(--rail)`, `(--cards)` (admin tables are cards: 1320px and below, and a tablet) and `(--columns)`, and `(--beside)` (wider than high: a picture beside its words, on a tablet too). A name stands alone in its `@media`. Code uses `usePhoneLayout`, `usePhone` (rail
  bar), `useTabletLayout` or the exported queries. Where this file says "760px and below" or "on a phone", it means the phone layout, and
  "860px and below" the rail bar. A tablet is a touch screen with no pointer that hovers, at least 761px wide and 600px high:
  an iPad with a trackpad has the wide layout.
- **On a tablet** the phone layout uses the room: a bottom sheet is a panel in the middle, `--sheet-w` wide (`Drawer.css`; a panel whose content
  arrives late sets `--sheet-h: 100%`), but a title and an episode are pages of the whole screen; poster grids fill the width with as many columns as fit, and the tab bar is as wide as
  its tabs. Preferences, Layout, Bottom bar can spread it over the width (`BOTTOM_BAR`, on this device).

- **Top of the page**: there is no top bar. A round glass Back button (`PhoneTopBar`) floats at the top left on a title, a library,
  and the pages under More, in a row `--phone-bar-h` tall under the top safe area. The row takes no taps beside it. It
  hides when the page scrolls down and comes back when it scrolls up; it stays while it has focus. A page with no Back has its
  title on that line (`--phone-lift`). The kownip mark is at the top left of Home only. It is part of the page, so it scrolls
  away with the artwork.
- **Tab bar** (`PhoneTabs`): three to five tabs. Home (`#/`) and More (`more/*`, `requests`, `preferences/*`, `admin/*`) are always there. Between them are one to three pages that the person chooses and orders in Preferences,
  Layout, Bottom bar (`BAR_PAGES`, `BAR_ORDER`, on this device; that tab is there in the phone layout only): Library (`library/*`), Search (`search`, `discover/*`), Calendar and Watch
  Party; the first three by default (`phone/barPages.ts`). A page without a tab opens from More, marks More and has Back to
  it. The Search tab puts the cursor in the page's field and opens the keyboard. It is the settings
  pages' phone tab bar: the markup and CSS of the Shell's phone side rail (`Shell.css`, the `.ph-rail` box). The page
  keeps `--phone-tabs-h` (plus the bottom safe area) free at the bottom. The mini player sits above it; the
  full player hides it. A swipe up or down on the mini player scrolls the page; a sideways drag moves the player
  and keeps its size: 340px, or the width of a small phone less its margins.
  Over a sheet or a dialog the mini player stays on top and in use (`player/host/overModal.ts`): it takes a place that covers no
  control, before one that covers no heading, and looks again when the panel's content changes size. A drag in any direction
  moves it. Its Close, size and Open player work at every moment, also while the film loads and after it failed.
- **Shell pages** (Library, Search, Shortcuts, Preferences) pass the chrome through `Shell`'s `phone` prop. The Shell then
  hides its own header and side rail at 760px and below. Home, a title, More and Watch Party render
  `WindowPhoneChrome` through `TopBar`.
- **From a page under More** (`more/*`, `requests`, `device`, `about`, `preferences/*`, `admin/*`) the More tab goes back to it: that page slides
  out to the right.
- **More** (`#/more`, phone only; wider screens go to Home) has the rows of Profile in the native apps, in the same order: a card with the
  person and the server; the pages that are not in the bottom bar; My Requests (only with acquisition) and Sign in a Device (`#/device`);
  Settings with Preferences, Server Settings (admins) and About; then Sign Out alone in the danger colour. A group without a row is left
  out. Sign Out asks first everywhere (`useSignOut` gives the `dialog`). The list, rows and card are the shared `MoreScreen`,
  `ProfileCard` and `MoreGroup` (`packages/shared/src/components/MoreList.tsx`). The admin portal's More uses them too.
- **About** (`#/about`, `about/AboutPage.tsx`): the versions of the server and of the web app, the licences (with those of the outside
  data in use) and the project. It is a page of the browse frame, and on a phone its Back goes to More.
- **Home hero** (`home/PhoneHero.tsx`): as tall as the smaller of 66% of the screen and 1.6 times its width, under
  the top bar. The backdrop runs 40% further down behind the first shelf and fades into the ground. One track holds the
  previous, the current and the next page, each complete (backdrop, clear art, facts, buttons); it follows the finger
  and slides as one piece, so nothing fades, mounts again or waits for data during a swipe or an auto-advance. On scroll the backdrop dims to half and moves with the page
  (`phone/backdropScroll.css`: no lag on a touch screen, or it comes to rest after the page). Each page
  reads its own details (`home/heroReady.ts`): the title text and the buttons show at once, the backdrop, the clear art
  and the overview fill in where they are. The copy sits at the bottom left and takes at most 40% of the hero: the
  clear art in a box at most 60% of the width (280px) and 72px tall (`object-fit: contain`; the title text in the same
  box without it), the facts on one muted line, the overview in two lines (dropped on a short screen), then a compact
  Play or Resume (40px, as wide as its label) and the round Details and More actions, 8px apart. Pages change by
  swiping (`home/heroSwipe.ts`: a quarter of the width or a fast flick turns the page; a rubber band at the ends) and
  turn by themselves every 8 seconds on the same track (paused while a finger is down, off under reduced motion, where
  a turn is instant). A bar per page shows where you are. No arrows. A tap on the overview opens all of it (up to 45% of the screen and never under the top bar, then it scrolls); while it is open, a blurred and darkened copy of the picture fades in over it, so the text reads at 4.5:1 or more on any picture. A tap on the picture or on empty space of the current page opens its title (the name link stretches over the page; the clear art is pressed in a little, also by a quick tap; the overview, Play, Details and the name keep their own action; off while the track is dragged or turns). A poster tap opens its title at once.
- **One page for every title** (`title/TitleDetail.tsx`, its parts in `title/page/`): a title that a library holds (`#/title/:id`) and one that
  none holds (`#/discover/:id`) have the same page, from Home, the Library, Discover, search, My Requests and the admin's Requests. There is no
  details window. `page/useTitle.ts` is the one model of what is known about it. After a request the page stays, and becomes the page of the
  library's title when that is there.
  - **Top** (`TitleTop.tsx`): as tall as the window less the head of the next part, so that the seasons and the switch of the list end above the floating bug button. It has up to five pictures from edge to edge (`scenes` of `GET /metadata/{id}/details`), which take turns (MOTION.md, "The
    pictures of a title's page"); a swipe to the left or right turns them. Low at the left: the logo or the title, one line of facts, the match
    line when Discover gave a match (the number only from 70%), two lines of the story with More, and the buttons. The bars of the pictures are at
    the right, level with the logo. A wide window has three names of the cast under them. The pictures are asked of TMDB for the width of the
    window (`backdropImageWidth`). One picture has no bars. Without a picture the poster stands beside the words.
  - **The large button** (`LargeButton.tsx`) says the one thing to do now, or how far it is: Play or Resume, Request (sends only `metadata_id`, or opens
    the Request dialog when there are several libraries and none is the default), Requested, Searching, Downloading 62 % with the time left, or the
    problem. It is glass in a colour: white for something to start, the accent for what is on its way. A download fills it from the leading
    side, and the words are dark on the full part. Several downloads of a series in the same stage count as their average (`titleArrival`).
    A press on it while something is on its way opens its status, or goes to the episodes when it is more than one. Nothing under the buttons
    says it again: only the reason of a problem, and for a title that no library holds the quiet line (`quiet.ts`): what happens next, and only what is known.
  - **Beside it**: Trailer, and "…" at the far right. The bar at the top has a second "…" with the same entries: `TitleMenu` with one list of
    entries, drawn twice (`InPageBar` puts it in the bar of the sheet or page; `TopBar` takes it as `actions`). All that is not Play, Request or
    Trailer is in there: Set Watched, Play From Beginning, the version, audio and subtitles (entries that open a second level), Choose Quality or Request More…, Cancel
    Request, what the status offers, the administrator's dialogs, File Info, Report a Problem. Do not add a row of round buttons.
  - **Under it**: the episodes (a series of a library: `SeasonList`; else a row of a season), Trailers when there is more than one, the cast
    and crew, the facts with the links, More From the library (a film), and **More Like This**. Each asks for its own data and holds its place; one that fails says so or stays away.
  - **More Like This** is one folded row that ends in the dark. A press unfolds it sideways, and its last box opens the Discover page of that kind (`more` of the
    answer). It stays unfolded for who comes back to the title.
  - **Trailer** (`Trailer.tsx`) plays in YouTube's player in place of the top. Nothing is loaded from YouTube before that press, so the
    Trailers row has the title's own pictures.
  - Without acquisition an old `#/discover/:id` link opens Home.
- **A title page on a phone** (`title/TitleSheet.tsx`) is a near full-height bottom sheet (`Drawer variant="bottom" head="float"`) over the page it
  was opened from. That page keeps rendering underneath (App.tsx renders the routes at the background location: the last page that was not a title in this visit), so
  closing finds it at its scroll position. A direct load or a reload has Home underneath. The sheet covers the top bar
  and the tab strip; its chrome is a round X at the top left over the picture and the "…" at the top right. It closes by the X, a swipe down
  from the top of the content, the backdrop, Escape and Back. A poster grows into the sheet's picture (a view
  transition; the sheet does not slide in as well) and shrinks back on close (the card takes the name in the same
  update). The dimming of the backdrop follows the sheet's body (`scroll(nearest)`; the script fallback listens to
  the body). Behind the content a colour wash: the backdrop drawn small, blurred, scaled up and dimmed, fixed to the
  sheet; the sharp picture fades into it with a mask over its lower part. A host's Play still goes through `useRoomPlay`.
- **Title page on a tablet**: the same component with `page`: a page of the whole screen (`Drawer variant="page"`) that slides in from the
  right over the page it was opened from, with a round Back at the top left. Nothing grows into it: Home, the title and the episode move as
  one row. The page keeps 96px free at its foot,
  so the bug button covers no episode. A title that opens from a title's page lies over it (`titles` in `App.tsx`), and Back leads to the
  first. A title stays what it was opened as (sheet, page or wide page) until it closes, also when the window is made narrow.
- **Episode page** (`title/detail/EpisodePage.tsx`): at every width an episode is a page of the whole screen over its title. In a window wider than
  high (`@media (--beside)`) the words and the buttons stand at the left of the picture; else the name is on the foot of the picture and the rest is under
  it. It has Play (or the state of its download, as on the title) and "…" twice with the same entries, the story, the other episodes of the season in one row, and who made it.
  Another episode of the row takes its place with a cross-fade and a `replace` of the address, so Back always leads to the series. The story always has
  the height of three lines, with More when it is longer, so the row under it does not move. An episode that is not on the
  server has the page too, with its picture in grey. Its address is `#/title/<id>?episode=<episode>`, and a link to that opens it over its
  title. After it closes the list shows the episode that it had last. Coming back from the player shows the title alone.
- **The end of an episode list** has a button to the season before and one to the next. They lead back to the chips, and the rows go out at one side while the
  new ones come in from the other (the next season from the trailing side), also from a chip. Under reduced motion they fade.
- **Pages** (`Drawer variant="page"`, `packages/shared/src/gesture/pagePull.ts`): the page below stays drawn and is seen while the page
  moves. Back, Escape, browser Back and a swipe to the right close it, one page at a time. The page follows the finger and closes past a
  third of the width or after a flick. A swipe to the left opens the page that was just left, as browser Forward does. From 32px at the
  edge of the screen every sideways swipe is the page's; elsewhere only a clear one, and none that starts on something that moves sideways
  itself (a row that scrolls, a field, or an element with `data-sideways`: the episode rows and Home's hero). When the browser takes the
  touch for its own Back, the page springs back, and a step that the browser showed itself (`hasUAVisualTransition`) moves nothing again.
- **Title not found:** the full page keeps the app frame. In the sheet it is the text alone, under the sheet's own X: a frame there would
  be a second top bar and tab bar. The text also names the other reason, a library that the account cannot open.
- **"N seasons"** (`seasonsText` in `title/detail/model.ts`) never counts Specials. The title page and the search card both use it.
- **Title editing dialogs** (administrators; in the "…" of a title): Manage files (`ManageFilesDialog`), History
  (`HistoryDialog`), Monitoring (`MonitoringDialog`), Edit (`EditTitleDialog`) and Delete (`DeleteTitleDialog`), each
  in `TitleDialog`: a centred modal on a wide screen, a bottom sheet at phone width. The title page has no monitor
  toggles; series monitoring is edited only in Monitoring (preset plus the season and episode tree, saved together).
  Edit sends only the changed fields; tags are chips with suggestions from `GET /admin/tags` and moss's rule
  (`titleAdmin.ts`, `tagProblem`); a new path asks to move the files first. Delete has no
  switches and is off until the files are known. Its button Delete always takes the files, or the links of what streams on
  demand. Its button Disable, only for a title with files on the disk, keeps them and leaves the folder out of scans, so
  the title does not come back; the library's details list the disabled titles, each with Enable, and the next scan adds the title again.
  Mark failed, file delete and the path move ask first (`ConfirmDialog`). In Manage files a Usenet stream file has a
  health line: a `Pill` with its state in words (`HEALTH_LABEL`), the last check time and Check now. Check now stays
  busy until moss answers (it can take minutes).
- **Manual Search** (`title/ReleaseSearch.tsx`): a row is a release, and a press on it asks, then grabs; it has no download icon. Under the whole name are chips: the group, the
  indexer, the languages, the score and the custom formats. The quality is a chip of its own in a column after the name, in the accent when moss
  accepts the release. Why one is refused stands in the row in words. A wide window keeps the columns that sort; a phone and a narrow window sort from a menu.
- **Request dialog** (`search/RequestDialog.tsx`, in `TitleDialog`): Choose Seasons and Quality… or Request More… in the "…" opens it. The dialog has
  two views. The first is "Request series" or "Request movie", over the dimmed poster of the title: for a series a
  table of seasons (with their episode counts and years), then Quality profile (only with `request_advanced`) and
  Library in one row, then (only with `request_advanced`) Tags (`TagField` with the tags from `GET /requests/options`).
  With no season picked the main button is "Select seasons" and is off. With `request_advanced` a More options row
  names the changed fields and opens the second view: client, the series options or minimum availability, folder name,
  Search now and Server (disabled, kow knows one server). Done, the back arrow, Escape and the backdrop go back to the
  first view. On a phone, Escape and a drag down close the dialog. A refusal for a field in More options opens that
  view. The body has only what differs from the defaults.
- **Download status on the title page** (`title/acquisition.ts`, `title/AcquisitionStatus.tsx`): kow reads
  `GET /titles/{id}/acquisition` (every 5 s while anything is on the way, else on focus and after any action) and maps
  each episode to one state: requested, searching, queued, downloading, paused, stalled, failed or importing
  (`episodeActivity`; a grab wins over a request; an item with no episodes covers its season). Wide screen: a row that
  is not selected shows a status lane in the length column (mark, label, time left, bar, size and speed). The selected
  row shows the progress button in the place of Play (an administrator pauses or resumes it when the client can;
  anyone else sees a `progressbar`), the actions (administrator: Try another release, Cancel download with a
  confirmation, or Choose a release and Stop searching, or Decline; a requester: Cancel request for their own request),
  Open in Downloads for administrators, and the card with the release, the source, the size and who asked. While
  searching or requested, the button is Search now or Approve for an administrator and a disabled pill for others.
  An owned episode with a grab is an upgrade: the lane and card, with "Upgrading 42%". When a grab goes away, kow reads
  the episodes again, and the new row says "Added just now" for this session. In the table view (administrators), the season chips
  show "held of aired" with a small bar, and a check when the season is complete, and the count reads "18 of 24 in the
  library · 2 on the way" (unaired episodes are not counted). Phone: the row has a status line and a bar, and a ring on the still while it
  downloads or imports. The pages of a title and of an episode say it on their large button, and have the actions in their "…". The
  button opens the status (`title/EpisodeStatus.tsx`; a dialog, on a phone a bottom sheet): the stages, the release, then the actions.
- **Library tab**: the libraries as a grouped list (the servers first when there are several). A library page has a
  three-column poster grid and one Sort and filter chip that opens a bottom sheet.
  Above 760px its posters fill the row with even gaps, at 7/8 to 7/6 of the chosen poster size, three a row at least.
- **Bottom sheets**: `Drawer variant="bottom"`, which always opens to just under the top safe area (every bottom sheet is as tall as the title sheet). A grab bar, then a header
  with the X (or `back`) on the left, the title in the middle and `actions` on the right (`head="float"`: no header
  row, only a round X and the grab pill over the content, with the X at the right when `closeEnd` is set and a round Back at the left; once a bottom sheet's body is scrolled, the ground fades in across
  its top edge, so the words pass under the X and are not cut by it). Drag down by the grab bar, the header or the body at its top:
  past 30% of the height or a fast flick closes it, otherwise it springs back. Only a tap that starts and ends on the
  backdrop closes it (a drag does not). Focus goes back to the opener without a scroll.
- **Empty states**: the shared `EmptyState` (centred muted text, an optional icon and `title` above and action below). At phone
  width it fills the free height under the content above it, down to the tab strip, and centres the message there
  with no scroll. Admin lists and the client's Home and Library use it (the admin keeps its wide-screen looks through
  the `empty`, `live-none` and `acq-empty` classes).
- **Watch Party** (`#/watch-party`): the page form of the Watch Party drawer, from the same parts (`views/RoomHome.tsx`,
  `SettingsList`). In a room: the room's name with Settings at the right end of its row, the members with the
  "+ Invite" chip centred under their panel, then the queue at the foot (one row of small cards, what plays first). Invite and Room Settings (a list, a page for each section, then Leave Room) are pages of their own.
  What is typed or opened on this page is a draft above the phone's page and the wide window's desk (`useDraft`,
  `watch-party/draft.tsx`), so a turn of the phone keeps it; Cancel or Close forgets it (`useClearDraft`).
- **Player at phone width**: the Watch Party button opens the same bottom sheet as elsewhere, over the player. The cast
  button (AirPlay on Safari, else Cast) sits at the top right on the row of Back and the title, only when a screen is
  found, and shows and hides with the other controls; the bottom row does not have it. Full screen uses the element
  Fullscreen API where it exists; on an iPhone (no such API) it opens Safari's own video player
  (`webkitEnterFullscreen`), which shows the stream's WebVTT track while kow's own subtitle layer is hidden (no reload).
- On a touch screen a tap on the player's picture shows or hides its controls; it does not play or pause.
- On a phone or touch tablet the keyboard help button is not drawn.
- **Continue watching on a phone or a tablet**: a card of an episode opens its title first, and then the episode's page comes in over it by itself, as soon
  as the title stands (`title/askedEpisode.ts`). It does not wait for data: until the episodes are there, it shows what the card knows, and
  its Play works. A swipe to the right closes the episode, and then the title is where it was. A card of a movie opens the title.
- **Search page**: a phone has no List/Cards switch (always the list) and a tablet starts with Cards; the saved choice counts on a tablet and a wide screen. Compact rows, and
  Advanced as a gear at the end of the search field that opens a bottom sheet (a dot while a filter is set). At every width a title that no library holds has a
  round plus on its poster, or at the end of its row (`search/RequestPlus.tsx`): it does what Request on the title's page does.
- **Admin portal at phone width**: the app's own chrome: the floating Back (`packages/shared/src/shell/PhoneTopBar.tsx`) and the app's tab bar with More current. On the rail bar without the phone layout (a narrow window with a mouse): the tab bar is Dashboard, Library, Requests, Downloads and More
  (without acquisition: Dashboard, Library, Users, Settings and More); a page opened from More adds no tab and marks More. More is the shared More list built from `NAV_GROUPS`.
- **Admin page headers at phone width**: header controls sit on the title row at the right; the section's settings
  button (`SectionGear`, the same `SlidersIcon` as the wide Settings button) is last. A section's other pages are one
  selector under the description (`SectionNav`, up to 860px), from `SECTION_PAGES` in `navItems.ts`, where `settings: true` marks
  the settings view. The selector is `LineTabs`, as on Insights: line tabs switch pages,
  and the folder (`FolderTabs`) switches settings, so the two look different.
  A page's lead is `PageHeader`'s (or `PageLead`'s where a page has its own title row): the full description on a wide
  screen, the one-sentence `summary` from `PAGE_LEADS` on a phone. Shared leads reserve two lines, or three on intermediate widths, so the next row has a consistent starting
  position. The lead can grow when text wraps further. On Settings the "Saved" stamp sits on the setting's title row at the right.

## Checking a page

1. Tests next to the page (`*.test.tsx`): toolbar order and dividers, selection and bulk
   actions, row menu, empty, loading and error states. `Libraries.test.tsx` is the template.
2. `npm run typecheck`, `npm run lint`, `npm test`.
3. Look at it in a browser at phone width (390px), desktop width (about 1400px) and ultrawide width (3440px): no
   clipped menus, no overflow, the action column over the page, the phone header on one row, and at ultrawide no
   content stretched too far and no fill or edge that stops short of the backdrop.
