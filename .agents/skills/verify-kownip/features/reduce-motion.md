# Reduce motion

Preferences → Appearance → Effects has a **Reduce motion** choice: Follow system (the default), On, or Off. With
motion reduced, nothing in kow slides, zooms or scales. Panels, menus, pages and the hero only fade (about 150 ms),
the side rail's glass fades to the current link, a title page from Home opens without a skeleton, and a dragged
phone hero or sheet snaps into place when the finger lifts. The choice is kept per browser (`localStorage`
`kow-look`), and it sets `data-reduced-motion` on `<html>`, which CSS and scripts read.

## Sub-features

- `rm-setting` radiogroup `Reduce motion` with `Follow system`, `On`, `Off`. On turns reduced motion on at once,
  and the choice is kept after a reload.
- `rm-system` Follow system uses the device's `prefers-reduced-motion`, and follows a change while the app runs.
- `rm-override` On and Off win over the device setting.
- `rm-rail` in Preferences, the rail glass fades out on the old link and in on the new one.
- `rm-rail-admin` the same in the admin portal.
- `rm-menu` the account menu fades in; it does not scale or slide.
- `rm-hero` the desktop Home hero changes title with a fade, not a slide.
- `rm-title` a poster on Home opens its title page with no zoom, no slide and no loading skeleton. Home waits up to
  0.6 s for the title's data and picture, then switches.
- `rm-phone-hero` at phone width, the hero strip follows the finger, and snaps when it lifts.
- `rm-phone-sheet` at phone width, a poster opens the title sheet; a half drag snaps back at once.
- Not in the journey yet: the player (open, skip, menus, minimise and expand), scrolls that a script starts (keyboard
  navigation, letter jumps: `instant`, not `smooth`), loops that stop (Watch Party marquee, skeleton sweeps, sign-in
  posters), spinners that pulse instead of turning, and tooltip fade-outs.

## How to get to it (user POV)

- Desktop: button `Account menu` → `Preferences` → rail link `Appearance` → tab `Effects` → `Reduce motion`.
- Phone: the More page (`#/more`) lists the Preferences pages; Appearance → tab `Effects`.
- A typed address: `#/preferences/appearance?tab=effects`.
- With Follow system: the device's own reduce-motion accessibility setting.

## Driving it with verify-kownip

Preconditions:

- `doctor` is all `ok`.
- Home shows a hero with at least two titles (`Next: …` button) and at least one shelf of posters.
- The admin can open `/admin/users` and `/admin/jobs`.
- At phone width, the phone hero (`.ph-track`) shows. The drive needs Chrome or Chromium: it sends touches over CDP.

Run `node --no-warnings $V drive reduce-motion`, then `node --no-warnings $V drive reduce-motion --phone`. The
journey adds a probe to each page before the app loads. It only listens: it logs each CSS transition and animation
that starts, each `Element.animate` and each view transition, and it can follow one element's box frame by frame.
An entry counts as a fade when it is a transition of opacity, visibility, a colour, box-shadow, fill, stroke or a
filter, or one of the animations `reduced-fade`, `reduced-fade-out`, `reduced-pulse` or `folder-skeleton-in`, or an
`Element.animate` of opacity only. Anything else is motion.

The steps:

- **Setting.** Go to `app('/preferences/appearance?tab=effects')`. In radiogroup `Reduce motion` choose radio `On`.
  It is checked, `<html>` has `data-reduced-motion`, and `kow-look` holds `reduceMotion: "on"`. Reload: still On.
- **Rail.** Go to `/preferences/general`; wait until link `General` in navigation `Main` is `aria-current="page"`
  and has the only glass that shows (the link's `::before`). Choose link `Player`. Only fades run, the current link takes
  at most two boxes, and then `Player` has the only glass.
- **Admin rail.** In a new admin page, set On there too (the choice is per browser), go to `/admin/users`, scroll
  link `Jobs` into view, wait for the glass, choose `Jobs`. The same checks.
- **Menu.** Choose button `Account menu`. The `menu` shows, only fades run, and its box never changes.
- **Hero.** On `/`, point at the hero, choose button `Next: <title>`. Only fades run, and the hero shows that title.
- **Title.** Choose the first poster of a shelf. The URL becomes `#/title/<id>`. Each frame of the title page from
  the first one shows no `.sk` skeleton, and only fades run.
- **Phone hero.** On `/`, drag `.ph-track` 140 px left with a finger, then lift. In the 600 ms after the lift, only
  fades run, and the strip takes at most two boxes.
- **Phone sheet.** Tap the first poster: `.drawer` shows. Drag its top 90 px down, then lift. The same two checks.
- **Control.** Choose `Off`, then open the account menu again (desktop) or repeat the hero swipe (phone). The probe must
  log a non-fade transition, and the menu must take at least three boxes, or the strip at least four. If the control fails, the probe is
  broken and the other steps prove nothing.
- **System.** Choose `Follow system`. Emulated `prefers-reduced-motion: reduce` sets the attribute and
  `no-preference` clears it, with no reload. Then `Off` under `reduce` clears it, and `On` under `no-preference` sets it.
- **Proof.** `motion.json` (for each step: `moving`, every entry the probe logged in `all`, and the boxes, with times
  in ms), `rm-setting.on.png`, `rm-rail.png`, `rm-rail-admin.png`, `rm-menu.png`, `rm-title.png`,
  `rm-phone-sheet.png` and `rm-override.png`. `PASS` in `steps.log` of `reduce-motion` and of `reduce-motion-phone`.

## Gotchas

- The rail glass, the phone hero strip (`.ph-track`) and the title sheet (`.drawer`) have no role or name: they are
  decoration or a container. The poster is found as `.hm-row .hm-open`: its button's name is the title and year,
  which changes with the data.
- After a change of the hash, the old page's rail shows for a moment, and the glass then fades to the new link.
  Measure only after `settle` (current link set, its glass the only one), or that change counts against the step.
- A Playwright click scrolls a partly hidden rail link into view, and the link moves with the list. Scroll the link
  into view before you measure.
- The hero arrows show only while the pointer is on the hero, and the first shelf's heading overlaps their lower edge.
- `rm-title` fails if the title's data or picture takes longer than 0.6 s: Home then switches and shows the
  skeleton. On a loaded machine, check `moss.log` for slow `/titles/` answers before you call it a bug.
- Following the finger during a drag is allowed. Only what moves after the finger lifts counts.
- A transition of a custom property (`--sheen-base`, `--pl-scrim`) is not on the fade list. None runs with motion
  reduced today. If one shows up, check what the property drives before you add it to `FADE`.
- 2026-12-11, `feat/reduce-motion`: desktop and phone pass on a copy of a small library (4 movies, 1 series), with
  the moss of `feat/optional-acquisition`.
