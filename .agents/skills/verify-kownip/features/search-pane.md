# Search pane on Home

On Home, a user opens a search pane over the page, types, and sees titles, libraries and settings as they type.
Enter opens the first result. The pane keeps recent searches and leads to the full search page.

## Sub-features

- `pane-open` opens the pane with the cursor in its field, from the `/` key and from the Search button.
- `pane-titles` lists matching titles (poster, title, year and library) with a count, and "See all results for “…”".
- `pane-enter` Enter on a query opens the first result's page and closes the pane.
- `pane-recent` lists recent searches when the field is empty. Clear removes them.
- `pane-miss` a query with no match shows `Titles 0` and still offers the full search.
- `pane-chip` the filters (All, Titles, Libraries, Settings, My Requests while acquisition is on, and Server Settings for an
  admin) limit the groups.
- `pane-page` Enter on an empty field, or the round search button, opens the full search page.
- `pane-tip` the first time the pane opens, a tip about `/` shows once.

## How to get to it (user POV)

- Press `/` on Home while no field has focus and no dialog is open.
- Choose the Search button (magnifier) in the top bar, toolbar "Main".
- Choose a recent search in the open pane.

## Driving it with verify-kownip

Preconditions:

- `doctor` is all `ok`.
- The movie `The Biggest Little Farm: The Return` and the library `Silver Screen` are in the copy.
- The search index has the copy's libraries. If `pane-chip` finds no `Silver Screen`, the copied index lacks its
  library rows: `POST /api/v1/admin/search/reindex` as the admin rebuilds it. Report it as a product gap.

Run `node --no-warnings $V drive search-pane`. The steps:

- **Open with `/`.** Go to `app('/')`, wait for toolbar "Main", click the page body, press `/`. The pane
  (`.hm-finder`) shows, and its field (placeholder `Search titles, libraries, settings`) has focus and is empty.
- **Titles.** Fill `biggest little`. The answer of `GET /api/v1/search?q=biggest little` holds the movie
  (`pane-titles.search.json`). The pane shows a button whose name starts with the movie title, and the button
  `See all results for “biggest little”`.
- **Enter.** Press Enter in the field. The pane closes and the first answer opens: `#/title/<id>` for a held
  title, or the request card (a dialog, closed with `Close`) when the first answer is a title no library holds.
- **Recent.** Go to Home and choose the Search button in toolbar "Main". The pane shows `Recent searches` and a
  button `biggest little`. Choose `Clear`: `Recent searches` goes away.
- **Miss.** Fill `qzxvykw`. The label `Titles 0` and `See all results for “qzxvykw”` show.
- **Filter.** Fill `silver`, choose `Libraries` in group "Filter results". A button whose name starts with
  `Silver Screen` shows, and the `Titles` label (`.hm-lab`) does not.
- **Full page.** Empty the field and press Enter. The URL is `#/search` and heading level 1 `Search` shows.
- **Tip.** Remove `kow.tip.slash` from `localStorage`, go to Home, open the pane. The text
  `Search from anywhere` shows, and `kow.tip.slash` is `1` again.
- **Proof.** `pane-titles.png`, `pane-enter.title.png`, `pane-recent.png`, `pane-miss.png`, `pane-chip.png`,
  `pane-page.png` and `pane-tip.png`, each with its `.aria.txt`, and `PASS` in `steps.log`.

Not in the journey yet: the round search button with a query, the arrow keys through results, the Server Settings filter
(see search-admin.md), `My Requests` (a mock), and dragging or resizing the pane.

## Gotchas

- The pane has no ARIA role or name. `Glass` takes `role` as a material name, so the `aria-label="Search"` on it
  is ignored. Find it with `.hm-finder` and its field by placeholder. Home has other elements named "Search"
  (the toolbar button, the field).
- On a new browser profile the `/` tip covers the pane. The journey marks it seen first, and checks it in its own
  step.
- `/` does nothing while a text field has focus or a modal dialog is open. Click the page body first.
- The `Titles` filter button and the `Titles` label have the same text. Use `.hm-lab` for the label.
- Results come 180 ms after the last key. Wait for the answer or the element.
- moss ranks by match first, so a title no library holds can come before the held one. Take the first item from
  the saved answer, not from this file.
- `My Requests` shows "No requests in this mock" (2026-12-09). It is not a feature to prove yet.
- 2026-12-17: the copied index had no library rows (`/api/v1/search?q=silver` found nothing for the viewer or the
  admin). After `POST /api/v1/admin/search/reindex` the journey passes. App gap, still open: moss does not repair a
  search index that lacks its library rows.
