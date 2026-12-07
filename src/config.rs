//! Settings from environment variables. Secrets (token hashes, the S3 secret,
//! the Sentry DSN) are never printed: `Config`'s debug output redacts them.

use std::{net::SocketAddr, path::PathBuf, time::Duration};

use crate::auth::{TokenTable, TokenTableError};

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("{0}: not a valid value")]
    Invalid(&'static str),
    #[error("{0} is required")]
    Missing(&'static str),
    #[error("SPEED_TOKENS: {0}")]
    Tokens(#[from] TokenTableError),
    #[error("SPEED_TOKENS is empty: refusing to start without callers")]
    NoTokens,
    #[error("set SPEED_S3_BUCKET (S3 storage) or SPEED_STORAGE_DIR (local storage)")]
    NoStorage,
}

/// Where finished files go.
#[derive(Clone)]
pub enum StorageConfig {
    /// Any S3-compatible bucket: Cloudflare R2, IDrive e2, AWS S3.
    S3 {
        endpoint: Option<String>,
        region: String,
        bucket: String,
        access_key_id: String,
        secret_access_key: String,
    },
    /// A folder on disk: tests and local demos only.
    Local { dir: PathBuf },
}

impl std::fmt::Debug for StorageConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::S3 {
                endpoint,
                region,
                bucket,
                ..
            } => f
                .debug_struct("S3")
                .field("endpoint", endpoint)
                .field("region", region)
                .field("bucket", bucket)
                .field("credentials", &"<redacted>")
                .finish(),
            Self::Local { dir } => f.debug_struct("Local").field("dir", dir).finish(),
        }
    }
}

#[derive(Clone)]
pub struct Config {
    /// gRPC + gRPC-Web, the only port exposed publicly.
    pub listen: SocketAddr,
    /// /healthz and /metrics. Never routed publicly.
    pub admin_listen: SocketAddr,
    pub tokens: TokenTable,
    pub storage: StorageConfig,
    /// Public base URL of the bucket (its own domain), no trailing slash.
    pub public_base_url: String,
    /// Deadline for one storage call (HEAD or PUT).
    pub storage_timeout: Duration,
    /// How long Speed remembers that a key exists, so repeat calls skip the HEAD.
    pub known_keys_ttl: Duration,
    /// The known-cards index on disk (a volume). Unset: memory only.
    pub known_db: Option<PathBuf>,
    /// A key checked longer ago than this is HEADed again.
    pub known_index_ttl: Duration,
    /// The read-only emoji art database baked into the image.
    pub emoji_db: PathBuf,
    pub glyph_cache_bytes: u64,
    /// Renders (new files) per app per second, and the burst on top.
    pub renders_per_sec: u32,
    pub render_burst: u32,
    /// New cards per app per day (refilled evenly): caps storage growth.
    pub renders_per_day: u32,
    /// Calls (hits included) per app per second, and the burst.
    pub calls_per_sec: u32,
    pub call_burst: u32,
    pub render_concurrency: usize,
    pub render_timeout: Duration,
    /// The ffmpeg binary stream frames run (the image ships a minimal static build).
    pub ffmpeg_path: PathBuf,
    /// Frame grabs running at once; a few more may wait, the rest are refused.
    pub frame_concurrency: usize,
    /// ffmpeg is killed after this long.
    pub frame_timeout: Duration,
    /// Clip extracts per app per hour (refilled evenly).
    pub frames_per_hour: u32,
    /// Regenerations per UTC day for all apps together (the operator's cost
    /// cap); over it, apps show the logo.
    pub frames_per_day: u32,
    /// Spread `frames_per_day` through the day (an hour's share at a time,
    /// unused leases carried over). On by default; tests turn it off.
    pub frames_paced: bool,
    /// Where stream clips live (a disk volume). Unset: stream frames are off.
    pub frames_dir: Option<PathBuf>,
    /// How long a clip is fresh; a request after that regenerates it.
    pub frame_ttl: Duration,
    /// Sentry-protocol DSN (Sentry, Bugsink, GlitchTip). Errors only; off when unset.
    pub sentry_dsn: Option<String>,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("listen", &self.listen)
            .field("admin_listen", &self.admin_listen)
            .field("tokens", &"<redacted>")
            .field("storage", &self.storage)
            .field("public_base_url", &self.public_base_url)
            .field("storage_timeout", &self.storage_timeout)
            .field("known_keys_ttl", &self.known_keys_ttl)
            .field("known_db", &self.known_db)
            .field("known_index_ttl", &self.known_index_ttl)
            .field("emoji_db", &self.emoji_db)
            .field("renders_per_sec", &self.renders_per_sec)
            .field("renders_per_day", &self.renders_per_day)
            .field("calls_per_sec", &self.calls_per_sec)
            .field("render_concurrency", &self.render_concurrency)
            .field("render_timeout", &self.render_timeout)
            .field("ffmpeg_path", &self.ffmpeg_path)
            .field("frame_concurrency", &self.frame_concurrency)
            .field("frame_timeout", &self.frame_timeout)
            .field("frames_per_hour", &self.frames_per_hour)
            .field("frames_per_day", &self.frames_per_day)
            .field("frames_paced", &self.frames_paced)
            .field("frames_dir", &self.frames_dir)
            .field("frame_ttl", &self.frame_ttl)
            .field("sentry", &self.sentry_dsn.as_ref().map(|_| "<redacted>"))
            .finish_non_exhaustive()
    }
}

fn var<T: std::str::FromStr>(
    get: &impl Fn(&str) -> Option<String>,
    name: &'static str,
    default: T,
) -> Result<T, ConfigError> {
    match get(name) {
        None => Ok(default),
        Some(v) if v.trim().is_empty() => Ok(default),
        Some(v) => v.trim().parse().map_err(|_| ConfigError::Invalid(name)),
    }
}

fn opt(get: &impl Fn(&str) -> Option<String>, name: &str) -> Option<String> {
    get(name)
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

fn required(
    get: &impl Fn(&str) -> Option<String>,
    name: &'static str,
) -> Result<String, ConfigError> {
    opt(get, name).ok_or(ConfigError::Missing(name))
}

impl Config {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let tokens = TokenTable::parse(&get("SPEED_TOKENS").unwrap_or_default())?;
        if tokens.is_empty() {
            return Err(ConfigError::NoTokens);
        }
        let storage = if let Some(bucket) = opt(&get, "SPEED_S3_BUCKET") {
            let endpoint = opt(&get, "SPEED_S3_ENDPOINT");
            if let Some(e) = &endpoint
                && !(e.starts_with("https://") || e.starts_with("http://"))
            {
                return Err(ConfigError::Invalid("SPEED_S3_ENDPOINT"));
            }
            StorageConfig::S3 {
                endpoint,
                region: opt(&get, "SPEED_S3_REGION").unwrap_or_else(|| "auto".into()),
                bucket,
                access_key_id: required(&get, "SPEED_S3_ACCESS_KEY_ID")?,
                secret_access_key: required(&get, "SPEED_S3_SECRET_ACCESS_KEY")?,
            }
        } else if let Some(dir) = opt(&get, "SPEED_STORAGE_DIR") {
            StorageConfig::Local { dir: dir.into() }
        } else {
            return Err(ConfigError::NoStorage);
        };
        let public_base_url = required(&get, "SPEED_PUBLIC_BASE_URL")?
            .trim_end_matches('/')
            .to_owned();
        if !(public_base_url.starts_with("https://") || public_base_url.starts_with("http://")) {
            return Err(ConfigError::Invalid("SPEED_PUBLIC_BASE_URL"));
        }
        let render_concurrency = var(&get, "RENDER_CONCURRENCY", 2usize)?;
        if render_concurrency == 0 {
            return Err(ConfigError::Invalid("RENDER_CONCURRENCY"));
        }
        let frame_concurrency = var(&get, "FRAME_CONCURRENCY", 2usize)?;
        if frame_concurrency == 0 {
            return Err(ConfigError::Invalid("FRAME_CONCURRENCY"));
        }
        let positive = |name: &'static str, default: u32| -> Result<u32, ConfigError> {
            match var(&get, name, default)? {
                0 => Err(ConfigError::Invalid(name)),
                n => Ok(n),
            }
        };
        Ok(Self {
            listen: var(&get, "LISTEN_ADDR", SocketAddr::from(([0, 0, 0, 0], 8080)))?,
            admin_listen: var(&get, "ADMIN_ADDR", SocketAddr::from(([0, 0, 0, 0], 9090)))?,
            tokens,
            storage,
            public_base_url,
            storage_timeout: Duration::from_millis(var(&get, "STORAGE_TIMEOUT_MS", 5000u64)?),
            known_keys_ttl: Duration::from_secs(var(&get, "KNOWN_KEYS_TTL_SECS", 600u64)?),
            known_db: match opt(&get, "KNOWN_DB").map(PathBuf::from) {
                Some(p) if !p.is_absolute() => return Err(ConfigError::Invalid("KNOWN_DB")),
                p => p,
            },
            known_index_ttl: Duration::from_secs(
                u64::from(positive("KNOWN_INDEX_TTL_DAYS", 30)?) * 86_400,
            ),
            emoji_db: opt(&get, "EMOJI_DB")
                .unwrap_or_else(|| "/usr/local/share/speed/emoji.sqlite".into())
                .into(),
            glyph_cache_bytes: var(&get, "GLYPH_CACHE_MAX_MB", 48u64)? << 20,
            renders_per_sec: positive("RENDERS_PER_SEC", 10)?,
            render_burst: positive("RENDER_BURST", 30)?,
            renders_per_day: positive("RENDERS_PER_DAY", 20_000)?,
            calls_per_sec: positive("CALLS_PER_SEC", 100)?,
            call_burst: positive("CALL_BURST", 200)?,
            render_concurrency,
            render_timeout: Duration::from_millis(var(&get, "RENDER_TIMEOUT_MS", 5000u64)?),
            ffmpeg_path: opt(&get, "FFMPEG_PATH")
                .unwrap_or_else(|| "/usr/local/bin/ffmpeg".into())
                .into(),
            frame_concurrency,
            frame_timeout: Duration::from_millis(var(&get, "FRAME_TIMEOUT_MS", 10_000u64)?),
            frames_per_hour: positive("FRAMES_PER_HOUR", 600)?,
            frames_per_day: positive("FRAMES_PER_DAY", 500)?,
            frames_paced: var(&get, "FRAMES_PACED", true)?,
            frames_dir: match opt(&get, "FRAMES_DIR").map(PathBuf::from) {
                Some(p) if !p.is_absolute() => return Err(ConfigError::Invalid("FRAMES_DIR")),
                p => p,
            },
            frame_ttl: Duration::from_secs(u64::from(positive("FRAME_TTL_SECS", 1800)?)),
            sentry_dsn: match opt(&get, "SPEED_SENTRY_DSN") {
                Some(dsn) if dsn.parse::<sentry::types::Dsn>().is_err() => {
                    return Err(ConfigError::Invalid("SPEED_SENTRY_DSN"));
                }
                dsn => dsn,
            },
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn lookup(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |k| m.get(k).cloned()
    }

    fn base(extra: &[(&'static str, &'static str)]) -> Vec<(&'static str, String)> {
        let mut v: Vec<(&'static str, String)> = vec![
            ("SPEED_TOKENS", format!("demo={}", "a".repeat(20))),
            ("SPEED_PUBLIC_BASE_URL", "https://cards.example.com/".into()),
        ];
        v.extend(extra.iter().map(|(k, val)| (*k, (*val).to_owned())));
        v
    }

    fn cfg(pairs: &[(&'static str, String)]) -> Result<Config, ConfigError> {
        let refs: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (*k, v.as_str())).collect();
        Config::from_lookup(lookup(&refs))
    }

    #[test]
    fn needs_tokens_and_storage() {
        assert!(matches!(
            Config::from_lookup(lookup(&[])),
            Err(ConfigError::NoTokens)
        ));
        assert!(matches!(cfg(&base(&[])), Err(ConfigError::NoStorage)));
    }

    #[test]
    fn local_defaults() {
        let c = cfg(&base(&[("SPEED_STORAGE_DIR", "/tmp/speed")])).unwrap();
        assert_eq!(c.listen.port(), 8080);
        assert_eq!(c.render_concurrency, 2);
        assert_eq!(c.frame_concurrency, 2);
        assert_eq!(c.frame_timeout, Duration::from_secs(10));
        assert_eq!(c.frames_per_hour, 600);
        assert_eq!(c.frames_per_day, 500);
        assert!(c.frames_paced);
        assert!(
            !cfg(&base(&[
                ("SPEED_STORAGE_DIR", "/tmp/speed"),
                ("FRAMES_PACED", "false")
            ]))
            .unwrap()
            .frames_paced
        );
        assert!(
            cfg(&base(&[
                ("SPEED_STORAGE_DIR", "/tmp/speed"),
                ("FRAMES_PACED", "1")
            ]))
            .is_err()
        );
        assert_eq!(c.ffmpeg_path, PathBuf::from("/usr/local/bin/ffmpeg"));
        assert_eq!(c.frames_dir, None);
        assert_eq!(c.known_db, None);
        assert_eq!(c.known_index_ttl, Duration::from_secs(30 * 86_400));
        assert_eq!(
            c.emoji_db,
            PathBuf::from("/usr/local/share/speed/emoji.sqlite")
        );
        assert!(
            cfg(&base(&[
                ("SPEED_STORAGE_DIR", "/tmp/speed"),
                ("KNOWN_DB", "known.sqlite")
            ]))
            .is_err()
        );
        assert_eq!(c.frame_ttl, Duration::from_secs(1800));
        let c = cfg(&base(&[
            ("SPEED_STORAGE_DIR", "/tmp/speed"),
            ("FRAMES_DIR", "/data/frames"),
        ]))
        .unwrap();
        assert_eq!(c.frames_dir, Some(PathBuf::from("/data/frames")));
        assert!(
            cfg(&base(&[
                ("SPEED_STORAGE_DIR", "/tmp/speed"),
                ("FRAMES_DIR", "frames")
            ]))
            .is_err()
        );
        assert_eq!(c.public_base_url, "https://cards.example.com");
        assert!(matches!(c.storage, StorageConfig::Local { .. }));
    }

    #[test]
    fn s3_and_redaction() {
        let c = cfg(&base(&[
            ("SPEED_S3_BUCKET", "cards"),
            ("SPEED_S3_ENDPOINT", "https://acct.r2.cloudflarestorage.com"),
            ("SPEED_S3_ACCESS_KEY_ID", "AKIDSECRETISH"),
            ("SPEED_S3_SECRET_ACCESS_KEY", "VERYSECRETVALUE"),
            ("SPEED_SENTRY_DSN", "https://dsnsecret@bugs.example.com/1"),
        ]))
        .unwrap();
        let StorageConfig::S3 { region, .. } = &c.storage else {
            unreachable!("expected S3")
        };
        assert_eq!(region, "auto");
        let shown = format!("{c:?}");
        for secret in [
            "a".repeat(20).as_str(),
            "AKIDSECRETISH",
            "VERYSECRETVALUE",
            "dsnsecret",
        ] {
            assert!(!shown.contains(secret), "{secret} leaked");
        }
    }

    #[test]
    fn s3_needs_credentials() {
        assert!(matches!(
            cfg(&base(&[("SPEED_S3_BUCKET", "cards")])),
            Err(ConfigError::Missing("SPEED_S3_ACCESS_KEY_ID"))
        ));
    }

    #[test]
    fn rejects_bad_values() {
        assert!(
            cfg(&base(&[
                ("SPEED_STORAGE_DIR", "/x"),
                ("RENDER_CONCURRENCY", "0")
            ]))
            .is_err()
        );
        assert!(
            cfg(&base(&[
                ("SPEED_STORAGE_DIR", "/x"),
                ("RENDERS_PER_SEC", "x")
            ]))
            .is_err()
        );
        let mut bad_url = base(&[("SPEED_STORAGE_DIR", "/x")]);
        bad_url[1].1 = "cards.example.com".into();
        assert!(cfg(&bad_url).is_err());
    }
}
