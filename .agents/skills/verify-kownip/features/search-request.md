# A title no library has: the request card

When search finds a film or series that no library holds, the user can open a card with its art, facts, overview,
seasons, cast and links. From there they can request it with all defaults (Request) or choose the options
(the round button Choose Seasons and Quality, for a film Choose Quality). `#/discover/<id>` is a link to the card.

## Sub-features

- `req-card` a "Not in your library" result opens a dialog with the title, the facts, the overview and the quiet line
  "It joins your library as soon as it is found." (after an approval, when the user needs one). The header's search opens the same dialog, and the page stays.
- `req-details` the dialog then shows the scenes, the cast, the crew, similar titles and, for a series, the episodes of a season. When the
  provider does not answer it shows "More details could not be loaded." and the rest stays.
- `req-quick` Request creates a request. The button says Requested, the quiet line what happens next, and the request shows
  under the user's requests.
- `req-options` Choose Seasons and Quality opens the Request dialog ("Request series" or "Request movie": seasons for a series and the
  library). A user with the `request_advanced` permission also sees the quality profile, the tags and More options,
  which opens a second view (download client, folder name and the rest). Done goes back. Cancel closes the dialog.
- `req-owned` a result that a library already holds shows "In your library." and an Open link.
- `req-discover` `#/discover/<id>` opens the card over the search page. Close goes back in the app's history, or to
  the search page when the link was the first page.
- `req-cancel` an open request (`pending` or `wanted`) shows Cancel request on the card. It cancels the request
  (`DELETE /api/v1/requests/<id>`), and the card offers Request and the options again.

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

- **Card.** Go to `app('/search?q=Frieren')`. Wait for the online answer and take the first item with
  `discovery: true`. In region `Not in your library` choose the button whose name starts with its title. A dialog
  with that title shows, with the quiet line and the buttons `Request` and
  `Choose Quality` (or `Choose Seasons and Quality`).
- **Options, viewer.** Choose the options button. The Request dialog shows (`Request movie` or `Request series`) with the
  Library field and no `More options`. Choose `Cancel`: the card comes back and nothing is requested
  (`GET /api/v1/requests` as this user lists no open request for the title).
- **Options, admin.** As the admin (who has `request_advanced`), open `app('/discover/<id>')` and choose
  the options button, then `More options`: the dialog's name is now `More options`. Choose `Done`, then `Cancel`.
- **Quick.** Open the card again and choose `Request`. The button shows `Requesting…`, then `Requested`. Save the answer of `POST /api/v1/requests` and then of `GET /api/v1/requests` (the user's requests, which list the title).
- **Discover.** Go to `app('/discover/<id>')` with the same id. The dialog shows the request state, not the buttons.
  Choose `Close`: the page is `#/search`.
- **Proof.** The card before and after the request, the card from its link, and the two JSON answers.

## Gotchas

- This feature writes a request. It goes to the copy only, and with no indexers and download clients nothing is
  searched or downloaded. Never drive it on the developer's servers.
- Online results depend on TMDB and change over time. Pick the title at run time.
- One request per title and user: a second run in the same `launch` finds it already requested. Run
  `stop` and `launch` for a clean state.
- The routes come from `kow/apps/app/src/queries/requests.ts` (`myRequestsQuery`, `createRequest`). The state text
  comes from `requestStateText` in `kow/apps/app/src/search/requests.ts`.
- A toast also has `role=status`. Read the card's quiet line from `.rqa-note p`, not from the status role.
- A cancelled request stays in `GET /api/v1/requests`. Look for an open one (`pending`, `wanted` or `grabbed`).
