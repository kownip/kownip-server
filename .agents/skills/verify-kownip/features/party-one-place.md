# One place for an account in a Watch Party room

A person can have the room open on many devices, but they watch on one. The last device where they press Join, Watch
here or Play has their place. The player on the device before it stops, its stream ends, and the page says "You are
watching on another device." with Watch here. The list of people has one row for the person, on each device.

## Sub-features

- `op-start` the first computer makes a room and plays the film. One stream is open.
- `op-idle` the second computer opens the room. It shows one row, no player and Watch here. The first one plays on.
- `op-take` Watch here on the second computer. The first player stops with the message, the room keeps its title, one
  stream is open, and the film goes on from where it was with no press on Play.
- `op-back` Watch here in the message takes the place back, and the second player stops with the message.
- `op-phone` a phone has one row and Join. Join takes the place.
- `op-stay` with all three pages open, no page takes the place back by itself.

## How to get to it (user POV)

Make a room on the Watch Party page and play a title in it. Open the Watch Party page on another device with the same
account, then press Watch here (wide window) or Join (phone, or the room's button in the header).

## Driving it with verify-kownip

Preconditions: a run from `launch --fresh` (the film `Test Movie` in `Films`). An admin account: the open streams come
from `/api/v1/admin/streams`.

Run `drive party-one-place` (journeys/party-one-place.mjs). Each page is its own browser context, so it is a device of
its own. A room from an earlier drive is ended first. Evidence: a screenshot of each page in each step, and
`op-room.json` (the room still has its title).

## Gotchas

- The first title of a room plays by itself when everybody is ready, so the journey does not press Play. A player can move for a moment before it stops at
  the room's position: `plays` asks for a position that only a room that plays can reach.
- The film is 20 seconds long. A step that waits too long gets a room whose title ended.
- On the Watch Party page "Watch here" is there twice after a take-over: on the screen, and in the message.
- The streams of a browser that was killed stay in the list for some minutes, so the journey counts only its own.
