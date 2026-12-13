//! Node-API binding of `stream-frames`, shipped prebuilt in the
//! `@jgb-solutions/cardy-frames-<platform>` packages and loaded by
//! `@jgb-solutions/cardy/frames` as `stream-frames.node`. Size checks are synchronous; the decode and the
//! encoding run on a worker thread and resolve to the loop and the still.

use std::{
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

use napi::{
    Env, Error, Result, Status, Task,
    bindgen_prelude::{AsyncTask, Buffer},
};
use napi_derive::napi;
use stream_frames::{
    Clip, RenderError, TIMEOUT, render,
    validate::{MAX_INIT_BYTES, MAX_MEDIA_BYTES, MAX_SEGMENTS},
};

/// Decodes at once, at most: each ffmpeg may use 256 MiB of address space,
/// and each holds a worker thread for up to [`TIMEOUT`].
const MAX_AT_ONCE: usize = 2;
static IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);

/// One of the [`MAX_AT_ONCE`] places, given back when the task ends.
struct Slot;

impl Slot {
    fn take() -> Option<Self> {
        let mut n = IN_FLIGHT.load(Ordering::Acquire);
        while n < MAX_AT_ONCE {
            match IN_FLIGHT.compare_exchange_weak(n, n + 1, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => return Some(Self),
                Err(now) => n = now,
            }
        }
        None
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        IN_FLIGHT.fetch_sub(1, Ordering::AcqRel);
    }
}

/// The error's message is the code alone: invalid, too_big, not_ts_or_mp4,
/// no_frame, timeout, busy or unavailable.
fn fail(code: &str) -> Error {
    Error::new(Status::GenericFailure, code.to_owned())
}

/// Sets up the fence once, at startup (Linux): compiles the seccomp filter
/// ffmpeg runs under, and makes this process non-dumpable so a compromised
/// ffmpeg can't read its memory. A failure here means no renders: each would
/// refuse to start ffmpeg without the filter.
#[napi]
pub fn init() -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        stream_frames::sandbox::init()
            .map_err(|e| Error::new(Status::GenericFailure, format!("seccomp filter: {e}")))?;
        stream_frames::sandbox::no_dumps()
            .map_err(|e| Error::new(Status::GenericFailure, format!("non-dumpable: {e}")))?;
    }
    Ok(())
}

/// The loop (animated WebP, 10 fps), the still (WebP) and their size.
#[napi(object)]
pub struct Frames {
    pub animation: Buffer,
    pub still: Buffer,
    pub width: u32,
    pub height: u32,
}

pub struct RenderTask {
    ffmpeg: PathBuf,
    segments: Vec<Vec<u8>>,
    init: Vec<u8>,
    _slot: Slot,
}

#[napi]
impl Task for RenderTask {
    type Output = Clip;
    type JsValue = Frames;

    fn compute(&mut self) -> Result<Self::Output> {
        // ffmpeg's pipes and timer need a runtime; this worker thread gets its own.
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()
            .map_err(|_| fail("unavailable"))?;
        rt.block_on(render(&self.ffmpeg, &self.segments, &self.init, TIMEOUT))
            .map_err(|e: RenderError| fail(e.code()))
    }

    fn resolve(&mut self, _: Env, clip: Self::Output) -> Result<Self::JsValue> {
        Ok(Frames {
            animation: clip.animation.into(),
            still: clip.still.into(),
            width: clip.width,
            height: clip.height,
        })
    }
}

/// Renders `segments` (after `init`, an fMP4 init section) with the ffmpeg at
/// `ffmpeg`, on a worker thread. Rejects at once when two renders are running
/// (busy) or the input is over the size caps, before copying it.
#[napi]
pub fn render_frames(
    ffmpeg: String,
    segments: Vec<Buffer>,
    init: Option<Buffer>,
) -> Result<AsyncTask<RenderTask>> {
    if segments.is_empty() || segments.len() > MAX_SEGMENTS {
        return Err(fail("invalid"));
    }
    let total: usize = segments.iter().map(|s| s.len()).sum();
    if total > MAX_MEDIA_BYTES || init.as_ref().is_some_and(|b| b.len() > MAX_INIT_BYTES) {
        return Err(fail("too_big"));
    }
    let slot = Slot::take().ok_or_else(|| fail("busy"))?;
    Ok(AsyncTask::new(RenderTask {
        ffmpeg: PathBuf::from(ffmpeg),
        segments: segments.iter().map(|s| s.to_vec()).collect(),
        init: init.map(|b| b.to_vec()).unwrap_or_default(),
        _slot: slot,
    }))
}
