# The opening animation

A fresh start of kownip opens with the logo: the chevron is painted, a line draws the glass bar, the chevron strikes
the bar, colours burst out of it and the name slides out. It lasts about 2.8 s, and Home or the sign-in page has loaded
behind it by then. It is the opening of the iPhone and iPad app. The code is `kow/packages/shared/src/opening/`: one small script,
written into `index.html` by a Vite plugin, that runs before the app's own files are there.

## Sub-features

- `op-start` it plays in a fresh tab at Home, over a Home that loads behind it, and leaves by itself.
- `op-once` a reload of the tab and pages inside the app have none.
- `op-link` a tab that opens at another page (a title, a room, a login code) has none, also not later at Home.
- `op-tests` a browser under automation does not see it, unless its tab asks.
- `op-click` a click ends it at once and does nothing to what lies below.
- `op-fade` the same while it fades out by itself.
- `op-key` a key ends it at once and still does its own work.
- `op-slow` when Home has nothing yet, the light runs down the glass again. It is gone after 4 s in any case.
- `op-dead` the same with no server, and when the app's own script does not load.
- `op-still` with reduced motion the finished logo fades in and out, and nothing moves.
- Not in the journey: the look of each moment, the five colour schemes, and reduced transparency.

## How to get to it (user POV)

- Open kownip in a new tab, or start the installed web app, at its start address.
- To see it again: a new tab. A reload does not play it.

## Driving it with verify-kownip

Preconditions:

- A run from `launch --fresh` that `doctor` reports as ready.
- Home shows at least one shelf of posters.

Run `node --no-warnings $V drive opening`, then `node --no-warnings $V drive opening --phone`. For each step the
journey opens a new page. A script before the app sets `sessionStorage['kownip.opening']` to `play`, which is how a test asks
for the opening, and only when the key is not there, so that a reload is a real one. A second script only listens: it
notes when `.kownip-opening` came and left, when the first poster came, and when a click or key arrived.

- **Start.** Go to `/app/`. The cover is there with `aria-hidden`, lies over the middle of the page, and the first
  poster comes while it is there. It is gone 2.6 to 4 s after it came.
- **Once.** Reload: the poster shows and no cover came. Go to `/library` and back: none either.
- **Link.** A new tab at `#/library`, then Home: none.
- **Tests.** A new tab that does not ask: none.
- **Click.** Stop the cover's clocks, click where the first poster is: the cover goes within 500 ms and the address stays Home. The
  control is the same click again, which opens the title.
- **Fade.** Once the cover is less than opaque, the topmost element over the first poster is still the cover's.
- **Key.** Stop the clocks, press Tab: the cover goes within 500 ms and an element of the page has the focus.
- **Slow.** Each API answer takes 7 s: an endless animation runs in the cover, and it is gone 4 to 5.2 s after it came.
- **Dead.** The API refuses every request: the sign-in page is there when the cover leaves. Then `main.tsx` does not load: the
  cover still leaves.
- **Still.** With `prefers-reduced-motion: reduce`, no keyframe of the cover has a transform.
- **Proof.** `op-start.png`, `op-start.home.png`, `op-slow.png`, and `times.json`: the times of each step in ms.

## Gotchas

- The cover has no role or name on purpose: it is hidden from assistive technology. The journey finds it by its class.
- Every other journey runs without the opening because Playwright sets `navigator.webdriver`. A browser that hides it sees the opening.
- The stop of the clocks in Click and Key keeps a slow machine from ending the opening before the press.
- To look at one moment, pause `getAnimations({ subtree: true })` of the cover and set `currentTime` to the moment of the
  script less 150 ms: the script starts there. Do it after 0.5 s: the light comes into the page a little later than the logo.
- 2026-12-31: desktop and phone pass after `launch --fresh`, in Chrome.
