use std::{io::Read, sync::Arc, time::Duration};

use speed::{
    admin,
    auth::{MIN_TOKEN_LEN, hash_text, is_valid_token, new_token},
    config::Config,
    health::{self, Health},
    server,
    socialcards::{SocialCards, emoji_art, known::KnownIndex, render::Renderer},
    storage::Storage,
    streamframes::{self, StreamFrames},
};
use tracing_subscriber::{EnvFilter, Layer, layer::SubscriberExt, util::SubscriberInitExt};

/// How often old stream clips are swept from FRAMES_DIR.
const SWEEP_EVERY: Duration = Duration::from_secs(3600);
/// How often old rows are pruned from the known-cards index.
const PRUNE_EVERY: Duration = Duration::from_secs(86_400);

type BoxError = Box<dyn std::error::Error + Send + Sync>;

fn main() -> Result<(), BoxError> {
    // `speed new-token` prints a new random token (20 of A–Z a–z 0–9).
    if std::env::args().nth(1).as_deref() == Some("new-token") {
        println!("{}", new_token()?);
        return Ok(());
    }

    // `speed hash-token` reads a token on stdin and prints the 20-character
    // hash to put in SPEED_TOKENS. The token never goes on the command line.
    if std::env::args().nth(1).as_deref() == Some("hash-token") {
        let mut token = String::new();
        std::io::stdin().read_to_string(&mut token)?;
        let token = token.trim();
        if !is_valid_token(token) {
            return Err(format!(
                "a token is at least {MIN_TOKEN_LEN} characters of A-Z a-z 0-9 (make one with `speed new-token`)"
            )
            .into());
        }
        println!("{}", hash_text(token));
        return Ok(());
    }

    // `speed build-emoji-db <archive.tar.zst> <out.sqlite>`: the read-only art
    // database the image ships (the Dockerfile runs it at build time).
    if std::env::args().nth(1).as_deref() == Some("build-emoji-db") {
        let (Some(archive), Some(out)) = (std::env::args().nth(2), std::env::args().nth(3)) else {
            return Err("usage: speed build-emoji-db <archive.tar.zst> <out.sqlite>".into());
        };
        let n = emoji_art::build(std::fs::File::open(archive)?, std::path::Path::new(&out))?;
        println!("{n} emoji");
        return Ok(());
    }

    // `speed healthcheck`: for Docker's HEALTHCHECK (the image has no curl).
    if std::env::args().nth(1).as_deref() == Some("healthcheck") {
        return healthcheck();
    }

    let config = Config::from_env()?;

    // Errors go to a Sentry-protocol server when a DSN is set. No personal
    // data: no IPs, no request bodies, no tracing spans; only `error!` events
    // become issues.
    let _sentry = config.sentry_dsn.as_deref().map(|dsn| {
        sentry::init(
            sentry::ClientOptions::new()
                .dsn(dsn)
                .release(concat!("speed@", env!("CARGO_PKG_VERSION")))
                .send_default_pii(false)
                .attach_stacktrace(true),
        )
    });

    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().json().with_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        ))
        .with(config.sentry_dsn.as_ref().map(|_| {
            sentry::integrations::tracing::ErrorLayer::new()
                .with_filter(tracing_subscriber::filter::LevelFilter::ERROR)
        }))
        .init();
    tracing::info!(?config, sentry = config.sentry_dsn.is_some(), "starting");

    // Linux: no core dumps, and no ptrace or memory reads from another process
    // of our user (a compromised ffmpeg). Then compile ffmpeg's seccomp filter
    // now, so a problem shows here rather than on the first clip.
    #[cfg(target_os = "linux")]
    {
        if let Err(e) = speed::streamframes::sandbox::no_dumps() {
            tracing::error!(error = %e, "PR_SET_DUMPABLE failed");
        }
        if let Err(e) = speed::streamframes::sandbox::init() {
            tracing::error!(error = %e, "ffmpeg seccomp filter unavailable: clips will fail");
        }
    }

    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        // Renders run on the blocking pool, capped by the render semaphore.
        .max_blocking_threads(8)
        .build()?
        .block_on(run(config))
}

async fn run(config: Config) -> Result<(), BoxError> {
    // Histograms (not summaries), so Grafana can take p50/p95/p99 across replicas.
    let metrics = metrics_exporter_prometheus::PrometheusBuilder::new()
        .set_buckets(&[
            0.001, 0.0025, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0,
        ])?
        // Clip sizes in bytes, not seconds.
        .set_buckets_for_metric(
            metrics_exporter_prometheus::Matcher::Full("speed_streamframes_bytes".into()),
            &[8e3, 16e3, 32e3, 64e3, 128e3, 256e3, 512e3, 1e6, 2e6, 3e6],
        )?
        .install_recorder()?;
    let art = emoji_art::open(&config.emoji_db)?;
    let renderer = Arc::new(Renderer::new(config.glyph_cache_bytes)?);
    tracing::info!(emoji = art, "emoji art open");
    // A missing or broken index is logged, not fatal: calls fall back to HEAD.
    let index = config.known_db.as_ref().and_then(|path| {
        match KnownIndex::open(path, config.known_index_ttl) {
            Ok(index) => {
                tracing::info!(rows = index.rows().unwrap_or(0), "known-cards index open");
                Some(index)
            }
            Err(e) => {
                tracing::error!(error = %e, path = %path.display(), "KNOWN_DB unusable");
                None
            }
        }
    });
    if let Some(index) = index.clone() {
        tokio::spawn(async move {
            let mut every = tokio::time::interval(PRUNE_EVERY);
            loop {
                every.tick().await;
                let index = index.clone();
                match tokio::task::spawn_blocking(move || index.prune()).await {
                    Ok(Ok(n)) => tracing::info!(removed = n, "known-cards prune"),
                    Ok(Err(e)) => tracing::warn!(error = %e, "known-cards prune failed"),
                    Err(e) => tracing::warn!(error = %e, "known-cards prune panicked"),
                }
            }
        });
    }
    let storage = Storage::from_config(
        &config.storage,
        &config.public_base_url,
        config.storage_timeout,
    )?;

    // Every folder Speed writes to is probed now and every few minutes: a
    // missing volume (read-only root), a full disk or a wrong owner is logged
    // and shown in /healthz, not found on the first clip. Not fatal: social
    // cards still work, and each clip write reports its own disk error.
    let health = Health::default();
    if let Some(dir) = &config.frames_dir {
        health.watch("frames", dir.clone());
    }
    if let Some(dir) = config.known_db.as_ref().and_then(|p| p.parent()) {
        health.watch("index", dir.to_path_buf());
    }
    health.probe_all();
    {
        let health = health.clone();
        tokio::spawn(async move {
            let mut every = tokio::time::interval(health::PROBE_EVERY);
            every.tick().await; // the first tick is now: probed above
            loop {
                every.tick().await;
                let health = health.clone();
                if let Err(e) = tokio::task::spawn_blocking(move || health.probe_all()).await {
                    tracing::warn!(error = %e, "folder probe panicked");
                }
            }
        });
    }

    let admin_listener = tokio::net::TcpListener::bind(config.admin_listen).await?;
    tokio::spawn(async move {
        if let Err(e) = axum::serve(admin_listener, admin::router(metrics, health)).await {
            tracing::error!(error = %e, "admin server stopped");
        }
    });

    let streamframes = StreamFrames::new(&config);
    if let Some(store) = streamframes.store() {
        tokio::spawn(async move {
            let mut every = tokio::time::interval(SWEEP_EVERY);
            loop {
                every.tick().await;
                let store = store.clone();
                match tokio::task::spawn_blocking(move || store.sweep(streamframes::MAX_STALE))
                    .await
                {
                    Ok(Ok(n)) => tracing::info!(removed = n, "clip sweep"),
                    Ok(Err(e)) => tracing::warn!(error = %e, "clip sweep failed"),
                    Err(e) => tracing::warn!(error = %e, "clip sweep panicked"),
                }
            }
        });
    }

    let routes = server::routes(
        &config,
        SocialCards::new(&config, renderer, storage, index),
        streamframes,
    );
    tracing::info!(addr = %config.listen, "speed listening");
    let listener = tokio::net::TcpListener::bind(config.listen).await?;
    server::serve(&config, routes, listener, shutdown()).await?;
    Ok(())
}

async fn shutdown() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! { () = ctrl_c => {}, () = term => {} }
    tracing::info!("shutting down");
}

fn healthcheck() -> Result<(), BoxError> {
    use std::io::Write;
    let port = std::env::var("ADMIN_ADDR")
        .ok()
        .and_then(|a| a.rsplit(':').next().and_then(|p| p.parse::<u16>().ok()))
        .unwrap_or(9090);
    let mut stream = std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_secs(2),
    )?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")?;
    let mut reply = String::new();
    stream.read_to_string(&mut reply)?;
    if reply.starts_with("HTTP/1.1 200") {
        Ok(())
    } else {
        Err("unhealthy".into())
    }
}
