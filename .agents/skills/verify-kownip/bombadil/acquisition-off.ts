// Feature map: features/acquisition-hidden.md. Bombadil explores kow at random (clicks, typing, scrolling, Back, and
// jumps to known routes) and checks in every state it reaches that nothing of acquisition shows, and that no page is
// broken. Run it through the harness, which signs in and picks the viewport:
//   node --no-warnings <skill>/bin/verify-kownip.mjs fuzz acquisition-off [--admin] [--phone] [--time 3m]
// With acquisition on, the same spec must find violations at once: `fuzz ... --admin --expect-violation` (the control).
import { extract, always, actions, weighted, registerCustomAction } from "@antithesishq/bombadil";
import { isAction } from "@antithesishq/bombadil/actions";
import { clicks, inputs, scroll, back } from "@antithesishq/bombadil/browser/defaults/actions";
export { noUncaughtExceptions, noUnhandledPromiseRejections } from "@antithesishq/bombadil/browser/defaults/properties";
// Not exported: noHttpErrorCodes (kow asks for unset preferences and gets 404 by design) and noConsoleErrors (the
// dev build logs React style warnings). Server errors are checked below instead.

// Extractors run in the page, so each keeps its patterns inside its own function.

/** Visible text that only acquisition puts on screen: lines of text, and the names of icon buttons and fields. The
    same list as journeys/acquisition-hidden.mjs. */
const acquisitionText = extract((state) => {
  const DENY = [
    /Not in your library/, /Not downloaded/, /\b(All|\d+) downloaded\b/, /^Airs\b/, /My Requests/,
    /^Requests?$/, /^Request\b(?! id)/, /^Releases$/, /Download clients?/, /Indexers?\b/, /Usenet(?! post list cleanup)/,
    /Torrent/, /\bMonitor(ed|ing)\b/, /Quality profiles?/, /Search (Movie|Monitored|Online)/, /\bWanted\b/, /\bGrab(bed|s)?\b/,
    /Blocklist/, /Custom formats?/, /Cutoff/, /on[- ]demand/i, /Not monitored/, /^Manual Search$/,
  ];
  const body = state.document.body;
  if (!body) return [];
  const names = [...body.querySelectorAll("[aria-label],[title],[placeholder]")]
    .filter((e) => (e as HTMLElement).checkVisibility?.() ?? true)
    .map((e) => e.getAttribute("aria-label") ?? e.getAttribute("title") ?? e.getAttribute("placeholder") ?? "");
  // "Download" alone is also the menu item that saves a file to the device; only a link of that name is the
  // acquisition page.
  const links = [...body.querySelectorAll("a")].filter((a) => a.checkVisibility?.() ?? true)
    .map((a) => a.innerText.trim()).filter((t) => /^(Requests|Releases|Download)$/.test(t)).map((t) => `link ${t}`);
  const lines = [...body.innerText.split("\n"), ...names].map((l) => l.trim()).filter(Boolean);
  return [...new Set([...links, ...lines.filter((l) => DENY.some((d) => d.test(l)))])].slice(0, 10);
});

/** The acquisition and online-search API routes that the page has asked for since it loaded. */
const acquisitionRequests = extract((state) => {
  const ASK = /^\/api\/v1\/(requests|search\/online|admin\/(indexers|indexer-tests|download-clients|download-queue|grabs|blocklist|quality-profiles|custom-formats|custom-format-tests|library-profiles|release-searches|requests\/|tags|libraries\/[^/]+\/quality-profile|series\/[^/]+\/(monitoring|search)|movies\/[^/]+\/(search|release-search)|episodes\/([^/]+\/search|monitored)|history\/[^/]+\/failed|files\/[^/]+\/health-check))(\/|$)|^\/api\/v1\/titles\/[^/]+\/acquisition/;
  return state.window.performance.getEntriesByType("resource")
    .map((e) => new URL(e.name).pathname)
    .filter((p) => ASK.test(p))
    .slice(0, 10);
});

/** An error panel, or a missing page reached by a link (a dead link to a page that only acquisition has). */
const brokenPage = extract((state) => {
  const text = state.document.body?.innerText ?? "";
  const m = text.match(/^(Not found|Couldn't load.*|Could not load.*|Something went wrong.*)$/m);
  return m ? `${m[0]} at ${state.window.location.hash}` : null;
});

/** How far the page reaches past the right edge of the viewport. */
const overflow = extract((state) => state.document.documentElement.scrollWidth - state.window.innerWidth);

const hash = extract((state) => state.window.location.hash);

export const noAcquisitionText = always(() => acquisitionText.current.length === 0);
export const noAcquisitionRequests = always(() => acquisitionRequests.current.length === 0);
export const noBrokenPage = always(() => brokenPage.current === null);
export const noSidewaysScroll = always(() => overflow.current <= 1);

// Actions. Clicks skip what would end the session or destroy the test data, so a run keeps exploring.
const DANGER = /sign ?out|log ?out|delete|remove|revoke|restart|shut ?down|reset|wipe|forget|unlink|regenerate/i;
const safeClicks = clicks.filter((a) => {
  if (!isAction(a, "Click")) return true;
  const f = a.Click.fingerprint;
  return !DANGER.test(`${f.accessibleName ?? ""} ${f.textContent ?? ""}`);
});

/** A jump to a route, as a user follows a bookmark. It reaches deep pages that random clicks seldom find. A viewer
    skips the admin routes: they are not found for a viewer by design, which is not what this spec is about. */
const goTo = registerCustomAction("goTo", async (_document, window, route: string) => {
  if (route.startsWith("/admin") || route === "/more/system") {
    const me = await (await window.fetch("/api/v1/auth/me")).json().catch(() => ({}));
    if (!me.is_admin) return;
  }
  window.location.hash = route;
});
const ROUTES = [
  "/", "/library", "/search?q=dune", "/search?q=breaking", "/search?q=test", "/watch-party", "/preferences/appearance",
  "/preferences/playback", "/more", "/more/system", "/admin/dashboard", "/admin/library", "/admin/library/settings/defaults",
  "/admin/library/settings/naming", "/admin/jobs", "/admin/queue", "/admin/settings", "/admin/playback", "/admin/playback/settings/playback", "/admin/library/settings/segments",
  "/admin/apps", "/admin/apps/strm", "/admin/users", "/admin/issues", "/admin/logs",
];
const jumps = actions(() => (hash.current.startsWith("#/login") ? [] : ROUTES.map((r) => goTo(r))));
/** "/" opens the search pane on Home, which has the request chips when acquisition is on. */
const slash = actions(() => [{ PressKey: { code: 191 } }]);

export const explore = weighted([
  [100, safeClicks],
  [25, inputs],
  [15, scroll],
  [8, back],
  [12, jumps],
  [3, slash],
  [5, actions(() => ["Wait"])], // the dev build renders late after a jump; a wait lets it catch up
]);
