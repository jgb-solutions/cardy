//! Request checks. Everything here is cheap and runs before any disk read or
//! decode.

use crate::pb::streamframes::{ExtractClipRequest, Variant};

/// Media bytes Speed decodes per call, all segments together. Real HLS
/// segments of a 640-wide variant are 0.2–1 MB.
pub const MAX_MEDIA_BYTES: usize = 8 * 1024 * 1024;
/// Segments per call: enough for 3 s of 1-second segments, plus one.
pub const MAX_SEGMENTS: usize = 4;
/// Largest fMP4 init section. Real ones are a few KB.
pub const MAX_INIT_BYTES: usize = 256 * 1024;
const MAX_CHANNEL_ID: usize = 64;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Invalid {
    #[error("channel_id must be 1-64 characters of [a-z0-9._-]")]
    ChannelId,
    #[error("variant must be LOOP or STILL")]
    Variant,
    #[error("send 1 to 4 non-empty segments")]
    Segments,
    #[error("segments are over 8 MiB in all")]
    TooLarge,
    #[error("init_segment is over 256 KiB")]
    InitTooLarge,
    #[error("segments are neither MPEG-TS nor MP4")]
    Container,
}

/// How the segments are packaged; picks ffmpeg's demuxer (never probed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Container {
    MpegTs,
    Mp4,
}

impl Container {
    /// ffmpeg's `-f` value.
    pub fn demuxer(self) -> &'static str {
        match self {
            Self::MpegTs => "mpegts",
            Self::Mp4 => "mov",
        }
    }
}

/// A checked extract request: the bytes to feed ffmpeg, init section first.
#[derive(Debug)]
pub struct ValidClip<'a> {
    pub channel_id: &'a str,
    pub container: Container,
    pub init: &'a [u8],
    pub segments: &'a [Vec<u8>],
}

impl ValidClip<'_> {
    /// The stream ffmpeg reads, in order: init section, then the segments.
    pub fn parts(&self) -> impl Iterator<Item = &[u8]> {
        std::iter::once(self.init).chain(self.segments.iter().map(Vec::as_slice))
    }
}

pub fn channel_id(id: &str) -> Result<&str, Invalid> {
    let ok = (1..=MAX_CHANNEL_ID).contains(&id.len())
        && id.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        });
    if ok { Ok(id) } else { Err(Invalid::ChannelId) }
}

pub fn variant(v: i32) -> Result<Variant, Invalid> {
    match Variant::try_from(v) {
        Ok(v @ (Variant::Loop | Variant::Still)) => Ok(v),
        _ => Err(Invalid::Variant),
    }
}

/// MPEG-TS packets start with the 0x47 sync byte every 188 bytes. A segment
/// may also start with a 4-byte timecode (M2TS, 192-byte packets): ffmpeg's
/// mpegts demuxer reads both.
fn looks_like_ts(b: &[u8]) -> bool {
    let sync = |stride: usize, at: usize| {
        (0..3)
            .map(|i| at + i * stride)
            .take_while(|&i| i < b.len())
            .all(|i| b[i] == 0x47)
    };
    b.first() == Some(&0x47) && sync(188, 0) || b.get(4) == Some(&0x47) && sync(192, 4)
}

/// An ISO BMFF box header: 4-byte size then a known type.
fn looks_like_mp4(b: &[u8]) -> bool {
    matches!(
        b.get(4..8),
        Some(b"ftyp" | b"styp" | b"moof" | b"moov" | b"sidx" | b"emsg" | b"prft")
    )
}

pub fn extract(req: &ExtractClipRequest) -> Result<ValidClip<'_>, Invalid> {
    let channel_id = channel_id(&req.channel_id)?;
    let segs = &req.segments;
    if segs.is_empty() || segs.len() > MAX_SEGMENTS || segs.iter().any(Vec::is_empty) {
        return Err(Invalid::Segments);
    }
    if segs.iter().map(Vec::len).sum::<usize>() > MAX_MEDIA_BYTES {
        return Err(Invalid::TooLarge);
    }
    if req.init_segment.len() > MAX_INIT_BYTES {
        return Err(Invalid::InitTooLarge);
    }
    // Every segment must match one container: a fixed demuxer never guesses.
    let container = if !req.init_segment.is_empty() || looks_like_mp4(&segs[0]) {
        Container::Mp4
    } else {
        Container::MpegTs
    };
    let fits = match container {
        Container::Mp4 => {
            (req.init_segment.is_empty() || looks_like_mp4(&req.init_segment))
                && segs.iter().all(|s| looks_like_mp4(s))
        }
        Container::MpegTs => segs.iter().all(|s| looks_like_ts(s)),
    };
    if !fits {
        return Err(Invalid::Container);
    }
    Ok(ValidClip {
        channel_id,
        container,
        init: &req.init_segment,
        segments: segs,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn ts(n: usize) -> Vec<u8> {
        let mut v = vec![0u8; 188 * n];
        for p in 0..n {
            v[p * 188] = 0x47;
        }
        v
    }

    fn req(id: &str, segments: Vec<Vec<u8>>, init: Vec<u8>) -> ExtractClipRequest {
        ExtractClipRequest {
            channel_id: id.into(),
            segments,
            init_segment: init,
        }
    }

    #[test]
    fn channel_ids_and_variants() {
        for ok in ["a", "tf1", "bbc-one.hd", "x_y", &"a".repeat(64)] {
            assert!(channel_id(ok).is_ok(), "{ok}");
        }
        for bad in ["", "A", "a/b", "a b", "../x", "é", &"a".repeat(65)] {
            assert!(channel_id(bad).is_err(), "{bad}");
        }
        assert_eq!(variant(1).unwrap(), Variant::Loop);
        assert_eq!(variant(2).unwrap(), Variant::Still);
        assert_eq!(variant(0).unwrap_err(), Invalid::Variant);
        assert_eq!(variant(9).unwrap_err(), Invalid::Variant);
    }

    #[test]
    fn sizes_and_containers() {
        let two = req("c", vec![ts(3), ts(2)], vec![]);
        let ok = extract(&two).unwrap();
        assert_eq!(ok.container, Container::MpegTs);
        assert_eq!(ok.parts().map(<[u8]>::len).sum::<usize>(), 188 * 5);
        assert_eq!(
            extract(&req("C", vec![ts(3)], vec![])).unwrap_err(),
            Invalid::ChannelId
        );
        assert_eq!(
            extract(&req("c", vec![], vec![])).unwrap_err(),
            Invalid::Segments
        );
        assert_eq!(
            extract(&req("c", vec![ts(1), vec![]], vec![])).unwrap_err(),
            Invalid::Segments
        );
        assert_eq!(
            extract(&req("c", vec![ts(1); 5], vec![])).unwrap_err(),
            Invalid::Segments
        );
        let half = vec![0x47; MAX_MEDIA_BYTES / 2 + 1];
        assert_eq!(
            extract(&req("c", vec![half.clone(), half], vec![])).unwrap_err(),
            Invalid::TooLarge
        );
        assert_eq!(
            extract(&req("c", vec![ts(1)], vec![0; MAX_INIT_BYTES + 1])).unwrap_err(),
            Invalid::InitTooLarge
        );
        assert_eq!(
            extract(&req("c", vec![b"<html>nope</html>".to_vec()], vec![])).unwrap_err(),
            Invalid::Container
        );
        let moof = b"\0\0\0\x10moof\0\0\0\0\0\0\0\0".to_vec();
        let ftyp = b"\0\0\0\x10ftypiso6\0\0\0\0".to_vec();
        let fmp4 = req("c", vec![moof.clone(), moof.clone()], ftyp.clone());
        assert_eq!(extract(&fmp4).unwrap().container, Container::Mp4);
        assert_eq!(
            extract(&req("c", vec![moof.clone()], b"garbage!".to_vec())).unwrap_err(),
            Invalid::Container
        );
        // Mixed containers are refused.
        assert_eq!(
            extract(&req("c", vec![moof.clone(), ts(2)], ftyp)).unwrap_err(),
            Invalid::Container
        );
        assert_eq!(
            extract(&req("c", vec![ts(2), moof], vec![])).unwrap_err(),
            Invalid::Container
        );
        // A TS stream with a broken second packet is not TS.
        let mut bad = ts(3);
        bad[188] = 0;
        assert_eq!(
            extract(&req("c", vec![bad], vec![])).unwrap_err(),
            Invalid::Container
        );
    }
}
