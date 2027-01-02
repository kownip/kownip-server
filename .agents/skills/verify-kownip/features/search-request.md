# A title no library has: its page, and a request

When search finds a film or series that no library holds, the user opens its page: the same page as a title that is there, with its art, facts,
overview, seasons, cast and links. The large button is Request (all defaults), and "…" has the options (Choose Seasons and Quality, for a film
Choose Quality). Its address is `#/discover/<id>`. On a phone the page is a sheet.

## Sub-features

- `req-card` a "Not in your library" result opens the page `#/discover/<id>` with the title, the facts, the overview and the quiet line
  "It joins your library as soon as it is found." (after an approval, when the user needs one). The header's search opens the same page.
- `req-details` the page then shows the scenes, the cast, the crew, similar titles and, for a series, the episodes of a season. When the
  provider does not answer it shows "More details could not be loaded." and the rest stays.
- `req-quick` Request creates a request. The button says Requested, the quiet line what happens next, and the request shows
  under the user's requests.
- `req-options` Choose Seasons and Quality in the "…" opens the Request dialog ("Request series" or "Request movie": seasons for a series and the
  library). A user with the `request_advanced` permission also sees the quality profile, the tags and More options,
  which opens a second view (download client, folder name and the rest). Done goes back. Cancel closes the dialog.
- `req-owned` a result that a library already holds opens the page of that title.
- `req-discover` Back leads to the page of the app that led here (the search). `#/discover/<id>` opens the page too, and when that link was the
  first page, Back leads to Home, as on every title.
- `req-cancel` an open request (`pending` or `wanted`) shows Cancel Request in the "…". It cancels the request
  (`DELETE /api/v1/requests/<id>`), and the page offers Request and the options again.

## How to get to it (user POV)

- Choose a result under "Not in your library" on the search page (list or cards).
- Choose such a title in the header's search.
- Open a `#/discover/<id>` link.

## Driving it with verify-kownip

Preconditions:

- `doctor` is all `ok`, and a TMDB key is present.
- Acquisition is on (`launch` turns it on). With it off, the online results do not show and `#/discover/<id>`
  goes to Home.
- A query whose online answer holds a title with `discovery: true`. On 2026-12-09, `Frieren` gave the movie
  `Young Ones Are Even Cold in the Summer`. Take the title from the saved online answer, not from this file.

Run: `drive search-request`. `journeys/search-request.mjs` does these steps:

- **Page.** Go to `app('/search?q=Frieren')`. Wait for the online answer and take the first item with
  `discovery: true`. In region `Not in your library` choose the button whose name starts with its title. The address is `#/discover/<id>`, and the region
  with that title shows, with the quiet line and the button `Request`.
- **Options, viewer.** In "More Actions" choose `Choose Quality` (or `Choose Seasons and Quality`). The Request dialog shows (`Request Movie` or
  `Request Series`) with the Library field and no `More Options`. Choose `Cancel`: the page is there and nothing is requested
  (`GET /api/v1/requests` as this user lists no open request for the title).
- **Options, admin.** As the admin (who has `request_advanced`), open `app('/discover/<id>')` and choose
  the same entry, then `More Options`: the dialog's name is now `More Options`. Choose `Done`, then `Cancel`.
- **Quick.** Open the page again and choose `Request`. The button shows `Requesting…`, then `Requested`. Save the answer of `POST /api/v1/requests` and then of `GET /api/v1/requests` (the user's requests, which list the title).
- **Discover.** Choose `Back`: the search is there again. Go to `app('/discover/<id>')` with the same id. The page shows `Requested`, not `Request`.
  Choose `Back`: Home.
- **Cancel.** `Cancel Request` in the "…".
- **Proof.** The page before and after the request, the page from its link, and the JSON answers.

## Gotchas

- This feature writes a request. It goes to the copy only, and with no indexers and download clients nothing is
  searched or downloaded. Never drive it on the developer's servers.
- Online results depend on TMDB and change over time. Pick the title at run time.
- One request per title and user: a second run in the same `launch` finds it already requested. Run
  `stop` and `launch` for a clean state.
- The routes come from `kow/apps/app/src/queries/requests.ts` (`myRequestsQuery`, `createRequest`). The state text
  comes from `requestStateText` in `kow/apps/app/src/search/requests.ts`.
- A toast also has `role=status`. Read the page's quiet line from `.tt-under [role=status]`.
- A cancelled request stays in `GET /api/v1/requests`. Look for an open one (`pending`, `wanted` or `grabbed`).
