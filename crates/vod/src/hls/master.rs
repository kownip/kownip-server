use super::*;

#[derive(Clone, Debug, Default)]
pub struct ClosedCaption {
    pub id: String,
    pub label: String,
    pub language: String,
    pub default_set: bool,
    pub is_default: bool,
}
pub struct MasterParams<'a> {
    pub conf: &'a Config,
    pub base_url: &'a str,
    pub media_uri: &'a str,
    pub tracks: &'a [Option<Track>],
    pub container: ContainerFormat,
    pub sample_aes_cenc: bool,
    pub closed_captions_set: bool,
    pub closed_captions: &'a [ClosedCaption],
    pub media_type_vod: bool,
    pub is_live_event: bool,
    pub clip_count: u32,
    pub audio_filtering_needed: bool,
    pub has_multi_sequences: bool,
    pub default_audio: i32,
    pub default_subtitle: i32,
    /// The parts of the stream that the tracks' `segment_sizes` are for: how
    /// long each is, in ms.
    pub segments_ms: &'a [u64],
    /// The shortest run of parts that has a rate of its own, in ms: half the
    /// target duration (RFC 8216, 4.3.4.2).
    pub rate_window_ms: u64,
}
#[derive(Default)]
struct Sets<'a> {
    muxed: Vec<(Option<&'a Track>, Option<&'a Track>)>,
    video: Vec<Vec<&'a Track>>,
    audio: Vec<Vec<&'a Track>>,
    sub: Vec<Vec<&'a Track>>,
}
impl Sets<'_> {
    fn total(&self) -> usize {
        self.muxed.len()
            + self.video.iter().map(Vec::len).sum::<usize>()
            + self.audio.len()
            + self.sub.len()
    }
}
fn sets(tracks: &[Option<Track>], muxed: bool) -> Sets<'_> {
    let all: Vec<_> = tracks.iter().flatten().collect();
    let labels: Vec<_> = all
        .iter()
        .filter(|t| t.media_type == MediaType::Audio && !t.label.0.is_empty())
        .map(|t| &t.label)
        .collect();
    let multi = labels
        .first()
        .is_some_and(|first| labels.iter().any(|label| label != first));
    let mut v: Vec<Vec<&Track>> = vec![];
    let mut a: Vec<Vec<&Track>> = vec![];
    let mut s: Vec<Vec<&Track>> = vec![];
    for t in &all {
        let groups = match t.media_type {
            MediaType::Video => &mut v,
            MediaType::Audio => &mut a,
            MediaType::Subtitle if !t.label.0.is_empty() => &mut s,
            _ => continue,
        };
        if let Some(group) = groups.iter_mut().find(|g| match t.media_type {
            MediaType::Video => true,
            MediaType::Audio => g[0].codec_id == t.codec_id && (!multi || g[0].label == t.label),
            _ => g[0].label == t.label,
        }) {
            if t.media_type != MediaType::Subtitle && !(t.media_type == MediaType::Audio && multi) {
                group.push(t);
            }
        } else {
            groups.push(vec![t]);
        }
    }
    let mut result = Sets::default();
    if muxed && !v.is_empty() {
        let mut sequences: Vec<Vec<&Track>> = vec![];
        for t in &all {
            if let Some(seq) = sequences
                .iter_mut()
                .find(|s| s[0].sequence_index == t.sequence_index)
            {
                seq.push(t)
            } else {
                sequences.push(vec![t])
            }
        }
        for seq in sequences {
            let has_video = seq.iter().any(|t| t.media_type == MediaType::Video);
            let audio = seq
                .iter()
                .copied()
                .find(|t| t.media_type == MediaType::Audio)
                .or_else(|| {
                    if has_video {
                        all.iter()
                            .copied()
                            .find(|t| t.media_type == MediaType::Audio)
                    } else {
                        None
                    }
                });
            for t in seq {
                if has_video && t.media_type == MediaType::Video {
                    result.muxed.push((Some(t), audio));
                } else if !has_video && t.media_type == MediaType::Audio {
                    result.muxed.push((None, Some(t)));
                }
            }
        }
        if a.len() > 1 {
            result.audio = a;
        }
    } else {
        result.video = v;
        result.audio = a;
    }
    result.sub = s;
    result
}
fn append(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(s.as_bytes());
}
fn url(p: &MasterParams<'_>, prefix: &str, tracks: &[Option<&Track>]) -> String {
    index_url(
        prefix,
        tracks,
        p.has_multi_sequences,
        p.base_url,
        p.media_uri,
    )
}
/// What Apple's players read to know a rendition as SDH: the system menu then
/// tells it from the plain subtitles of the same language, and the system's
/// "Closed Captions + SDH" setting finds it.
const SDH_CHARACTERISTICS: &str = "CHARACTERISTICS=\"public.accessibility.describes-spoken-dialog,public.accessibility.describes-music-and-sound\",";
fn media_tags(out: &mut Vec<u8>, p: &MasterParams<'_>, groups: &[Vec<&Track>], audio: bool) {
    out.push(b'\n');
    let choice = if audio {
        p.default_audio
    } else {
        p.default_subtitle
    };
    let chosen = |i: usize| {
        let (g, t) = (&groups[i], groups[i][0]);
        if choice > 0 {
            g.iter().any(|t| t.index as i64 + 1 == choice as i64)
        } else if t.default_set {
            t.is_default
        } else {
            audio && i == 0
        }
    };
    // An audio group is one codec. Without a default in it, Apple's players
    // play a variant that names it without sound, so its first track is one.
    let leads = |i: usize| {
        let mut group =
            (0..groups.len()).filter(|&j| groups[j][0].codec_id == groups[i][0].codec_id);
        audio && group.clone().next() == Some(i) && !group.any(chosen)
    };
    for (i, g) in groups.iter().enumerate() {
        let t = g[0];
        let typ = if audio { "AUDIO" } else { "SUBTITLES" };
        let id = if audio {
            format!("audio{}", t.codec_id.0.wrapping_sub(CodecId::AAC.0))
        } else {
            "subs".into()
        };
        append(
            out,
            &format!("#EXT-X-MEDIA:TYPE={typ},GROUP-ID=\"{id}\",NAME=\""),
        );
        if t.label.0.is_empty() {
            append(out, "default")
        } else {
            out.extend_from_slice(&t.label.0)
        }
        append(out, "\",");
        if !t.lang_str.0.is_empty() {
            append(out, "LANGUAGE=\"");
            out.extend_from_slice(&t.lang_str.0);
            append(out, "\",");
        }
        let default = chosen(i) || leads(i);
        let auto = default || (!audio && t.forced);
        append(
            out,
            &format!(
                "AUTOSELECT={},DEFAULT={},",
                if auto { "YES" } else { "NO" },
                if default { "YES" } else { "NO" }
            ),
        );
        if !audio && t.forced {
            append(out, "FORCED=YES,");
        }
        if !audio && t.sdh {
            append(out, SDH_CHARACTERISTICS);
        }
        if audio {
            // Apple's players offer an Atmos rendition as one by "16/JOC".
            let channels = match t.atmos_objects {
                Some(objects) => format!("{objects}/JOC"),
                None => t.channels.to_string(),
            };
            append(out, &format!("CHANNELS=\"{channels}\","));
        }
        append(
            out,
            &format!("URI=\"{}\"\n", url(p, &p.conf.index_prefix, &[Some(t)])),
        );
    }
    out.push(b'\n');
}
fn video_range(t: &Track) -> &'static str {
    if t.is_dovi {
        ",VIDEO-RANGE=PQ"
    } else {
        match t.transfer_chr {
            1 => ",VIDEO-RANGE=SDR",
            16 => ",VIDEO-RANGE=PQ",
            18 => ",VIDEO-RANGE=HLG",
            _ => "",
        }
    }
}
/// `rate` as a playlist can state it.
fn stated(rate: u64) -> u64 {
    rate.min(media::MAX_BITRATE.into())
}
/// The bit rate of the busiest run of `parts`, each its bytes and its length in
/// ms. A run is at least `window` ms long, or all the parts: a part of 1 ms has
/// no rate of its own.
pub fn peak_rate(parts: &[(u64, u64)], window: u64) -> u64 {
    let whole: u64 = parts.iter().map(|(_, ms)| ms).sum();
    let window = window.min(whole).max(1);
    let (mut peak, mut from, mut size, mut ms) = (0, 0, 0u64, 0);
    for (bytes, length) in parts {
        size += bytes;
        ms += length;
        // The shortest run that ends here and is long enough.
        while ms - parts[from].1 >= window {
            size -= parts[from].0;
            ms -= parts[from].1;
            from += 1;
        }
        if ms >= window {
            peak = peak.max((size * 8000).div_ceil(ms));
        }
    }
    peak
}
/// The peak and the average bit rate of tracks that play together, or `None`
/// when no segment sizes are known. A track without sizes counts with its
/// bitrate and a tenth for its container.
fn measured_rates(p: &MasterParams<'_>, tracks: &[Option<&Track>]) -> Option<(u64, u64)> {
    let (sized, flat): (Vec<&Track>, Vec<&Track>) = tracks
        .iter()
        .flatten()
        .partition(|t| t.segment_sizes.len() == p.segments_ms.len());
    let whole: u64 = p.segments_ms.iter().sum();
    if sized.is_empty() || whole == 0 {
        return None;
    }
    let flat: u64 = flat.iter().map(|t| u64::from(t.bitrate) * 11 / 10).sum();
    let bytes = |i: usize| sized.iter().map(|t| t.segment_sizes[i]).sum::<u64>();
    let segments = p.segments_ms.iter().enumerate();
    let parts: Vec<_> = segments.map(|(i, &ms)| (bytes(i), ms)).collect();
    let size: u64 = parts.iter().map(|(bytes, _)| bytes).sum();
    Some((
        flat + peak_rate(&parts, p.rate_window_ms),
        flat + (size * 8000).div_ceil(whole),
    ))
}
fn stream(
    out: &mut Vec<u8>,
    p: &MasterParams<'_>,
    sets: &Sets<'_>,
    video: Option<&Track>,
    audio: Option<&Track>,
    group: Option<&Track>,
) {
    let a = group.or(audio);
    if let Some(v) = video {
        let mut rate = v.bitrate as u64;
        let mut avg = v.avg_bitrate as u64;
        if let Some(a) = a {
            rate += a.bitrate as u64;
            if avg != 0 {
                avg += a.avg_bitrate as u64;
            }
        }
        if let Some((peak, average)) = measured_rates(p, &[Some(v), a]) {
            (rate, avg) = (peak, average);
        }
        if v.bandwidth_override != 0 {
            rate = v.bandwidth_override;
            avg = 0;
        }
        let (rate, avg) = (stated(rate), stated(avg));
        let milli = media::frame_rate_milli(v.timescale, v.min_frame_duration, v.frame_duration_ns);
        let (integer, fraction) = (milli / 1000, milli % 1000);
        append(out,&format!("#EXT-X-STREAM-INF:PROGRAM-ID=1,BANDWIDTH={rate},RESOLUTION={}x{},FRAME-RATE={integer}.{fraction:03},CODECS=\"",v.width,v.height));
        if !v.codecs_override.is_empty() {
            append(out, &v.codecs_override)
        } else {
            append(out, &v.codec_name);
            if let Some(a) = a {
                append(out, ",");
                append(out, &a.codec_name);
            }
        }
        append(out, "\"");
        // Only fMP4 carries the configuration box that goes with it.
        if !v.supplemental_codecs.is_empty() && p.container == ContainerFormat::Fmp4 {
            let codecs = &v.supplemental_codecs;
            append(out, &format!(",SUPPLEMENTAL-CODECS=\"{codecs}\""));
        }
        if avg != 0 {
            append(out, &format!(",AVERAGE-BANDWIDTH={avg}"));
        }
        append(out, video_range(v));
    } else if let Some(a) = a {
        let (rate, avg) = measured_rates(p, &[Some(a)])
            .unwrap_or((u64::from(a.bitrate), u64::from(a.avg_bitrate)));
        let (rate, avg) = (stated(rate), stated(avg));
        append(
            out,
            &format!(
                "#EXT-X-STREAM-INF:PROGRAM-ID=1,BANDWIDTH={rate},CODECS=\"{}\"",
                a.codec_name
            ),
        );
        if avg != 0 {
            append(out, &format!(",AVERAGE-BANDWIDTH={avg}"));
        }
    }
    if !sets.audio.is_empty() && sets.total() > 1 {
        let a = group.unwrap();
        append(
            out,
            &format!(
                ",AUDIO=\"audio{}\"",
                a.codec_id.0.wrapping_sub(CodecId::AAC.0)
            ),
        );
    }
    if !sets.sub.is_empty() {
        append(out, ",SUBTITLES=\"subs\"");
    }
    if p.closed_captions_set {
        append(
            out,
            if p.closed_captions.is_empty() {
                ",CLOSED-CAPTIONS=NONE"
            } else {
                ",CLOSED-CAPTIONS=\"cc0\""
            },
        );
    }
    out.push(b'\n');
}
fn variants(out: &mut Vec<u8>, p: &MasterParams<'_>, s: &Sets<'_>, group: Option<&Track>) {
    let rows: Vec<(Option<&Track>, Option<&Track>)> = if !s.muxed.is_empty() {
        s.muxed.clone()
    } else if !s.video.is_empty() {
        s.video.iter().flatten().map(|v| (Some(*v), None)).collect()
    } else {
        s.audio.iter().flatten().map(|a| (None, Some(*a))).collect()
    };
    for (v, a) in rows {
        stream(out, p, s, v, a, group);
        append(out, &url(p, &p.conf.index_prefix, &[v, a, None]));
        out.push(b'\n');
    }
    out.push(b'\n');
}
pub fn build_master_playlist(p: &MasterParams<'_>) -> Result<Vec<u8>, &'static str> {
    let muxed = !p.conf.force_unmuxed && !p.sample_aes_cenc;
    let mut s = sets(p.tracks, muxed);
    if muxed && !s.audio.is_empty() && s.total() > 1 {
        s = sets(p.tracks, false);
    }
    if s.muxed.is_empty() && s.video.is_empty() && s.audio.is_empty() {
        return Err("hls: no audio/video tracks");
    }
    let iframe = p.conf.output_iframes_playlist
        && (p.media_type_vod || p.is_live_event)
        && p.clip_count <= 1
        && !p.audio_filtering_needed
        && (!s.muxed.is_empty() || !s.video.is_empty());
    let mut out = b"#EXTM3U\n".to_vec();
    let alternative = !s.audio.is_empty() && s.total() > 1;
    if alternative {
        media_tags(&mut out, p, &s.audio, true);
    }
    if !s.sub.is_empty() {
        media_tags(&mut out, p, &s.sub, false);
    }
    if p.closed_captions_set && !p.closed_captions.is_empty() {
        for (i, cc) in p.closed_captions.iter().enumerate() {
            append(
                &mut out,
                &format!(
                    "#EXT-X-MEDIA:TYPE=CLOSED-CAPTIONS,GROUP-ID=\"cc0\",NAME=\"{}\",",
                    cc.label
                ),
            );
            if !cc.language.is_empty() {
                append(&mut out, &format!("LANGUAGE=\"{}\",", cc.language));
            }
            let d = if cc.default_set {
                cc.is_default
            } else {
                i == 0
            };
            append(
                &mut out,
                &format!(
                    "AUTOSELECT={},DEFAULT={},INSTREAM-ID=\"{}\"\n",
                    if d { "YES" } else { "NO" },
                    if d { "YES" } else { "NO" },
                    cc.id
                ),
            );
        }
        out.push(b'\n');
    }
    if alternative {
        let mut seen = vec![];
        for g in &s.audio {
            let t = g[0];
            if !seen.contains(&t.codec_id) {
                seen.push(t.codec_id);
                variants(&mut out, p, &s, Some(t));
            }
        }
    } else {
        let group = if !s.audio.is_empty()
            && s.muxed.len() + s.video.len() + s.audio.len() + s.sub.len() > 1
        {
            Some(s.audio[0][0])
        } else {
            None
        };
        variants(&mut out, p, &s, group);
    }
    if iframe {
        // An fMP4 I-frame playlist has the video alone.
        let fmp4 = p.container == ContainerFormat::Fmp4;
        let rows: Vec<_> = if !s.muxed.is_empty() {
            s.muxed.clone()
        } else {
            s.video.iter().flatten().map(|v| (Some(*v), None)).collect()
        };
        for (v, a) in rows {
            if let Some(v) = v {
                let a = a.filter(|_| !fmp4);
                if (!fmp4
                    && p.conf.container == ContainerFormat::Auto
                    && v.codec_id != CodecId::AVC)
                    || v.key_frame_bitrate == 0
                {
                    continue;
                }
                append(&mut out,&format!("#EXT-X-I-FRAME-STREAM-INF:BANDWIDTH={},RESOLUTION={}x{},CODECS=\"{}\",URI=\"{}\"{}\n",stated(v.key_frame_bitrate.into()),v.width,v.height,v.codec_name,url(p,&p.conf.iframes_prefix,&[Some(v),a,None]),video_range(v)));
            }
        }
    }
    Ok(out)
}
