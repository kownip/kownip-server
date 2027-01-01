//! Step 5's deferred `internal/catalog` tests: the store writes the metadata
//! and scan packages drive (image replacement, provider data, collections,
//! the metadata link) and the removed-file purge.

use super::*;

async fn count(db: &db::Db, sql: &str, args: &[&str]) -> i64 {
    let mut query = db.query(sql);
    for arg in args {
        query = query.bind(*arg);
    }
    let row = query.fetch_one(db).await.expect("count");
    row.get("n").expect("count")
}

// --- images ---------------------------------------------------------------

// --- series provider data -------------------------------------------------

// --- collections ----------------------------------------------------------

// --- purge ----------------------------------------------------------------

#[tokio::test]
async fn purge_removed() {
    let (store, db) = store().await;
    let lib = library(&store).await;

    let gone = movie(&store, &lib, "Gone", 2000); // only file removed long ago
    let shared = movie(&store, &lib, "Shared", 2001); // one version removed, one live
    let recent = movie(&store, &lib, "Recent", 2002); // removed after the cutoff
    let gone = gone.await;
    let shared = shared.await;
    let recent = recent.await;
    for id in [&gone.id, &shared.id, &recent.id] {
        store
            .set_external_id(OWNER_MOVIE, id, "tmdb", id)
            .await
            .expect("external id");
    }
    store
        .replace_images(
            OWNER_MOVIE,
            &gone.id,
            IMAGE_POSTER,
            &[Image {
                file_path: "p.jpg".to_string(),
                ..Image::default()
            }],
        )
        .await
        .expect("images");
    for id in [&gone.id, &shared.id] {
        db.db()
            .query(
                "INSERT INTO watch_progress (user_id, owner_kind, owner_id, position_ms, duration_ms, updated_at) \
                 VALUES ('u', 'movie', ?, 1, 2, 3)",
            )
            .bind(id)
            .execute(db.db())
            .await
            .expect("progress");
    }
    let gone_file = file(&store, &lib, &gone, "gone.mkv").await;
    let shared_old = file(&store, &lib, &shared, "shared-1080p.mkv").await;
    let _shared_4k = file(&store, &lib, &shared, "shared-4k.mkv").await;
    let recent_file = file(&store, &lib, &recent, "recent.mkv").await;

    let old = Timestamp(1_000);
    let newer = Timestamp(9_000);
    for (id, at) in [
        (&gone_file.id, old),
        (&shared_old.id, old),
        (&recent_file.id, newer),
    ] {
        store.mark_file_removed(id, at).await.expect("mark");
    }

    let n = store
        .purge_removed(&lib.id, Timestamp(5_000))
        .await
        .expect("purge");
    assert_eq!(n, 2, "purged files");

    assert!(matches!(
        store.get_movie(&gone.id).await,
        Err(Error::NotFound)
    ));
    let check = |table: &str, column: &str, id: &str| {
        let table = table.to_string();
        let column = column.to_string();
        let id = id.to_string();
        let db = db.db().clone();
        async move {
            let sql = format!("SELECT COUNT(*) AS n FROM {table} WHERE {column} = ?");
            let row = db
                .query(&sql)
                .bind(&id)
                .fetch_one(&db)
                .await
                .expect("count");
            row.get::<i64>("n").expect("n")
        }
    };
    assert_eq!(check("external_ids", "owner_id", &gone.id).await, 0);
    assert_eq!(check("images", "owner_id", &gone.id).await, 0);
    assert_eq!(check("watch_progress", "owner_id", &gone.id).await, 0);
    assert_eq!(check("watch_progress", "owner_id", &shared.id).await, 1);
    assert_eq!(
        count(db.db(), "SELECT COUNT(*) AS n FROM tracks", &[]).await,
        0
    );
    for m in [&shared, &recent] {
        store.get_movie(&m.id).await.expect("movie survived");
    }
    assert_eq!(
        check("video_files", "owner_id", &shared.id).await,
        1,
        "files of the shared movie"
    );
}

// --- episodes.has_file -------------------------------------------------------

/// Asserts that `has_file` of every episode equals "has a live file".
async fn assert_has_file_in_step(db: &db::Db, step: &str) {
    let bad = count(
        db,
        "SELECT COUNT(*) AS n FROM episodes e WHERE e.has_file <> EXISTS ( \
         SELECT 1 FROM video_files f WHERE f.owner_kind = 'episode' AND f.owner_id = e.id \
         AND f.removed_at IS NULL)",
        &[],
    )
    .await;
    assert_eq!(bad, 0, "has_file differs from the live files after {step}");
}

async fn has_file(store: &Store, id: &str) -> bool {
    store.get_episode(id).await.expect("episode").has_file
}

#[tokio::test]
async fn has_file_follows_every_file_writer() {
    let (store, db) = store().await;
    let lib = show_library(&store).await;
    let ser = series(&store, &lib, "Files", 2020).await;
    let season = season(&store, &ser, 1).await;
    let mut one = episode(&store, &season, 1, "One").await;
    one.match_status = MATCH_MATCHED.to_string();
    store.save_episode(&mut one).await.expect("matched");
    let two = episode(&store, &season, 2, "Two").await;
    assert_has_file_in_step(db.db(), "creating episodes").await;
    assert!(!has_file(&store, &one.id).await);

    let mut file = episode_file(&store, &lib, &one, "files-1.mkv").await;
    assert_has_file_in_step(db.db(), "insert").await;
    assert!(has_file(&store, &one.id).await);

    // A second file, then a move of the first to another episode.
    let extra = episode_file(&store, &lib, &one, "files-1b.mkv").await;
    file.owner_id = two.id.clone();
    store
        .save_video_file(&mut file, &mut [])
        .await
        .expect("move");
    assert_has_file_in_step(db.db(), "move").await;
    assert!(has_file(&store, &one.id).await, "one keeps its other file");
    assert!(has_file(&store, &two.id).await);

    store
        .mark_file_removed(&extra.id, Timestamp(1_000))
        .await
        .expect("remove");
    assert_has_file_in_step(db.db(), "mark removed").await;
    assert!(!has_file(&store, &one.id).await);

    store.mark_file_restored(&extra.id).await.expect("restore");
    assert_has_file_in_step(db.db(), "restore").await;
    assert!(has_file(&store, &one.id).await);

    store
        .mark_file_removed(&extra.id, Timestamp(1_000))
        .await
        .expect("remove again");
    store
        .purge_removed(&lib.id, Timestamp(9_000))
        .await
        .expect("purge");
    assert_has_file_in_step(db.db(), "purge").await;
    assert!(!has_file(&store, &one.id).await);

    // A rename drops a removed duplicate of the target path.
    let stale = episode_file(&store, &lib, &two, "files-2-old.mkv").await;
    store
        .mark_file_removed(&stale.id, Timestamp(1_000))
        .await
        .expect("remove stale");
    assert!(store
        .rename_video_file(&file.id, "files-1.mkv", "files-2-old.mkv")
        .await
        .expect("rename"));
    assert_has_file_in_step(db.db(), "rename over a removed duplicate").await;
    assert!(has_file(&store, &two.id).await);
}

// --- delete a title ---------------------------------------------------------

async fn cached_title(store: &Store, provider_id: &str) -> TitleMetadata {
    let mut title = TitleMetadata {
        kind: TITLE_SERIES.to_string(),
        provider: "tmdb".to_string(),
        provider_id: provider_id.to_string(),
        title: format!("Title {provider_id}"),
        detailed: true,
        ..TitleMetadata::default()
    };
    store
        .upsert_title_metadata(&mut title)
        .await
        .expect("title");
    title
}

#[tokio::test]
async fn delete_series_takes_live_files_and_keeps_shared_title_rows() {
    let (store, db) = store().await;
    let lib = show_library(&store).await;
    let ser = series(&store, &lib, "Live", 2020).await;
    let season = season(&store, &ser, 1).await;
    let ep = episode(&store, &season, 1, "One").await;
    let file = episode_file(&store, &lib, &ep, "Live/Season 1/live-1.mkv").await;
    insert_image(&db, OWNER_EPISODE, &ep.id, IMAGE_POSTER, "still.jpg").await;
    // A live file no longer refuses the delete; its row goes and the
    // exclusion is written in the same transaction.
    let deleted = store
        .delete_series(&ser.id, &["Live".to_string(), String::new()], "admin")
        .await
        .expect("delete");
    assert_eq!(deleted.file_ids, vec![file.id.clone()]);
    for table in ["series", "episodes", "images", "video_files"] {
        let got = count(db.db(), &format!("SELECT COUNT(*) AS n FROM {table}"), &[]).await;
        assert_eq!(got, 0, "{table} left");
    }
    // The root ("") is never excluded.
    assert_eq!(
        store.scan_exclusions(&lib.id).await.expect("exclusions"),
        vec!["Live".to_string()]
    );
    let ser = series(&store, &lib, "Live", 2020).await;
    let season = self::season(&store, &ser, 1).await;
    let ep = episode(&store, &season, 1, "One").await;
    let file = episode_file(&store, &lib, &ep, "live-1.mkv").await;

    // A series in another library that links the same title row keeps it
    // (one library holds one row per title).
    let other = library_named(&store, "More shows", KIND_SHOWS).await;
    let sibling = series(&store, &other, "Sibling", 2020).await;
    let title = cached_title(&store, "2").await;
    for id in [&ser.id, &sibling.id] {
        store
            .link_metadata(OWNER_SERIES, id, &title.id, &[])
            .await
            .expect("link");
    }
    store
        .mark_file_removed(&file.id, Timestamp(1_000))
        .await
        .expect("mark");
    store
        .delete_series(&ser.id, &[], "admin")
        .await
        .expect("delete");
    store.get_title_metadata(&title.id).await.expect("kept");

    // A request that wants the title keeps it too.
    let wanted = cached_title(&store, "3").await;
    let lone = series(&store, &lib, "Lone", 2020).await;
    store
        .link_metadata(OWNER_SERIES, &lone.id, &wanted.id, &[])
        .await
        .expect("link");
    store
        .set_title_wanted(&wanted.id, true)
        .await
        .expect("wanted");
    store
        .delete_series(&lone.id, &[], "admin")
        .await
        .expect("delete");
    store
        .get_title_metadata(&wanted.id)
        .await
        .expect("wanted kept");
}

#[tokio::test]
async fn the_paths_of_one_disabled_title_are_one_entry() {
    let (store, _db) = store().await;
    let lib = show_library(&store).await;
    let loose = series(&store, &lib, "Loose", 2020).await;
    let files = ["loose-1.mkv".to_string(), "loose-2.mkv".to_string()];
    store
        .delete_series(&loose.id, &files, "admin")
        .await
        .expect("delete");
    let disabled = store.disabled_titles(&lib.id).await.expect("disabled");
    assert_eq!(disabled.len(), 1);
    assert_eq!(disabled[0].title, "Loose");
    assert_eq!(disabled[0].paths, files);
}
