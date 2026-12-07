//! Social cards: share images (og:image and friends) for pages with no real
//! image. Service `speed.socialcards.v1.SocialCardService`.
//!
//! One call: auth → per-app call limit → validate → the app's theme → storage
//! key → known key (memory, then the index on disk)? → HEAD in the bucket? → per-app render limit → render
//! (semaphore + timeout + size cap) → PUT → URL. The render and PUT run in
//! their own task, so they finish even if the caller's deadline passes. The
//! PNG is dropped as soon as it is stored; Speed keeps no image bytes.

pub mod emoji_art;
pub mod keys;
pub mod known;
pub mod render;
pub mod validate;

use std::{sync::Arc, time::Instant};

use bytes::Bytes;
use tokio::sync::Semaphore;
use tonic::{Request, Response, Status};

use crate::{
    auth::CallerApp,
    config::Config,
    limits::{AppLimiter, per_app},
    pb::socialcards::{
        GetCardRequest, GetCardResponse,
        social_card_service_server::{SocialCardService, SocialCardServiceServer},
    },
    storage::Storage,
};
use render::{Renderer, Theme};
use validate::{ValidCard, validate};

pub const CONTENT_TYPE: &str = "image/png";
/// Largest card we will store. Real link cards are 35–50 KB.
pub const MAX_OUTPUT_BYTES: usize = 2 * 1024 * 1024;
/// Largest request we will decode. Real requests are well under 1 KB.
pub const MAX_REQUEST_BYTES: usize = 16 * 1024;
/// Keys remembered in memory as existing, at most. The index on disk holds
/// the rest; memory only keeps the hot ones and makes concurrent calls for a
/// new card wait for one render.
const KNOWN_KEYS_MAX: u64 = 20_000;

pub struct SocialCards {
    storage: Storage,
    drawer: Drawer,
    /// Keys known to exist in the bucket (short TTL), so repeat calls skip the
    /// HEAD. Also makes concurrent calls for the same new card wait for one render.
    known: moka::future::Cache<String, ()>,
    /// Keys known to exist, on disk (`KNOWN_DB`), so restarts skip the HEAD too.
    index: Option<known::KnownIndex>,
    calls: AppLimiter,
    renders: AppLimiter,
    renders_daily: AppLimiter,
}

/// What a call did, for metrics.
#[derive(Clone, Copy)]
enum Outcome {
    /// Key known to exist: no storage call.
    HitMemory,
    /// Key found in the index on disk: no storage call.
    HitIndex,
    /// HEAD found it.
    HitStorage,
    /// Rendered and stored now.
    Created,
}

impl Outcome {
    fn label(self) -> &'static str {
        match self {
            Self::HitMemory => "hit_memory",
            Self::HitIndex => "hit_index",
            Self::HitStorage => "hit_storage",
            Self::Created => "created",
        }
    }
}

impl SocialCards {
    pub fn new(
        config: &Config,
        renderer: Arc<Renderer>,
        storage: Storage,
        index: Option<known::KnownIndex>,
    ) -> Self {
        Self {
            drawer: Drawer {
                renderer,
                storage: storage.clone(),
                slots: Arc::new(Semaphore::new(config.render_concurrency)),
                timeout: config.render_timeout,
            },
            storage,
            known: moka::future::Cache::builder()
                .max_capacity(KNOWN_KEYS_MAX)
                .time_to_live(config.known_keys_ttl)
                .build(),
            index,
            calls: per_app(config.calls_per_sec, config.call_burst),
            renders: per_app(config.renders_per_sec, config.render_burst),
            renders_daily: crate::limits::per_app_daily(config.renders_per_day),
        }
    }

    pub fn into_server(self) -> SocialCardServiceServer<Self> {
        SocialCardServiceServer::new(self)
            .max_decoding_message_size(MAX_REQUEST_BYTES)
            .max_encoding_message_size(64 * 1024)
    }

    fn reject(app: &str, reason: &'static str) {
        metrics::counter!("speed_rejected_total", "feature" => "socialcards", "app" => app.to_owned(), "reason" => reason)
            .increment(1);
    }

    /// The index, then HEAD, then render and PUT if missing; a key found or
    /// stored goes into the index. Runs once per key at a time. An index error
    /// only costs the HEAD.
    async fn resolve(
        &self,
        app: &str,
        theme: Theme,
        key: &str,
        card: ValidCard,
    ) -> Result<Outcome, Status> {
        let Some(index) = &self.index else {
            return self.ensure(app, theme, key, card).await;
        };
        let (i, k) = (index.clone(), key.to_owned());
        match tokio::task::spawn_blocking(move || i.contains(&k)).await {
            Ok(Ok(true)) => return Ok(Outcome::HitIndex),
            Ok(Ok(false)) => {}
            Ok(Err(e)) => index_error("read", &e),
            Err(e) => index_error("read", &e),
        }
        let outcome = self.ensure(app, theme, key, card).await?;
        // Written in the background: the caller has its answer.
        let (i, k) = (index.clone(), key.to_owned());
        tokio::task::spawn_blocking(move || {
            if let Err(e) = i.remember(&k) {
                index_error("write", &e);
            }
        });
        Ok(outcome)
    }

    /// HEAD, then render and PUT if missing.
    async fn ensure(
        &self,
        app: &str,
        theme: Theme,
        key: &str,
        card: ValidCard,
    ) -> Result<Outcome, Status> {
        let t = Instant::now();
        let found = self.storage.exists(key).await.map_err(|e| {
            tracing::error!(error = %e, app, "storage head failed");
            Self::reject(app, "storage");
            Status::unavailable("storage unavailable")
        })?;
        metrics::histogram!("speed_storage_seconds", "op" => "head")
            .record(t.elapsed().as_secs_f64());
        if found {
            return Ok(Outcome::HitStorage);
        }

        if self.renders.check_key(&app.to_owned()).is_err() {
            Self::reject(app, "rate_renders");
            return Err(Status::resource_exhausted("render rate limit"));
        }
        if self.renders_daily.check_key(&app.to_owned()).is_err() {
            Self::reject(app, "quota_renders");
            return Err(Status::resource_exhausted("daily new-card limit"));
        }
        // Drawn and stored in its own task: callers use short deadlines, and a
        // caller giving up must not throw away a render that is nearly done,
        // or a slow card would never get stored and would time out forever.
        let job = tokio::spawn(self.drawer.clone().draw_and_store(
            app.to_owned(),
            theme,
            key.to_owned(),
            card,
        ));
        job.await.map_err(|_| Status::internal("render failed"))??;
        Ok(Outcome::Created)
    }
}

fn index_error(op: &'static str, e: &dyn std::fmt::Display) {
    tracing::warn!(error = %e, op, "known-cards index error");
    metrics::counter!("speed_known_index_errors_total", "op" => op).increment(1);
}

/// Everything a render-and-store needs, cheap to clone into a task.
#[derive(Clone)]
struct Drawer {
    renderer: Arc<Renderer>,
    storage: Storage,
    slots: Arc<Semaphore>,
    timeout: std::time::Duration,
}

impl Drawer {
    async fn draw_and_store(
        self,
        app: String,
        theme: Theme,
        key: String,
        card: ValidCard,
    ) -> Result<(), Status> {
        let template = card.template.name();
        let png = self.render(&app, theme, card).await.inspect_err(|s| {
            // Timeouts are counted where they happen.
            if s.code() != tonic::Code::DeadlineExceeded {
                SocialCards::reject(&app, "render");
            }
        })?;
        if png.len() > MAX_OUTPUT_BYTES {
            tracing::error!(bytes = png.len(), template, "card over size cap");
            SocialCards::reject(&app, "render");
            return Err(Status::internal("card too large"));
        }
        let bytes = png.len();
        let t = Instant::now();
        self.storage
            .put(&key, CONTENT_TYPE, png)
            .await
            .map_err(|e| {
                tracing::error!(error = %e, app, "storage put failed");
                SocialCards::reject(&app, "storage");
                Status::unavailable("storage unavailable")
            })?;
        metrics::histogram!("speed_storage_seconds", "op" => "put")
            .record(t.elapsed().as_secs_f64());
        tracing::info!(app, template, bytes, "card stored");
        Ok(())
    }

    async fn render(&self, app: &str, theme: Theme, card: ValidCard) -> Result<Bytes, Status> {
        let started = Instant::now();
        let template = card.template.name();
        let renderer = Arc::clone(&self.renderer);
        let slots = Arc::clone(&self.slots);
        let job = async move {
            let permit = slots
                .acquire_owned()
                .await
                .map_err(|_| Status::unavailable("shutting down"))?;
            tokio::task::spawn_blocking(move || {
                let _permit = permit; // held until the render finishes, even after a timeout
                renderer.render(theme, &card)
            })
            .await
            .map_err(|_| Status::internal("render failed"))?
            .map_err(|e| {
                tracing::error!(error = %e, "render failed");
                Status::internal("render failed")
            })
        };
        let png = match tokio::time::timeout(self.timeout, job).await {
            Ok(result) => result?,
            Err(_) => {
                SocialCards::reject(app, "timeout");
                return Err(Status::deadline_exceeded("render timed out"));
            }
        };
        metrics::histogram!("speed_render_seconds", "feature" => "socialcards", "template" => template)
            .record(started.elapsed().as_secs_f64());
        Ok(png)
    }
}

#[tonic::async_trait]
impl SocialCardService for SocialCards {
    async fn get_card(
        &self,
        request: Request<GetCardRequest>,
    ) -> Result<Response<GetCardResponse>, Status> {
        let started = Instant::now();
        let app = request
            .extensions()
            .get::<CallerApp>()
            .map(|c| c.0.clone())
            .ok_or_else(|| Status::unauthenticated("missing or invalid token"))?;
        if self.calls.check_key(&app).is_err() {
            Self::reject(&app, "rate_calls");
            return Err(Status::resource_exhausted("rate limit"));
        }
        let card = validate(request.get_ref()).map_err(|e| {
            Self::reject(&app, "invalid");
            Status::invalid_argument(e.to_string())
        })?;
        let Some(theme) = Theme::for_app(&app) else {
            Self::reject(&app, "no_theme");
            return Err(Status::failed_precondition(
                "this app has no card theme yet",
            ));
        };
        if !render::supports(card.format) {
            Self::reject(&app, "format");
            return Err(Status::unimplemented("this card format is not drawn yet"));
        }
        let (width, height) = card.format.size();
        let key = keys::storage_key(&app, theme.template_version(&card.template), &card);

        let mut outcome = Outcome::HitMemory;
        let entry = self
            .known
            .entry(key.clone())
            .or_try_insert_with(async {
                outcome = self.resolve(&app, theme, &key, card).await?;
                Ok::<_, Status>(())
            })
            .await
            .map_err(|e| Status::new(e.code(), e.message()))?;
        // A caller that waited on another caller's render saw the card made, not by it.
        if !entry.is_fresh() {
            outcome = Outcome::HitMemory;
        }

        metrics::counter!("speed_requests_total", "feature" => "socialcards", "app" => app.clone(), "result" => outcome.label())
            .increment(1);
        metrics::histogram!("speed_request_seconds", "feature" => "socialcards", "result" => outcome.label())
            .record(started.elapsed().as_secs_f64());
        Ok(Response::new(GetCardResponse {
            url: self.storage.url(&key),
            width,
            height,
            content_type: CONTENT_TYPE.to_owned(),
            created: matches!(outcome, Outcome::Created),
            key,
        }))
    }
}
