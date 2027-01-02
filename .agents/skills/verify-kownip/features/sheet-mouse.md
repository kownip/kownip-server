# Bottom sheets with a mouse

Below the phone width a panel is a bottom sheet that a person can drag down. In a narrow desktop window the pointer is a mouse: each link
and button of the sheet must act on a click, also in the area that takes the drag (the header, the picture at the top).

## Sub-features

- `sm-search` a search hit opens its title in a sheet: every control gets its click. A drag down leads back to the search.
- `sm-episode` the page of an episode on a series page. Back closes it.
- `sm-title` a title page in a sheet, from a card on Home.
- `sm-admin` the Add user sheet of the admin portal.
- In each one: a drag down by the grab bar closes the sheet.

## Driving it with verify-kownip

Precondition: a run from `launch` (a copy of the data) with the series `The Apothecary Diaries` in the library.

```sh
node --no-warnings $V drive sheet-mouse   # about 20 s, always 390x844 with a mouse
```

Evidence: `sm-*.pressed.json` (the controls that were pressed, and those that lost their click), `sm-*.png`.

## Gotchas

- A press is a real mouse press (`page.mouse`). `element.click()` sends the click to the element itself and hides this fault.
- `--phone` has a touch screen, where a tap never had the fault. The journey opens its own page without touch.
- The admin account of the copy can be in a Watch Party room, and its join notice covers the page. Only `sm-admin` uses that account.
