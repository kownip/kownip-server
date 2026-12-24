# The Watch Party page on a phone: what plays is in the queue

On a phone the room has no Now Playing card. What plays is the first card of a low queue. While the host waits for this
person, the card is wider and holds Join, and a tap anywhere on it goes to the player. After that the card has no Join.

## Sub-features

- `pq-room` a person on a computer makes a room, the phone joins it, and then the host plays a film.
- `pq-row` the first card of the queue is what plays, with Join. The card is 48 px high at most, and the queue 100 px.
- `pq-open` a tap on the picture of the card, not on Join, goes to the player.
- `pq-back` back on the Watch Party page, the card is there with no Join.

## How to get to it (user POV)

Join a room on a phone before the host plays a title. Stay on the Watch Party page until the host presses Play.

## Driving it with verify-kownip

Preconditions: a run from `launch --fresh` (the film `Test Movie` in `Films`).

Run `drive party-queue-phone` (journeys/party-queue-phone.mjs). The host is the viewer on a computer, and the admin has the
phone, with or without `--phone`. Evidence: a screenshot of the phone in each step.

## Gotchas

- The phone must be in the room before the film starts. A person who joins a room that has a title goes to the player at
  once, and the card with Join does not show.
