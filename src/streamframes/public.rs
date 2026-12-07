//! The public, read-only route viewers load clips from, behind Cloudflare's
//! cache, so viewing runs no Worker:
//!
//! ```text
//! GET /frames/<app>/<channel_id>/loop.webp
//! GET /frames/<app>/<channel_id>/still.webp
//! ```
//!
//! No token: it only reads files Speed made. It never decodes, never writes a
//! clip and never fetches. The path is checked strictly before anything
//! touches the disk: `<app>` must be an app with a token, `<channel_id>` must
//! pass [`validate::channel_id`] (`[a-z0-9._-]`, 1–64), and the file name is
//! one of two fixed names. The file read is always
//! `FRAMES_DIR/<known app>/<blake3 hash>/<fixed name>`, so nothing in the URL
//! reaches the filesystem in clear. Raw path bytes are checked (no
//! percent-decoding), so `%2e%2e` and the like are simply invalid.
//!
//! - Fresh: 200, `Cache-Control: public, max-age=<time left>`.
//! - Stale (under a day old): 200 with the old clip, `max-age=60`, and the
//!   channel is marked wanted.
//! - Missing, too old, invalid or off: 404 with `max-age=60` (the apps show
//!   the logo: `onerror` / `onError`); a missing or too-old clip of a valid
//!   path is marked wanted.
//! - Any query string: 404, `no-store`, before the disk is touched.
//! - Clips carry `ETag` and `Last-Modified` (from the file's time and size);
//!   a matching `If-None-Match` (or, without one, `If-Modified-Since`) gets
//!   304 with the same `Cache-Control`, so a revalidation costs no body.
//! - Disk error: 503, `no-store`.
//!
//! Wanted marks count only for channels the app registered (`SetChannels`)
//! and are limited per client IP (`CF-Connecting-IP`, else the peer). A
//! channel marked from two IPs or more is regenerated first ([`Demand::want`]).

use std::{
    collections::HashSet,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    num::NonZeroU32,
    sync::Arc,
    time::{Duration, SystemTime},
};

use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    http::{HeaderValue, StatusCode, header},
    response::Response,
    routing::get,
};
use governor::{DefaultKeyedRateLimiter, Quota, RateLimiter};
use tonic::transport::server::TcpConnectInfo;

use super::{
    MAX_STALE, RETRY_SECS,
    demand::{Demand, Mark},
    keys,
    store::ClipStore,
    validate,
};
use crate::pb::streamframes::Variant;

/// Wanted marks per client IP: steady rate and burst.
const MARKS_PER_SEC: u32 = 1;
const MARK_BURST: u32 = 60;
/// IPs remembered before idle ones are dropped.
const MAX_IPS: usize = 100_000;
/// The label for a path whose app has no token (keeps label sets bounded).
const UNKNOWN_APP: &str = "-";

#[derive(Clone)]
pub struct Public {
    store: Option<ClipStore>,
    demand: Demand,
    ttl: Duration,
    apps: Arc<HashSet<String>>,
    ips: Arc<DefaultKeyedRateLimiter<IpAddr>>,
}

impl Public {
    pub fn new(
        store: Option<ClipStore>,
        demand: Demand,
        ttl: Duration,
        apps: impl IntoIterator<Item = String>,
    ) -> Self {
        let rate = NonZeroU32::new(MARKS_PER_SEC).unwrap_or(NonZeroU32::MIN);
        let burst = NonZeroU32::new(MARK_BURST).unwrap_or(rate);
        Self {
            store,
            demand,
            ttl,
            apps: Arc::new(apps.into_iter().collect()),
            ips: Arc::new(RateLimiter::keyed(
                Quota::per_second(rate).allow_burst(burst),
            )),
        }
    }

    pub fn router(self) -> Router {
        Router::new()
            // One catch-all: `frame` parses the raw path itself, so any
            // other shape under /frames is a plain, cacheable 404.
            .route("/frames/{*rest}", get(frame))
            .with_state(self)
    }

    fn mark(&self, app: &str, channel: &str, ip: IpAddr) {
        if self.ips.len() > MAX_IPS {
            self.ips.retain_recent();
        }
        let result = if self.ips.check_key(&ip).is_err() {
            "limited"
        } else {
            match self.demand.want(app, channel, Some(ip)) {
                Mark::Queued => "queued",
                Mark::AlreadyQueued => "already",
                Mark::Popular => "popular",
                Mark::Unregistered => "unregistered",
            }
        };
        metrics::counter!("speed_streamframes_wanted_total", "app" => app.to_owned(), "result" => result)
            .increment(1);
    }
}

/// The parts of a valid path: a known app, a valid channel id, a variant.
fn parse<'a>(path: &'a str, apps: &HashSet<String>) -> Option<(&'a str, &'a str, Variant)> {
    let rest = path.strip_prefix("/frames/")?;
    let mut parts = rest.split('/');
    let (app, channel, file) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || !apps.contains(app) {
        return None;
    }
    let channel = validate::channel_id(channel).ok()?;
    let variant = match file {
        "loop.webp" => Variant::Loop,
        "still.webp" => Variant::Still,
        _ => return None,
    };
    Some((app, channel, variant))
}

/// The client's IP: Cloudflare's header, else the TCP peer. An IPv6 address
/// is cut to its /64, the block one host usually holds, so cycling through
/// it doesn't multiply the limit.
fn client_ip(req: &Request) -> IpAddr {
    let ip = req
        .headers()
        .get("cf-connecting-ip")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse().ok())
        .or_else(|| {
            req.extensions()
                .get::<TcpConnectInfo>()
                .and_then(TcpConnectInfo::remote_addr)
                .map(|a| a.ip())
        })
        .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
    limit_key(ip)
}

fn limit_key(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(Ipv6Addr::from(u128::from(v6) & !((1u128 << 64) - 1))),
        },
        v4 @ IpAddr::V4(_) => v4,
    }
}

/// A stored clip, open for reading.
struct Clip {
    file: tokio::fs::File,
    len: u64,
    made: SystemTime,
}

/// The clip's validator: its write time and size. A clip is replaced by
/// rename, never edited, so a new clip always has a new time.
fn etag(made: SystemTime, len: u64) -> String {
    let t = made
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    format!("\"{:x}.{:x}-{len:x}\"", t.as_secs(), t.subsec_nanos())
}

/// True when the request's validators show the client already has this clip.
fn not_modified(req: &Request, tag: &str, made: SystemTime) -> bool {
    let h = req.headers();
    if let Some(v) = h.get(header::IF_NONE_MATCH) {
        // `If-None-Match` wins over `If-Modified-Since` (RFC 9110 13.2.2).
        return v.to_str().is_ok_and(|v| {
            v.split(',')
                .map(|t| t.trim().trim_start_matches("W/"))
                .any(|t| t == "*" || t == tag)
        });
    }
    h.get(header::IF_MODIFIED_SINCE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| httpdate::parse_http_date(v).ok())
        // HTTP dates have whole seconds.
        .is_some_and(|since| {
            made.duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
                <= since
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs()
        })
}

/// A 200 with the clip, or a 304 when the client has it already.
fn clip_reply(req: &Request, cache: &str, clip: Clip) -> Response {
    let tag = etag(clip.made, clip.len);
    let fresh = not_modified(req, &tag, clip.made);
    let made = clip.made;
    let mut res = if fresh {
        reply(StatusCode::NOT_MODIFIED, cache, None)
    } else {
        reply(StatusCode::OK, cache, Some((clip.file, clip.len)))
    };
    let h = res.headers_mut();
    if let Ok(v) = HeaderValue::from_str(&tag) {
        h.insert(header::ETAG, v);
    }
    if let Ok(v) = HeaderValue::from_str(&httpdate::fmt_http_date(made)) {
        h.insert(header::LAST_MODIFIED, v);
    }
    res
}

fn reply(status: StatusCode, cache: &str, body: Option<(tokio::fs::File, u64)>) -> Response {
    let len = body.as_ref().map(|(_, n)| *n);
    let body = body.map_or_else(Body::empty, |(file, _)| {
        // Streamed from the file in chunks: no whole-file read on the
        // blocking pool, no full copy in memory.
        Body::from_stream(tokio_util::io::ReaderStream::with_capacity(file, 64 * 1024))
    });
    let mut res = Response::new(body);
    *res.status_mut() = status;
    let h = res.headers_mut();
    if let Ok(v) = HeaderValue::from_str(cache) {
        h.insert(header::CACHE_CONTROL, v);
    }
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("cross-origin"),
    );
    h.insert("x-robots-tag", HeaderValue::from_static("noindex"));
    if status == StatusCode::OK {
        h.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/webp"));
    }
    if let Some(n) = len {
        h.insert(header::CONTENT_LENGTH, HeaderValue::from(n));
    }
    res
}

fn served(app: &str, result: &'static str) {
    metrics::counter!("speed_streamframes_served_total", "app" => app.to_owned(), "result" => result)
        .increment(1);
}

async fn frame(State(p): State<Public>, req: Request) -> Response {
    let retry = format!("public, max-age={RETRY_SECS}");
    let not_found = |app: &str, result| {
        served(app, result);
        reply(StatusCode::NOT_FOUND, &retry, None)
    };
    // A query string is never part of a clip's address: it can only be an
    // attempt to get past Cloudflare's cache. Answer at once, without the
    // disk, and with `no-store` so Cloudflare doesn't keep that 404 under the
    // clip's cache key (the Cache Rule ignores the query string).
    if req.uri().query().is_some() {
        served(UNKNOWN_APP, "query");
        return reply(StatusCode::NOT_FOUND, "no-store", None);
    }
    let Some((app, channel, variant)) = parse(req.uri().path(), &p.apps) else {
        return not_found(UNKNOWN_APP, "invalid");
    };
    let Some(store) = &p.store else {
        return not_found(app, "off");
    };
    let dir = keys::channel_dir(app, channel);
    let stored = match store.open(&dir, variant).await {
        Ok(s) => s,
        Err(e) => {
            tracing::error!(error = %e, app, "clip read failed");
            served(app, "error");
            return reply(StatusCode::SERVICE_UNAVAILABLE, "no-store", None);
        }
    };
    let aged = stored.map(|(file, made, len)| {
        let age = SystemTime::now().duration_since(made).unwrap_or_default();
        (Clip { file, len, made }, age)
    });
    match aged {
        Some((clip, age)) if age < p.ttl => {
            served(app, "fresh");
            let left = super::secs(p.ttl - age);
            clip_reply(&req, &format!("public, max-age={left}"), clip)
        }
        Some((clip, age)) if age < MAX_STALE => {
            p.mark(app, channel, client_ip(&req));
            served(app, "stale");
            clip_reply(&req, &retry, clip)
        }
        _ => {
            p.mark(app, channel, client_ip(&req));
            not_found(app, "missing")
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn apps() -> HashSet<String> {
        ["tvapp".to_owned()].into()
    }

    #[test]
    fn only_strict_paths_parse() {
        let a = apps();
        assert_eq!(
            parse("/frames/tvapp/news-24/loop.webp", &a),
            Some(("tvapp", "news-24", Variant::Loop))
        );
        assert_eq!(
            parse("/frames/tvapp/fr.tf1_hd/still.webp", &a),
            Some(("tvapp", "fr.tf1_hd", Variant::Still))
        );
        for bad in [
            "/frames/other/news/loop.webp",    // app without a token
            "/frames/tvapp/News/loop.webp",    // upper case
            "/frames/tvapp/%2e%2e/loop.webp",  // encoded, not decoded
            "/frames/tvapp/a%2Fb/loop.webp",   // encoded slash
            "/frames/tvapp/news/loop.png",     // other file
            "/frames/tvapp/news/Loop.webp",    // other file
            "/frames/tvapp/news/loop.webp/x",  // extra segment
            "/frames/tvapp//loop.webp",        // empty id
            "/frames/../tvapp/news/loop.webp", // app is ".."
            "/frames/tvapp/news",              // too short
            "/x/tvapp/news/loop.webp",         // other prefix
            &format!("/frames/tvapp/{}/loop.webp", "a".repeat(65)),
        ] {
            assert_eq!(parse(bad, &a), None, "{bad}");
        }
    }

    #[test]
    fn revalidation_gets_304_only_for_this_clip() {
        let made = SystemTime::UNIX_EPOCH + Duration::from_millis(1_765_000_000_250);
        let tag = etag(made, 1234);
        assert_eq!(tag, "\"6933c340.ee6b280-4d2\"");
        let with = |name: header::HeaderName, v: &str| {
            Request::builder()
                .header(name, v)
                .body(Body::empty())
                .unwrap()
        };
        let plain = Request::builder().body(Body::empty()).unwrap();
        assert!(!not_modified(&plain, &tag, made));
        assert!(not_modified(&with(header::IF_NONE_MATCH, &tag), &tag, made));
        assert!(not_modified(
            &with(header::IF_NONE_MATCH, &format!("\"x\", W/{tag}")),
            &tag,
            made
        ));
        assert!(!not_modified(
            &with(header::IF_NONE_MATCH, "\"x\""),
            &tag,
            made
        ));
        let date = httpdate::fmt_http_date(made);
        assert!(not_modified(
            &with(header::IF_MODIFIED_SINCE, &date),
            &tag,
            made
        ));
        let before = httpdate::fmt_http_date(made - Duration::from_secs(5));
        assert!(!not_modified(
            &with(header::IF_MODIFIED_SINCE, &before),
            &tag,
            made
        ));
        assert!(!not_modified(
            &with(header::IF_MODIFIED_SINCE, "junk"),
            &tag,
            made
        ));
        // A replaced clip of the same size still gets a new tag.
        assert_ne!(etag(made + Duration::from_nanos(1), 1234), tag);
    }

    #[test]
    fn ipv6_is_limited_per_64() {
        let a = limit_key("2001:db8:1:2:aaaa::1".parse().unwrap());
        let b = limit_key("2001:db8:1:2:ffff:1:2:3".parse().unwrap());
        assert_eq!(a, b);
        assert_eq!(a, "2001:db8:1:2::".parse::<IpAddr>().unwrap());
        assert_ne!(a, limit_key("2001:db8:1:3::1".parse().unwrap()));
        let v4: IpAddr = "203.0.113.9".parse().unwrap();
        assert_eq!(limit_key(v4), v4);
        assert_eq!(limit_key("::ffff:203.0.113.9".parse().unwrap()), v4);
    }

    #[test]
    fn marks_are_limited_per_ip() {
        let d = Demand::new(10, Duration::from_secs(1800), None);
        d.set_channels("tvapp", vec!["a".into()]);
        let p = Public::new(None, d.clone(), Duration::from_secs(1800), ["tvapp".into()]);
        let ip: IpAddr = "203.0.113.9".parse().unwrap();
        for _ in 0..MARK_BURST {
            assert!(p.ips.check_key(&ip).is_ok());
        }
        // That IP's burst is spent: its mark is dropped, others still count.
        p.mark("tvapp", "a", ip);
        assert_eq!(d.pop_wanted("tvapp"), None);
        p.mark("tvapp", "a", "203.0.113.10".parse().unwrap());
        assert_eq!(
            d.pop_wanted("tvapp").map(|w| w.channel).as_deref(),
            Some("a")
        );
    }
}
