# Materials

Every translucent surface in KOW is one material role. A component names a role; it carries no look
of its own (no fill, blur, border or shadow). The roles and their properties are typed in
`packages/shared/src/materials/materials.ts`; the recipe that paints them is
`packages/shared/src/materials/materials.css`; a theme supplies the values once in
`packages/shared/src/tokens/themes/<name>.css`.

Glass is for the floating chrome layer only. Content is a quiet surface. Never glass on glass.

## Roles

| Role | Layer | Used by |
|---|---|---|
| `bar` | glass | `Header` (`.topbar`, painted on its `::before`) |
| `side rail` | glass | `Sidebar` (`.side-rail`: the phone tab bar; the wide side rail is boxless and resets it) |
| `menu` | glass | `Menu`; the confirmation dialog (`ConfirmDialog`) |
| `sheet` | glass | `Drawer` |
| `toast` | glass | `Toast` |
| `tip` | glass | Tooltips in `Toolbar`, `Menu` and `Sidebar`, the title page's `data-tip` tips, the `Spotlight` card (both through `TipShape`) |
| `control` | glass | `Tabs` (the capsule), the title page's download progress button (`.acq-pbtn`). Its lit states — the tab and side rail capsules, lit icon buttons, the header search field and avatar — keep their own state washes, see below |
| `panel` | content | `Surface` panel, `Panel`. Not lit: the sheen is for the controls inside it |
| `tile` | content | `Surface` tile, `Tile` |
| `data` | content | What holds figures and charts: the shared stat `Tile`, the cards of Insights, the Dashboard's widgets. Nearly opaque, one hairline, no lit edge and no sheen, so numbers and chart colours look the same over every backdrop |
| `pending` | content | `Surface` pending (the dashboard's "Not available yet" section) |
| `well` | content | Nested rows: list-page stats, failed-file and job lists, `.nest` lists, the title page's download card (`.acq-card`) |
| `edge` | none | A control that sits on a glass surface and must not add glass of its own: the chevron that unfolds the Metadata Server row, and the `Switch` track. No fill, blur, line or shadow, so it takes no theme tokens; only the lit edge from the sheen |

`well` is in the contract because it is a distinct darker content material used in several places,
not a variation of `panel`.

**States stay with the component.** MATERIALS.md's contract covers the resting look. A hover or a
selection is stronger than the role: a lit icon button, the side rail and tab capsules, the header search
field and avatar, and the list pages' empty state each keep their own fill and their own `:hover`
rule. Those rules read the role's tokens (`--mat-control-fill`, `--mat-control-blur`) instead of
copying a fill, and the `control` role's lit state is the one place a component still declares a
`backdrop-filter` — it says so with a `material-allow:` comment, which the test recognises.

**ConfirmDialog.** The confirmation dialog maps to `sheet`: heavy glass, `blur(56px) saturate(1.6)` and
`--radius-panel`. It used to map to `menu`, which is now the lighter dropdown glass below.

**Menus.** The `menu` role is the dropdown styling from the title-page mock-ups: `--glass-menu` (18,18,18 at
58%) with `--glass-blur`, no dim underneath, `--radius-panel` and `--shadow-float`. Rows are 38px at
`--fs-sm` in full ink, hover is a white 12% wash, icons stay muted.

**Tips.** Every tip is glass: a grey fill (`64,64,70` at 55%) under `blur(24px) saturate(1.8)`, a lit top edge
(white 42%), a 16% hairline and a drop shadow. It is lighter than the page and the chrome under it, so a tip stands
out; the old near-black `17,17,17` blended in (a user request). A tip that points at something draws the role through
`TipShape`: one glass layer clipped to the box and its arrow, so the blur runs under the arrow too, with the line, the
lit edge and the shadow drawn round the whole outline.

## Properties

Every role defines all eight. Content roles set `blur` to `none`, so the contract is uniform.

| Property | Meaning |
|---|---|
| `fill` | the translucent colour laid over the backdrop |
| `base` | the dim layer under the fill, or `transparent` |
| `blur` | the `backdrop-filter`, or `none` |
| `line` | the hairline border colour |
| `edge` | the brighter 1px top edge |
| `shadow` | the outer shadow, or `none` (the edge is separate) |
| `radius` | the role's canonical corner radius |
| `fallback` | the opaque fill used without `backdrop-filter` or with reduced transparency |

The eight properties are colours and lengths, not a box model, so the recipe paints them in three
shapes, one per layer: chrome draws a real 1px border and an inset top hairline over its drop
shadow; `panel` and `tile` draw the line as an inset ring and the edge as the `::before` hairline
that fades at the corners (a border would take 2px of layout); `data` draws only the ring; `pending` is dashed and `well` has no
line. A role whose `base` is `transparent` paints the fill alone, and one whose `edge` or `shadow`
is `transparent`/`none` does not paint that layer.

## Token naming

`--mat-<role>-<property>`, for example `--mat-sheet-blur`. `materialToken(role, prop)` returns the
name, and the role and property lists are typed, so a typo fails at compile time:

```ts
materialToken('sheet', 'blur') // '--mat-sheet-blur'
```

## How a component selects a role

A React component selects a role; a plain element gets the same attribute. No component CSS paints
the recipe.

```tsx
<Glass role="sheet">…</Glass>          // data-material="sheet", chrome only
<Surface variant="panel">…</Surface>   // data-material="panel", content only
<nav className="side-rail" data-material="side-rail">…</nav>
```

`Glass` takes a `role` (`GLASS_ROLES`); `Surface` takes a `variant` (`CONTENT_ROLES`: `panel`,
`tile`, `data`, `pending`, `well`) so its existing call sites keep their props. Both keep their
`kow-glass`/`kow-surface` class names for the box and the ink. `GLASS_ROLES` and `CONTENT_ROLES`
together are `MATERIAL_ROLES`, in this file's order; a test checks the split.

The component keeps its layout (position, size, spacing) and any shape a breakpoint changes: the
phone bar's 34px/30px corners, the tab capsule's 999px, the drawer's frameless phone state. The
phone's floating selection group is toast-like glass but not the toast recipe (its radius and
tucked shadow differ), so it keeps its own recipe with a `material-allow:` comment until the
contract grows a role for it.

## Where the recipe lives, and the fallbacks

`packages/shared/src/materials/materials.css`, imported from `packages/shared/src/styles.css`, which both apps import. It paints every role
from the tokens and owns the fallbacks. The opaque switch is four flags on `:root`, each a pair where
one is `initial` and the other empty: `--mat-chrome-live`/`--mat-chrome-solid` and
`--mat-all-live`/`--mat-all-solid`, and a declaration reads
`var(--mat-chrome-live, A) var(--mat-chrome-solid, B)`, which is `A` normally and `B` when the pair
flips. They flip in three places: the unsupported-backdrop query (chrome only), 
`prefers-reduced-transparency: reduce` unless `<html data-reduce-transparency="off">`, and
`<html data-reduce-transparency="on">` (both flags). The chrome roles fall back to their opaque token
when the browser has no `backdrop-filter`; every role does under reduced transparency. A component
that needs a fallback uses the same pair form and never its own media query. A test fails if any
other CSS under `packages/shared/src` and `apps/*/src` declares a `backdrop-filter`, unless the line is `none` or carries a
`material-allow:` comment (for example `control`'s lit state). An allowed blur still uses the pair form, and nothing but
`materials.css`, `look.ts` and `motion/reducedMotion.ts` asks the device for less transparency or motion: two more tests check that.

## Blur strength

Preferences, Appearance, Effects has **Blur strength** (`blur` in `look.ts`, kept in this browser). Low and High set `data-blur` on
`<html>`. Medium sets nothing and is the look in this file.

- `--blur-scale` multiplies the radius of every blur of glass: write `blur(calc(36px * var(--blur-scale)))`. A test fails on a fixed radius.
- `--blur-veil` is added to the opacity of the dark see-through fills in Low, so that text stays readable over sharper shapes.
- The radius alone does not make a page faster. On an M5 Pro, 12 large panes at 2560x1440 and 2x cost about 30% of the GPU at 36px,
  30% at 6px, 38% at 11px and 20% with no blur: Chrome makes the picture smaller before a large blur. The number of blurred layers
  sets the cost. So Low also takes the blur off `control` and `tip` (in the theme, with a denser fill): Home has 3 blurred layers
  instead of 25, a title page 3 instead of 14.
- Reduce transparency wins: there is no blur, and the setting is off and says why (`useReducedTransparency`).

## Liquid glass of the player

The player's buttons keep `data-material="control"`. Where the browser can do it, one canvas draws their panes from the video
instead of `backdrop-filter` (`apps/app/src/player/glass/`). It is for the player only: a page has no single picture to read, and the
canvas would cost it far more than the CSS glass. Menus, sheets and tips keep their material, so there is no glass on glass.

- **Layers.** `.pl-glass` lies over the picture and the fades, and under the controls. `data-glass` on the player says that it draws
  now. `glass.css` then takes the button's own paint off (`--mat-control-*`, `--pl-scrim-share`, `--pl-veil`). The buttons keep
  their place, size, name, focus ring and icon.
- **One frame.** The video is drawn to a small 2D canvas, and that goes to WebGL one time for each frame of the film. The blur runs one time for all
  buttons. Read the video only through the 2D canvas: straight to WebGL, Chrome gives an HDR film grey colours.
- **When it runs.** Only while a button shows and the film has a new frame, a button moves or a setting changes. With the
  controls hidden, or a paused film, nothing runs. `player-glass` (verify-kownip) checks both.
- **Lengths** are shares of the picture's size, so the glass looks the same in the corner card and in a full window.
- **Icons.** The glass covers less of the film than the CSS look, so the icon has a dark edge of its own. The shader still adds black under
  the icon on a bright film (`LIMIT` and `CEIL` of `scrim.ts`, times `cover`).
- **The plain buttons stay** with no WebGL2 on a GPU, with Reduce transparency, with a film that the page may not read (until the next film), after
  a third lost WebGL context, and on a device that is too slow (`Pace` in `support.ts`): more than half of the last 24 drawings
  took more than 8 ms on the CPU or on the GPU, or the video lost 10 in 100 frames more than it does with the controls hidden, in two
  windows of 48 frames after each other.
- **Lost frames count only in steady play** (`videoSource` in `sources.ts`). A video that waited for data loses the frames that are late by
  then, with the glass and without. So nothing counts while the video waits, starts, jumps, changes its size or speed or has sound but no
  new pictures, for 3 seconds after that, or in a hidden page.
- **How long "too slow" lasts.** The first time, until another film or stream comes in: the device can have been busy with something else.
  The second time, until the page loads again or the viewer turns the glass off and on, so a slow device does not stutter in each film.
- **No flash.** The buttons lose their own paint only after the first drawing, and get it back in the same step that hides the canvas.

The values are in Preferences, Player, Video, **Glass buttons** (`settings.ts`, kept in this browser). `Balanced`, the default, is
clearer and less soft than liquid-glass-js itself (transparency 80, the others 50): the shapes of the film show inside a button. Transparency also changes the plain buttons (`plainLook`); its default leaves them as they were.

## Fading glass

Fade the glass element itself, never an element around it. An element with `opacity` below 1 (or a `filter` or a `mask`) cuts its
children off from the page behind them, so glass in it shows with no blur until the fade ends, and then the blur appears at
once. To show and hide a group of glass controls, set a custom property on the group and let each control read it
(`--pl-shown` in `PlayerHost.css`).

A `view-transition-name` cuts an element off in the same way, also at rest. Set it only while a transition runs
(`:root[data-slide] .topbar`), or the glass in the element has nothing to blur. A test checks the stylesheets.

## Adding a theme

1. Copy `packages/shared/src/tokens/themes/glass.css` to `.../themes/<name>.css`.
2. Change the selector to `:root[data-theme="<name>"]` and set the values. Keep every token.
3. Import it from `packages/shared/src/styles.css`, or ship it as the only theme if it replaces glass.
4. Run `npm test` from `kow/`: it reads every file under `packages/shared/src/tokens/themes/` and fails on a missing token
   or a `--mat-*` name outside the contract.

A theme is token values only. It does not target components.

## Sheen

The lit edges of every chrome and content role except tip, data, pending, well and panel (and `edge`, which is only a lit edge) brighten near the
pointer, as if a light followed it. It is part of the recipe: `materials.css` paints a masked 1px ring on `::after`
from `--sheen-rim` and `--sheen-radius` (tokens in `kow.css`), and `materials/sheen.ts`'s `installSheen()`,
called once from each app's `main.tsx`, writes `--sheen-x`, `--sheen-y` and `--sheen-o` on each lit element. It
is deliberately subtle, and a component never writes its own. It only runs for a mouse or trackpad
(`hover: hover` and `pointer: fine`) and not under reduced motion, so phones and TVs keep the static
edge. A phone app can drive the same variables from the gyroscope instead. Large surfaces (tile, sheet) use the stronger `--sheen-*-large` tokens: a thin faint edge vanishes on a big card.
To make a surface react,
give it a role; there is nothing else to add.

Under the pointer a clickable item's whole edge lights (`data-sheen-in`, set by `installSheen()`) to the same level as the
spot's peak; the spot gives way to it so the edge never goes brighter than that. A tile inside a button or link counts
the whole control, caption included. Things that are not clickable (the hero) only get the spot. A panel gets no sheen at
all: it only holds controls, and the controls in it (segmented choices, switches) light on their own.

**What the light says.** The shimmer (the spot of light moving along a glass edge) means the component can be
interacted with. The whole edge lighting (`data-sheen-in`) means it can be clicked. A disabled control is neither,
so it has no shimmer, no edge highlight and no hover wash: it turns the pointer off and drops the sheen
(`.kow-segmented[data-disabled]`, `.kow-switch:disabled` and `.kow-check` in `Fields.css` are the pattern). Never leave the shimmer on
something that does nothing.
