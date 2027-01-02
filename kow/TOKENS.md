# KOW design tokens (draft)

## Current base: glass chrome, quiet content, dark

Source of truth in code form: `packages/shared/src/tokens/kow.css`. Values come from the approved
prototype `design/library-glass/glass.css`. The sections below this one are the
earlier Linear-based draft, kept for the original theme (see `design/THEMES.md`).
Nothing here is final until the real build passes the inspector.

The compact floating form-label size is `--fs-2xs` (11px); ordinary small text uses `--fs-xs` (13px).

Roles: `ground #000`, `surface #111`, `raised #2a2a2a`, `skeleton #25282d` (loading blocks, a touch cool so they do not read brown against the warm backdrop wash), `--title-tint` and `--title-tint-deep` (a title with no picture: the lightness and chroma of its two-stop gradient; the title gives the hue, as `oklch(var(--title-tint) <hue>)`, so white text reads the same on every hue), text `#fff` / muted
`#cdcdcd` / faint `#c1c1c1`, one data hue (moss `#9fd35c`), failure `#e5566f`,
warning `#e5a93b`. The Watch Party debug readout (opt-in on each device) shows the room's time in `--debug-room #6cc7e8` and the
device's gap to it in `--debug-delta #c9a2ff`, so neither reads as the player's own time. The navigation layer is glass: white 9% over the backdrop, a
1px top edge at 36%, a 1px outline at 16%, `blur(36px) saturate(1.5)`. The header
is a darker glass (black 55%). Toasts are their own glass: an `18,18,18`
fill at 58% over a 62% black dim (`--glass-menu`, `--glass-menu-base`); tooltips
are a light grey glass with a lit top edge and a drop shadow (`tip`), so they stand out from the page. A tip that points at something (the title page's `data-tip` tips, the
`Spotlight` card) draws its fill with `TipShape`, one glass shape with an arrow. Menus are
heavier: an `18,18,18` fill at 80% over a 72% black dim with `blur(56px)
saturate(1.6)` (the `menu` role in `packages/shared/src/tokens/themes/glass.css`), so the backdrop only tints them and the
labels never sit on a bright patch; a menu over the glass header does not become
glass on glass. This was a user request: menus are less see-through than toasts. Nested wells are black 40%.

Content is a quiet surface instead: a white 9% fill with a black 25% base, a 1px
`--surface-line` border at 12%, and a crisp 1px top edge at 26% that fades toward
the corners. No blur, no vignette, no dim gradient over the fill. The base is a
single token, `--material-base`, shared with the glass chrome (see "The material
base" below). Apple's Liquid Glass guidance reserves the material for the
navigation layer that floats above the content, and content (a table view) stays
out of it so the hierarchy does not compete (WWDC25 session 219). `DESIGN.md` has
the quote.

`--gold` (`#f6d57a`) and `--gold-light` (the stops of a turning gradient) are only for the best rated title of a Discover band: its score, its
ring and the glow around it. They say "found", and are no second accent.

Contrast, WCAG 2.x, computed here against the flat colours:

| Pair | Ratio |
|---|---|
| `text` on `ground` | 21.0 |
| `muted` on `ground` | 13.2 |
| `faint` on `ground` | 11.7 |
| `faint` on `surface` | 10.5 |
| `faint` on `raised` | 8.0 |
| moss on `ground` | 11.9 |
| failure red on `ground` | 5.9 |
| failure red on its pill (`#2c1a20`) | 4.6 |
| moss on its pill, warning on its pill | 9.0, 7.4 |
| `text` on neutral pill | 15.9 |

The backdrop fields have the colors of the person's palette. A page can give them its own with `useGlow` (shared): the
title page takes them from the title's picture (`title/titleGlow.ts`), never lighter than the lightest fields of the palettes.

The content surface sits on the backdrop without blur, so its worst case is the
brightest point of the backdrop, not a blurred average. The three backdrop
fields composited in DOM order over `ground` peak at `#30623b` (relative
luminance 0.0968): that is the value used below.

The surface is the white fill at 9% over that backdrop, with the black base at
25% composited over it. WCAG 2.x relative luminance, computed with a small
script:

| Pair | Surface over brightest backdrop |
|---|---|
| composite colour | `#325439` (L 0.0733) |
| `text` | 8.5 |
| `muted` | 5.4 |
| `faint` | 4.7 |
| moss | 4.8 |

That is a little below the prototype's glass measurement for content: white 10.7,
muted 6.7, faint 5.6, moss 6.1 (measured by a subagent over ten viewport sizes;
I checked it only as far as reading the report). All four still pass AA; the more
see-through base, with a lighter `--faint` to pay for it, is what the eye
preferred on the dashboard. Those glass figures still hold for the chrome, where
the blur and the darker fill remain.

The base and `--faint` are a pair: with the 9% fill, removing the base gives
muted 3.6 and faint 3.0, both failing AA. At 25% the old `--faint` (#bcbcbc) is
4.483, just under AA; at `#c1c1c1` it is 4.7. That pairing is the floor. Going
lighter needs a lighter `--faint` too, so measure the two together; do not lower
the fill, which is what makes the surface read as lit.

Toasts and tooltips measure separately, because they can sit over the header and
over the brightest backdrop field. `--glass-menu` is `18,18,18` at 58% and
`--glass-menu-base` is black 62% under it. Over the brightest field (`#30623b`)
the panel composites to about `#0c140d`: `muted` is 11.8:1 and `faint` is 10.3:1
there. Menus are darker still (80% fill over a 72% dim), so they pass by a wider
margin. If a fill is lowered again, darken the dim layer instead of raising the
alpha.

Open:
- `control` `#444` on `ground` is 2.2:1. Controls and focus states need 3:1 for
  non-text contrast (WCAG 1.4.11); outlines on glass are not measured at all.
- The failure red on bare glass is 3.0:1. It is only used on its own dark pill or
  as a graphic, never as text on glass. Keep that rule.
- The type sizes carry half pixels (`14.5`, `15.5`, `16.5`, ...) because the whole
  prototype was scaled up 10% mechanically. Round to a clean scale in the build.
- Backdrop field sizes and the blur radii live in the prototype CSS, not in the
  tokens file, since they depend on viewport width. Decide where they belong.
- The `data-theme` switch and a second backdrop colour mixture are backlog items.

## Glass for chrome, Surface for content

The typed material contract — roles, token names and how to add a theme — is in `MATERIALS.md`.

Two materials, split by layer, following Apple's Liquid Glass guidance: the
material belongs to the navigation layer that floats above the content, and
content (tables, panels, rows) stays off it. Both are defined in
`packages/shared/src/tokens/kow.css` and shared components under `packages/shared/src/components/`.

**Chrome: `Glass`** (`Glass.tsx`), kept for the navigation layer only: the
header, side rail, menus, drawers, toasts, tooltips and the small lit controls inside
them. It takes a `role` prop — `bar`, `side rail`, `menu`, `sheet`, `toast`, `tip` or
`control` — and renders `data-material="<role>"`; the look comes from that role's
recipe in `packages/shared/src/materials/materials.css`, and the values from the theme. Never
put one glass element on another.

**Content: `Surface`** (`Surface.tsx`), the quiet surface for everything on the
page. Its `variant` is the content role:

- `panel` — 16px radius (`--radius-panel`), used by `Panel` for dashboard and
  table panels.
- `tile` — 12px radius (`--radius-tile`), used by `Tile` for stat tiles.
- `pending` — the "Not available yet" look: dashed `--surface-line`, transparent,
  no top edge.
- `well` — a nested row one step darker than its parent; the list pages' stats
  cells, failed-file and job lists use it.

A surface is a white 9% fill (`--surface-fill`) with a black 25% base
(`--surface-base`, an alias of `--material-base`), a 1px `--surface-line` line
at 12%, and a crisp 1px `--surface-edge` top edge at 26% that fades toward the
corners. Ghost gridlines use `--surface-faint` (white 6%), one step quieter than
a border. No blur, no vignette, no dim gradient over the fill: it is lit, not
pillowy.

**Where the recipe lives.** `packages/shared/src/materials/materials.css` paints every role
once from the `--mat-<role>-<property>` tokens (`packages/shared/src/tokens/themes/<name>.css`), and
is the only place the fallbacks for no `backdrop-filter` and reduced transparency
live. A component names a role and owns only its layout, its hover and selected
states, and the shapes a breakpoint changes (the phone bar's 34px/30px corners,
the tab capsule's 999px). `Glass.css` and `Surface.css` are the box and ink only.
See `MATERIALS.md`.

**The material base (one standard).** Every component that uses the 9% white
fill gets the same base under it: `--material-base`, black 25%, defined once in
`packages/shared/src/tokens/kow.css`. `--surface-base` (content) and `--glass-dim` (chrome) are
aliases, not values of their own. A new material component composes its fill over
that base; it does not add a base token. The AA floor pairs this base with
`--faint` at `#c1c1c1`; changing one means re-measuring the other.

- `Surface` panel/tile: fill + base, no blur.
- `Glass` chrome roles: their own fill, base and blur from the theme; the
  header, menus, drawers and toasts stay darker than the side rail for legibility.
  Drawers and dialogs (`sheet`) use the heavy glass: `--glass-heavy` (18,18,18 at 80%) over
  `--glass-heavy-base` (black 72%) with `--glass-heavy-blur`. Menus use the lighter
  `--glass-menu` with `--glass-blur` and no dim layer (see MATERIALS.md). `Preview`, `ConfirmDialog` and `Drawer` are the exception: at 80% of the window the heavy fill reads as a hole, so it lightens the sheet to `--glass-stage` over `--glass-stage-base` (36% grey 58 / 6% black) with the same blur, and dims the page with `--scrim-stage` (black 40%).
  Components inside a `Preview` use the glass fills `--stage-fill`, `--stage-fill-hover` and `--stage-well` (translucent white, with the `--stage-ring` hairline); the rim of a hovered list row is `--sheen-rim-row` and its pane `--glass-row-hover`; a picked row or chip is `--glass-select` (`--glass-select-hover` on hover); `Preview.css` remaps `--active`, `--well` and `--control` to them.
- Blur strength (Preferences): `--blur-scale` (1; Low 0.22, High 2) multiplies each blur radius, and `--blur-veil` (0; Low 0.16) is
  added to the opacity of `--glass-bar`, `--glass-menu`, `--glass-stage` and the tip fill. Low also has its own `--glass`,
  `--mat-control-*` and `--mat-tip-*` (see MATERIALS.md, "Blur strength").
- The list pages' lower Activity and Jobs sections are not a panel material: they
  sit on the page ground with a `--rule` hairline, by design.

**Drawer** (`Drawer.tsx`) — heavy-glass chrome that floats `--drawer-inset` (10px) from the window edge
like the header, `--drawer-w` (460px) wide, `--radius-panel` corners, `--shadow-float`. The title is the dialog's
`h1`, with an optional `description` line under it (the dialog's accessible description). A `--surface-line` hairline
shows under the header only while the body is scrolled (`data-scrolled`). The page behind it is dimmed by `--scrim` (black
78%); `ConfirmDialog` uses the same scrim. Under 520px wide it fills the screen with no frame. Motion is a
short slide and fade (only a fade under reduced motion). `actions` puts buttons in the header before the close X (the
episode details' Previous and Next). The centred variant (`variant="modal"`) is `--modal-w` (1240px) wide; a panel sets
`--drawer-w` or `--modal-w` on its own class to change the width (the episode details modal uses 1040px). A form dialog
sets it to `--modal-w-form` (680px). A form with section tabs at the left (`FormSections`) uses `--modal-w-form-nav` (880px). A form whose sections change what they hold (the download client form) also gets a fixed height, `--modal-h-form-nav` (940px, up to the window), so a choice in it never resizes it; FormSections alone already keeps the body at the height of its tallest section (Edit library). A title's information modal (the request card: a search result's, the title page's Get Info…) is `--modal-w-title` wide, as wide as the episode details (1040px up to 1600px, 86vw between). A list to read in a modal (a title's History and Manage Files) is `--modal-w-list` (960px). Forms and settings stay narrow, information is wide. The information modals (the episode and season details and the request card) have a fixed height, `--modal-h-title` (92vh: most of the window), so details that load later never resize them. Under 520px the centred variant fades in only, because its slide
uses the centring offset. Behind a modal the page dims with `--scrim`, and the page does not scroll; behind a side drawer it dims with `--scrim-stage`. With `back` set, a side or centred panel shows a back arrow before the title and no close
button; Escape and the backdrop still call `onClose`.

`Drawer`, `Preview` and a page-level `ConfirmDialog` sit in `ModalLayer` (`ModalLayer.tsx`): a full-window, transparent
native modal `<dialog>`. The browser makes the page behind inert and draws the layer above everything, so they need no
z-index and no focus trap. A panel that portals out of its place (a `Menu`, a `Spotlight`) goes into the open modal
dialog through `useOverlayRoot()`; outside it nobody can click it. Hotkey guards that skip while a dialog is open must
match `dialog[open]` as well as `[role="dialog"]`.

**Preview** (`Preview.tsx`) — the large sibling of `Drawer`, for content that needs room (a sample beside the controls that
change it, an image). The same heavy-glass panel floating `--stage-inset-x` / `--stage-inset-y` (10vw / 10vh) from the edges, so it is 80% of the
window each way and the page still shows around it, like an image preview, with a short scale-in (a fade under reduced motion); under 520px it fills the
screen. Escape, the close button and the backdrop close it; focus goes in and returns to the opener. `actions` puts
controls (a switch, say) in the header's right end beside the close button. `footer` pins buttons under the scrolling body, as
`Drawer`'s does. Used by the Add library wizard, the subtitle designer and the
keyboard shortcuts preview.

**Sheen** — the shimmer on a glass edge says "you can interact with this" and the whole edge lighting says "you can click it"; a disabled control shows neither (MATERIALS.md, Sheen). `--sheen-rim` (white 34%) is the colour of the pointer-lit edge and `--sheen-radius` (200px; 480px and a gentler fade for large surfaces) is how far
the light reaches. Both are read by the recipe in `materials.css`; see MATERIALS.md, Sheen. The `-large` variants (`--sheen-rim-large`, `--sheen-radius-large`, `--sheen-edge-large`) apply to tile, panel and sheet.

Components on top:

- **`Panel`** (`Panel.tsx`) — a `Surface` panel with an optional `title` (an h2,
  also the region name). The old `header` vignette and fading divider are gone;
  a table panel draws one plain hairline under its header row instead.
- **`Tile`** (`Tile.tsx`) — a `data` surface at `--radius-tile` with a label, value and optional note, and an optional
  `icon` at the top right (decoration; the dashboard's figures use it). It is only read, so it has no sheen. Cards that
  hold charts are `data` surfaces too (Insights' `Card`). The dashboard's Now playing cards are `tile` surfaces.
  A "Not available yet" figure is a `Surface` with `variant="pending"`.
- **`Hero`** (`Hero.tsx`, with `HeroActions`, `HeroButton`, `HeroIconButton`, `HeroMenu`,
  `HeroSelector`, `HeroDivider`) — the billboard at the top of Home and of a movie's and a
  series' page. One size on all three: `clamp(572px, 70.4vh, 792px)` tall (528px on a phone),
  40px inset (24px on a phone), `--radius-panel`, a 640px measure for the text; the action row
  may run wider. Actions are 52px tall at radius 14 (`HeroIconButton` is a 52px square);
  selectors are 40px. The backdrop fits the hero height at the right, fading into a blurred
  extension on the left. `HeroTitle` reserves a stable 120px heading area, displays optional title artwork and falls back
  to text when artwork is unavailable. A page puts its own words in the hero (eyebrow, `h1`, meta, lede) and
  never resizes it. Content under the hero lines up on `--td-inset`, which equals the hero's inset.
  `onNext` (with `nextLabel`) adds a chevron strip down the picture's right edge: the chevron fades in when the pointer
  is over the strip (always visible where there is no hover; above the text block on a phone) and the strip is a
  button, for the page to step to the next item.
- **`Toolbar`** (`Toolbar.tsx`, with `ToolGroup`, `ToolDivider` and `Tip`) — the
  page toolbar: a lead (count, note) at the left and icon-only tools at the right.
  Every icon button is one `--control-height` square; groups are 8px apart and a
  1px `--glass-line` divider, 17px tall, separates two groups that both have
  content. Tooltips are the side rail's label, below the icon. On a phone the dividers,
  tips and the selection count go, and with `page-head` on the page root the tools
  share the title's row. A toolbar inside a settings section (`.kow-set-body`, Security's Apps and Access keys) keeps
  its own row instead.
- **`Rows`** (`Rows.tsx`) — a hairline-separated list of `<li>` inside a panel.
  It adds no material of its own (no surface inside a surface); the separators
  use `--surface-line`.
- **`Menu`** (`Menu.tsx`) — chrome at menu scale: the `menu` role (light frosted glass,
  see above), a `--radius-panel` panel and 38px rows at
  `--radius-item` (8px), a
  token of its own because a menu row is denser than a nav item and must not
  borrow the pill radius. The panel is portalled to `<body>`, so a table's scroller
  can never clip it. A chosen entry is a neutral white 12% wash with full-strength ink
  (never a check mark); hover is neutral white 12%. The one exception is a `toggle` entry in a menu of actions
  (`role="menuitemcheckbox"`): no wash, ink unchanged, and a `CheckIcon` at the
  right while it is on, because a wash would read as the chosen value of a picker. Menus never nest. `triggerMaterial` puts a chrome
  role on the trigger, for an icon trigger that is quiet at rest and glass on hover (the title page's `.quiet`
  buttons: the `control` role with its fill, blur and edge switched off until hover, focus or open).
  `search` puts a field over a long list (more than 12 entries): it has the focus at once with a mouse, Enter takes the first match, and a
  letter on an entry goes on with the search. On a touch screen the keyboard waits for a tap on the field.
  `container` (a ref) draws the panel into that element instead of `<body>`: the player passes its root, since a
  fullscreen element draws nothing outside itself.
- **AuthCard** (`AuthCard.tsx`): the pre-app card (login, admins only). Backdrop, mark, one `Surface` panel; no new tokens. See `PAGES.md`.
- **Fields** (`Fields.tsx`): `TextInput` (one height, `--well` fill, `--control`
  line), a `textarea` with `.kow-input` (the same fill and line, `--radius-nested` corners, at least two
  `--control-height` tall), `Segmented` (a short row of exclusive choices in one pill, the chosen one
  on `--accent` with `--ground` ink; the optional `labels` map shows other text for a stored value, e.g. `tmdb` as "TMDB"; with `icons` it shows icons only, in square 38px segments, so the
  track is 44px tall like a search field, and each label becomes that option's name and tooltip; the icon version is a
  `--radius-chrome` rounded square, not a pill, and the glass of the chosen option is a neutral `--text` wash (`--radius-item`) with `--text` ink, not the accent; its icons are 20px and the ones that are not chosen are faded), `Checkbox` (a native checkbox under a drawn 20px box: `--well` with a `--control`
  hairline, `--accent` with a `--ground` tick when on, a dash when mixed; the tick draws in with
  `--dur-base`; pass `label` for a row, or `aria-label` for a bare box in a table or tile), `Switch` (a `role="switch"` button; the track
  is `--well` with a `--control` hairline and turns `--accent` when on, the thumb
  `--accent`-side `--ground`), and `ChoiceList` (a vertical radio list where a
  choice can carry a hint, e.g. "Coming soon", or be disabled; its radios line up with the text around the list and the
  hover wash hangs past that edge; `stacked` puts a hint that is a sentence under its
  label, lights the chosen row and keeps that row's box on the edge), and `Select` (the
  standard dropdown: a hairline pill with a muted name, the current value and a
  chevron, opening a single-choice `Menu`; `HeroSelector` is `Select` at hero size).
- **Swatches** (`Swatches.tsx`): a radio group of round colour dots with a name under each, spread across the
  row, for colour choices on a phone (more than `Segmented` holds there). Each dot is `[data-swatch="<id>"]` drawn
  with that element's `--logo-1/2/3` gradient, so its colours come from the stylesheet (`schemes.css`), never the
  component. The chosen dot has a `--text` ring and its name is `--text` at 600. Press and drag to preview, as in
  `Segmented`.

The old vignette recipe (radial header gradient plus a divider fading at both
ends, `--glass-vignette`, `--glass-vignette-soft`, `--glass-divider`) is
superseded and its tokens are removed. The older flat rules below are also
superseded (see "Space, shape, density").

---

Status: leaning, nothing agreed. Values only, no stack, no class names (F3). The
process and the reasons are in `DESIGN.md`. Base: StyleKit's Linear Style, with
changes listed at the end. Contrast ratios were computed (WCAG 2.x relative
luminance), not estimated.

Naming: `DESIGN.md` says a token document would take that name and the plan move
to `DESIGN-PLAN.md`. Not decided, so this file is `TOKENS.md` for now.

## Colour roles

Dark is the first theme. Light uses the same roles. Colour means status or
action, never decoration. Status is always paired with text or an icon.

| Role | Dark | Light | Use |
|---|---|---|---|
| `bg` | `#0a0a0b` | `#fafafa` | Page |
| `surface` | `#111112` (white 3%) | `#ffffff` | Panels, table, inputs |
| `surface-hover` | `#19191a` (white 6%) | `#f1f1f3` | Row and button hover |
| `border` | white 10%, 1px | black 10%, 1px | All dividers and outlines |
| `text` | `#ffffff` | `#09090b` | Primary |
| `text-2` | `#a1a1aa` | `#52525b` | Secondary |
| `text-3` | `#8a8a93` | `#6b6b74` | Muted, labels |
| `accent` | `#5e6ad2` | `#4f5bc4` | Fills: primary button, selection |
| `accent-text` | `#7c87e8` | `#4450b8` | Accent used as text or link |
| `on-accent` | `#ffffff` | `#ffffff` | Text on an accent fill |
| `success` | `#3fb67a` | `#15803d` | Healthy, succeeded |
| `warning` | `#e5a53a` | `#8a5a00` | Stale, degraded, needs a look |
| `danger` | `#f26d6d` | `#c62828` | Failed, unreachable |
| `info` | `#5aa9e6` | `#1d5fa8` | Running, neutral notice |
| `focus` | `#7c87e8` | `#4450b8` | 2px outline, 2px offset |

Focus rings show in keyboard mode only. Write `:focus-visible:where([data-input-mode="keyboard"] *)` (no specificity cost)
in every stylesheet. `installInputModality()` in `main.tsx` sets `data-input-mode` on `<html>`. Text fields (caret fields) keep the
plain `:focus-visible`; `focusRing.test.ts` enforces the rule and lists those exceptions. In script use `isKeyboardFocus(el)`,
not `el.matches(':focus-visible')`.

The ring pulses its `outline-offset` from `--focus-ring-start` (default 10px) to `--focus-ring-rest` (default 2px). To move
a ring, set these two variables, not `outline-offset`. If you set the offset directly, the pulse ends at one place and the ring
then jumps to another. In a box that clips (a scroll list, a collapse), put both values inside the element, with a few px
of room for the spring overshoot (for example `.hm-hit`: -9px to -3px). `focusRing.test.ts` checks this too.

Contrast against `bg` (dark) and `bg` (light), AA needs 4.5 for text:

| Pair | Dark | Light |
|---|---|---|
| `text` | 19.8 | 19.1 |
| `text-2` | 7.7 | 7.4 |
| `text-3` | 5.8 | 5.1 |
| `accent-text` | 6.1 | 6.5 |
| `on-accent` on `accent` | 4.7 | 5.8 |
| `success` | 7.7 | 4.8 |
| `warning` | 9.2 | 5.7 |
| `danger` | 6.8 | 5.4 |
| `info` | 7.8 | 6.2 |

Rules:
- A notice is panel glass with a gradient from `--notice-tint-strong` to `--notice-tint` and a ring of `--notice-line` (both the warning hue,
  mixed from `--warning`) laid over it, so it reads as a message and not as another card.
- One accent. Status colours are not used for buttons or branding.
- A status never relies on colour alone: badge text says the state ("Failed",
  "Running"), and an icon shape differs per state.
- Not yet checked: text on `surface-hover` in both themes, and the focus ring
  against both themes. The table above is against `bg`; against `surface` the
  dark ratios drop by about 0.3 to 0.4 (`text-3` is 5.5) and the light ones rise.

## Type

- Sans: Inter, one family. Tracking slightly tight on headings only.
- Mono: one monospace face, for data only (paths, ids, codecs, log lines,
  durations). Never for labels or buttons. Face not chosen; use the system
  monospace stack until it is.
- Numbers in tables use tabular figures. `body` turns on Inter's `tnum`; our Inter file leaves the hyphen out of that
  feature, because upstream gives it a digit's width and every hyphenated word gets gaps ("lady - in - waiting").

| Role | Size / line | Weight |
|---|---|---|
| Page title | 20 / 28 | 600 |
| Section title | 16 / 24 | 600 |
| Body | 14 / 20 | 400 |
| Table cell, dense | 13 / 20 | 400 |
| Label, caption | 12 / 16 | 500 |
| Data (mono) | 13 / 20 | 400 |

- No hero size. KOW has no marketing page.
- Labels are sentence case, not uppercase, and are not put above every section.
- Line length of running text: 65 to 75 characters.

## Space, shape, density

Superseded by the surfaces above: content panels are now 16px-radius quiet
surfaces with a hairline and a lit top edge, and chrome is glass, not 8px flat
"no shadows". Kept here for the original theme only.

- Grid: 4px. Scale: 4, 8, 12, 16, 24, 32.
- Radius: 6px for controls and badges, 8px for panels. Nothing rounder, no pills
  (status badges are 6px rectangles).
- Border: 1px `border`. Hierarchy comes from borders and `surface`, not shadow.
  No shadows.
- Panels: padding 16px. No panel inside a panel.
- Density levels (between Grafana and Sonarr): table row 32px by default, 28px
  compact. Controls 32px tall. Page padding 16px on narrow screens, 24px above. The client's pages (`.hm`: Home,
  the title page, Watch Party) set their side margin as `--page-x`. It is at least `--page-edge`: `--pad`, or on an ultrawide screen (21:9 and wider,
  above 820px) `--page-x-wide` (3% of the width, 24px to 96px), so the text and the rows are not against the edges. On a
  window wider than the page's body it grows, so the body is at most `--page-w` wide and centred (see Content width). The
  header bar keeps `--pad` from the edges, so it can be wider than the page under it. The art bleeds by `--page-x`.
- Poster cards grow with the window. `--card-px` is 1px up to a 1600x900 window, then the smaller of width / 1600 and
  height / 900, at most 2px. A card's size is a count of it (`168 * var(--card-px) * var(--cs)` for a Home poster), and
  `cardSize.ts` uses the same rule for the width of the image it asks for. The library grid's least column width is
  `168 * var(--card-px) * var(--cs)` on the screen. `--hero-scale` (set on the root by `installHeroScale` in `cardSize.ts`) grows at 60% of the
  card scale's rate, at most 1.2. Every page grows by it above the phone layout, so nothing on a screen is left at a
  different size: the shell's header, side rail and page (`Shell.css`), the Home and title page header bar, hero text and
  buttons, season chips and episode list, the Watch Party pages and the sign-in column. A menu or dropdown takes the
  zoom of the button that opened it (`Menu`). Code that measures the screen inside a zoomed part divides by
  `currentCSSZoom` (the sheen, a drag of a widget). A size that already grows with `--card-px` inside a zoomed page is divided
  by `--hero-scale` (the library grid), or it grows twice. The Home play disc grows with its card (`--card-px * --cs`).
  Overlays grow by it too: a drawer or modal (`Drawer`), a confirm dialog, the preview and the Watch Party panel get a
  width (and a fixed height, when they have one) times `--hero-scale` and zoom their children, so the box keeps its
  `100vw`/`100vh` limits and its corners. An information modal (`.td-details-panel`: a title's, an episode's or a season's
  information) keeps its share of the window instead (`--modal-w-title`, `--modal-h-title`), and only its contents zoom.
  The player is left out (it has its own scaling).
- Container units (`cqw`, `cqh`, `cqi`) inside such a zoom: Safari counts the zoom twice, Chrome once. `installHeroScale`
  measures this once with a hidden box and sets `--cq-fix` on the root next to `--hero-scale`: 1, or 1 / `--hero-scale` in
  an engine that counts twice. Multiply each container unit that is read inside a `--hero-scale` zoom by it
  (`calc(100cqw * var(--cq-fix, 1))`). Do not use it outside such a zoom (the subtitle layer's `cqh` in the player).
- Content width: every admin page's body caps at `--admin-page-w` (1560px) and is centred (`SystemShell.css`), so a
  table or a page of figures (Insights, the Dashboard) does not run across an ultrawide window. Inside that, tables use
  the full width; forms and prose cap at 720px. A settings page (`.kow-set-page`: admin
  Settings, Playback and the other settings pages, Developer, Preferences) caps at `--set-page-w` (1200px) and is centred,
  so on a wide screen a control stays near its name.
  A title page's season chips and episode rows cap at `--title-list-w` (1440px) and are centred the same way. Their side
  padding grows, not a max-width, so the list still scrolls when the pointer is beside the rows.
  Every client page's body caps at `--page-w` (2200px) and is centred. Home, a title and Watch Party (`.hm`) get it from
  `--page-x`, which grows; Search, Discover, the Libraries list and Preferences get it from the Shell (`.canvas > .page`).
  One page has no limit: a library's own grid (`/library/:id`, `Shell`'s `wide`). Do not write a max-width of this kind in a
  page. The art and the header bar are not body: they keep the window's width. Where the body has its full width, the hero's
  text, the headings, the Details and the first card of each row share its left edge (`--td-inset`, `--hero-copy-left`).
  A row of cards (`.hm-row`) runs to the window's edges; where the body is narrower than the window it ends `--row-fade`
  (96px) past the body and its cards fade out over that, so no card is cut in the middle of an empty window.

## Motion

- Smooth and slightly springy. Curves are `--ease-*` tokens and durations `--dur-*` tokens in
  `packages/shared/src/tokens/kow.css`; the full rules, the table of which to use when, and the checklist are in
  `MOTION.md`. No raw `ease`, `cubic-bezier()` or millisecond values in components.
- Motion marks change: a value updating, a job moving state. Nothing animates at
  rest.
- Reduced motion (the person's choice, or the device's): only quick fades and colour changes. See `MOTION.md`.

## States (every screen)

Defined from the checklist in `DESIGN.md`, with the roles above:

| State | Treatment |
|---|---|
| Loading | Skeleton rows at real row height; no spinner over content |
| Empty | One sentence of what is missing and the one action that fixes it |
| Error | `danger` badge, the `error.code` in mono, what to do, a retry |
| Stale | `warning` badge with the age of the data ("updated 2 min ago") |
| Unreachable | Banner: moss address, last success time, retry; data kept, marked stale |
| Partial | Section-level error for the failed part; the rest shows (see `unavailable` in `API.md`) |

## Personality

Linear is restrained, so personality cannot come from decoration. Suggested, not
agreed: the accent, a wordmark for "KOW", and plain wording with a little voice
in empty states and the first-run text. No mascot. Open: a name treatment and
whether the accent stays `#5e6ad2`.

## Changes from the Linear Style kit, and why

- **Light theme added.** The kit forbids light backgrounds. You asked for both.
  The light values here are new and have not been compared with a reference.
- **`text-3` is `#8a8a93`, not the kit's zinc-500 `#71717a`.** The kit's value
  is 4.1:1 on `bg`, which fails AA for text.
- **`accent-text` added.** `#5e6ad2` as text on the dark `bg` is 4.2:1 and
  fails. It stays valid as a fill with white text (4.7).
- **Flat accent button, no gradient.** The kit's indigo-to-violet gradient is on
  the slop list in `DESIGN.md`.
- **Mono face allowed for data.** The kit bans it; paths and ids need alignment.
- **Status colours added.** The kit defines none and bans pink, green and orange
  utility colours. The four here are muted and contrast-checked.
- **Smaller type, no hero.** Body 14px and 13px dense cells; the kit's 36px hero
  is dropped. Uppercase tracked labels dropped (the kit's own checklist warns
  about them).
- **Radius 6 and 8, not 8 only.** Smaller controls read denser.
- **Dropped:** the kit's navigation, hero, card-grid and footer templates, the
  Tailwind class names, and its "refuse" wording, which is written for code
  generators.
- **Kept:** near-black base, 1px translucent borders, no shadows, one accent
  used sparingly, 150ms transitions, Inter, `lg` radius at most.

## Added with the shared tab bar

`SettingsTabs` (`components/SettingsTabs.tsx`, see PAGES.md) and `useQueryTabs`. Classes: `.kow-set-tabs` (the bar and
body as one block), `.kow-set-tabbar` (12px under it; `data-levels` 1 or 2) and `.kow-set-tabbar-end`, and the wide
two-level strip `.kow-set-tabstrip` (`-sub`, `-in`, `-div`; the sub tabs open on `--dur-slow`/`--ease-in-out`).
They replace `.pf-tab-strip*`, `.set-tabbar`, `.logs-tabbar` and `.acq-tabbar`. `Tabs` and `Chips` use manual
activation (no `manual` prop).

## Added with the Downloader page

`TabItem.count` (a small number after a tab's or chip's label while it is above zero: `.kow-tab-count`), `DataTable`
`renderDetail` with `expandedIds` (a second row across the columns under an open row: `tr.dt-detail`) and `Sparkline`
(`admin/components/Sparkline.tsx`: a line with no axes in the accent tone (`--accent`), with the label a screen reader hears; it has no
motion). The page's own classes are `.dlr-*` in `pages/downloader/Downloader.css`; the settings dialog's are `.dlr-set-*`
in `pages/downloader/settings/Settings.css`. `TagsField` (`admin/components/TagsField.tsx`) is the chips input for a
list of tags (Enter or a comma adds, a chip's X removes).

## Added with the Browse page

`Pill` (`neutral|positive|negative|warning|running`, a word with a shape), `FoldToggle` (chevron that
rotates on `--dur-fast`/`--ease-soft`), `PosterArt` (shared material-tile frame for poster images),
`PosterStrip` (one scrolling row of poster cells),
`Spotlight` (a vignette and a glass `sheet` card with an arrow pointing at one element, for a one-time tip; the
caller owns whether it shows; `mark` gives the target the keyboard-focus outline), `useStored`
(JSON in `localStorage`), `ShellItem.sub`, and
the icons `PinIcon`, `ServerIcon`, `ViewSplitIcon`, `ViewShelvesIcon`.

## Added with search views

`ViewListIcon` (pictures with text), `ViewCardsIcon` (tiles) and `ViewTableIcon` (a header line and rows in columns): the icons of `ViewSwitch`, an icon `Segmented`. Discover adds `ViewBandsIcon` (staggered tiles) and `ViewShelvesIcon` (lines that go on past the edge). They are for views only; `TableIcon`, a framed grid, is the database. `PosterGrid` cards are links when the item has an `href` (buttons when it has `onOpen` instead), and a full `https://` poster URL (a
provider poster) is used as it is, without the API base.

## Added with Acquisition

`FormSection` (admin, `components/FormSection.tsx`): a label column (title and a short line, sticky on
desktop, above the content at 1100px and below) beside the content. It uses only `--fs-*`, `--faint`
and `--header-h`. `ProfileDrawer`, `FormatDrawer` and `SizeRow` (`components/`, each with its own CSS) and the profile rows in `pages/Acquisition.css`
and use the same tokens as Settings rows (`--surface-line`, `--muted`, `--faint`, `--accent` for the
cutoff, the "Saved" stamp and a matching format, `--pill-negative-ink` for errors). `Checkbox` with a `label`
prop now has a style (`.kow-check-row`, in `Fields.css`): box and label in one row.

`SettingsCard`, `AddCard` and `TipChip` (admin, `components/SettingsCard.tsx` and `.css`): the card grid on Acquisition.
A card is `--surface` with a `--surface-line` border; on hover the border is `--glass-edge` and the fill `--active`. The
status dot is `--pill-positive-ink` (active) or `--faint`. A chip is outlined; the cutoff chip is filled with `--accent`
and `--ground`; a required chip uses `--pill-positive-*` and a negated chip `--pill-negative-*`. The member tip of a group
chip is `data-material="tip"`. `CloneIcon` (`packages/shared/src/icons/`) is the Clone button. The size slider's track is a
curve (value to the power 1/1.1), and the size-per-hour tip under a size field is also `data-material="tip"`. The profile editor's size rows (`.psize-*`, in `ProfileSizeRow.css`) use `--control` borders, with `--accent` on a row that has its own limits. A "Not built yet" tag (`.acq-soon`, in `Acquisition.css`) uses `--pill-warning-*`.

## Added with the title page download status

`title/AcquisitionStatus.tsx` and `.css` (classes `acq-*`). The progress ring, the bars and the progress button fill use
`--text` (white is "on the way"), with tracks in `color-mix` of `--text`; paused or stalled uses `--warning`, failed
`--negative`, and `--accent` means only "in the library" (the chip and strip segments of held episodes, the complete
check). The status lane and the card text use `--fs-*`, `--muted` and `--faint`. The progress button
is a `--control-height` pill at `--radius-control` (44px in a row at 820px and below, the same as the row's other
buttons; `--phone-action` in the phone sheet) on the `control` material, with its fill width in `--acq-fill`; the card is the `well` material. Bars are `--radius-control`. The season chip
count is `--faint` on a chip at rest and a dark tint on the pressed (white) chip. Transitions use `--dur-*` and
`--ease-*` only. New icons (`packages/shared/src/icons/`, 20px, stroke 1.5): `SwapIcon` (Try another release),
`ClockIcon` (queued, requested) and `WarningIcon` (stalled, failed).

The status pill (`StatusPill`) and the status dialog (`EpisodeStatusDialog`, `acq-dlg-*`) tint the `control` glass with
the stage's tone (`--acq-tone`, mixed into the fill and the edge): `--tone-look` (searching, not found), `--tone-wait`
(waiting for approval), `--text` (queued, downloading), `--tone-check` (verifying), `--tone-move` (importing, adding),
`--warning` (paused, stalled) and `--negative` (failed, import failed). The tone is always shown with a label and an
icon. Green (`--accent`) is not a tone.

## Added with the Watch Party widget

`WatchPartyWidget` (`apps/app/src/watch-party/`, with `WatchPartyWidget.css`): no new tokens. The header button is the round `icon-btn`
with a count badge (`--accent` on `--ground`) and a pulse (`--accent`, `--dur-loop`, `--ease-in-out`) when a prompt waits.
The panel is a `Glass role="menu"` popover, or a `Drawer` on a phone; rows are `data-material="well"`. Marks use
`--pill-neutral-*` and `--pill-warning-*`; errors `--pill-negative-ink`. New icons: `WatchPartyIcon` and `CrownIcon`
(`packages/shared/src/icons/`, 20px, stroke 1.5).
The player overlays (`PlayerWatchParty.css`) use `toast` and `sheet` materials; the member dot is `--warning`, the counter `--control`.
The bottom row of the player's menu puts Invite at the left, a small Settings button (the sliders icon at 1em, as tall as the text) in the middle, and Leave Room at the right. The Settings button uses `--control-height-sm` (`28px`), a small text button in a dense row, and `--fs-xs`.

The header pill (also `WatchPartyWidget.css`): no new tokens. It is always `data-material="control"` glass: a circle out of a room, a pill with the room name in one. With no poster the icon sits right on the glass (no `--well` disc). Hover and open add the `--glass-row-hover` wash. In a room it keeps a
`--glass-line` hairline; Needs you is `--notice-tint` with a `--notice-line` edge. The bars are `--accent`, the avatar
ring `--warning`. The width eases with `--dur-slow` / `--ease-elastic`; parts cross-fade with `--dur-base` /
`--ease-soft`; the bars loop on `--dur-loop` / `--ease-in-out`; the marquee lasts a multiple of `--dur-loop` (longer
text, more turns). The join notice is the pill itself (it grows to show who started what, with a Join button); no card drops down. In the
panel the Now Playing card is a `well`, the empty frame is `pending`, the status dots are `--positive`, `--control` and
`--warning`, the progress fill `--accent` on `--surface-line`. New icons: `InviteIcon`, `LinkIcon`, `PowerIcon`.

## Added with the Watch Party page desk

The Watch Party page on a wide window (`apps/app/src/watch-party/desk/`, `WatchPartyDesk.css`): no tokens. Surfaces are the material roles
`panel` (the screen, the rail, the hero), `tile` (rooms), `pending` (the empty block) and `control` (Room settings, Invite).
People status uses `--positive`, `--warning` and `--muted`. The player in stage mode (`.pl[data-mode="stage"]`,
`PlayerHost.css`) adds no tokens; `.stage-slot` (`player/stage.css`) is a `--radius-panel` 16:9 box.

## Account button

`AccountMenu` (`packages/shared/src/components/`, styles in `Avatar.css`): no new tokens. On desktop it is a
`control` glass pill: a 32px `--accent` disc with `--surface` initials (`--fs-xs`), the first word of the display name
(`--fs-sm`) and a `--muted` chevron. The chevron turns when the menu opens, and the disc grows a little on hover
(`--dur-base` / `--ease-elastic`). Hover and open add the `--glass-row-hover` wash. At phone width (860px and less, and touch tablets) it is
a 44px glass circle with the initials right on the glass in `--text`, and no name or chevron. A photo fills 34px.

## Added with the sign-in redesign

- `--font-display`: Open Sauce Sans Bold (the logo's face, OFL, Latin subset in `assets/fonts/`), falling back to
  `--font`. For the pre-app display title only; nothing else uses it.
- `--phone-bar-h`: `52px`, the row of the phone's floating Back button (`PhoneTopBar.css`), without the top safe area.
- `--phone-tabs-h`: `70px`, the room the phone's floating tab bar takes at the bottom (the 60px bar and its 10px
  margin), without the bottom safe area. Pages pad their foot by it; the mini player sits above it.
- `--sheet-w`: `720px`, the width of a bottom sheet on a touch tablet, where it is a panel in the middle (`Drawer.css`). A title and an episode are pages there (`Drawer variant="page"`), which do not use it.
- `--fs-input-touch`: `16px`, the smallest text in a field on a touch screen (`base.css` applies it under `(hover: none) and (pointer: coarse)`). iOS Safari zooms the whole page into a focused field with smaller text. Do not block zoom in the viewport meta instead.
- `--fs-display`: `clamp(34px, 3vw, 44px)`, the sign-in title. The one size above `--fs-title`.
- `--radius-art`: 28px, the sign-in picture panel. `--inset-art`: 12px, its gap from the window edge.
- `KownipMark` (`packages/shared/src/icons/KownipMark.tsx`): the chevron and glass bar alone, cut from `KownipLogo`
  by hand. Keep them in step when the logo changes.
- Motion: pictures fade in with `--dur-morph` / `--ease-out` and settle from 1.04 scale over `--dur-wash`; strips
  are staggered by 0.6 × `--dur-fast`. Backdrops then drift along their slant, 3% of their height, back and forth
  over `--dur-drift` (40s) with `--ease-drift`; alternate strips move in opposite directions. Reduced motion keeps
  the fade only.
- `KownipName` (`packages/shared/src/icons/KownipName.tsx`): the logo's "kownip." alone, one em tall, so it sits in a
  line of `--font-display` text at the same size (`.auth-name`: `height: 1em; vertical-align: -0.2em`). The sign-in
  title uses it when the server has no name.

## Short windows

`@media (max-height: 500px)`: a phone held sideways, a short laptop window, a zoomed one. The name and Play show
without a scroll. The billboard on Home and on a title page drops its minimum heights (Home's `620px`, the title's
`clamp(572px, …)` and the copy's `340px`): it is as high as the window allows, or as its content when that is more.
The logo box is 72px, the synopsis and tagline are left out, Home's first shelf follows the hero instead of lying over
it, and the phone's and the title sheet's picture is `44svh`. Taller windows are as before. A media query cannot read a
custom property, so the 500px is written where it is used (`HomePage.css`, `TitleDetail.css`).

## Added with the phone sheets

- `--phone-btn-h`: `40px`, a compact phone action: the Home hero's Play and its round Details and More buttons.
- `--phone-action`: `44px`, a round phone action with a label under it (`LabelledActions`), and the Play row's height.
- `--phone-logo-h`: `72px`, the height of the Home hero's clear-art box (the title text uses the same box).
- `--phone-pages-h`: `20px`, the row of the Home hero's page bars.
- `--preview-h` (`188px`) and `--preview-h-tall` (`320px`): the two heights of the picture under a setting (`PreviewStage`,
  `preferences/preview/`). The stage is a `well` with `--radius-tile` corners and `--space-md` inside; `tall` is for a poster in the size it
  has in the app. `DrawnArt` takes its hues from `--accent` and the chart colours, mixed with `--ground` and `--text`.
- The badges on posters (`badges/badges.css`) have no tokens of their own. Dark is `--ground` at 84% under `--text`, light is `--text` at 92%
  under `--ground`, accent is `--accent` under `--ground`. The unwatched count has `--accent` in the dark and light looks, and the
  dark pair in the accent look. The heights are 18, 22 and 26px on a poster under 150px, from 150px and from 260px.
- `--setting-row-h`: `50px`, a row of the grouped settings list (`SettingList.tsx`: `SettingGroup`, `SettingRow`,
  `SettingValueRow`, `SettingSwitchRow`, `SettingStepperRow`, `Stepper`). Groups are `well` boxes; header and footer
  are `--fs-xs` in `--muted`.
- `--field-h`: `40px`, a text field or select in a dialog form (`ModalForm.tsx`), and the button beside one.
  Its box: `--well` fill, `--control` border, `--radius-item` corners; focus rings it in `--text`.
- `--space-2xs` (6px), `--space-md` (16px), `--space-lg` (24px): vertical rhythm of the phone action rows and the
  settings groups.
- `EmptyState` (`packages/shared/src/components/EmptyState.tsx`): centred `--muted` text at `--fs-md`, the icon in
  `--faint`. No new colours.
- Menu rows take `tone: 'danger'` (`--negative`) for an action that removes or ends something.
- `MinusIcon`: the bar of `AddIcon`, for a stepper's Decrease.
- The title sheet's colour wash and the floating X use existing tokens (`--ground` for the dim, the `control`
  material for the X).
- `--grabber`: white 50%, the title sheet's grab pill over its picture (like the phone's home indicator). That sheet
  has no top hairline.

## Colour palette

The Color palette setting (moss, ocean, canyon, nebula, blossom; `data-scheme` on `:root`, set in
`packages/shared/src/tokens/schemes.css`) sets the palette's own colours: `--accent`, `--scan`, the three `--logo` stops
and the three `--backdrop` fields. Neutrals and the status colours (`--positive`, `--negative`, `--warning`, `--fail`, the
pills) do not change with it, so a state keeps its meaning in every palette. A colour that should follow the palette is
derived from those tokens, never written as a value:

- `--selection`: the wash on a marked row (episode list and table). `--accent` and `--logo-3` met halfway in oklch, at
  26% over the ground. `--selection-hover` is the same at 34%. No edge: the wash alone marks the row.

## Logo colours

The logo (`KownipLogo` for sign-in, `KownipWordmark` for the nav bar, in
`packages/shared/src/icons/KownipLogo.tsx`) takes its colours from the page, so it follows the colour palette.

- `--logo-1`, `--logo-2`, `--logo-3`: the accent gradient (light to deep) on the chevron, the k and the dot
  on the i. Each scheme, moss included, sets its own in `schemes.css`. `--logo-2` equals the scheme's
  `--accent`. The values come from `COLOURS` in `design/branding/build.py`: change both together.
- White parts use `currentColor`. The desktop and phone nav bars and the sign-in name use `--text`.

The file is generated by `design/branding/export_react.py` (as JSX, through `svg_jsx.py`). Do not edit it by hand.

## Keyboard keys

`Keycap` (`.keycap`) is a raised key of clear glass: `--key-face` fades to `--key-dish`, the rim and the lit top edge are the glass
tokens, light gathers at the bottom (`--key-glow`), and the side shows under it (`--key-side`). It has no blur, because it sits on
a panel that has one. Use `KeyboardShortcut` for more than one key: it draws a cap for each key. In the lists of shortcuts
(`KeyList`) a key that the person holds down sinks (`pressed`); under reduced motion it does not glide there.

## Buttons with an icon

A `.btn` has 16px at an end with text and 12px at an end with an icon (a direct `svg` child), so that the icon looks centred in the
round end. `controls.css` finds the end itself. Put a label that comes before an icon in a `<span>`, because CSS does not see bare
text. A button that sets its own padding keeps it: make the icon's end 2px to 4px smaller there too.

## Space in a dialog

Every modal, bottom sheet and confirmation uses one scale: `--space-sm` (8px), `--space-md` (16px), `--space-lg` (24px).

- **Inside a group: 8px.** A label, its field and its hint; rows of one list; buttons side by side.
- **Between groups: 24px.** One field with its label and hint is a group. Two sections of a form have a hairline or 40px.
- **One margin.** The title, the body and the buttons start `--modal-pad` from the side: 24px, and 16px on a phone. A box in the
  dialog has the same padding on every side.
- **Room for a thumb.** On a phone the buttons at the end are `--phone-action` (44px) tall.

## Not yet done

- Icon set: one set, not chosen.
- Mono face and the Inter delivery (self-hosted, since KOW may run offline).
- Contrast of the focus ring and of text on `surface-hover`.
- Screenshots of the dashboard against the slop list (review gate in
  `DESIGN.md`).

## Added with the apps that read the library

`OtherApps.css` (admin; Access keys, .strm export, WebDAV, Local mount, Jellyfin apps, SABnzbd apps): no new tokens. A revoked key's row is `--faint` (its pill
`--muted`); card dates are `--faint` at `--fs-sm`. The last run's counts use `--fs-lg` and `--fs-xs`, with errors in
`--pill-negative-ink`; run states use the shared pill tones. The not-https note is `--pill-warning-bg` and
`--pill-warning-ink` at `--radius-item`. Links are `--accent`. `.list-page .pill` in `ListPage.css` now also colours
`.positive`, `.negative` and `.warning` (it used to override them by load order). Icons reused: `KeyIcon`, `LinkIcon`,
`FolderIcon`; new: `DriveIcon` (Local mount). The status block classes are `oa-status-*` (they were `oa-run-*`), for
the export's last run and the mount state. The NFS listener pill sits in `.oa-listener`, its error in
`--pill-negative-ink` at `--fs-sm`; the mounted folder (`.oa-path`) is `--text` at `--fs-sm` and breaks anywhere. Jellyfin apps
(`JellyfinApps.tsx`) adds no classes: it uses `.oa-listener`, `.oa-connect`, `.oa-facts`, `.oa-url` and `.oa-warning`.

## Shared settings parts

`Settings.css` and `PageHeader.css` (shared, `packages/shared/src/components/`): the settings layout that Preferences
and the admin settings pages share. No new tokens. Classes are `kow-set-*` (area, section, intro, group, rows, row,
name, tag, desc, meta, error, control, stamp, extra) and `kow-page-*` (title, lead, leadrow); they replace the admin
`set-*` layout rules, Preferences' `pf-section` and `pf-row-*` rules and Developer's `dev-*` row rules.

- Rows: name `--fs-base` 500; description `--muted` at `--fs-sm`; the meta line `--faint` at `--fs-xs` with the key in
  `--mono`; the error `--pill-negative-ink`; dividers `--surface-line`; the "Saved" stamp `--accent` at `--fs-xs`.
- Tone: `planned` mutes the name to `--muted`; `advanced` sets it in `--fs-sm`, italic, `--faint`. The tag is
  `--faint` at `--fs-xs` in a `--surface-line` ring at `--radius-item`.
- Section intro: title `--fs-lg` 600, line `--faint` at `--fs-sm`, sticky at `--header-h` + 24px.
- Page head: the title is 32px / 38px (28px / 34px on a phone admin page head); the lead `--faint` at `--fs-md`, at
  most 62ch, keeps two lines (three between 760px and 1100px, none on a phone).
- The area fade: out over `--dur-fast` with `--ease-soft` and a 4px drop; in over `--dur-base` with `--ease-out`.
  The stamp fades in over `--dur-base`. Reduced motion keeps both fades, without the drop.
- Breakpoints: sections stack at 1100px (Developer too, which used 860px); a row's control drops under its text at
  860px; at 760px the stamp moves onto the name row.

## Added with the Downloads tables

`AcquisitionDownloads.css` (admin; the Downloads page's Queue, History, Blocklist and one request's downloads), on a `dt-flat`
DataTable with the `dl-table` class:

- `--row-h-dense`: `48px`, a one-line table row, as in sonarr. Cells are padded `--space-2xs` by `--gap`, text at
  `--fs-sm`. Text that does not fit ends in an ellipsis; the cell's hover text has it whole.
- A cell's main text is `--text` at weight 500. The table leaves out the second line of Title (the release name)
  and Grabbed (the client); the card layout shows them. Episode shows `3x12 (60) · Episode title` on one line, the
  title `--faint`. The anime number of an episode is `--muted`. Quality is the neutral `.pill` (`--pill-neutral-bg` /
  `--pill-neutral-ink`) at 24px and `--fs-xs`; a result is a toned `.pill` of the same size, then the reason
  `--faint`. A blocklist reason is `--muted` at `--fs-sm`.
- Status, on one line: the word in its tone (`--pill-positive-ink`, `--pill-warning-ink`, `--pill-negative-ink` or
  `--muted`, set as `--tone` by `.tone-*`), the detail `--faint` at `--fs-xs` (`--pill-negative-ink` at 80% for an
  error), the percent `--muted` in tabular numbers at the end. Under them, a 3px bar at `--radius-control` with a
  `--surface-line` track and a `--tone` fill (its width moves over `--dur-base` with `--ease-soft`).
- The summary line over a table: `--faint` at `--fs-sm`, the numbers `--text` at weight 600 (needs you in
  `--pill-negative-ink`), the parts split by 1px `--surface-line` rules.
- Formats: chips on one line (22px), at `--radius-control` and `--fs-xs`. A custom format is `--pill-positive-bg` / `--pill-positive-ink`
  with its score at `--fs-2xs`, opacity .75; a language has a `--surface-line` border and `--muted` text.
- A linked title or episode underlines on hover; its focus ring is a 2px `--text` outline.
- Pause, Resume and Remove (and the blocklist's Remove) are `.icon-btn` at `--control-height`. With a pointer at table width they fade in
  (`--dur-fast`, `--ease-soft`) on the hovered or focused row.

## Added with the Insights charts

- `--chart-1` to `--chart-6`: the hues for kinds of things. They are the hue families of the colour palettes
  (`schemes.css`), a step darker, so they sit with every `--accent`, and they do not change with the palette.

  | Token | Value | Hue | Means (`CHART_COLOR`) |
  |---|---|---|---|
  | `--chart-1` | #09846f | teal | direct play |
  | `--chart-2` | #ae6408 | canyon | transcode |
  | `--chart-3` | #16a1e9 | ocean | direct stream; issues reported |
  | `--chart-4` | #7268cd | nebula | movies |
  | `--chart-5` | #65ac4b | moss | shows and episodes |
  | `--chart-6` | #c678b0 | blossom | free |

  Any two can touch. The dataviz validator passes all pairs on the `data` surface over every palette's backdrop
  (#141415 to #1a1718): lightness band, chroma, colour blindness (worst ΔE 9.6, target 8), normal vision (worst 15.4,
  floor 15), contrast at least 3:1. After a change to a hue or to `--surface-data`, run it again:
  `validate_palette.js "<the six>" --mode dark --surface "#1a1718" --pairs all`.
- A chart of one series, and a total, uses `--accent`. `--positive`, `--warning` and `--negative` keep their meaning: in a
  chart only `failed` takes one (`--negative`), always with its own shape or a name beside it.
- Marks only: text never takes a chart colour.
- `--chart-scale-1` to `--chart-scale-5`: how much (the heatmap). The accent at 42, 56, 70, 85 and 100% over #111, so it
  follows the palette. Every step is visibly brighter than the one before, and step 1 is at least 2:1 on the surface, in
  all five palettes. `--chart-track`: an empty cell, and the unfilled part of a bar.
- `--chart-h` (200px): the plot height of a chart on a page (columns, lines, the heatmap's grid). `--chart-h-min` (72px): the smallest plot of a
  compact chart, which fills its box. `--chart-bar-h` (6px): a thin bar (a ranked list, a meter, a job's progress);
  `--chart-bar-h-dense` (4px) in a dense row.
- `--widget-row` (160px): one row of the Dashboard's grid, the height of a 1 × 1 widget. One of two rows has the gap too.
- `--chart-tip-w` (240px): the widest a chart tooltip grows. `--chart-gap` (2px): the gap between touching marks
  (stacked parts, heatmap cells). `--chart-line-w` (2px): the line of a line chart and its key. `--chart-key` (10px): a
  colour key. `--radius-mark` (4px): the rounded end of a mark (a column top, a heatmap cell, a key). The SVG needs
  numbers: `MARK` in `chartScale.ts` repeats three of these, and a test keeps them equal.
- `--surface-data`: the fill of the `data` material role (MATERIALS.md), rgba(22, 22, 23, 0.9).

## Added with the Insights page layout

- `--admin-page-w` (1560px): the widest an admin page's body grows (all admin pages, `SystemShell.css`), centred on a
  wide screen. It was `--data-page-w`, for Insights only.
- `styles/controls.css` loads before every component (first import of `main.tsx`), so one class is enough for a component to size
  its own button. On a phone a button stays at least `--control-height` high.
- `.btn.ghost` (`styles/controls.css`): a text button with no line at rest and `--muted` ink, `--text` and the
  `--raised` wash on hover. It sits beside an outlined `.btn` for the quieter action (Reset beside Refresh).
- `LineTabs` (`admin/components/LineTabs.tsx`): text tabs at `--fs-md` on a `--surface-line` hairline, `--muted` ink,
  `--text` for the open tab, with a `--chart-gap` line in `--text` under it that fades in (`--dur-base`, `--ease-soft`). The bar scrolls sideways when the
  tabs do not fit, and an edge that hides tabs fades out over `--space-lg` (a mask). For a page of data; a settings
  page keeps `SettingsTabs`.
- `PresetGroup` (`admin/components/PresetGroup.tsx`): a row of preset buttons (`aria-pressed`) in one `--control`
  hairline capsule at `--control-height`; the pressed one has an `--accent` wash (28%) and `--text` ink. For more
  presets than `Segmented` holds.
- `CalendarIcon` (`packages/shared/src/icons/`): the range menu's button on Insights and Playback.

## Added with the Libraries card redesign

- `--fs-xl`: `22.5px`, between `--fs-lg` and `--fs-title`. The number strip in a library's unfolded details.
- `ProgressBar` (`admin/components/ProgressBar.tsx`) draws the thin bar (`--chart-bar-h` on `--chart-track`, the fill in
  `--accent`) and its text line by itself; a page's own rules win over it. It takes `variant="line"`: only the track (2px, `--glass-line`), the fill in
  `--accent`, with no text line. With `indeterminate` the ARIA value is left out and a 40% segment crosses the track with
  `kow-bar-sweep` (reduced motion pulses the whole track with `--reduced-pulse`). The Libraries card uses it as the
  header's lower edge.
- Running pill with a known total (`RunPill` in `pages/LibraryStatus.tsx`, styles in `ListPage.css`): `.pill-ring`, a
  14px determinate ring (`conic-gradient` of `--accent` over `--glass-line`, masked, from `--pill-p`), and `.pill-pct`
  in `--muted`. `.list-page .pill` has `max-inline-size: 100%`, so a pill never leaves its cell; the label ellipsises.
- Card header hover (`.library-card-hl`, `LibraryCards.css`): one `--glass-row-hover` pane per row, behind the content,
  clipped to the zone under the pointer with the row's `--radius-panel` (`clip-path: inset(... round ...)`). The clip
  moves over `--dur-base` with `--ease-elastic`; the pane fades over `--dur-fast` with `--ease-soft`. No new tokens.
- Card subtitle (`.library-card-progress-note`): `--muted` at `--fs-xs`, tabular numbers; the failed count is `--pill-negative-ink`.
- Details: "Needs attention" is a `well` list (`.lib-attention`, `.lib-group` rows) with `StateRingIcon` rows and a
  `--pill-negative-ink` `StateTriangleIcon` row for failed files; the facts strip is `.lib-facts` (`--faint` labels,
  `--muted` sub lines at `--fs-xs`).

## Added with the session tables' client marks

- Brand marks (`packages/shared/src/icons/brands/`, `BrandMark` with a `BrandId`): browsers, platforms and apps
  (Safari, Chrome, Firefox, Opera, Brave, Vivaldi, Apple, Android, Roku, LG, Infuse, Jellyfin), copied from Simple
  Icons (simpleicons.org), one file per mark. They are the one exception to the stroke-icon rule: a filled shape in a
  24px box (`BrandFrame`, `fill="currentColor"`), as Simple Icons draws it. Do not draw a brand mark by hand: a brand
  that Simple Icons does not have, or has only as a wordmark too small to read at icon size (Edge, Samsung, Fire TV,
  Plezy), gets a generic icon. Credit each mark's licence in `packages/shared/THIRD-PARTY.md`.
- `ClientCell` (`admin/pages/insights/SessionCells.tsx`): the mark at one em in `--muted`, centred on the name's first
  line (a `1lh` box), `--space-2xs` before the name.

## Added with the calendar

- `--cal-row-min`: `126px`, the least height of a week in the month: the day number, two releases and `+n more`.
- `--cal-chip-h`: `36px`, a release in a day of the month with the gap under it. `--cal-more-h`: `20px`, the `+n more` line.
  `MonthGrid.tsx` reads both to find how many releases fit, so a change here needs no change in the script.
- `--cal-next-w`: `340px`, the Up next column beside the month and the week.
- `--cal-add-h`: `720px`, the fixed height of the Add shows modal (up to the window), so its lists never resize it.

## Added with the details window

- Three durations for its scenes: `--dur-scene`, `--dur-scene-fade`, `--dur-scene-drift` (MOTION.md). No new colours: the shade
  under the words is made of `--surface` and `--ground`, the match `--accent`, and the rating the gold of every rating.
- The window sets three lengths of its own (`search/card/TitleView.css`): `--rqc-pad`, the space at both sides that the hero, the
  shelves and the trailers share; `--rqc-h`, the height of the window, from which the hero takes its own; and `--rqc-dot`, the
  space around the dots of the facts line. Each length in container units is multiplied by `--cq-fix`.
