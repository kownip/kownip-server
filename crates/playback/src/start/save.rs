//! What a device keeps to watch a title without a connection. The file and the
//! tracks are chosen as a start chooses them, but nothing is converted except
//! a sound the device does not take. No session opens: a save is not a play.

use moss_vodengine::{Target, Track, TRACK_SUBTITLE};

use super::*;

/// What a save asks for.
#[derive(Debug, Clone, Default)]
pub struct SaveRequest {
    /// What the device can play.
    pub profile: ClientProfile,
    /// The track choices, as in a start.
    pub preferences: Preferences,
    /// The file to save; empty picks the one a start would play.
    pub file_id: String,
    /// The sound of a stream; `None` picks the one a start would play.
    pub audio_track: Option<i64>,
    /// The device can keep the file as it is.
    pub accept_file: bool,
    /// The device can keep an HLS stream (fMP4).
    pub accept_hls: bool,
    /// Whether a title that streams from a download source may be saved.
    pub on_demand: bool,
}

/// What would be saved.
#[derive(Debug, Clone)]
pub struct SavePlan {
    /// The chosen file.
    pub file: VideoFile,
    /// The file streams from a download source.
    pub on_demand: bool,
    /// The stream's path (`hlsfmp4/<file id>/master-...m3u8`); `None` for the
    /// file as it is.
    pub location: Option<String>,
    /// The chosen sound.
    pub audio: Option<Track>,
    /// The stream holds the sound converted.
    pub audio_converted: bool,
    /// The subtitle tracks to keep beside a stream.
    pub subtitles: Vec<SavedTrack>,
    /// The fonts in the file, beside a stream.
    pub fonts: Vec<moss_vodengine::Attachment>,
    /// The file's chapters.
    pub chapters: Vec<chapters::Chapter>,
    /// The parts to skip.
    pub segments: Vec<PlaybackSegment>,
    /// The title's length.
    pub duration_ms: u64,
}

/// A subtitle track to keep beside a stream.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedTrack {
    /// "vtt", "ass" or "sup": also the extension of its whole file.
    pub format: &'static str,
    /// The track.
    pub track: Track,
}

/// Why a title is not saved.
#[derive(Debug)]
pub enum SaveError {
    /// It streams from a download source, and those are not saved.
    OnDemand,
    /// The device would need a conversion.
    NeedsConversion,
    /// As a start.
    Start(StartError),
}

impl From<StartError> for SaveError {
    fn from(error: StartError) -> SaveError {
        SaveError::Start(error)
    }
}

impl Service {
    /// Plans a save of `item_id` for `user`. The caller checks that saving is
    /// on.
    pub async fn plan_save(
        &self,
        user: Option<&identity::User>,
        item_id: &str,
        request: SaveRequest,
    ) -> Result<SavePlan, SaveError> {
        let SaveRequest {
            mut profile,
            mut preferences,
            file_id,
            audio_track,
            accept_file,
            accept_hls,
            on_demand,
        } = request;
        profile
            .validate()
            .map_err(|e| StartError::Invalid(InvalidRequest::Profile(e.to_string())))?;
        preferences
            .validate()
            .map_err(|e| StartError::Invalid(InvalidRequest::Preferences(e.to_string())))?;
        if let Some(track) = audio_track {
            if track < 1 {
                let out_of_range = true;
                return Err(
                    StartError::Invalid(InvalidRequest::AudioTrack { out_of_range }).into(),
                );
            }
            preferences.audio_track = track;
        }
        if !accept_file {
            profile.direct_containers.clear();
        }
        profile.protocols.clear();
        profile.packagers.clear();
        if accept_hls {
            profile.protocols.push(moss_vodengine::PROTOCOL_HLS.into());
            profile.packagers.push(moss_vodengine::PACKAGER_FMP4.into());
        } else if profile.direct_containers.is_empty() {
            return Err(SaveError::NeedsConversion);
        }

        let user_id = user.map(|user| user.id.clone()).unwrap_or_default();
        let mut held = self.held().await?;
        let mut item = match held.item_files(self.items.as_ref(), item_id).await {
            Ok(item) => item,
            Err(moss_catalog::Error::NotFound) => {
                return Err(StartError::ItemNotFound(item_id.to_string()).into())
            }
            Err(e) => return Err(StartError::Internal(format!("item {item_id}: {e}")).into()),
        };
        // No Watch Party room: a room pass is for watching now.
        self.check_access(&mut held, user, &user_id, &item.owner_kind, item_id, "")
            .await?;
        if item.files.is_empty() {
            return Err(StartError::NoPlayableFile(kind_name(&item.owner_kind)).into());
        }
        let mut streamed = std::collections::HashSet::new();
        for file in &item.files {
            if held.streams(&file.id).await? {
                streamed.insert(file.id.clone());
            }
        }
        if !on_demand {
            item.files
                .retain(|file| !streamed.contains(&file.id) || file.id == file_id);
            if item.files.is_empty() || streamed.contains(&file_id) {
                return Err(SaveError::OnDemand);
            }
        }
        let user_choices = self.user_choices(&mut held, &user_id).await;
        let series_choices = self
            .series_choices(&mut held, &user_id, &item.series_id)
            .await;
        drop(held);

        let ask = Ask {
            profile,
            preferences,
            quality: selection::QUALITY_ORIGINAL.to_string(),
            burn: 0,
            save: true,
            user_choices,
            series_choices,
            original_language: item.original_language.clone(),
            wait_until: Instant::now() + ENGINE_TEST_TIMEOUT.std(),
        };
        let Planned {
            file,
            info,
            answers,
            subtitle_languages,
        } = self.plan_item(&item.files, &file_id, &ask).await?;
        let selection = match answers.selection {
            Ok(selection) if selection.target.transcode.is_some() => {
                return Err(SaveError::NeedsConversion)
            }
            Ok(selection) => selection,
            Err(selection::Error::CannotPlay(_)) => return Err(SaveError::NeedsConversion),
            Err(e) => return Err(refusal(&file.id, 0, e).into()),
        };
        let direct = selection.mode == selection::MODE_DIRECT;
        let location = match direct {
            true => None,
            false => Some(stream_location(&file.id, answers.location)?),
        };
        let mut held = self.held().await?;
        let segments = held.segments(&file).await;
        drop(held);
        let find = |kind: &str, number: i64| {
            let mut tracks = info.tracks.iter();
            tracks
                .find(|track| track.track_type == kind && track.number == number)
                .cloned()
        };
        let fonts = info.extra.iter().flat_map(|extra| &extra.attachments);
        Ok(SavePlan {
            on_demand: streamed.contains(&file.id),
            audio: find(TRACK_AUDIO, selection.audio),
            audio_converted: !direct && selection.target.converts_audio(),
            subtitles: match direct {
                true => Vec::new(),
                false => saved_tracks(&info, &subtitle_languages),
            },
            fonts: match direct {
                true => Vec::new(),
                false => fonts.filter(|font| is_served_font(font)).cloned().collect(),
            },
            chapters: chapters::list(&file.media_info),
            segments,
            duration_ms: info.duration_ms,
            location,
            file,
        })
    }

    /// The parts to skip in `file`, as the server knows them now.
    pub async fn saved_segments(
        &self,
        file: &VideoFile,
    ) -> Result<Vec<PlaybackSegment>, StartError> {
        Ok(self.held().await?.segments(file).await)
    }
}

impl Held {
    /// Whether the file streams from a download source.
    async fn streams(&mut self, file_id: &str) -> Result<bool, StartError> {
        let Some(mut db) = self.db() else {
            return Ok(false);
        };
        let row = db
            .query("SELECT 1 FROM stream_sources WHERE file_id = ?")
            .bind(file_id.to_string())
            .fetch_optional_on(&mut db)
            .await
            .map_err(|e| StartError::Internal(format!("stream of file {file_id}: {e}")))?;
        Ok(row.is_some())
    }
}

/// The stream a device keeps: only the chosen picture and sound, and the
/// chosen subtitle track when it is text. An app saves everything a playlist
/// lists, so tracks nobody asked for stay out.
pub(super) fn saved_target(info: &MediaInfo, selection: &selection::Selection) -> Target {
    let subtitle = info.tracks.iter().find(|track| {
        track.track_type == TRACK_SUBTITLE
            && track.number == selection.subtitle
            && matches!(saved_format(info, track), Some("vtt" | "ass"))
    });
    Target {
        video: selection.video,
        audio: selection.audio,
        subtitle: subtitle.map_or(0, |track| track.number),
        only_selected: true,
        all_subtitles: false,
        ..selection.target.clone()
    }
}

/// The format of the whole file of a subtitle track; `None` when the engine
/// makes none.
fn saved_format(info: &MediaInfo, track: &Track) -> Option<&'static str> {
    if !matches!(info.container.as_str(), "matroska" | "webm" | "mpegts") {
        return None;
    }
    if selection::is_served_pgs(&info.container, track) {
        return Some("sup");
    }
    match track.subtitle_format.as_str() {
        "srt" | "webvtt" => Some("vtt"),
        "ass" | "ssa" => Some("ass"),
        _ => None,
    }
}

/// The subtitles to keep: every text track, because they are small, and of the
/// picture tracks (up to 50 MB each) the forced ones and those in `languages`.
fn saved_tracks(info: &MediaInfo, languages: &[String]) -> Vec<SavedTrack> {
    let languages: Vec<String> = languages
        .iter()
        .map(|language| moss_platform::languagecode::normalize(language))
        .filter(|language| !language.is_empty())
        .collect();
    let mut out = Vec::new();
    for track in &info.tracks {
        if track.track_type != TRACK_SUBTITLE {
            continue;
        }
        let Some(format) = saved_format(info, track) else {
            continue;
        };
        let language = moss_platform::languagecode::normalize(&track.language);
        if format != "sup" || track.forced || languages.contains(&language) {
            out.push(SavedTrack {
                format,
                track: track.clone(),
            });
        }
    }
    out
}

/// The subtitle languages of the person: those of the request, else the saved
/// default.
pub(super) fn subtitle_languages(
    preferences: &Preferences,
    defaults: &selection::Defaults,
) -> Vec<String> {
    if !preferences.subtitle_languages.is_empty() {
        return preferences.subtitle_languages.clone();
    }
    match defaults.subtitle_language.as_str() {
        "" | "none" => Vec::new(),
        language => vec![language.to_string()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(number: i64, format: &str, language: &str, forced: bool) -> Track {
        Track {
            number,
            track_type: TRACK_SUBTITLE.to_string(),
            subtitle_format: format.to_string(),
            language: language.to_string(),
            forced,
            ..Track::default()
        }
    }

    fn info(container: &str) -> MediaInfo {
        MediaInfo {
            container: container.to_string(),
            tracks: vec![
                track(1, "srt", "fre", false),
                track(2, "ass", "jpn", false),
                track(3, "pgs", "ger", false),
                track(4, "pgs", "fre", false),
                track(5, "pgs", "fre", true),
                track(6, "vobsub", "ger", false),
            ],
            ..MediaInfo::default()
        }
    }

    #[test]
    fn picture_subtitles_are_kept_only_when_the_person_reads_them_or_they_are_forced() {
        let kept = |info: &MediaInfo, languages: &[&str]| {
            let languages: Vec<String> = languages.iter().map(|l| l.to_string()).collect();
            saved_tracks(info, &languages)
                .iter()
                .map(|saved| (saved.track.number, saved.format))
                .collect::<Vec<_>>()
        };
        let text = [(1, "vtt"), (2, "ass")];
        let info_mkv = info("matroska");
        assert_eq!(kept(&info_mkv, &[]), [text[0], text[1], (5, "sup")]);
        assert_eq!(
            kept(&info_mkv, &["de"]),
            [text[0], text[1], (3, "sup"), (5, "sup")]
        );
        assert_eq!(kept(&info("mp4"), &["de"]), []);
    }

    #[test]
    fn a_saved_stream_lists_one_track_of_each_kind_and_never_a_picture_subtitle() {
        let selection = |subtitle| selection::Selection {
            target: Target {
                all_subtitles: true,
                only_selected: true,
                ..Target::new("hls", "fmp4")
            },
            video: 1,
            audio: 2,
            subtitle,
            verdict: Default::default(),
            mode: moss_vodengine::MODE_REMUX.to_string(),
            transcode_reason: Default::default(),
            transcode_reasons: Vec::new(),
            lowered_for_speed: false,
            unavailable: Vec::new(),
        };
        let at = |subtitle| {
            let target = saved_target(&info("matroska"), &selection(subtitle));
            moss_vodengine::location("f", &target).expect("location")
        };
        assert_eq!(at(1), "hlsfmp4/f/master-v1-a2-t1.m3u8");
        assert_eq!(at(3), "hlsfmp4/f/master-v1-a2.m3u8");
        assert_eq!(at(0), "hlsfmp4/f/master-v1-a2.m3u8");
    }
}
