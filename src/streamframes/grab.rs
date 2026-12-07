//! Runs ffmpeg on the segments and returns about 3 s of frames as RGB: 10 per
//! second, fitted in 640x360.
//!
//! ffmpeg is a separate process so a bug in a decoder can only take that
//! process down, and it runs fenced in:
//! - the bytes arrive on stdin and frames leave on stdout: no files, and
//!   `-protocol_whitelist pipe` refuses every other protocol (the image's
//!   build has no network protocols at all);
//! - the demuxer is fixed (`-f mpegts` or `-f mov`), never probed;
//! - one decoding thread and one filter thread, no stdin from the terminal,
//!   and an empty environment except one glibc setting: a single malloc
//!   arena ([`MALLOC_TUNABLES`]), so ffmpeg's pipeline threads (demuxer,
//!   decoder, filters, encoder, muxer) don't each reserve a 64 MiB arena of
//!   address space and trip the rlimit below;
//! - decoders refuse pictures larger than 1080p in area (`-max_pixels`), so a
//!   4K variant can't make ffmpeg hold huge frames;
//! - on Linux, rlimits: 256 MiB of address space, 15 s of CPU, no core dumps,
//!   no files larger than 0 bytes. With two decodes at once that stays well
//!   inside the container's memory limit, next to Speed's own buffers. CI
//!   measures the lowest limit each fixture decodes under
//!   (`tests/streamframes.rs`, `address_space_headroom`) and fails if the
//!   headroom shrinks;
//! - on Linux, a seccomp filter: no sockets, no opening files for writing,
//!   no signals or ptrace to other processes ([`super::sandbox`]);
//! - on Linux, an OOM score of 1000, so the kernel kills ffmpeg before Speed;
//! - killed after the timeout, and on drop;
//! - stdout is read up to [`MAX_OUTPUT_BYTES`]; more is an error.

use std::{path::Path, process::Stdio, time::Duration};

use bytes::Bytes;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};

use super::validate::ValidClip;

/// Frames are fitted inside this box, never enlarged.
pub const MAX_WIDTH: u32 = 640;
pub const MAX_HEIGHT: u32 = 360;
/// Frames per second in the loop.
pub const FPS: u32 = 10;
/// Frames read, at most: 3 s.
pub const MAX_FRAMES: u32 = 3 * FPS;
/// Thirty 640x360 RGB frames and their headers fit with room to spare.
pub const MAX_OUTPUT_BYTES: usize =
    MAX_FRAMES as usize * (MAX_WIDTH as usize * MAX_HEIGHT as usize * 3 + 32) + 4096;
/// The largest picture a decoder accepts, in pixels: 1920x1080.
pub const MAX_INPUT_PIXELS: u32 = 1920 * 1080;
/// ffmpeg's address-space limit (Linux), in bytes.
pub const MAX_ADDRESS_SPACE: u64 = 256 << 20;
/// One malloc arena for all of ffmpeg's threads: glibc otherwise reserves up
/// to 64 MiB of address space per thread that allocates, which the
/// address-space rlimit counts. Harmless where glibc isn't the libc.
pub const MALLOC_TUNABLES: &str = "glibc.malloc.arena_max=1";
/// ffmpeg's error output kept for the log (its first line or so).
const MAX_STDERR_BYTES: usize = 2048;

#[derive(Debug, thiserror::Error)]
pub enum GrabError {
    #[error("ffmpeg could not start: {0}")]
    Spawn(std::io::Error),
    #[error("ffmpeg timed out")]
    Timeout,
    #[error("ffmpeg wrote more than the output cap")]
    TooMuchOutput,
    #[error("ffmpeg output: {0}")]
    Output(&'static str),
    #[error("io with ffmpeg: {0}")]
    Io(std::io::Error),
}

/// One decoded frame, packed RGB: a view into ffmpeg's output, not a copy.
#[derive(Debug, Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgb: Bytes,
}

/// What ffmpeg produced: the frames it decoded (maybe none) and how it exited.
#[derive(Debug)]
pub struct Grabbed {
    pub frames: Vec<Frame>,
    pub exit_ok: bool,
    /// The start of ffmpeg's error output, for logs only (never returned to callers).
    pub stderr: String,
}

/// ffmpeg's arguments for one clip, read with `demuxer` from stdin.
pub fn args(demuxer: &str) -> Vec<String> {
    let vf = format!(
        "fps={FPS},scale=w=min({MAX_WIDTH}\\,iw):h=min({MAX_HEIGHT}\\,ih):\
         force_original_aspect_ratio=decrease:force_divisible_by=2"
    );
    [
        "-hide_banner",
        "-nostdin",
        "-loglevel",
        "error",
        "-threads",
        "1",
        "-filter_threads",
        "1",
        "-protocol_whitelist",
        "pipe",
        "-max_pixels",
        &MAX_INPUT_PIXELS.to_string(),
        "-f",
        demuxer,
        "-i",
        "pipe:0",
        "-map",
        "0:v:0",
        "-an",
        "-sn",
        "-dn",
        "-vf",
        &vf,
        "-fps_mode",
        "passthrough",
        "-frames:v",
        &MAX_FRAMES.to_string(),
        "-c:v",
        "ppm",
        "-f",
        "image2pipe",
        "pipe:1",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect()
}

#[cfg(target_os = "linux")]
fn fence(cmd: &mut Command) -> Result<(), GrabError> {
    // No filter, no ffmpeg: fail closed.
    let filter = super::sandbox::program()
        .map_err(|e| GrabError::Spawn(std::io::Error::other(format!("seccomp filter: {e}"))))?;
    // SAFETY: runs in the child between fork and exec; it only calls
    // setrlimit, prctl and seccomp, which are async-signal-safe, and
    // allocates nothing (the filter was compiled before the fork).
    unsafe {
        cmd.pre_exec(move || {
            let lim = |n: libc::rlim_t| libc::rlimit {
                rlim_cur: n,
                rlim_max: n,
            };
            let ok = |rc: libc::c_int| {
                if rc == 0 {
                    Ok(())
                } else {
                    Err(std::io::Error::last_os_error())
                }
            };
            ok(libc::setrlimit(libc::RLIMIT_AS, &lim(MAX_ADDRESS_SPACE)))?;
            ok(libc::setrlimit(libc::RLIMIT_CPU, &lim(15)))?;
            ok(libc::setrlimit(libc::RLIMIT_CORE, &lim(0)))?;
            ok(libc::setrlimit(libc::RLIMIT_FSIZE, &lim(0)))?;
            ok(libc::setrlimit(libc::RLIMIT_NOFILE, &lim(32)))?;
            // Last: the filter refuses nothing the calls above need.
            super::sandbox::apply(filter)
        });
    }
    Ok(())
}

/// macOS (development only): the kill timer and output cap still apply.
#[cfg(not(target_os = "linux"))]
fn fence(_cmd: &mut Command) -> Result<(), GrabError> {
    Ok(())
}

/// Linux: ffmpeg goes first when memory runs out. A failure is logged once
/// (no `/proc`, say) and doesn't stop the decode.
#[cfg(target_os = "linux")]
fn after_spawn(pid: Option<u32>) {
    static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let Some(pid) = pid else { return };
    if let Err(e) = super::sandbox::raise_oom_score(pid)
        && !WARNED.swap(true, std::sync::atomic::Ordering::Relaxed)
    {
        tracing::warn!(error = %e, "could not raise ffmpeg's OOM score");
    }
}

#[cfg(not(target_os = "linux"))]
fn after_spawn(_pid: Option<u32>) {}

/// Feeds the segments to ffmpeg and collects its frames, within `timeout`.
pub async fn grab(
    ffmpeg: &Path,
    clip: &ValidClip<'_>,
    timeout: Duration,
) -> Result<Grabbed, GrabError> {
    let mut cmd = Command::new(ffmpeg);
    cmd.args(args(clip.container.demuxer()))
        .env_clear()
        .env("GLIBC_TUNABLES", MALLOC_TUNABLES)
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    fence(&mut cmd)?;
    let mut child = cmd.spawn().map_err(GrabError::Spawn)?;
    after_spawn(child.id());
    let (Some(mut stdin), Some(mut stdout), Some(mut stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Err(GrabError::Output("missing pipe"));
    };

    let run = async {
        // Write and read at once, or a full pipe would stall both sides.
        let write = async move {
            // Straight from the request's buffers, no joined copy. ffmpeg may
            // stop reading early (it has its frames): not an error.
            for part in clip.parts() {
                if stdin.write_all(part).await.is_err() {
                    break;
                }
            }
            drop(stdin);
        };
        let read_out = async {
            let mut buf = Vec::new();
            let n = (&mut stdout)
                .take(MAX_OUTPUT_BYTES as u64 + 1)
                .read_to_end(&mut buf)
                .await
                .map_err(GrabError::Io)?;
            if n > MAX_OUTPUT_BYTES {
                return Err(GrabError::TooMuchOutput);
            }
            Ok(buf)
        };
        let read_err = async {
            let mut buf = Vec::new();
            let _ = (&mut stderr)
                .take(MAX_STDERR_BYTES as u64)
                .read_to_end(&mut buf)
                .await;
            // Drain the rest so ffmpeg never blocks on a full stderr pipe.
            let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
            buf
        };
        let ((), out, err) = tokio::join!(write, read_out, read_err);
        let status = child.wait().await.map_err(GrabError::Io)?;
        Ok::<_, GrabError>((out?, err, status))
    };
    let (out, err, status) = match tokio::time::timeout(timeout, run).await {
        Ok(r) => r?,
        Err(_) => return Err(GrabError::Timeout), // kill_on_drop ends ffmpeg
    };
    let frames = parse_ppm_stream(&Bytes::from(out))?;
    Ok(Grabbed {
        frames,
        exit_ok: status.success(),
        stderr: String::from_utf8_lossy(&err).trim().to_owned(),
    })
}

/// Reads concatenated binary PPM (P6, maxval 255) images. Each frame's pixels
/// are a slice of `all`, so nothing is copied.
pub fn parse_ppm_stream(all: &Bytes) -> Result<Vec<Frame>, GrabError> {
    let mut frames = Vec::new();
    let mut at = 0;
    while at < all.len() {
        let (width, height, start, len) = parse_ppm(&all[at..])?;
        let from = at + start;
        frames.push(Frame {
            width,
            height,
            rgb: all.slice(from..from + len),
        });
        at = from + len;
    }
    Ok(frames)
}

/// One P6 header: width, height, and where its pixels start and how long
/// they are, relative to `b`.
fn parse_ppm(b: &[u8]) -> Result<(u32, u32, usize, usize), GrabError> {
    let bad = GrabError::Output("not a P6 image");
    let rest = b.strip_prefix(b"P6").ok_or(bad)?;
    let mut fields = [0u32; 3];
    let mut rest = rest;
    for f in &mut fields {
        rest = skip_space_and_comments(rest);
        let digits = rest.iter().take_while(|c| c.is_ascii_digit()).count();
        if digits == 0 || digits > 5 {
            return Err(GrabError::Output("bad P6 header"));
        }
        *f = std::str::from_utf8(&rest[..digits])
            .ok()
            .and_then(|s| s.parse().ok())
            .ok_or(GrabError::Output("bad P6 header"))?;
        rest = &rest[digits..];
    }
    let [width, height, maxval] = fields;
    // Exactly one whitespace byte ends the header.
    let rest = match rest.split_first() {
        Some((c, r)) if c.is_ascii_whitespace() => r,
        _ => return Err(GrabError::Output("bad P6 header")),
    };
    if maxval != 255 || width == 0 || height == 0 || width > MAX_WIDTH || height > MAX_HEIGHT {
        return Err(GrabError::Output("unexpected frame size"));
    }
    let len = width as usize * height as usize * 3;
    if rest.len() < len {
        return Err(GrabError::Output("truncated frame"));
    }
    Ok((width, height, b.len() - rest.len(), len))
}

fn skip_space_and_comments(mut b: &[u8]) -> &[u8] {
    loop {
        match b.first() {
            Some(c) if c.is_ascii_whitespace() => b = &b[1..],
            Some(b'#') => {
                let end = b.iter().position(|&c| c == b'\n').unwrap_or(b.len());
                b = &b[end..];
            }
            _ => return b,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn ppm(w: u32, h: u32, v: u8) -> Vec<u8> {
        let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
        out.extend(std::iter::repeat_n(v, (w * h * 3) as usize));
        out
    }

    #[test]
    fn parses_concatenated_frames() {
        let mut s = ppm(4, 2, 10);
        s.extend(b"P6 # comment\n 2 2 255 ");
        s.extend([7u8; 12]);
        let f = parse_ppm_stream(&Bytes::from(s)).unwrap();
        assert_eq!(f.len(), 2);
        assert_eq!((f[0].width, f[0].height, f[0].rgb.len()), (4, 2, 24));
        assert_eq!((f[1].width, f[1].height), (2, 2));
        assert!(f[1].rgb.iter().all(|&c| c == 7));
        assert!(parse_ppm_stream(&Bytes::new()).unwrap().is_empty());
    }

    #[test]
    fn refuses_bad_output() {
        assert!(parse_ppm_stream(&Bytes::from_static(b"P5\n1 1\n255\n\0")).is_err());
        assert!(parse_ppm_stream(&Bytes::from_static(b"P6\n1 1\n65535\n\0\0\0\0\0\0")).is_err());
        let mut short = ppm(4, 2, 1);
        short.pop();
        assert!(parse_ppm_stream(&Bytes::from(short)).is_err());
        assert!(parse_ppm_stream(&Bytes::from(ppm(MAX_WIDTH + 2, 2, 0))).is_err());
        assert!(parse_ppm_stream(&Bytes::from_static(b"P6\n99999999 1\n255\n")).is_err());
    }

    #[test]
    fn args_are_fenced() {
        let a = args("mpegts");
        let pos = |s: &str| a.iter().position(|x| x == s).unwrap();
        assert_eq!(a[pos("-protocol_whitelist") + 1], "pipe");
        assert_eq!(a[pos("-f") + 1], "mpegts");
        assert!(pos("-max_pixels") < pos("-i"));
        assert_eq!(a[pos("-filter_threads") + 1], "1");
        assert_eq!(a[pos("-max_pixels") + 1], "2073600");
        assert_eq!(a[pos("-i") + 1], "pipe:0");
        assert_eq!(a.last().unwrap(), "pipe:1");
        assert_eq!(a[pos("-frames:v") + 1], "30");
        assert!(a[pos("-vf") + 1].starts_with("fps=10,scale=w=min(640"));
        assert!(a.iter().all(|x| !x.contains("http")));
    }
}
