# KOW motion

Every animation in KOW should feel smooth and slightly springy, never linear and never
the browser default. Curves come from [easingwizard.com](https://easingwizard.com) (Bézier,
Spring, Overshoot families), stored as tokens in `packages/shared/src/tokens/kow.css`.

## The rule

1. **Never write `ease`, `ease-in`, `ease-out`, `ease-in-out` or `linear`** as a timing function,
   and never write a raw `cubic-bezier(...)` or `linear(...)` in a component. Use an `--ease-*`
   token.
2. **Never write a raw duration** in a transition or animation. Use a `--dur-*` token.
3. **Under reduced motion nothing slides or zooms; things only fade.** `base.css` does this for every
   element. A new animation is still by default: let it fade instead when it shows something that
   arrives or leaves (see Reduced motion). Never write the `prefers-reduced-motion` media query.
4. **Animate `transform`, `translate`, `scale`, `opacity` and colours.** Not `width`, `height`,
   `top`, `left`, except where a component already does (grid columns in `AppShell`, the width of the
   `Tabs` bar when tabs come or go and of the Watch Party header pill; the Home search panel eases its width, result height and poster size through registered custom properties).
5. Motion marks change: something arriving, leaving, moving or being toggled. Nothing animates at
   rest, except in three places. The pictures of a title's page take turns (see "The pictures of a title's page"). The swipe preview in Preferences (`SwipeDemo`) repeats in view, and has a pause button (the
   other previews of settings play once: `PreviewStage`, PAGES.md). The
   widgets of the Dashboard wiggle in edit mode, which says that they can be moved (see Wiggle). Hover must not restyle, only expand.

## Tokens

| Token | Curve | Use for |
|---|---|---|
| `--ease-out` | `0.22, 1, 0.36, 1` | **Default.** Things arriving: drawers, pages, menus, fades in |
| `--ease-in-out` | `0.32, 0.72, 0, 1` | Things travelling between two places: a bar that changes its width, header hide/show, layout shifts |
| `--ease-soft` | `0.33, 1, 0.68, 1` | Quiet changes: tooltips, hover colour, exits |
| `--ease-overshoot` | `0.34, 1.56, 0.64, 1` | A small pop: toggles snapping on, a lock closing, badges appearing |
| `--ease-elastic` | `0.32, 1.4, 0.5, 1` | Lively scale: icon growth, press release |
| `--ease-press` | `0.34, 1.8, 0.5, 1` | The release of a press (`installPress` draws it for everything that can be clicked) |
| `--ease-spring` | `linear()` spring | Rare hero moments that should visibly wobble. Max one per screen |

| Token | Value | Use for |
|---|---|---|
| `--dur-fast` | 150ms | Colour, opacity, hover |
| `--dur-stagger` | 30ms | The step between items that arrive one after another (a `transition-delay`, not a duration): the title actions row |
| `--dur-base` | 220ms | Small movement, tooltips, toggles |
| `--dur-slow` | 380ms | Things that travel a distance, layout shifts |
| `--dur-morph` | 700ms | A picture travelling between two layouts (a card growing into the title hero, and back), with `--ease-in-out` |
| `--dur-swing` | 260ms | Half a swing of a widget that wiggles in edit mode, with `--ease-drift` |
| `--dur-loop` | 1100ms | One turn of a loading indicator that repeats while something is awaited, with `--ease-in-out` so it surges and settles instead of spinning at one speed |
| `--dur-loop-slow` | 1800ms | One pass of a slow sweep across a progress bar (the highlight on a running job), with `--ease-in-out` |
| `--dur-instant` | 70ms | The way in of a press, before anything else moves |
| `--stagger-step` | 120ms | The step between rows of a loading list that pulse one after another, and between the rows of a Discover page that fly in (a delay, written `calc(var(--stagger-step) * n)`) |
| `--dur-wash` | 900ms | A colour change across the whole screen (the backdrop moving to a new scheme), with `--ease-soft` |

| `--dur-shimmer` | 7s | One turn of the light around the best title of a Discover band, with `--ease-turn` (linear). It moves at rest, as only the sign-in posters and the pictures of a title's page do: the owner asked for it (decision 19). It moves only while it is on the screen (`data-live`), and is a still ring under reduced motion |
| `--dur-scene` | 6s | How long a picture stays at the top of a title's page. Its bar fills in this time with `--ease-turn`, and the end of that animation is what turns to the next scene |
| `--dur-scene-fade` | 1300ms | One scene fading in over the one before it |
| `--dur-scene-drift` | 7500ms | The slow zoom of a scene, 1.02 to 1.11: its time and the fade into the next one |
| `--dur-reduced` | 150ms | Every movement duration under reduced motion. Only `base.css` uses it |

`--ease-spring` is a hand-approximated spring (replace it with an easingwizard.com export if it looks off) written as a `linear()` easing, so it needs a longer duration than the Béziers
(`--dur-slow` or more) to show its settles. Browsers without `linear()` drop the declaration;
put a Bézier fallback on the line before it.

## Choosing

- Entering → `--ease-out`. Leaving → `--ease-soft`, shorter than the entrance.
- Moving a thing from A to B → `--ease-in-out`.
- Toggling or confirming something small → `--ease-overshoot`.
- Scaling in response to the pointer → `--ease-elastic`.
- A press → nothing to write. See "The press" below.
- Colour and opacity only → `--ease-soft` at `--dur-fast`. No overshoot on colour: it can't
  overshoot visibly and looks like a flicker.
- A chart that arrives (`Charts.css`): the columns grow from the baseline (`--dur-slow`, `--ease-out`), lines, bars and cells fade
  in. It runs once, when the chart appears; new figures in a chart on screen do not move. The column under the pointer gets a
  wash behind it and keeps its colour.
- A choice that makes the page render a lot (`ViewSwitch`): show the choice first and tell the page after that frame is
  painted. The glass fades with `opacity` only, so the browser goes on with it while the page renders.
- The chosen item of a bar (the side rail, tabs, a `Segmented` with words): each item has its own glass, and it fades in and out with
  `--dur-base` and `--ease-soft`. No glass moves between items (see PAGES.md). One glass does: a `Segmented` with icons
  (the list and table switch) has one glass that jumps on `SPRING.bouncy`. Two are not glass and
  slide on `SPRING.travel`: the line of `LineTabs`, and the open tab of a phone folder (`FolderTabs`).
- Turning a page of a table (`DataTable`): the new rows slide in from the side the page lies on; the chevron of the pressed
  arrow is pushed that way and springs back (`Pagination.css`).
- Keep overshoot to roughly 10% past the target (scale 1 → 1.1 at most for UI). More reads as a toy.
- Pointer-tracking motion (scrub, drag) has no transition while the pointer is down; the
  transition returns on release.

## Wiggle

Only the edit mode of the Dashboard has it (`Dashboard.css`, `useWiggle.ts`). The corner of every widget moves 1.3px to each side, so
the angle gets smaller as the widget gets larger: 0.5 degrees for one cell, much less for a full row. Each widget has its own phase
and pace. Only `rotate` moves, on the content and the veil over it; the buttons stay still. It is paused while a widget is
dragged or resized, while a menu or a dialog is open, and for widgets off the screen. A held widget is straight. Done and Cancel end it,
and under reduced motion there is none. Do not use it anywhere else.

## Springs in a script

A thing that is pushed or let go while it moves needs its speed, and a CSS curve has none. `packages/shared/src/motion/spring.ts`
makes those movements. It writes a `translate` (or a `clip-path`) with the Web Animations API, so the browser runs it without a
layout. Do not write another spring, and do not add a library for one.

| `SPRING` | Response, damping | Use for |
|---|---|---|
| `travel` | 0.42 s, 0.88 | A thing that makes room for another one (the widgets of the Dashboard), or the mark of the open tab that goes to another (`LineTabs`, `FolderTabs`) |
| `settle` | 0.36 s, 0.8 | A thing that was let go |
| `sheet` | 0.45 s, 0.95 | A bottom sheet or a page that comes, goes or is let go. It does not pass its place |
| `bouncy` | 0.4 s, 0.55 | A small thing that shows a choice: the glass of an icon `Segmented`, the icon of a button that changed its state. It passes its place by about an eighth of the way |

`glide(el, { from, speed, spring, frame })` lets an element glide to its place. To interrupt it, give what `glideAt(el)` says to the
next `glide`: it goes on from where it is, as fast as it moves. Under reduced motion the element is in its place at once.

## Bottom sheets

`sheetMotion.ts` moves a bottom `Drawer`. A finger can take the sheet at any moment, and it leaves the finger at the finger's speed. The X,
the backdrop, Escape and Cancel (`DrawerCancel`) slide it out too. The dim of the page is bound to the sheet's place. A sheet under another one
steps back to 0.94 of its size. The script writes `translate` and `opacity` on the two elements, not a custom property: a custom
property makes the browser restyle all that is in the sheet on each step.

## Pages on a touch screen

A title on a tablet, and an episode on every touch screen, is a page of the whole screen (`Drawer variant="page"`). `sheetMotion.ts` moves it
sideways with the same spring (`SPRING.sheet`): in from the right, out to the right, and with the finger in both directions
(`gesture/pagePull.ts`). The dim of the page below is bound to its place. What opens from a card comes in two steps: the title, and then the
episode, as soon as the title stands. Under reduced motion a page fades in and out, and it still follows a finger. A Back that the browser showed
itself moves nothing again.

## Backdrops

The picture at the top of Home and of a title dims to half while it scrolls away (`apps/app/src/phone/backdropScroll.css`). With a mouse it also lags
the page by 0.4 of the scroll. On a touch screen it does not: a finger can stop a fast scroll at once, and a lagging picture comes to rest after
the page.

## Menus and dropdowns

A panel that a button opens has the class `kow-pop` on its glass (`motion/pop.css`), and `usePop` and `growFrom` (`motion/pop.ts`):

- It grows out of the middle of its button, up or down. On a wide window: from 0.95, `--dur-base`, `--ease-out`. At phone width: from 0.85 with
  `--ease-overshoot`, because the finger hides the button.
- It goes back in `--dur-fast`. While it goes it takes no press, no key and no focus, and it has no role.
- They are transitions, so a menu that is closed while it grows turns back from there.
- The keys open and close it at once. Under reduced motion it only fades.
- The row under the pointer lights in `--dur-instant`, and the wash fades behind it.

Keep a menu under 300 ms. Do not put the opacity on a parent of the glass: the glass loses its blur.

## A button that changes its state

Set watched, Monitor, Pin and Copy use `useStateChange(state)`: the icon is squeezed and springs back, and new words come up.
`WatchedIcon` draws one tick, and a second one beside it when the thing is watched. Nothing moves when the button first shows.

## The press

Everything that can be clicked is pressed in while the pointer is down, and springs back when it goes up. `installPress()`
(`packages/shared/src/motion/pressable.ts`) does this for the whole page. A new button, link, title, row or card has it with no code.

- In: `--dur-instant` with `--ease-out`. Out: `--dur-slow` with `--ease-press`. A quick click goes all the way in first.
- Size: 8% smaller, and never more than 10px, so a wide row does not jump.
- A finger must rest for 90ms, or lift, before the press shows. A scroll or a swipe shows none.
- A link in the middle of a text cannot change its size. It dims.
- A link whose `::after` covers its card presses the card.
- A disabled control, a text field and a slider have no press. Reduced motion has none.

**Do not write a press in CSS.** `press.css.test.ts` fails on `:active` with `scale`, `translate`, `rotate` or `transform`, and on `[data-pressed]` with `scale`. Colour on `:active` is
fine. To move a second part with the press, such as a chevron, use `[data-pressed]`, which is on the element while it is pressed.

Say what is pressed only when it is not the clicked element itself:

| Attribute | Meaning |
|---|---|
| `data-press` | An element with `onClick` that is no button or link (a table row). The lint rule `kow/press-on-click` asks for it |
| `data-press="parent"` | The element around it is pressed (a season chip and the fill behind it) |
| `data-press="none"` | No press: a backdrop, the video, a grip |
| `data-press-part` | On a part inside a button: only this part is pressed (the disc of a hero arrow) |

## The pictures of a title's page

The top of a title's page (`title/page/Reel.tsx`) moves at rest: the owner chose the design that does. Up to five pictures (scenes)
take turns. There is one clock, the fill of the scene's bar (`useReel.ts`), so a paused bar is a paused scene and no timer can
run beside it.

- The next scene fades in only once it has loaded. One that fails is left out, and the last one left stays with no bars.
- The scenes stop while the tab is hidden, the hero is scrolled out of view, a trailer plays, another title or a dialog lies
  over it, and when the person chose one with its bar or with a swipe. The chosen bar pressed again lets them go on.
- Under reduced motion they do not change by themselves: the fill has no animation, so it never ends. The bars still work, and
  the picture changes with a short fade.

Do not build this into other pages.

The press of Request: the white pill turns to the accent, "Request" goes up and "Requested" comes from below, and one light
goes over it in `--dur-wash` (`title/page/LargeButton.css`). The light comes only with a request made now, never with one that was there.

## Changing the page with the phone's bottom bar

`switchTab` (`shell/slide.ts`): the page fades out, and the new one glides in 32px from the side on which its tab lies. Under reduced
motion it only fades.

## Reduced motion

The person sets it in Preferences > Appearance > Effects: Follow system, On or Off (kept in this
browser). On and Off override the device. `applyLook` turns the answer into one attribute,
`data-reduced-motion` on `<html>`, for CSS and scripts. Only `motion/reducedMotion.ts` asks the device;
a test checks this.

While it is on, `base.css`:

- keeps transitions of opacity, visibility, colours, shadows and filters only. Position and size
  change at once;
- gives the movement durations one value, `--dur-reduced`, and makes the staggers 0;
- stops every animation, unless its component names a replacement.

To let an animation fade instead, put `--reduced-animation` beside it. It does not inherit, so the
children stay still.

```css
.panel { animation: panel-in var(--dur-base) var(--ease-out); --reduced-animation: var(--reduced-fade); }
.panel[data-static] { animation: none; --reduced-animation: none; }
```

| Token | Use for |
|---|---|
| `--reduced-fade` | Something that arrives: fade in |
| `--reduced-fade-out` | Something that leaves with an animation: fade out, and stay out |
| `--reduced-pulse` | A spinner: a slow pulse of opacity, so it still says "busy" |

A hidden state that pairs `opacity: 0` with a `transform` or `scale` jumps before it fades. Reset that
part in `html[data-reduced-motion] .thing`.

In a script, call `reducedMotion()` when the movement starts, not when the module loads. For a scroll,
use `scrollBehavior()`. A view transition does not run.

## Adding a new curve

Design it at easingwizard.com, then add it to `packages/shared/src/tokens/kow.css` as `--ease-<name>` with a comment
saying what it is for, and add a row to the table above. Do not paste a one-off curve into a
component. If the existing tokens fit, use them.

## Checklist before calling an animation done

- [ ] Timing function is an `--ease-*` token, duration a `--dur-*` token.
- [ ] Looks right at 390px and desktop width, watched in a browser, not just read in CSS.
- [ ] With Reduce motion on (Preferences > Appearance > Effects) it fades or is still, and reaches its final state.
- [ ] Interrupting it (hover out mid-way, toggling twice quickly) doesn't jump.

## Existing code to migrate

Older rules use raw values (`150ms ease`, `cubic-bezier(0.32, 0.72, 0, 1)` and so on). When you
touch one, swap it for the matching token; don't do a drive-by rewrite of files you aren't
otherwise changing.

## The opening of a fresh start

The one film in kow, and the one exception to the tokens: its curves and times are the numbers of a finished design, the same as in the
iPhone and iPad app, and it runs before any stylesheet is there. They are all in `packages/shared/src/opening/script.ts`; do not use them
elsewhere. It moves only `transform` and `opacity` with the Web Animations API, so it goes on while the app loads. What it copies from the app
(the scheme colours, the outlines of the name) is checked by a test. A page that is ready to be seen calls `openingReady()`.
Which starts have an opening: `playsOpening` in the same file. The browser journey is `opening` (verify-kownip).

## The glass of the phone's bottom bar

It works as an iOS tab bar (`shell/useTabLens.ts`). A finger that touches the bar calls the glass at once:
it lifts into a lens, goes to the finger and follows it. It gets longer with its speed, and holds a larger copy of the bar in the accent
(the bar has a hole in its place). Letting go opens the tab under it. A page that opens draws the bar again, and its lens goes on from there.

At rest there is no lens: the glass is the tab's own `::before`. So it cannot rest beside its icon, and a bar that cannot move it still
shows the right tab. Only this bar has it. Under reduced motion the glass changes tab with no travel and no growth.
Tests: `useTabLens.test.tsx`; in the app: `verify-kownip.mjs drive phone-glass-bar`.
