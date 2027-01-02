//! The studios that a genre has a row of. People know the live-action shows by
//! the network they were made for, so for those it is mostly networks.

use serde::Serialize;

use super::taste::World;
use super::topic::Type;

/// Who makes films and series.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Studio {
    /// Its name in the API.
    pub id: &'static str,
    /// Its name for a person, as it writes it.
    pub name: &'static str,
    /// What TMDB is asked for.
    #[serde(skip)]
    pub ids: Ids,
    /// The worlds it has enough films in for a row.
    #[serde(skip)]
    movies: &'static [World],
    /// The same of its series.
    #[serde(skip)]
    shows: &'static [World],
}

/// TMDB's ids of a studio: it has more than one where TMDB splits it, and
/// networks are not among the companies.
#[derive(Debug, PartialEq, Eq)]
pub enum Ids {
    Companies(&'static [i64]),
    Networks(&'static [i64]),
}

use Ids::{Companies, Networks};
use World::{Anime, Cartoons, Films, Series};

const fn studio(
    id: &'static str,
    name: &'static str,
    ids: Ids,
    movies: &'static [World],
    shows: &'static [World],
) -> Studio {
    Studio {
        id,
        name,
        ids,
        movies,
        shows,
    }
}

/// kow has the names that do not follow from the id (`STUDIO_NAMES`), and a test
/// of it reads this list.
#[rustfmt::skip]
const STUDIOS: &[Studio] = &[
    studio("a-1-pictures", "A-1 Pictures", Companies(&[13113]), &[Anime], &[Anime]),
    studio("bones", "Bones", Companies(&[2849, 244_314]), &[Anime], &[Anime]),
    studio("cloverworks", "CloverWorks", Companies(&[121_589]), &[], &[Anime]),
    studio("comix-wave-films", "CoMix Wave Films", Companies(&[3756]), &[Anime], &[]),
    studio("kyoto-animation", "Kyoto Animation", Companies(&[5438]), &[Anime], &[Anime]),
    studio("madhouse", "Madhouse", Companies(&[3464]), &[Anime], &[Anime]),
    studio("mappa", "MAPPA", Companies(&[21444]), &[Anime], &[Anime]),
    studio("pierrot", "Pierrot", Companies(&[3234]), &[Anime], &[Anime]),
    studio("production-ig", "Production I.G", Companies(&[529]), &[Anime], &[Anime]),
    studio("shaft", "Shaft", Companies(&[6689]), &[Anime], &[Anime]),
    studio("studio-ghibli", "Studio Ghibli", Companies(&[10342]), &[Anime], &[]),
    studio("sunrise", "Sunrise", Companies(&[3153]), &[Anime], &[Anime]),
    studio("toei-animation", "Toei Animation", Companies(&[5542]), &[Anime], &[Anime]),
    studio("trigger", "Trigger", Companies(&[50908]), &[], &[Anime]),
    studio("ufotable", "ufotable", Companies(&[5887]), &[Anime], &[Anime]),
    studio("wit-studio", "Wit Studio", Companies(&[31058]), &[Anime], &[Anime]),

    studio("20th-television-animation", "20th Television Animation", Companies(&[154_887]), &[], &[Cartoons]),
    studio("aardman", "Aardman", Companies(&[297]), &[Cartoons], &[]),
    studio("cartoon-network-studios", "Cartoon Network Studios", Companies(&[7899]), &[Cartoons], &[Cartoons]),
    studio("cartoon-saloon", "Cartoon Saloon", Companies(&[23948]), &[Cartoons], &[]),
    studio("disney-television-animation", "Disney Television Animation", Companies(&[3475]), &[], &[Cartoons]),
    studio("dreamworks-animation", "DreamWorks Animation", Companies(&[521, 42141]), &[Cartoons], &[Cartoons]),
    studio("hanna-barbera", "Hanna-Barbera", Companies(&[1353]), &[], &[Cartoons]),
    studio("illumination", "Illumination", Companies(&[6704]), &[Cartoons], &[]),
    studio("laika", "Laika", Companies(&[11537]), &[Cartoons], &[]),
    studio("nickelodeon-animation", "Nickelodeon Animation", Companies(&[4859]), &[], &[Cartoons]),
    studio("pixar", "Pixar", Companies(&[3]), &[Cartoons], &[]),
    studio("sony-pictures-animation", "Sony Pictures Animation", Companies(&[2251]), &[Cartoons], &[]),
    studio("titmouse", "Titmouse", Companies(&[4152]), &[], &[Cartoons]),
    studio("walt-disney-animation", "Walt Disney Animation", Companies(&[6125, 158_526]), &[Cartoons], &[]),
    studio("warner-bros-animation", "Warner Bros. Animation", Companies(&[2785]), &[Cartoons], &[Cartoons]),

    studio("a24", "A24", Companies(&[41077]), &[Films], &[Series]),
    studio("blumhouse", "Blumhouse", Companies(&[3172]), &[Films], &[]),
    studio("castle-rock", "Castle Rock", Companies(&[97]), &[Films], &[]),
    studio("dc-studios", "DC Studios", Companies(&[184_898, 128_064]), &[Films], &[]),
    studio("film4", "Film4", Companies(&[6705]), &[Films], &[]),
    studio("focus-features", "Focus Features", Companies(&[10146]), &[Films], &[]),
    studio("hammer", "Hammer", Companies(&[1314]), &[Films], &[]),
    studio("legendary", "Legendary", Companies(&[923]), &[Films], &[]),
    studio("lucasfilm", "Lucasfilm", Companies(&[1]), &[Films], &[]),
    studio("marvel-studios", "Marvel Studios", Companies(&[420]), &[Films], &[Series]),
    studio("miramax", "Miramax", Companies(&[14]), &[Films], &[]),
    studio("new-line-cinema", "New Line Cinema", Companies(&[12]), &[Films], &[]),
    studio("plan-b", "Plan B", Companies(&[81]), &[Films], &[]),
    studio("searchlight-pictures", "Searchlight Pictures", Companies(&[43, 127_929]), &[Films], &[]),
    studio("toho", "Toho", Companies(&[882]), &[Films], &[]),
    studio("working-title", "Working Title", Companies(&[10163, 221_513]), &[Films], &[]),

    studio("bad-robot", "Bad Robot", Companies(&[11461]), &[], &[Series]),
    studio("shondaland", "Shondaland", Companies(&[34209]), &[], &[Series]),
    studio("amc", "AMC", Networks(&[174]), &[], &[Series]),
    studio("apple-tv", "Apple TV", Networks(&[2552]), &[], &[Series]),
    studio("bbc", "BBC", Networks(&[4, 332]), &[], &[Series]),
    studio("channel-4", "Channel 4", Networks(&[26]), &[], &[Series]),
    studio("disney-plus", "Disney+", Networks(&[2739]), &[], &[Series]),
    studio("fx", "FX", Networks(&[88]), &[], &[Series]),
    studio("hbo", "HBO", Networks(&[49]), &[], &[Series]),
    studio("hulu", "Hulu", Networks(&[453]), &[], &[Series]),
    studio("netflix", "Netflix", Networks(&[213]), &[], &[Series]),
    studio("prime-video", "Prime Video", Networks(&[1024]), &[], &[Series]),
    studio("showtime", "Showtime", Networks(&[67]), &[], &[Series]),
    studio("tvn", "tvN", Networks(&[866]), &[], &[Series]),
];

/// The studios with films, or series, of a world, by name.
pub fn studios(of: Type, world: World) -> Vec<&'static Studio> {
    let mut studios: Vec<&Studio> = STUDIOS
        .iter()
        .filter(|studio| match of {
            Type::Movies => studio.movies.contains(&world),
            Type::Shows => studio.shows.contains(&world),
        })
        .collect();
    studios.sort_by_key(|studio| studio.name.to_lowercase());
    studios
}

/// The studio with this id.
pub fn by_id(id: &str) -> Option<&'static Studio> {
    STUDIOS.iter().find(|studio| studio.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_world_has_studios_to_choose_from() {
        for of in Type::ALL {
            for world in [Anime, Cartoons, if of.is_series() { Series } else { Films }] {
                let many = studios(of, world).len();
                assert!((8..=16).contains(&many), "{of:?} {world:?}: {many}");
            }
        }
        let ids = |ids: &Ids| match ids {
            Companies(ids) | Networks(ids) => ids.len(),
        };
        assert!(STUDIOS.iter().all(|studio| ids(&studio.ids) > 0));
    }

    #[test]
    fn an_id_names_one_studio_in_plain_words() {
        for studio in STUDIOS {
            assert_eq!(by_id(studio.id), Some(studio));
            let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
            assert!(studio.id.chars().all(plain), "{}", studio.id);
            assert!(studio.id.len() <= 40, "{}", studio.id);
        }
    }
}
