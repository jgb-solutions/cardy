//! Speed: our private service for CPU-heavy work.
//!
//! One tonic server (gRPC, and gRPC-Web so Connect-ES clients on Cloudflare
//! Workers and Bun can call it) with one module per feature. Shared plumbing
//! lives at the top: per-app tokens (`auth`), settings (`config`), rate
//! limits (`limits`), storage (`storage`), the server and its layers
//! (`server`), the internal admin port (`admin`) and what it reports
//! (`health`).
//!
//! Features:
//! - `socialcards`: share images for pages that have no real image.
//! - `streamframes`: a short loop and a still of a live channel, made from
//!   stream segments the caller sends, kept on a local disk.

pub mod admin;
pub mod auth;
pub mod config;
pub mod health;
pub mod limits;
pub mod server;
pub mod socialcards;
pub mod storage;
pub mod streamframes;

/// Generated protobuf and tonic code, one module per feature package.
#[allow(clippy::all, clippy::pedantic, missing_docs)]
pub mod pb {
    pub mod socialcards {
        tonic::include_proto!("speed.socialcards.v1");
    }
    pub mod streamframes {
        tonic::include_proto!("speed.streamframes.v1");
    }
}
