use super::*;
use crate::progress::testenv::{Env, START};
use moss_platform::timestamp::{DAY, HOUR, SECOND};

fn place(position_ms: i64) -> Entry {
    Entry {
        user_id: "local".to_string(),
        owner_kind: KIND_MOVIE.to_string(),
        owner_id: "m1".to_string(),
        position_ms,
        duration_ms: 100_000,
        ..Entry::default()
    }
}

fn by(player: &str) -> SaveOrder {
    SaveOrder {
        player: player.to_string().try_into().expect("id"),
        seq: 1,
    }
}

/// A playback and a mark are both as old as `ago` says, and not from before
/// 1970, where a time is "not set".
#[tokio::test]
async fn a_save_is_stored_with_the_time_it_was_reached_at() {
    for (ago, reached_at) in [
        (Duration::ZERO, START.0),
        (2 * SECOND, START.0 - 2_000),
        (HOUR, START.0 - 3_600_000),
        (3 * DAY, START.0 - 259_200_000),
        (100 * 365 * DAY, 0),
        (Duration(i64::MAX), 0),
    ] {
        for mark in [false, true] {
            let env = Env::new().await;
            let saved = if mark {
                env.store.save_mark(place(1_000), None, ago).await
            } else {
                env.store.save_playback(place(1_000), None, ago).await
            };
            saved.expect("save");
            let stored = env.store.get("local", KIND_MOVIE, "m1").await.expect("get");
            assert_eq!(stored.updated_at.0, reached_at, "{ago}, mark: {mark}");
        }
    }
}

/// Two players that were offline: the place reached last stays in both orders.
#[tokio::test]
async fn the_place_reached_last_stays_in_both_orders_of_two_players() {
    for ago in [Duration::ZERO, 2 * SECOND, HOUR, 3 * DAY] {
        let earlier = ("tv", 60_000, ago + SECOND);
        let later = ("phone", 20_000, ago);
        for order in [[earlier, later], [later, earlier]] {
            let env = Env::new().await;
            for (player, position, ago) in order {
                env.store
                    .save_playback(place(position), Some(&by(player)), ago)
                    .await
                    .expect("save");
            }
            let stored = env.store.get("local", KIND_MOVIE, "m1").await.expect("get");
            assert_eq!(stored.position_ms, 20_000, "{order:?}");
        }
    }
}
