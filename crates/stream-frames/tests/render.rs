//! Stream frames against a real ffmpeg: the synthetic segments in
//! tests/fixtures (see make.sh there), decoded and encoded to a loop and a
//! still. In the image build, ffmpeg is the one the image ships.
//!
//! ffmpeg comes from `STREAM_FRAMES_FFMPEG`, else the first `ffmpeg` on PATH.
//! These tests fail rather than skip without it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{path::PathBuf, time::Duration};

use stream_frames::{
    RenderError,
    grab::{GrabError, MAX_FRAMES, grab},
    picture::{encode_clip, usable},
    render, validate,
};

fn fixture(name: &str) -> Vec<u8> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn ffmpeg() -> PathBuf {
    if let Some(p) = std::env::var_os("STREAM_FRAMES_FFMPEG") {
        return p.into();
    }
    std::env::var_os("PATH")
        .and_then(|paths| {
            std::env::split_paths(&paths)
                .map(|d| d.join("ffmpeg"))
                .find(|p| p.is_file())
        })
        .expect("ffmpeg not found: install it or set STREAM_FRAMES_FFMPEG")
}

const TIMEOUT: Duration = Duration::from_secs(10);

/// An animated WebP: RIFF/WEBP with an ANIM chunk.
fn is_animated_webp(b: &[u8]) -> bool {
    &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" && b.windows(4).any(|w| w == b"ANIM")
}

#[tokio::test]
async fn h264_ts_skips_black_frames_and_fits_640x360() {
    let segs = [fixture("h264-1080p.ts")];
    let g = grab(&ffmpeg(), &validate::check(&segs, &[]).unwrap(), TIMEOUT)
        .await
        .unwrap();
    assert!(g.exit_ok, "{}", g.stderr);
    // 1 s at 10 fps: half black slate, half test pattern.
    assert!(
        (8..=MAX_FRAMES as usize).contains(&g.frames.len()),
        "frames: {}",
        g.frames.len()
    );
    assert!(!usable(&g.frames[0]), "first frames are the black slate");
    assert!(g.frames.iter().all(|f| (f.width, f.height) == (640, 360)));
    let clip = encode_clip(&g.frames, 100).unwrap().unwrap();
    assert_eq!((clip.width, clip.height), (640, 360));
    assert!(is_animated_webp(&clip.animation));
    assert_eq!(&clip.still[8..12], b"WEBP");
    assert!(!is_animated_webp(&clip.still));
}

#[tokio::test]
async fn hevc_ts_keeps_its_size() {
    let segs = [fixture("hevc-360p.ts")];
    let g = grab(&ffmpeg(), &validate::check(&segs, &[]).unwrap(), TIMEOUT)
        .await
        .unwrap();
    assert!(
        !g.frames.is_empty(),
        "exit ok: {}, ffmpeg: {}",
        g.exit_ok,
        g.stderr
    );
    assert!(g.frames.iter().all(|f| (f.width, f.height) == (640, 360)));
}

#[tokio::test]
async fn fmp4_with_init_section_is_fitted() {
    let segs = [fixture("fmp4-480p.m4s")];
    let init = fixture("fmp4-init.mp4");
    let g = grab(&ffmpeg(), &validate::check(&segs, &init).unwrap(), TIMEOUT)
        .await
        .unwrap();
    assert!(
        !g.frames.is_empty(),
        "exit ok: {}, ffmpeg: {}",
        g.exit_ok,
        g.stderr
    );
    // 854x480 fitted in 640x360.
    assert!(g.frames.iter().all(|f| (f.width, f.height) == (640, 360)));
}

#[tokio::test]
async fn black_and_garbage_give_no_clip() {
    let black = [fixture("black.ts")];
    let g = grab(&ffmpeg(), &validate::check(&black, &[]).unwrap(), TIMEOUT)
        .await
        .unwrap();
    assert!(
        !g.frames.is_empty(),
        "exit ok: {}, ffmpeg: {}",
        g.exit_ok,
        g.stderr
    );
    assert!(encode_clip(&g.frames, 100).unwrap().is_none());

    // Valid TS sync bytes around random payload: ffmpeg finds no video.
    let mut junk = vec![0u8; 188 * 50];
    for (i, b) in junk.iter_mut().enumerate() {
        *b = if i % 188 == 0 {
            0x47
        } else {
            (i * 31 % 251) as u8
        };
    }
    let segs = [junk];
    match grab(&ffmpeg(), &validate::check(&segs, &[]).unwrap(), TIMEOUT).await {
        Ok(g) => assert!(encode_clip(&g.frames, 100).unwrap().is_none()),
        Err(e) => assert!(matches!(e, GrabError::Output(_)), "{e}"),
    }
}

#[tokio::test]
async fn slow_decodes_are_killed() {
    let segs = [fixture("h264-1080p.ts")];
    let r = grab(
        &ffmpeg(),
        &validate::check(&segs, &[]).unwrap(),
        Duration::from_millis(1),
    )
    .await;
    assert!(matches!(r, Err(GrabError::Timeout)));
}

/// `render`, the one call the Node-API module makes: a clip, or a code.
#[tokio::test]
async fn render_gives_a_clip_or_a_code() {
    let ff = ffmpeg();
    let clip = render(&ff, &[fixture("h264-1080p.ts")], &[], TIMEOUT)
        .await
        .unwrap();
    assert!(is_animated_webp(&clip.animation));
    assert_eq!(&clip.still[8..12], b"WEBP");
    assert_eq!((clip.width, clip.height), (640, 360));
    let fmp4 = render(
        &ff,
        &[fixture("fmp4-480p.m4s")],
        &fixture("fmp4-init.mp4"),
        TIMEOUT,
    )
    .await
    .unwrap();
    assert!(is_animated_webp(&fmp4.animation));

    let code = |r: Result<_, RenderError>| r.map(|_| ()).unwrap_err().code();
    assert_eq!(
        code(render(&ff, &[fixture("black.ts")], &[], TIMEOUT).await),
        "no_frame"
    );
    assert_eq!(
        code(render(&ff, &[b"<html>nope</html>".to_vec()], &[], TIMEOUT).await),
        "not_ts_or_mp4"
    );
    assert_eq!(code(render(&ff, &[], &[], TIMEOUT).await), "invalid");
    let big = vec![0x47; validate::MAX_MEDIA_BYTES + 1];
    assert_eq!(code(render(&ff, &[big], &[], TIMEOUT).await), "too_big");
    assert_eq!(
        code(
            render(
                &ff,
                &[fixture("h264-1080p.ts")],
                &[],
                Duration::from_millis(1)
            )
            .await
        ),
        "timeout"
    );
    assert_eq!(
        code(
            render(
                std::path::Path::new("/nonexistent/ffmpeg"),
                &[fixture("hevc-360p.ts")],
                &[],
                TIMEOUT
            )
            .await
        ),
        "unavailable"
    );
}

/// How close ffmpeg runs to its address-space limit: each fixture decoded under
/// a lower and lower RLIMIT_AS (the same arguments and malloc setting as
/// production) and reports the lowest that still gives frames. Fails if
/// production's limit leaves less than 32 MiB of headroom on any fixture, so a
/// heavier ffmpeg is caught in the image build and not in production.
#[cfg(target_os = "linux")]
#[test]
fn address_space_headroom() {
    use std::{io::Write, os::unix::process::CommandExt, process::Stdio};

    use stream_frames::grab::{MALLOC_TUNABLES, MAX_ADDRESS_SPACE, args};

    const MIB: u64 = 1 << 20;
    let decodes = |input: &[u8], demuxer: &str, limit: u64| -> bool {
        let mut cmd = std::process::Command::new(ffmpeg());
        cmd.args(args(demuxer))
            .env_clear()
            .env("GLIBC_TUNABLES", MALLOC_TUNABLES)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // SAFETY: only setrlimit between fork and exec; nothing allocated.
        unsafe {
            cmd.pre_exec(move || {
                let lim = libc::rlimit {
                    rlim_cur: limit,
                    rlim_max: limit,
                };
                if libc::setrlimit(libc::RLIMIT_AS, &lim) == 0 {
                    Ok(())
                } else {
                    Err(std::io::Error::last_os_error())
                }
            });
        }
        let mut child = cmd.spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let input = input.to_vec();
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
        let out = child.wait_with_output().unwrap();
        let _ = writer.join();
        out.status.success() && out.stdout.starts_with(b"P6")
    };

    let mut fmp4 = fixture("fmp4-init.mp4");
    fmp4.extend(fixture("fmp4-480p.m4s"));
    let cases = [
        ("h264-1080p.ts", fixture("h264-1080p.ts"), "mpegts"),
        ("hevc-360p.ts", fixture("hevc-360p.ts"), "mpegts"),
        ("fmp4-480p (init + media)", fmp4, "mov"),
    ];
    let mut report = String::from("| fixture | lowest RLIMIT_AS that decodes |\n|---|---|\n");
    let mut worst = 0;
    for (name, input, demuxer) in &cases {
        assert!(
            decodes(input, demuxer, MAX_ADDRESS_SPACE),
            "{name} fails at production's limit"
        );
        // Binary search in MiB between 16 MiB (fails) and the limit (works).
        let (mut bad, mut good) = (16, MAX_ADDRESS_SPACE / MIB);
        while good - bad > 1 {
            let mid = (bad + good) / 2;
            if decodes(input, demuxer, mid * MIB) {
                good = mid;
            } else {
                bad = mid;
            }
        }
        worst = worst.max(good);
        report.push_str(&format!("| {name} | {good} MiB |\n"));
    }
    report.push_str(&format!(
        "\nProduction limit: {} MiB; largest need: {worst} MiB.\n",
        MAX_ADDRESS_SPACE / MIB
    ));
    println!("{report}");
    assert!(
        worst + 32 <= MAX_ADDRESS_SPACE / MIB,
        "less than 32 MiB of headroom: {report}"
    );
}

/// CPU seconds (user + system) and peak memory (KiB) of this process or its
/// reaped children (ffmpeg), from getrusage.
fn usage(who: libc::c_int) -> (f64, i64) {
    // SAFETY: getrusage only writes the struct we pass.
    let mut u: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: as above; `who` is RUSAGE_SELF or RUSAGE_CHILDREN.
    let rc = unsafe { libc::getrusage(who, &mut u) };
    assert_eq!(rc, 0);
    let secs = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
    (secs(u.ru_utime) + secs(u.ru_stime), u.ru_maxrss)
}

/// The numbers for the TV-clips PR: a live channel's typical clip (two 2 s
/// segments of 720p H.264 at 2.5 Mbps, tests/fixtures/make.sh) rendered 20
/// times, one at a time. Prints wall time p50/p95, CPU per render (ffmpeg and
/// the encoder) and peak memory. Run alone, in the image build:
/// `cargo test --release -p stream-frames --test render bench -- --ignored --nocapture`.
#[tokio::test]
#[ignore = "benchmark: run on its own with --ignored"]
async fn bench_realistic_clip() {
    const RUNS: usize = 20;
    let ff = ffmpeg();
    let segs = [fixture("bench-720p-a.ts"), fixture("bench-720p-b.ts")];
    let (self0, _) = usage(libc::RUSAGE_SELF);
    let (kids0, _) = usage(libc::RUSAGE_CHILDREN);
    let mut ms = Vec::with_capacity(RUNS);
    let mut sizes = (0, 0);
    for _ in 0..RUNS {
        let t = std::time::Instant::now();
        let clip = render(&ff, &segs, &[], TIMEOUT).await.unwrap();
        ms.push(t.elapsed().as_secs_f64() * 1000.0);
        sizes = (clip.animation.len(), clip.still.len());
    }
    let (self1, self_peak) = usage(libc::RUSAGE_SELF);
    let (kids1, kid_peak) = usage(libc::RUSAGE_CHILDREN);
    ms.sort_by(f64::total_cmp);
    let pick = |q: f64| ms[((q * RUNS as f64) as usize).min(RUNS - 1)];
    eprintln!(
        "bench: {RUNS} renders of 2x2 s 720p H.264: wall p50 {:.0} ms, p95 {:.0} ms; \
         CPU per render: ffmpeg {:.2} s, encoder {:.2} s; peak memory: ffmpeg {} MiB, \
         test process {} MiB; loop {} KiB, still {} KiB",
        pick(0.5),
        pick(0.95),
        (kids1 - kids0) / RUNS as f64,
        (self1 - self0) / RUNS as f64,
        kid_peak / 1024,
        self_peak / 1024,
        sizes.0 / 1024,
        sizes.1 / 1024,
    );
}
