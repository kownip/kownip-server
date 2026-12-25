//! The catalog summaries and card art carry what a Continue Watching card and
//! the hero draw.

use super::*;
use moss_catalog::testing::{
    episode, episode_file, file, library, movie, season, series, show_library, store,
};
use moss_catalog::Image;
use std::sync::Arc;

async fn image(store: &Store, owner_kind: &str, owner_id: &str, kind: &str) {
    let img = Image {
        file_path: format!("images/{owner_id}-{kind}.jpg"),
        ..Image::default()
    };
    store
        .replace_images(owner_kind, owner_id, kind, &[img])
        .await
        .expect("image");
}

#[tokio::test]
async fn card_art_has_urls_only_for_stored_images() {
    let (store, _db) = store().await;
    let films = library(&store).await;
    let m = movie(&store, &films, "Heat", 1995).await;
    image(&store, OWNER_MOVIE, &m.id, IMAGE_POSTER).await;
    image(&store, OWNER_MOVIE, &m.id, IMAGE_BACKDROP).await;
    let shows = show_library(&store).await;
    let show = series(&store, &shows, "Dark", 2017).await;
    let s1 = season(&store, &show, 1).await;
    let e1 = episode(&store, &s1, 1, "Secrets").await;
    let e2 = episode(&store, &s1, 2, "Lies").await;
    image(&store, OWNER_SERIES, &show.id, IMAGE_POSTER).await;
    image(&store, OWNER_SERIES, &show.id, IMAGE_LOGO).await;
    image(&store, OWNER_EPISODE, &e1.id, IMAGE_THUMB).await;
    image(&store, OWNER_EPISODE, &e2.id, IMAGE_THUMB).await;
    image(&store, OWNER_EPISODE, &e2.id, IMAGE_STILL).await;

    let items = CatalogItems::new(Arc::clone(&store));
    let mut cards = Vec::new();
    for (kind, id) in [
        (KIND_MOVIE, &m.id),
        (KIND_EPISODE, &e1.id),
        (KIND_EPISODE, &e2.id),
    ] {
        cards.push(items.summary(kind, id).await.expect("summary"));
    }
    let art = items
        .card_art(&cards.iter().collect::<Vec<_>>())
        .await
        .expect("art");
    assert_eq!(
        art[0],
        CardArt {
            poster_url: poster_url(&m.id),
            backdrop_url: backdrop_url(&m.id),
            ..CardArt::default()
        },
        "no logo stored; a movie has no still"
    );
    let show_art = CardArt {
        poster_url: series_poster_url(&show.id),
        logo_url: series_logo_url(&show.id),
        ..CardArt::default()
    };
    assert_eq!(
        art[1],
        CardArt {
            still_url: episode_thumb_url(&e1.id),
            ..show_art.clone()
        },
        "the thumb stands in for a missing still"
    );
    assert_eq!(
        art[2],
        CardArt {
            still_url: episode_still_url(&e2.id),
            ..show_art
        },
        "as getEpisode: the still wins over the thumbnail"
    );
    assert!(items.card_art(&[]).await.expect("none").is_empty());
}

#[tokio::test]
async fn an_item_has_a_file_while_it_has_a_live_one() {
    let (store, _db) = store().await;
    let films = library(&store).await;
    let film = movie(&store, &films, "Heat", 1995).await;
    let shows = show_library(&store).await;
    let show = series(&store, &shows, "Dark", 2017).await;
    let s1 = season(&store, &show, 1).await;
    let pilot = episode(&store, &s1, 1, "Secrets").await;
    let items = CatalogItems::new(Arc::clone(&store));
    let film_file = file(&store, &films, &film, "heat.mkv").await;
    let pilot_file = episode_file(&store, &shows, &pilot, "dark.mkv").await;
    for (kind, id, file) in [
        (KIND_MOVIE, &film.id, film_file),
        (KIND_EPISODE, &pilot.id, pilot_file),
    ] {
        assert!(items.has_file(kind, id).await.expect("live"), "{kind}");
        store
            .mark_file_removed(&file.id, moss_platform::timestamp::Timestamp(5))
            .await
            .expect("remove");
        assert!(!items.has_file(kind, id).await.expect("removed"), "{kind}");
        store.mark_file_restored(&file.id).await.expect("restore");
        assert!(items.has_file(kind, id).await.expect("restored"), "{kind}");
    }
}

#[tokio::test]
async fn the_specials_of_a_series_stand_apart() {
    let (store, _db) = store().await;
    let shows = show_library(&store).await;
    let show = series(&store, &shows, "Dark", 2017).await;
    let mut ids = Vec::new();
    for number in [0, 1, 2] {
        let season = season(&store, &show, number).await;
        ids.push(episode(&store, &season, 1, "Secrets").await.id);
    }
    let items = CatalogItems::new(Arc::clone(&store));
    let found = items.series_episodes(&show.id).await.expect("episodes");
    let found = found.expect("the series");
    assert_eq!(found.specials, ids[..1]);
    assert_eq!(found.numbered, ids[1..]);
    assert_eq!(found.all(), ids);
    assert_eq!(items.series_episodes("nope").await.expect("none"), None);
}
