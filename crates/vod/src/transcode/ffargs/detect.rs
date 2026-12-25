use crate::{
    context::Context,
    error::{Error, Result},
    transcode::child::run_child,
};
use std::{
    collections::HashSet,
    process::{Command, Stdio},
    time::Duration,
};

crate::sentinel!(
    /// ffmpeg did not answer in time. This says how busy the machine is, not
    /// what ffmpeg can do: ask again.
    pub ERR_NO_ANSWER, "ffargs: ffmpeg did not answer in time"
);

#[derive(Clone, Debug, Default)]
pub struct Info {
    pub version: String,
    pub encoders: HashSet<String>,
    pub decoders: HashSet<String>,
    pub filters: HashSet<String>,
}
impl Info {
    pub fn require(&self) -> Result<()> {
        let mut missing = Vec::new();
        for e in ["libx264", "aac"] {
            if !self.encoders.contains(e) {
                missing.push(format!("encoder {e}"));
            }
        }
        for f in ["scale", "overlay", "format"] {
            if !self.filters.contains(f) {
                missing.push(format!("filter {f}"));
            }
        }
        if missing.is_empty() {
            Ok(())
        } else {
            Err(Error::new(format!(
                "ffargs: ffmpeg lacks {}",
                missing.join(", ")
            )))
        }
    }
    pub fn can_decode_audio(&self, codec: &str) -> bool {
        let names: &[&str] = match codec {
            "aac" => &["aac", "aac_fixed"],
            "ac3" => &["ac3", "ac3_fixed"],
            "eac3" => &["eac3"],
            "dts" => &["dca"],
            "truehd" => &["truehd"],
            "opus" => &["opus", "libopus"],
            "vorbis" => &["vorbis", "libvorbis"],
            "mp3" => &["mp3", "mp3float"],
            "mp2" => &["mp2", "mp2float"],
            "pcm" => &["pcm_s16le", "pcm_s24le", "pcm_s32le", "pcm_f32le"],
            _ => &[codec],
        };
        names.iter().any(|n| self.decoders.contains(*n))
    }
    pub fn can_encode_audio(&self, codec: &str) -> bool {
        self.encoders.contains(codec)
    }
}
pub fn names(listing: &str) -> HashSet<String> {
    listing
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let flags = fields.next()?;
            let name = fields.next()?;
            if name == "="
                || flags.len() < 2
                || !flags
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b == b'.' || b == b'|')
            {
                return None;
            }
            Some(name.to_owned())
        })
        .collect()
}
fn output(ctx: &Context, ffmpeg: &str, arg: &str, limit: Duration) -> Result<String> {
    let fail = |msg: String| Error::new(format!("ffargs: {ffmpeg} {arg}: {msg}"));
    let (ctx, _cancel) = ctx.with_timeout(limit);
    let done = run_child(
        &ctx,
        Command::new(ffmpeg)
            .args(["-hide_banner", arg])
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    )
    .map_err(|e| fail(e.to_string()))?;
    if done.stopped.is_some() {
        return Err(Error::wrap(
            format!("ffargs: {ffmpeg} {arg}: no answer in {limit:?}"),
            &ERR_NO_ANSWER,
        ));
    }
    let stdout = done.stdout.map_err(|e| fail(e.to_string()))?;
    if !done.status.success() {
        return Err(fail(format!(
            "exit status {}",
            done.status.code().unwrap_or(-1)
        )));
    }
    Ok(String::from_utf8_lossy(&stdout).into_owned())
}

/// Asks `ffmpeg` what it can do. Each of the four launches gets `limit` for
/// itself. An error that is [`ERR_NO_ANSWER`] leaves the question open; every
/// other one is the answer that this ffmpeg does not work.
pub fn detect(ctx: &Context, ffmpeg: &str, limit: Duration) -> Result<Info> {
    let ask = |arg| output(ctx, ffmpeg, arg, limit);
    let version = ask("-version")?;
    let encoders = ask("-encoders")?;
    let decoders = ask("-decoders")?;
    let filters = ask("-filters")?;
    Ok(Info {
        version: version.lines().next().unwrap_or("").trim().into(),
        encoders: names(&encoders),
        decoders: names(&decoders),
        filters: names(&filters),
    })
}
