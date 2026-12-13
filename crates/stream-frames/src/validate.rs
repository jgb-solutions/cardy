//! Input checks. Everything here is cheap and runs before any decode.

/// Media bytes decoded per call, all segments together. Real HLS segments of
/// a 640-wide variant are 0.2–1 MB.
pub const MAX_MEDIA_BYTES: usize = 8 * 1024 * 1024;
/// Segments per call: enough for 3 s of 1-second segments, plus one.
pub const MAX_SEGMENTS: usize = 4;
/// Largest fMP4 init section. Real ones are a few KB.
pub const MAX_INIT_BYTES: usize = 256 * 1024;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Invalid {
    #[error("send 1 to 4 non-empty segments")]
    Segments,
    #[error("segments are over 8 MiB in all")]
    TooLarge,
    #[error("init section is over 256 KiB")]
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

/// Checked input: the bytes to feed ffmpeg, init section first.
#[derive(Debug)]
pub struct ValidClip<'a> {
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

/// The segments (and the fMP4 init section, empty when there is none),
/// checked: count, sizes, and one container for all of them.
pub fn check<'a>(segments: &'a [Vec<u8>], init: &'a [u8]) -> Result<ValidClip<'a>, Invalid> {
    if segments.is_empty() || segments.len() > MAX_SEGMENTS || segments.iter().any(Vec::is_empty) {
        return Err(Invalid::Segments);
    }
    if segments.iter().map(Vec::len).sum::<usize>() > MAX_MEDIA_BYTES {
        return Err(Invalid::TooLarge);
    }
    if init.len() > MAX_INIT_BYTES {
        return Err(Invalid::InitTooLarge);
    }
    // Every segment must match one container: a fixed demuxer never guesses.
    let container = if !init.is_empty() || looks_like_mp4(&segments[0]) {
        Container::Mp4
    } else {
        Container::MpegTs
    };
    let fits = match container {
        Container::Mp4 => {
            (init.is_empty() || looks_like_mp4(init)) && segments.iter().all(|s| looks_like_mp4(s))
        }
        Container::MpegTs => segments.iter().all(|s| looks_like_ts(s)),
    };
    if !fits {
        return Err(Invalid::Container);
    }
    Ok(ValidClip {
        container,
        init,
        segments,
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

    #[test]
    fn sizes_and_containers() {
        let two = [ts(3), ts(2)];
        let ok = check(&two, &[]).unwrap();
        assert_eq!(ok.container, Container::MpegTs);
        assert_eq!(ok.parts().map(<[u8]>::len).sum::<usize>(), 188 * 5);
        assert_eq!(check(&[], &[]).unwrap_err(), Invalid::Segments);
        assert_eq!(check(&[ts(1), vec![]], &[]).unwrap_err(), Invalid::Segments);
        assert_eq!(
            check(&(0..5).map(|_| ts(1)).collect::<Vec<_>>(), &[]).unwrap_err(),
            Invalid::Segments
        );
        let half = vec![0x47; MAX_MEDIA_BYTES / 2 + 1];
        assert_eq!(
            check(&[half.clone(), half], &[]).unwrap_err(),
            Invalid::TooLarge
        );
        assert_eq!(
            check(&[ts(1)], &vec![0; MAX_INIT_BYTES + 1]).unwrap_err(),
            Invalid::InitTooLarge
        );
        assert_eq!(
            check(&[b"<html>nope</html>".to_vec()], &[]).unwrap_err(),
            Invalid::Container
        );
        let moof = b"\0\0\0\x10moof\0\0\0\0\0\0\0\0".to_vec();
        let ftyp = b"\0\0\0\x10ftypiso6\0\0\0\0".to_vec();
        assert_eq!(
            check(&[moof.clone(), moof.clone()], &ftyp)
                .unwrap()
                .container,
            Container::Mp4
        );
        assert_eq!(
            check(std::slice::from_ref(&moof), b"garbage!").unwrap_err(),
            Invalid::Container
        );
        // Mixed containers are refused.
        assert_eq!(
            check(&[moof.clone(), ts(2)], &ftyp).unwrap_err(),
            Invalid::Container
        );
        assert_eq!(check(&[ts(2), moof], &[]).unwrap_err(), Invalid::Container);
        // A TS stream with a broken second packet is not TS.
        let mut bad = ts(3);
        bad[188] = 0;
        assert_eq!(check(&[bad], &[]).unwrap_err(), Invalid::Container);
        assert_eq!(Container::Mp4.demuxer(), "mov");
    }
}
