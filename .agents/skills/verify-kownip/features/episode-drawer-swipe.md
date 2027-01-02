# The page of a Continue watching card takes every swipe

Journey: `journeys/episode-drawer-swipe.mjs` (phone). The card opens the title's sheet and the page of the episode over it, from the right. The journey delays
the series' episode list, so that the list answers before, during and after a swipe on the episode's page.

- A swipe to the right closes the episode's page when the list is loaded, while the page comes in, while the list loads, and when the list answers
  under a finger that rests or drags. The page does not come back, and a swipe down closes the title's sheet.
- A page caught just before it stands in its place and let go there still gets the real episode (Play), and closes on the next swipe.
