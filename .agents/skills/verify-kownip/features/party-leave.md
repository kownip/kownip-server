# The ways out of a Watch Party room

When a person leaves a room, or the room lets go of them, their picture does not change: a paused one stays paused and a
playing one goes on, at the same place and at normal speed. The page that lists the rooms is live. Resume in a room
starts at the saved place. A member hears why a key does nothing, and that their page has no connection.

## Sub-features

- `pl-list` a room that opens, becomes hidden, opens again and ends shows on another person's page with no reload. While
  the room is hidden, the event stream of that person does not name it.
- `pl-host`, `pl-member` the host or a member presses Leave Room, then Leave.
- `pl-end` the host ends the room: the picture of the host and of the member.
- `pl-kick` the host removes the member.
- `pl-lost` the member's room socket is cut and refused, their own row and the pill say "Reconnecting…", and the room ends
  meanwhile. When the network is back, the page hears that the room ended and leaves it.
- `pl-keys` with Who Controls Playback on Host only, Space, K and the right arrow show "Only the host can do this".
- `pl-resume` Resume in a room starts at the saved place, and the place is still saved after the room ended.
- `pl-no-library` a person who sees no library makes a room and reads why there is nothing to play. In the room of
  another person they read why they are out of it when the host goes on with a title that they cannot see: the reason
  stays, and no player opens. The host answers the question about them on the title page, with no player open.
- `pl-address` a link to the player with no position starts at the saved place, `?t=0` starts at 0, and a reload goes on
  where the film was.
- `pl-middle` who joins a room in the middle of a title loads the segment of that place first, not segment 1.
- `pl-phone` on a phone, Back closes the Leave dialog, then the sheet of the room, and not the player. One Back leaves the
  player, and Back from the page of a room does not leave the room.

Each way out runs two times: with the room paused, and with it playing.

## How to get to it (user POV)

Open Watch Party, press Create room, and play a title. Another account opens Watch Party and joins. Then use Leave Room
at the foot of the list of people.

## Driving it with verify-kownip

Preconditions: a run from `launch --fresh` (`Test Movie` and `Track Test` in `Films`).

Run `drive party-leave` (journeys/party-leave.mjs). The host is the admin and the guest is the run's viewer, each in a
browser context of its own. Evidence: `steps.log` has the state of the picture before, just after and 2.5 s after each way
out.

## Gotchas

- The films are 20 seconds long, so each case sets the host's progress to 0 first.
- A film that plays saves its place as its page goes, so set the progress over the API after the page has left the player,
  and reload: the title page keeps the progress that it has read.
- `Test Movie` has two segments, of 10.4 and 9.6 seconds, so `pl-middle` puts the room at 14 seconds.
- The player takes no keys while its opening plays, for about two seconds.
- The player in the page of the room (the stage) takes no shortcuts: the keys are pressed in the full player.
- After the host leaves, the guest is the host of the room, so the guest leaves first when the journey clears up.
