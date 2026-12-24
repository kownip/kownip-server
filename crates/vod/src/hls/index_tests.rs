use super::*;
use crate::segment::{SegmentDurationItem, SegmentDurations};
fn track(media_type: MediaType) -> Track {
    Track {
        media_type,
        ..Default::default()
    }
}
fn durations(items: &[(u32, u32, u64, bool)]) -> SegmentDurations {
    SegmentDurations {
        timescale: 1000,
        items: items
            .iter()
            .map(
                |&(segment_index, repeat_count, duration, discontinuity)| SegmentDurationItem {
                    segment_index,
                    repeat_count,
                    duration,
                    discontinuity,
                    ..Default::default()
                },
            )
            .collect(),
        ..Default::default()
    }
}
fn build(set: &PlaylistSet, durations: &SegmentDurations, container: ContainerFormat) -> String {
    String::from_utf8(
        build_index_playlist(&IndexParams {
            conf: &Config::default(),
            base_url: "",
            segments_base_url: "",
            container,
            set,
            durations,
            max_segment_duration: 4000,
            encryption: EncryptionMethod::None,
            iframes_only: false,
        })
        .unwrap(),
    )
    .unwrap()
}
