//! Stream frames against a real ffmpeg: the synthetic segments in
//! tests/fixtures/streamframes (see make.sh there), decoded, encoded to a loop
//! and a still, and stored on disk through the same service the server runs.
//!
//! ffmpeg comes from `SPEED_TEST_FFMPEG`, else the first `ffmpeg` on PATH.
//! CI installs one; these tests fail rather than skip without it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use speed::{
    auth::CallerApp,
    config::Config,
    pb::streamframes::{
        ClipState, ExtractClipRequest, GetClipRequest, GetClipResponse, NextClipsRequest,
        NextClipsResponse, ReportFailureRequest, SetChannelsRequest, Variant,
        stream_frames_service_server::StreamFramesService,
    },
    streamframes::{
        StreamFrames,
        grab::{GrabError, MAX_FRAMES, grab},
        keys::channel_dir,
        picture::{encode_clip, usable},
        store::file_name,
        validate,
    },
};
use tonic::{Code, Request};

fn fixture(name: &str) -> Vec<u8> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/streamframes")
        .join(name);
    std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn ffmpeg() -> PathBuf {
    if let Some(p) = std::env::var_os("SPEED_TEST_FFMPEG") {
        return p.into();
    }
    std::env::var_os("PATH")
        .and_then(|paths| {
            std::env::split_paths(&paths)
                .map(|d| d.join("ffmpeg"))
                .find(|p| p.is_file())
        })
        .expect("ffmpeg not found: install it or set SPEED_TEST_FFMPEG")
}

fn request(channel: &str, segments: &[&str], init: Option<&str>) -> ExtractClipRequest {
    ExtractClipRequest {
        channel_id: channel.into(),
        segments: segments.iter().map(|s| fixture(s)).collect(),
        init_segment: init.map(fixture).unwrap_or_default(),
    }
}

const TIMEOUT: Duration = Duration::from_secs(10);

/// An animated WebP: RIFF/WEBP with an ANIM chunk.
fn is_animated_webp(b: &[u8]) -> bool {
    &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" && b.windows(4).any(|w| w == b"ANIM")
}

#[tokio::test]
async fn h264_ts_skips_black_frames_and_fits_640x360() {
    let req = request("c", &["h264-1080p.ts"], None);
    let g = grab(&ffmpeg(), &validate::extract(&req).unwrap(), TIMEOUT)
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
    let req = request("c", &["hevc-360p.ts"], None);
    let g = grab(&ffmpeg(), &validate::extract(&req).unwrap(), TIMEOUT)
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
    let req = request("c", &["fmp4-480p.m4s"], Some("fmp4-init.mp4"));
    let g = grab(&ffmpeg(), &validate::extract(&req).unwrap(), TIMEOUT)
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
    let black = request("c", &["black.ts"], None);
    let g = grab(&ffmpeg(), &validate::extract(&black).unwrap(), TIMEOUT)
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
    let req = ExtractClipRequest {
        channel_id: "x".into(),
        segments: vec![junk],
        init_segment: Vec::new(),
    };
    match grab(&ffmpeg(), &validate::extract(&req).unwrap(), TIMEOUT).await {
        Ok(g) => assert!(encode_clip(&g.frames, 100).unwrap().is_none()),
        Err(e) => assert!(matches!(e, GrabError::Output(_)), "{e}"),
    }
}

#[tokio::test]
async fn slow_decodes_are_killed() {
    let req = request("c", &["h264-1080p.ts"], None);
    let r = grab(
        &ffmpeg(),
        &validate::extract(&req).unwrap(),
        Duration::from_millis(1),
    )
    .await;
    assert!(matches!(r, Err(GrabError::Timeout)));
}

fn service(frames_dir: Option<&Path>, per_hour: &str, per_day: &str) -> StreamFrames {
    let ff = ffmpeg();
    let storage = std::env::temp_dir().join("speed-streamframes-unused-bucket");
    let mut vars = vec![
        ("SPEED_TOKENS", format!("tvapp={}", "a".repeat(20))),
        (
            "SPEED_PUBLIC_BASE_URL",
            "https://files.example.com".to_owned(),
        ),
        ("SPEED_STORAGE_DIR", storage.display().to_string()),
        ("FFMPEG_PATH", ff.display().to_string()),
        ("FRAMES_PER_HOUR", per_hour.to_owned()),
        ("FRAMES_PER_DAY", per_day.to_owned()),
        ("FRAMES_PACED", "false".to_owned()),
    ];
    if let Some(d) = frames_dir {
        vars.push(("FRAMES_DIR", d.display().to_string()));
    }
    let config =
        Config::from_lookup(|k| vars.iter().find(|(n, _)| *n == k).map(|(_, v)| v.clone()))
            .unwrap();
    StreamFrames::new(&config)
}

fn as_app<T>(req: T) -> Request<T> {
    let mut r = Request::new(req);
    r.extensions_mut().insert(CallerApp("tvapp".into()));
    r
}

async fn get(svc: &StreamFrames, channel: &str, variant: Variant) -> GetClipResponse {
    svc.get_clip(as_app(GetClipRequest {
        channel_id: channel.into(),
        variant: variant.into(),
    }))
    .await
    .unwrap()
    .into_inner()
}

async fn next(svc: &StreamFrames) -> NextClipsResponse {
    svc.next_clips(as_app(NextClipsRequest { max: 5 }))
        .await
        .unwrap()
        .into_inner()
}

/// Makes a channel's stored files look `age` old.
fn age_files(root: &Path, channel: &str, age: Duration) {
    let dir = root.join(channel_dir("tvapp", channel));
    for v in [Variant::Loop, Variant::Still] {
        let f = std::fs::File::options()
            .write(true)
            .open(dir.join(file_name(v)))
            .unwrap();
        f.set_modified(SystemTime::now() - age).unwrap();
    }
}

#[tokio::test]
async fn clip_lifecycle_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    // Two decodes an hour per app, three regenerations a day in all.
    let svc = service(Some(dir.path()), "2", "3");
    let registered = svc
        .set_channels(as_app(SetChannelsRequest {
            channel_ids: ["tf1", "dark", "other", "gone"].map(String::from).to_vec(),
        }))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(registered.registered, 4);

    // Cold disk: MISSING with a short cache, and the channel is now wanted.
    let r = get(&svc, "tf1", Variant::Loop).await;
    assert_eq!(r.state(), ClipState::Missing);
    assert!(r.image.is_empty());
    assert_eq!(r.max_age_seconds, 60);
    get(&svc, "tf1", Variant::Still).await; // wanted once, not twice
    // An unregistered id is never wanted.
    get(&svc, "zzz", Variant::Loop).await;

    // No lease, no decode.
    let err = svc
        .extract_clip(as_app(request("tf1", &["h264-1080p.ts"], None)))
        .await
        .unwrap_err();
    assert_eq!(err.code(), Code::FailedPrecondition);
    assert_eq!(err.message(), "no_lease");

    let n = next(&svc).await;
    assert_eq!(n.channel_ids, ["tf1"]);
    assert_eq!(n.registered, 4);
    assert_eq!(n.regenerations_left_today, 2);
    // The cap is kept on disk for restarts.
    let budget = std::fs::read_to_string(dir.path().join(".budget")).unwrap();
    assert!(budget.trim_end().ends_with(" 1"), "{budget}");

    // The lease holder sends the stream: a loop and a still come back.
    let made = svc
        .extract_clip(as_app(request("tf1", &["h264-1080p.ts"], None)))
        .await
        .unwrap()
        .into_inner();
    assert_eq!((made.width, made.height), (640, 360));
    assert_eq!(made.max_age_seconds, 1800);
    assert!(made.captured_at > 1_700_000_000);
    assert!(is_animated_webp(&made.r#loop));
    assert_eq!(&made.still[8..12], b"WEBP");
    // On disk, under a hashed folder: no channel id in clear.
    let folder = dir.path().join(channel_dir("tvapp", "tf1"));
    assert!(!folder.display().to_string().contains("tf1"));
    let mut names: Vec<_> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["loop.webp", "still.webp"]);

    // A second extract right after returns the stored pair without decoding
    // (and without a lease or the hourly quota).
    let again = svc
        .extract_clip(as_app(request("tf1", &["hevc-360p.ts"], None)))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(again.r#loop, made.r#loop);

    // FRESH: the stored bytes, cached for the time left.
    let r = get(&svc, "tf1", Variant::Loop).await;
    assert_eq!(r.state(), ClipState::Fresh);
    assert_eq!(r.image, made.r#loop);
    assert!(
        (1790..=1800).contains(&r.max_age_seconds),
        "{}",
        r.max_age_seconds
    );
    assert_eq!(get(&svc, "tf1", Variant::Still).await.image, made.still);

    // STALE: the old image with a short cache, but no new lease within 30
    // minutes of the last one.
    age_files(dir.path(), "tf1", Duration::from_secs(2000));
    let r = get(&svc, "tf1", Variant::Loop).await;
    assert_eq!(r.state(), ClipState::Stale);
    assert_eq!(r.image, made.r#loop);
    assert_eq!(r.max_age_seconds, 60);
    assert!(next(&svc).await.channel_ids.is_empty());

    // Older than a day counts as MISSING.
    age_files(dir.path(), "tf1", Duration::from_secs(25 * 3600));
    let r = get(&svc, "tf1", Variant::Loop).await;
    assert_eq!(r.state(), ClipState::Missing);
    assert!(r.image.is_empty());

    // No usable frame: FAILED_PRECONDITION "no_frame", nothing stored.
    get(&svc, "dark", Variant::Loop).await;
    assert_eq!(next(&svc).await.channel_ids, ["dark"]);
    let err = svc
        .extract_clip(as_app(request("dark", &["black.ts"], None)))
        .await
        .unwrap_err();
    assert_eq!(err.code(), Code::FailedPrecondition);
    assert_eq!(err.message(), "no_frame");
    assert!(!dir.path().join(channel_dir("tvapp", "dark")).exists());

    // Two decodes per hour: the third is refused before decoding, and its
    // lease stays open.
    get(&svc, "other", Variant::Loop).await;
    let n = next(&svc).await;
    assert_eq!(n.channel_ids, ["other"]);
    assert_eq!(n.regenerations_left_today, 0);
    let err = svc
        .extract_clip(as_app(request("other", &["hevc-360p.ts"], None)))
        .await
        .unwrap_err();
    assert_eq!(err.code(), Code::ResourceExhausted);

    // The daily cap is spent: a wanted channel gets no lease (logo).
    get(&svc, "gone", Variant::Loop).await;
    let n = next(&svc).await;
    assert!(n.channel_ids.is_empty());
    assert_eq!(n.regenerations_left_today, 0);

    // A failed fetch can be reported.
    svc.report_failure(as_app(ReportFailureRequest {
        channel_id: "gone".into(),
    }))
    .await
    .unwrap();

    // Out-of-range requests.
    let err = svc
        .next_clips(as_app(NextClipsRequest { max: 0 }))
        .await
        .unwrap_err();
    assert_eq!(err.code(), Code::InvalidArgument);
    let err = svc
        .set_channels(as_app(SetChannelsRequest {
            channel_ids: vec!["ok".into(), "../x".into()],
        }))
        .await
        .unwrap_err();
    assert_eq!(err.code(), Code::InvalidArgument);

    // Bad input is refused without spending quota.
    let mut bad = request("x", &["hevc-360p.ts"], None);
    bad.channel_id = "../etc".into();
    let err = svc.extract_clip(as_app(bad)).await.unwrap_err();
    assert_eq!(err.code(), Code::InvalidArgument);
    let err = svc
        .get_clip(as_app(GetClipRequest {
            channel_id: "tf1".into(),
            variant: 0,
        }))
        .await
        .unwrap_err();
    assert_eq!(err.code(), Code::InvalidArgument);

    // No token, no call.
    let err = svc
        .get_clip(Request::new(GetClipRequest {
            channel_id: "tf1".into(),
            variant: Variant::Loop.into(),
        }))
        .await
        .unwrap_err();
    assert_eq!(err.code(), Code::Unauthenticated);
}

#[tokio::test]
async fn off_without_frames_dir() {
    let svc = service(None, "10", "10");
    let err = svc
        .get_clip(as_app(GetClipRequest {
            channel_id: "tf1".into(),
            variant: Variant::Loop.into(),
        }))
        .await
        .unwrap_err();
    assert_eq!(err.code(), Code::Unavailable);
    let err = svc
        .extract_clip(as_app(request("tf1", &["hevc-360p.ts"], None)))
        .await
        .unwrap_err();
    assert_eq!(err.code(), Code::Unavailable);
}

/// Loop and still sizes, wall time and CPU time for a real clip. Not run by
/// default: save 1–4 consecutive segments of one variant and point
/// SPEED_MEASURE_TS at them (comma-separated, in order); SPEED_MEASURE_INIT
/// at the init section for fragmented MP4.
#[tokio::test]
#[ignore = "measurement; needs SPEED_MEASURE_TS"]
async fn measure_clip_size() {
    fn cpu(who: libc::c_int) -> f64 {
        // SAFETY: getrusage only writes the struct it is given.
        let mut u: libc::rusage = unsafe { std::mem::zeroed() };
        unsafe { libc::getrusage(who, &mut u) };
        let t = |v: libc::timeval| v.tv_sec as f64 + v.tv_usec as f64 / 1e6;
        t(u.ru_utime) + t(u.ru_stime)
    }
    let paths = std::env::var("SPEED_MEASURE_TS").expect("SPEED_MEASURE_TS");
    let req = ExtractClipRequest {
        channel_id: "m".into(),
        segments: paths
            .split(',')
            .map(|p| std::fs::read(p).unwrap())
            .collect(),
        init_segment: std::env::var("SPEED_MEASURE_INIT")
            .map(|p| std::fs::read(p).unwrap())
            .unwrap_or_default(),
    };
    let input: usize = req.segments.iter().map(Vec::len).sum();
    let (child0, self0, t0) = (
        cpu(libc::RUSAGE_CHILDREN),
        cpu(libc::RUSAGE_SELF),
        std::time::Instant::now(),
    );
    let g = grab(&ffmpeg(), &validate::extract(&req).unwrap(), TIMEOUT)
        .await
        .unwrap();
    let grab_wall = t0.elapsed();
    let t = std::time::Instant::now();
    let clip = encode_clip(&g.frames, 100).unwrap().unwrap();
    println!(
        "input {input} B frames {} {}x{} loop {} B still {} B grab {grab_wall:?} encode {:?} \
         cpu ffmpeg {:.3}s speed {:.3}s",
        g.frames.len(),
        clip.width,
        clip.height,
        clip.animation.len(),
        clip.still.len(),
        t.elapsed(),
        cpu(libc::RUSAGE_CHILDREN) - child0,
        cpu(libc::RUSAGE_SELF) - self0,
    );
    if let Ok(dir) = std::env::var("SPEED_MEASURE_OUT") {
        std::fs::write(format!("{dir}/loop.webp"), &clip.animation).unwrap();
        std::fs::write(format!("{dir}/still.webp"), &clip.still).unwrap();
    }
}

/// M1: how much address space ffmpeg really needs. Decodes each fixture under
/// a lower and lower RLIMIT_AS (the same arguments and malloc setting as
/// production) and reports the lowest that still gives frames; in CI the
/// numbers go to the job summary. Fails if production's limit leaves less
/// than 32 MiB of headroom on any fixture, so a heavier ffmpeg is caught here
/// and not in production.
#[cfg(target_os = "linux")]
#[test]
fn address_space_headroom() {
    use std::{io::Write, os::unix::process::CommandExt, process::Stdio};

    use speed::streamframes::grab::{MALLOC_TUNABLES, MAX_ADDRESS_SPACE, args};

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
    if let Some(summary) = std::env::var_os("GITHUB_STEP_SUMMARY") {
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(summary)
            .unwrap();
        writeln!(f, "### ffmpeg address space (M1)\n\n{report}").unwrap();
    }
    assert!(
        worst + 32 <= MAX_ADDRESS_SPACE / MIB,
        "less than 32 MiB of headroom: {report}"
    );
}
