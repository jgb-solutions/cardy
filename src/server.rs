//! The public server: gRPC over HTTP/2 and gRPC-Web over HTTP/1.1, every
//! service behind the per-app token check.
//!
//! One route has no token, by design: the
//! read-only `GET /frames/…` that viewers load stream clips from behind
//! Cloudflare's cache (`streamframes::public`). It only reads files Speed
//! made: it never decodes, renders, writes a clip or fetches. Nothing else
//! is reachable without a token.
//!
//! A new feature adds its service in `routes` (see docs/ADDING-A-FEATURE.md).

use std::{sync::Arc, time::Duration};

use tonic::service::{Routes, interceptor::InterceptedService};

use crate::{
    auth::TokenTable, config::Config, socialcards::SocialCards, streamframes::StreamFrames,
};

/// Every feature's service, each wrapped in the token interceptor.
pub fn routes(config: &Config, socialcards: SocialCards, streamframes: StreamFrames) -> Routes {
    let tokens: Arc<TokenTable> = Arc::new(config.tokens.clone());
    let guard = move |req| tokens.intercept(req);
    let frames = streamframes.public(config).router();
    let grpc = Routes::new(InterceptedService::new(
        socialcards.into_server(),
        guard.clone(),
    ))
    .add_service(InterceptedService::new(streamframes.into_server(), guard));
    // gRPC-Web wraps the gRPC routes only: its layer answers any plain
    // HTTP/1 request with 400, which would hide the public route.
    Routes::from(
        grpc.into_axum_router()
            .layer(tonic_web::GrpcWebLayer::new())
            .merge(frames),
    )
}

pub async fn serve(
    config: &Config,
    routes: Routes,
    listener: tokio::net::TcpListener,
    shutdown: impl std::future::Future<Output = ()>,
) -> Result<(), tonic::transport::Error> {
    // Worst case for one call: HEAD + render + PUT (cards), or a wait for a
    // decode slot + ffmpeg + encode + disk write (stream clips), plus slack. A
    // clip call cut off here still finishes and stores in its own task.
    let deadline = config.render_timeout.max(config.frame_timeout * 2)
        + config.storage_timeout * 2
        + Duration::from_secs(2);
    tonic::transport::Server::builder()
        .accept_http1(true)
        .timeout(deadline)
        .concurrency_limit_per_connection(32)
        // Bound what one connection can hold open: streams, header size, and
        // dead peers (keepalive pings drop connections that stop answering).
        .max_concurrent_streams(64)
        .http2_max_header_list_size(16 * 1024)
        .http2_keepalive_interval(Some(Duration::from_secs(30)))
        .http2_keepalive_timeout(Some(Duration::from_secs(10)))
        .add_routes(routes)
        .serve_with_incoming_shutdown(
            tonic::transport::server::TcpIncoming::from(listener)
                .with_nodelay(Some(true))
                .with_keepalive(Some(Duration::from_secs(60))),
            shutdown,
        )
        .await
}
