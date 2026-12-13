//! Stream frames: a few seconds of a live channel's HLS segments in, a
//! looping animated WebP and a WebP still out (docs/STREAM-FRAMES.md).
//!
//! The steps, all in [`render`]:
//! 1. [`validate`]: MPEG-TS or MP4 only, 1–4 segments, 8 MiB in all;
//! 2. [`grab`]: about 3 s decoded at 10 fps, fitted in 640x360, by ffmpeg as
//!    a fenced child process (stdin and stdout only, rlimits, seccomp on
//!    Linux, a timeout);
//! 3. [`picture`]: black and single-colour frames dropped, then the loop and
//!    the still encoded with libwebp.
//!
//! Nothing here reads or writes files, or knows where the bytes came from:
//! fetching segments, storage and caching belong to the caller.
//!
//! Moved from OnAir (2026-12-13), which had it from Speed (2026-12-06).

pub mod grab;
pub mod picture;
#[cfg(target_os = "linux")]
pub mod sandbox;
pub mod validate;

use std::{path::Path, time::Duration};

pub use picture::Clip;

/// Largest loop kept: a 3 s 640x360 loop is 0.3–1.5 MB.
pub const MAX_LOOP_BYTES: usize = 3 * 1024 * 1024;
/// Largest still kept.
pub const MAX_STILL_BYTES: usize = 512 * 1024;
/// How long ffmpeg may take (wall clock); its CPU rlimit is the same.
pub const TIMEOUT: Duration = Duration::from_secs(15);

/// Why no frames came out. [`RenderError::code`] is what callers see.
#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    #[error("send 1 to 4 non-empty segments")]
    Invalid,
    #[error("input or output over the size cap")]
    TooBig,
    #[error("segments are neither MPEG-TS nor MP4")]
    NotTsOrMp4,
    #[error("no usable frame (black, a single colour, or not decodable)")]
    NoFrame,
    #[error("decode timed out")]
    Timeout,
    #[error("decoder unavailable: {0}")]
    Unavailable(String),
}

impl RenderError {
    /// A stable code: invalid, too_big, not_ts_or_mp4, no_frame, timeout or
    /// unavailable.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Invalid => "invalid",
            Self::TooBig => "too_big",
            Self::NotTsOrMp4 => "not_ts_or_mp4",
            Self::NoFrame => "no_frame",
            Self::Timeout => "timeout",
            Self::Unavailable(_) => "unavailable",
        }
    }
}

impl From<validate::Invalid> for RenderError {
    fn from(e: validate::Invalid) -> Self {
        match e {
            validate::Invalid::Segments => Self::Invalid,
            validate::Invalid::TooLarge | validate::Invalid::InitTooLarge => Self::TooBig,
            validate::Invalid::Container => Self::NotTsOrMp4,
        }
    }
}

/// The loop and the still from `segments` (after `init`, an fMP4 init
/// section, or empty), decoded by the ffmpeg at `ffmpeg` within `timeout`.
/// CPU-bound once ffmpeg is done (the WebP encoding): run it off the main
/// thread.
pub async fn render(
    ffmpeg: &Path,
    segments: &[Vec<u8>],
    init: &[u8],
    timeout: Duration,
) -> Result<Clip, RenderError> {
    let input = validate::check(segments, init)?;
    let grabbed = match grab::grab(ffmpeg, &input, timeout).await {
        Ok(g) => g,
        Err(grab::GrabError::Timeout) => return Err(RenderError::Timeout),
        Err(grab::GrabError::Spawn(e)) => return Err(RenderError::Unavailable(e.to_string())),
        // Bad or hostile input: ffmpeg output we refuse is "no frame".
        Err(_) => return Err(RenderError::NoFrame),
    };
    // A partial decode (ffmpeg exited with an error) can still make a clip.
    let clip = picture::encode_clip(&grabbed.frames, 1000 / grab::FPS)
        .map_err(|e| RenderError::Unavailable(e.to_string()))?
        .ok_or(RenderError::NoFrame)?;
    if clip.animation.len() > MAX_LOOP_BYTES || clip.still.len() > MAX_STILL_BYTES {
        return Err(RenderError::TooBig);
    }
    Ok(clip)
}
