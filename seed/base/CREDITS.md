# Credits for the base seed's media and images

The sample films and the show are not part of this repository: `scripts/dev/seed-media.mjs` downloads them
(`media.toml`). The stills and posters in `catalogue/images/` that come from them are committed and keep the
licence of the work they come from. Licences were read on each film's own site (peach, durian, mango and
orange.blender.org) and, for Pioneer One, in its release files.

## Films

| Film | Licence | Credit |
|---|---|---|
| Big Buck Bunny (2008) | [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/) | (c) copyright 2008, Blender Foundation / www.bigbuckbunny.org |
| Sintel (2010) | [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/) | (c) copyright Blender Foundation \| durian.blender.org |
| Tears of Steel (2012) | [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/) | (CC) Blender Foundation \| mango.blender.org |
| Elephants Dream (2006) | [CC BY 2.5](https://creativecommons.org/licenses/by/2.5/) | Orange Open Movie Project, (c) Blender Foundation \| orange.blender.org |

Tears of Steel: Blender's `copyright.txt` gives the soundtrack files (not used here) as CC BY-ND 3.0, (C) Joram
Letwory. Its six subtitle files state no licence of their own; they are served beside the film on Blender's server.

## Show

**Pioneer One** (2010), season 1: [CC BY-NC-SA 3.0](https://creativecommons.org/licenses/by-nc-sa/3.0/).
Credit: "Pioneer One, directed by Bracey Smith, released by VODO under CC BY-NC-SA 3.0".

The episodes are VODO's own 720p season release as kept on archive.org (item
`pioneer.one.season1.720p.x264-vodo`). VODO's `vodo.nfo` says "Creative Commons BY-NC-SA"; the version (3.0) comes
from `License.txt` in archive.org's own 2010 copy of episode 1 (item `PioneerOneS01E01`). The 2024 item's page says
4.0, which does not match the release; we follow the release.

The six clips (the first 2:33 to 3:58 of each episode, cut by us without re-encoding) and the stills, poster and
backdrop taken from them are adaptations: they carry the same licence and credit (non-commercial, share-alike).

## Images in `catalogue/images/`

From the films (frames picked with `scripts/dev/seed-art.mjs`, which lists each source and second), each under the
licence and credit of its film above:

| Files | From |
|---|---|
| `big-buck-bunny-poster.webp`, `big-buck-bunny-backdrop.webp` | Big Buck Bunny, 720p release |
| `sintel-poster.webp`, `sintel-backdrop.webp` | Sintel, 720p release |
| `tears-of-steel-poster.webp`, `tears-of-steel-backdrop.webp` | Tears of Steel, 720p release |
| `elephants-dream-poster.webp`, `elephants-dream-backdrop.webp` | Elephants Dream, 720p release |
| `pioneer-one-poster.webp`, `pioneer-one-backdrop.webp`, `pioneer-one-s01e01-still.webp` to `pioneer-one-s01e06-still.webp` | Pioneer One clips (CC BY-NC-SA 3.0) |

Every other image (the made-up titles' posters and backdrops) is gradient art made for kownip with ffmpeg; like the
generated clips (ffmpeg's lavfi test sources), it holds no third-party work.

## Metadata

`catalogue/titles.json` holds facts (TMDB, TVDB and IMDb ids, titles, dates, genres, the people named, Pioneer One's
episode titles and air dates) and overviews written for kownip. No overview is copied from TMDB or elsewhere. The
made-up titles are invented.
