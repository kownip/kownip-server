use crate::{
    context::Context,
    error::{Error, Result},
    transcode::child::run_child,
};
use rustix::io::Errno;
use std::{
    collections::HashSet,
    io,
    os::unix::process::ExitStatusExt,
    process::{Command, Stdio},
    time::Duration,
};

crate::sentinel!(
    /// ffmpeg did not come to an answer. This says how busy the machine is,
    /// not what ffmpeg can do: ask again.
    pub ERR_NO_ANSWER, "ffargs: ffmpeg did not answer"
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
/// Whether a program that did not start can start later: the machine is out of
/// processes, memory or file handles.
fn short_of_resources(err: &io::Error) -> bool {
    let passing = [Errno::AGAIN, Errno::NOMEM, Errno::MFILE, Errno::NFILE];
    Errno::from_io_error(err).is_some_and(|errno| passing.contains(&errno))
}

fn output(ctx: &Context, ffmpeg: &str, arg: &str, limit: Duration) -> Result<String> {
    let text = |msg: String| format!("ffargs: {ffmpeg} {arg}: {msg}");
    let fail = |msg: String| Error::new(text(msg));
    let no_answer = |msg: String| Error::wrap(text(msg), &ERR_NO_ANSWER);
    let (ctx, _cancel) = ctx.with_timeout(limit);
    let done = run_child(
        &ctx,
        Command::new(ffmpeg)
            .args(["-hide_banner", arg])
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    )
    .map_err(|e| match short_of_resources(&e) {
        true => no_answer(e.to_string()),
        false => fail(e.to_string()),
    })?;
    if done.stopped.is_some() {
        return Err(no_answer(format!("no answer in {limit:?}")));
    }
    // Killed from outside, for example because memory ran out.
    if done.status.signal() == Some(rustix::process::Signal::KILL.as_raw()) {
        return Err(no_answer("killed".into()));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_machine_is_not_an_answer() {
        let from = |errno: Errno| io::Error::from_raw_os_error(errno.raw_os_error());
        for errno in [Errno::AGAIN, Errno::NOMEM, Errno::MFILE, Errno::NFILE] {
            assert!(short_of_resources(&from(errno)), "{errno:?}");
        }
        for errno in [Errno::NOENT, Errno::ACCESS, Errno::NOEXEC] {
            assert!(!short_of_resources(&from(errno)), "{errno:?}");
        }
    }
}
