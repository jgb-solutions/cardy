//! Stream frames: a short silent loop (animated WebP) and a still of a live
//! channel. Service `speed.streamframes.v1.StreamFramesService`, plus the
//! public read-only route viewers load clips from ([`public`]).
//!
//! Temporary output, so it lives on a local disk volume (`FRAMES_DIR`), never
//! in the bucket: one loop and one still per channel ([`store`]). Viewers
//! load them from `GET /frames/<app>/<channel>/loop.webp|still.webp` behind
//! Cloudflare's cache, so viewing runs no Worker. Speed fetches nothing:
//!
//! - A stale or missing read (the public route, or `GetClip`) marks the
//!   channel as wanted, if the app registered it (`SetChannels`).
//! - `NextClips` (the app's backend, about once a minute) turns wanted
//!   channels into leases, under a global daily cap and at least 30 minutes
//!   between two leases of one channel ([`demand`]).
//! - `ExtractClip`: the lease holder sends ~3 s of the stream it fetched
//!   through its own egress. auth → validate → lease → per-app hourly limit
//!   → a decode slot (2 at once, a short queue, then refused) → ffmpeg
//!   (fenced: see [`grab`]) → loop and still → atomic replace on disk → both
//!   images back. The work runs in its own task, so it finishes even if the
//!   caller leaves.
//! - `ReportFailure`: the lease holder could not fetch the stream.
//!
//! Failures (decode or fetch) lengthen the channel's interval, so a dead
//! stream is retried less and less often (up to twice a day).

pub mod demand;
pub mod grab;
pub mod keys;
pub mod picture;
pub mod public;
#[cfg(target_os = "linux")]
pub mod sandbox;
pub mod store;
pub mod validate;

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use tokio::sync::Semaphore;
use tonic::{Code, Request, Response, Status};

use crate::{
    auth::CallerApp,
    config::Config,
    limits::{AppLimiter, per_app, per_app_hourly},
    pb::streamframes::{
        ClipState, ExtractClipRequest, ExtractClipResponse, GetClipRequest, GetClipResponse,
        NextClipsRequest, NextClipsResponse, ReportFailureRequest, ReportFailureResponse,
        SetChannelsRequest, SetChannelsResponse, Variant,
        stream_frames_service_server::{StreamFramesService, StreamFramesServiceServer},
    },
};
use demand::{Begin, Demand, MAX_REGISTERED, NoLease};
use store::ClipStore;
use validate::{MAX_INIT_BYTES, MAX_MEDIA_BYTES, MAX_SEGMENTS};

/// Largest request decoded: the segments, an init section and framing.
pub const MAX_REQUEST_BYTES: usize = MAX_MEDIA_BYTES + MAX_INIT_BYTES + MAX_SEGMENTS * 16 + 4096;
/// Largest loop and still kept. Real loops are a few hundred KB.
pub const MAX_LOOP_BYTES: usize = 3 * 1024 * 1024;
pub const MAX_STILL_BYTES: usize = 512 * 1024;
/// Largest response: both images and framing.
const MAX_RESPONSE_BYTES: usize = MAX_LOOP_BYTES + MAX_STILL_BYTES + 4096;
/// Calls waiting for a decode slot, at most; past that the call is refused.
const MAX_QUEUED: usize = 8;
/// Cache lifetime of a STALE or MISSING answer: when the next try happens.
pub const RETRY_SECS: u32 = 60;
/// A stale clip is served this long at most, then counts as missing.
pub const MAX_STALE: Duration = Duration::from_secs(24 * 3600);
/// A clip this young is returned by `ExtractClip` without decoding again.
const RECENT: Duration = Duration::from_secs(60);
/// Most leases one `NextClips` call hands out.
pub const MAX_NEXT: u32 = 20;
/// Wanted channels one `NextClips` call looks at, at most (bounds its work
/// when many are fresh or too soon).
const MAX_LOOKED_AT: usize = 200;

const FEATURE: &str = "streamframes";
const OFF: &str = "stream frames are off";

pub struct StreamFrames {
    worker: Worker,
    calls: AppLimiter,
    extracts: AppLimiter,
}

/// Everything one extract needs, cheap to clone into a task.
#[derive(Clone)]
struct Worker {
    store: Option<ClipStore>,
    demand: Demand,
    ffmpeg: Arc<PathBuf>,
    slots: Arc<Semaphore>,
    /// Calls holding or waiting for a slot.
    busy: Arc<AtomicUsize>,
    max_busy: usize,
    timeout: Duration,
    ttl: Duration,
}

/// Counts a call as busy until dropped.
struct Busy(Arc<AtomicUsize>);

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn reject(app: &str, reason: &'static str) {
    metrics::counter!("speed_rejected_total", "feature" => FEATURE, "app" => app.to_owned(), "reason" => reason)
        .increment(1);
}

fn done(app: &str, result: &'static str, started: Instant) {
    metrics::counter!("speed_requests_total", "feature" => FEATURE, "app" => app.to_owned(), "result" => result)
        .increment(1);
    metrics::histogram!("speed_request_seconds", "feature" => FEATURE, "result" => result)
        .record(started.elapsed().as_secs_f64());
}

fn no_frame(app: &str) -> Status {
    metrics::counter!("speed_streamframes_no_frame_total", "app" => app.to_owned()).increment(1);
    reject(app, "no_frame");
    Status::failed_precondition("no_frame")
}

fn unix(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or_default()
}

fn secs(d: Duration) -> u32 {
    u32::try_from(d.as_secs()).unwrap_or(u32::MAX).max(1)
}

/// Whether an extract error is the stream's fault (see [`Worker::extract`]).
fn is_bad_input(e: &Status) -> bool {
    match e.code() {
        Code::DeadlineExceeded => true,
        Code::FailedPrecondition => e.message() == "no_frame",
        _ => false,
    }
}

fn caller<T>(request: &Request<T>) -> Result<String, Status> {
    request
        .extensions()
        .get::<CallerApp>()
        .map(|c| c.0.clone())
        .ok_or_else(|| Status::unauthenticated("missing or invalid token"))
}

impl StreamFrames {
    pub fn new(config: &Config) -> Self {
        let demand = Demand::new(
            config.frames_per_day,
            config.frame_ttl,
            config.frames_dir.as_ref().map(|d| d.join(".budget")),
        )
        .paced(config.frames_paced);
        metrics::gauge!("speed_streamframes_regeneration_cap")
            .set(f64::from(config.frames_per_day));
        Self {
            worker: Worker {
                store: config.frames_dir.as_ref().map(ClipStore::new),
                demand,
                ffmpeg: Arc::new(config.ffmpeg_path.clone()),
                slots: Arc::new(Semaphore::new(config.frame_concurrency)),
                busy: Arc::new(AtomicUsize::new(0)),
                max_busy: config.frame_concurrency + MAX_QUEUED,
                timeout: config.frame_timeout,
                ttl: config.frame_ttl,
            },
            calls: per_app(config.calls_per_sec, config.call_burst),
            extracts: per_app_hourly(config.frames_per_hour),
        }
    }

    /// The clip store, for the hourly sweep; `None` when stream frames are off.
    pub fn store(&self) -> Option<ClipStore> {
        self.worker.store.clone()
    }

    /// The public read-only route (no token): see [`public`].
    pub fn public(&self, config: &Config) -> public::Public {
        public::Public::new(
            self.worker.store.clone(),
            self.worker.demand.clone(),
            self.worker.ttl,
            config.tokens.apps().map(str::to_owned),
        )
    }

    pub fn into_server(self) -> StreamFramesServiceServer<Self> {
        StreamFramesServiceServer::new(self)
            .max_decoding_message_size(MAX_REQUEST_BYTES)
            .max_encoding_message_size(MAX_RESPONSE_BYTES)
    }

    fn store_or_off(&self, app: &str) -> Result<&ClipStore, Status> {
        self.worker.store.as_ref().ok_or_else(|| {
            reject(app, "off");
            Status::unavailable(OFF)
        })
    }

    fn limit_calls(&self, app: &str) -> Result<(), Status> {
        self.calls.check_key(&app.to_owned()).map_err(|_| {
            reject(app, "rate_calls");
            Status::resource_exhausted("call rate limit")
        })
    }
}

/// What the extract task hands back.
struct Made {
    clip: picture::Clip,
    captured_at: i64,
}

impl Worker {
    fn enter(&self) -> Option<Busy> {
        let prev = self.busy.fetch_add(1, Ordering::AcqRel);
        let guard = Busy(Arc::clone(&self.busy));
        (prev < self.max_busy).then_some(guard)
    }

    async fn extract(
        self,
        app: String,
        dir: String,
        request: ExtractClipRequest,
        _busy: Busy,
        _in_flight: demand::InFlight,
    ) -> Result<Made, Status> {
        let outcome = self.extract_inner(&app, &dir, &request).await;
        match &outcome {
            Ok(_) => self.demand.succeeded(&dir),
            // Only the stream's fault counts against the channel (and backs
            // it off): no frame in what was sent, or a decode that ran out
            // of time. A disk, spawn or encode error, or a shutdown, is
            // ours: the lease opens again instead.
            Err(e) if is_bad_input(e) => self.demand.failed(&dir),
            Err(_) => self.demand.reopen(&dir),
        }
        outcome
    }

    async fn extract_inner(
        &self,
        app: &str,
        dir: &str,
        request: &ExtractClipRequest,
    ) -> Result<Made, Status> {
        let store = self
            .store
            .as_ref()
            .ok_or_else(|| Status::unavailable(OFF))?;
        let clip =
            validate::extract(request).map_err(|e| Status::invalid_argument(e.to_string()))?;
        let permit = self
            .slots
            .acquire()
            .await
            .map_err(|_| Status::unavailable("shutting down"))?;
        let started = Instant::now();
        let grabbed = grab::grab(&self.ffmpeg, &clip, self.timeout).await;
        drop(permit);
        let result = match &grabbed {
            Ok(g) if g.frames.is_empty() => "no_frame",
            Ok(_) => "ok",
            Err(grab::GrabError::Timeout) => "timeout",
            Err(_) => "error",
        };
        metrics::histogram!("speed_streamframes_grab_seconds", "result" => result)
            .record(started.elapsed().as_secs_f64());
        let grabbed = match grabbed {
            Ok(g) => g,
            Err(grab::GrabError::Timeout) => {
                reject(app, "timeout");
                return Err(Status::deadline_exceeded("decode timed out"));
            }
            Err(e @ grab::GrabError::Spawn(_)) => {
                tracing::error!(error = %e, "ffmpeg unavailable");
                reject(app, "ffmpeg");
                return Err(Status::internal("decoder unavailable"));
            }
            Err(e) => {
                // Bad or hostile input: ffmpeg output we refuse is "no frame".
                tracing::warn!(error = %e, app, "segments not decoded");
                return Err(no_frame(app));
            }
        };
        if !grabbed.exit_ok {
            // Partial output can still make a clip; the log keeps ffmpeg's reason.
            tracing::info!(app, frames = grabbed.frames.len(), stderr = %grabbed.stderr, "ffmpeg exited with an error");
        }

        let frame_ms = 1000 / grab::FPS;
        let started = Instant::now();
        let encoded =
            tokio::task::spawn_blocking(move || picture::encode_clip(&grabbed.frames, frame_ms))
                .await
                .map_err(|_| Status::internal("encode failed"))?
                .map_err(|e| {
                    tracing::error!(error = %e, "webp encode failed");
                    reject(app, "encode");
                    Status::internal("encode failed")
                })?;
        metrics::histogram!("speed_streamframes_encode_seconds")
            .record(started.elapsed().as_secs_f64());
        let Some(clip) = encoded else {
            return Err(no_frame(app));
        };
        if clip.animation.len() > MAX_LOOP_BYTES || clip.still.len() > MAX_STILL_BYTES {
            tracing::warn!(
                app,
                loop_bytes = clip.animation.len(),
                still_bytes = clip.still.len(),
                "clip over the size cap"
            );
            reject(app, "encode");
            return Err(Status::internal("clip too large"));
        }
        let captured_at = unix(SystemTime::now());
        let t = Instant::now();
        store
            .write(dir, &clip.still, &clip.animation)
            .await
            .map_err(|e| {
                tracing::error!(error = %e, app, "clip write failed");
                reject(app, "disk");
                Status::unavailable("disk unavailable")
            })?;
        metrics::histogram!("speed_streamframes_disk_seconds", "op" => "write")
            .record(t.elapsed().as_secs_f64());
        metrics::histogram!("speed_streamframes_bytes", "variant" => "loop")
            .record(clip.animation.len() as f64);
        metrics::histogram!("speed_streamframes_bytes", "variant" => "still")
            .record(clip.still.len() as f64);
        tracing::info!(
            app,
            loop_bytes = clip.animation.len(),
            still_bytes = clip.still.len(),
            width = clip.width,
            height = clip.height,
            "clip stored"
        );
        Ok(Made { clip, captured_at })
    }
}

#[tonic::async_trait]
impl StreamFramesService for StreamFrames {
    async fn get_clip(
        &self,
        request: Request<GetClipRequest>,
    ) -> Result<Response<GetClipResponse>, Status> {
        let started = Instant::now();
        let app = caller(&request)?;
        let req = request.into_inner();
        let (channel_id, variant) = match validate::channel_id(&req.channel_id)
            .and_then(|c| validate::variant(req.variant).map(|v| (c, v)))
        {
            Ok(ok) => ok,
            Err(e) => {
                reject(&app, "invalid");
                return Err(Status::invalid_argument(e.to_string()));
            }
        };
        self.limit_calls(&app)?;
        let store = self.store_or_off(&app)?;
        let dir = keys::channel_dir(&app, channel_id);

        let t = Instant::now();
        let stored = store.read(&dir, variant).await.map_err(|e| {
            tracing::error!(error = %e, app, "clip read failed");
            reject(&app, "disk");
            Status::unavailable("disk unavailable")
        })?;
        metrics::histogram!("speed_streamframes_disk_seconds", "op" => "read")
            .record(t.elapsed().as_secs_f64());

        let ttl = self.worker.ttl;
        let aged = stored.map(|s| {
            let age = SystemTime::now().duration_since(s.made).unwrap_or_default();
            (s, age)
        });
        let response = match aged {
            Some((s, age)) if age < ttl => GetClipResponse {
                state: ClipState::Fresh.into(),
                image: s.bytes,
                max_age_seconds: secs(ttl - age),
                captured_at: unix(s.made),
            },
            Some((s, age)) if age < MAX_STALE => GetClipResponse {
                state: ClipState::Stale.into(),
                image: s.bytes,
                max_age_seconds: RETRY_SECS,
                captured_at: unix(s.made),
            },
            _ => GetClipResponse {
                state: ClipState::Missing.into(),
                image: Vec::new(),
                max_age_seconds: RETRY_SECS,
                captured_at: 0,
            },
        };
        if response.state() != ClipState::Fresh {
            // The app asking is trusted: its mark goes to the popular queue.
            let mark = match self.worker.demand.want(&app, channel_id, None) {
                demand::Mark::Queued => "queued",
                demand::Mark::AlreadyQueued => "already",
                demand::Mark::Popular => "popular",
                demand::Mark::Unregistered => "unregistered",
            };
            metrics::counter!("speed_streamframes_wanted_total", "app" => app.clone(), "result" => mark)
                .increment(1);
        }
        let result = match response.state() {
            ClipState::Fresh => "fresh",
            ClipState::Stale => "stale",
            _ => "missing",
        };
        done(&app, result, started);
        Ok(Response::new(response))
    }

    async fn extract_clip(
        &self,
        request: Request<ExtractClipRequest>,
    ) -> Result<Response<ExtractClipResponse>, Status> {
        let started = Instant::now();
        let app = caller(&request)?;
        self.limit_calls(&app)?;
        let request = request.into_inner();
        // Checked here too, so a bad request costs no quota.
        let channel_id = match validate::extract(&request) {
            Ok(c) => c.channel_id.to_owned(),
            Err(e) => {
                reject(&app, "invalid");
                return Err(Status::invalid_argument(e.to_string()));
            }
        };
        let store = self.store_or_off(&app)?;
        let dir = keys::channel_dir(&app, &channel_id);
        let ttl = secs(self.worker.ttl);

        // Someone just made it (a second lease holder, a retry): no new decode.
        if let (Ok(Some(l)), Ok(Some(s))) = (
            store.read(&dir, Variant::Loop).await,
            store.read(&dir, Variant::Still).await,
        ) && SystemTime::now().duration_since(l.made).unwrap_or_default() < RECENT
        {
            done(&app, "recent", started);
            let (width, height) = picture::webp_size(&l.bytes).unwrap_or_default();
            return Ok(Response::new(ExtractClipResponse {
                width,
                height,
                captured_at: unix(l.made),
                max_age_seconds: ttl,
                r#loop: l.bytes,
                still: s.bytes,
            }));
        }

        let in_flight = match self.worker.demand.begin(&dir) {
            Ok(f) => f,
            Err(Begin::NoLease) => {
                reject(&app, "no_lease");
                return Err(Status::failed_precondition("no_lease"));
            }
            Err(Begin::InProgress) => {
                reject(&app, "in_progress");
                return Err(Status::aborted("in_progress"));
            }
        };
        // Refused before it starts: the lease stays open for a retry.
        if self.extracts.check_key(&app).is_err() {
            in_flight.give_back();
            reject(&app, "rate_frames");
            return Err(Status::resource_exhausted("hourly extract limit"));
        }
        let Some(busy) = self.worker.enter() else {
            in_flight.give_back();
            reject(&app, "queue_full");
            return Err(Status::resource_exhausted("busy: retry later"));
        };

        let job =
            tokio::spawn(
                self.worker
                    .clone()
                    .extract(app.clone(), dir, request, busy, in_flight),
            );
        let outcome = job.await.map_err(|_| Status::internal("extract failed"))?;
        let result = match &outcome {
            Ok(_) => "created",
            Err(s) if s.message() == "no_frame" => "no_frame",
            Err(_) => "error",
        };
        done(&app, result, started);
        let made = outcome?;
        Ok(Response::new(ExtractClipResponse {
            width: made.clip.width,
            height: made.clip.height,
            captured_at: made.captured_at,
            max_age_seconds: ttl,
            r#loop: made.clip.animation,
            still: made.clip.still,
        }))
    }

    async fn report_failure(
        &self,
        request: Request<ReportFailureRequest>,
    ) -> Result<Response<ReportFailureResponse>, Status> {
        let started = Instant::now();
        let app = caller(&request)?;
        let req = request.into_inner();
        let channel_id = validate::channel_id(&req.channel_id).map_err(|e| {
            reject(&app, "invalid");
            Status::invalid_argument(e.to_string())
        })?;
        self.limit_calls(&app)?;
        self.store_or_off(&app)?;
        // Only registered channels keep failure state, so random ids can't
        // grow the channel map.
        if !self.worker.demand.is_registered(&app, channel_id) {
            done(&app, "ignored", started);
            return Ok(Response::new(ReportFailureResponse {}));
        }
        self.worker
            .demand
            .failed(&keys::channel_dir(&app, channel_id));
        done(&app, "reported", started);
        Ok(Response::new(ReportFailureResponse {}))
    }

    async fn set_channels(
        &self,
        request: Request<SetChannelsRequest>,
    ) -> Result<Response<SetChannelsResponse>, Status> {
        let started = Instant::now();
        let app = caller(&request)?;
        let ids = request.into_inner().channel_ids;
        if ids.len() > MAX_REGISTERED {
            reject(&app, "invalid");
            return Err(Status::invalid_argument(format!(
                "channel_ids: at most {MAX_REGISTERED}"
            )));
        }
        if let Some(e) = ids.iter().find_map(|id| validate::channel_id(id).err()) {
            reject(&app, "invalid");
            return Err(Status::invalid_argument(e.to_string()));
        }
        self.limit_calls(&app)?;
        self.store_or_off(&app)?;
        let n = self.worker.demand.set_channels(&app, ids);
        metrics::gauge!("speed_streamframes_registered", "app" => app.clone()).set(n as f64);
        done(&app, "registered", started);
        Ok(Response::new(SetChannelsResponse {
            registered: u32::try_from(n).unwrap_or(u32::MAX),
        }))
    }

    async fn next_clips(
        &self,
        request: Request<NextClipsRequest>,
    ) -> Result<Response<NextClipsResponse>, Status> {
        let started = Instant::now();
        let app = caller(&request)?;
        let max = request.into_inner().max;
        if !(1..=MAX_NEXT).contains(&max) {
            reject(&app, "invalid");
            return Err(Status::invalid_argument(format!("max: 1 to {MAX_NEXT}")));
        }
        self.limit_calls(&app)?;
        let store = self.store_or_off(&app)?;
        let demand = &self.worker.demand;
        let mut leased = Vec::new();
        // After a failed save of the count, try again first: until one
        // succeeds no lease is given (the cap fails closed).
        demand.flush().await;
        for _ in 0..MAX_LOOKED_AT {
            if leased.len() >= max as usize {
                break;
            }
            let Some(wanted) = demand.pop_wanted(&app) else {
                break;
            };
            let dir = keys::channel_dir(&app, &wanted.channel);
            // Made since it was wanted: nothing to do.
            if let Ok(Some(made)) = store.made(&dir).await
                && SystemTime::now().duration_since(made).unwrap_or_default() < self.worker.ttl
            {
                continue;
            }
            match demand.try_lease(&dir) {
                Ok(count) => {
                    demand.save_budget(count).await;
                    metrics::counter!("speed_streamframes_leases_total", "app" => app.clone())
                        .increment(1);
                    leased.push(wanted.channel);
                }
                // A later stale read marks it again.
                Err(NoLease::TooSoon) => {}
                Err(no @ (NoLease::Cap | NoLease::Paced | NoLease::Unsaved)) => {
                    metrics::counter!(
                        "speed_streamframes_capped_total",
                        "app" => app.clone(),
                        "reason" => no.reason()
                    )
                    .increment(1);
                    demand.requeue_front(&app, wanted);
                    break;
                }
            }
        }
        let left = demand.left_today();
        metrics::gauge!("speed_streamframes_regenerations_today")
            .set(f64::from(demand.cap().saturating_sub(left)));
        done(&app, "next", started);
        Ok(Response::new(NextClipsResponse {
            channel_ids: leased,
            registered: u32::try_from(demand.registered(&app)).unwrap_or(u32::MAX),
            regenerations_left_today: left,
        }))
    }
}
