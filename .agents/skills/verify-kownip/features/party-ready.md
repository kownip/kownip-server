# The start of a Watch Party room

The first film of a room waits on pause until everybody in the room is ready, and then plays by itself. Everybody sees
who is ready. A person whom the host removes stays out until the host invites them.

## Sub-features

- `pr-wait` the host plays a film while the guest's page is slow (its player loads nothing). Both pages say who is
  Ready and Not ready, and nothing plays.
- `pr-start` the guest's film loads. The room plays on both pages, and nobody pressed Play.
- `pr-removed` the host removes the guest. The guest reads why, and the link says that the host must invite them.
- `pr-invited` the host invites the guest, and the link lets them in.
- `pr-now` the same wait in a new room, and the guest presses Play now: the host plays.

## Driving it with verify-kownip

Preconditions: a run from `launch --fresh` (the film `Test Movie` in `Films`). Run `drive party-ready`
(journeys/party-ready.mjs), also with `--phone` for the list of names on a phone. The journey holds back the guest's video
requests to make a slow member.

## Gotchas

- The film is 20 seconds long, and a room waits 60 seconds at most after the first person is ready.
