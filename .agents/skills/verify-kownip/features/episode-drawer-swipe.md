# The drawer of a Continue watching card takes every swipe down

Journey: `journeys/episode-drawer-swipe.mjs` (phone). It delays the series' episode list, so that the list answers before, during and
after a swipe on the episode's drawer.

- A swipe closes the episode's drawer when the list is loaded, while the drawer rises, while the list loads, and when the list answers
  under a finger that rests or drags. The drawer does not come back, and the next swipe closes the title's.
- A drawer caught just before it stands in its place and let go there still gets the real episode (Play), and closes on the next swipe.
