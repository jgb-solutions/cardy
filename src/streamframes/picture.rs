//! Turning decoded frames into the loop (animated WebP) and the still.

use super::grab::Frame;

/// A frame darker than this (mean luma, 0–255) is treated as black.
const MIN_MEAN_LUMA: f64 = 20.0;
/// A frame whose luma varies less than this (standard deviation) is a single
/// colour: a slate, a fade or a blank test card.
const MIN_LUMA_SPREAD: f64 = 10.0;
/// Pixels sampled per row and column when measuring a frame.
const SAMPLES: u32 = 64;
/// WebP quality (0–100) of the still: a 640x360 frame is 15–40 KB.
const STILL_QUALITY: f32 = 70.0;
/// WebP quality of each loop frame: lower than the still, since frames are on
/// screen for 100 ms and the loop is the bigger file.
const LOOP_QUALITY: f32 = 45.0;

/// Mean and standard deviation of luma (BT.601) on a sparse grid.
pub fn luma_stats(f: &Frame) -> (f64, f64) {
    let (w, h) = (f.width, f.height);
    let (sx, sy) = (w.min(SAMPLES), h.min(SAMPLES));
    let (mut sum, mut sq, mut n) = (0.0_f64, 0.0_f64, 0.0_f64);
    for j in 0..sy {
        let y = (j * h / sy) as usize;
        for i in 0..sx {
            let x = (i * w / sx) as usize;
            let p = (y * w as usize + x) * 3;
            let Some(&[r, g, b]) = f.rgb.get(p..p + 3) else {
                continue;
            };
            let l = 0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b);
            sum += l;
            sq += l * l;
            n += 1.0;
        }
    }
    if n == 0.0 {
        return (0.0, 0.0);
    }
    let mean = sum / n;
    (mean, (sq / n - mean * mean).max(0.0).sqrt())
}

pub fn usable(f: &Frame) -> bool {
    let (mean, spread) = luma_stats(f);
    mean >= MIN_MEAN_LUMA && spread >= MIN_LUMA_SPREAD
}

#[derive(Debug, thiserror::Error)]
#[error("WebP encoding failed: {0}")]
pub struct EncodeError(&'static str);

fn dims(f: &Frame) -> Result<(i32, i32), EncodeError> {
    let w = i32::try_from(f.width).map_err(|_| EncodeError("size"))?;
    let h = i32::try_from(f.height).map_err(|_| EncodeError("size"))?;
    if w == 0 || h == 0 || f.rgb.len() != f.width as usize * f.height as usize * 3 {
        return Err(EncodeError("size"));
    }
    Ok((w, h))
}

/// Lossy WebP still at [`STILL_QUALITY`].
pub fn still(f: &Frame) -> Result<Vec<u8>, EncodeError> {
    let (w, h) = dims(f)?;
    let mut out: *mut u8 = std::ptr::null_mut();
    // SAFETY: `rgb` holds exactly width*height*3 bytes (checked in `dims`)
    // and outlives the call; libwebp allocates `out`, which is copied then
    // freed with WebPFree exactly once.
    unsafe {
        let len = libwebp_sys::WebPEncodeRGB(f.rgb.as_ptr(), w, h, w * 3, STILL_QUALITY, &mut out);
        if out.is_null() {
            return Err(EncodeError("still"));
        }
        let bytes = (len > 0).then(|| std::slice::from_raw_parts(out, len).to_vec());
        libwebp_sys::WebPFree(out.cast());
        bytes.ok_or(EncodeError("still"))
    }
}

/// Frees the encoder on every path.
struct Encoder(*mut libwebp_sys::WebPAnimEncoder);

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: created by WebPAnimEncoderNewInternal, deleted once here.
        unsafe { libwebp_sys::WebPAnimEncoderDelete(self.0) }
    }
}

/// Frees a picture's pixels on every path.
struct Picture(libwebp_sys::WebPPicture);

impl Drop for Picture {
    fn drop(&mut self) {
        // SAFETY: initialised by WebPPictureInit; Free is safe on an empty picture.
        unsafe { libwebp_sys::WebPPictureFree(&mut self.0) }
    }
}

/// An animated WebP that loops forever, `frame_ms` per frame, at
/// [`LOOP_QUALITY`]. Every frame must have the first frame's size; the loop
/// stops at the first one that does not (a mid-stream resolution change).
pub fn animation(frames: &[Frame], frame_ms: u32) -> Result<Vec<u8>, EncodeError> {
    use libwebp_sys as w;
    let first = frames.first().ok_or(EncodeError("no frames"))?;
    let (cw, ch) = dims(first)?;
    let step = i32::try_from(frame_ms).map_err(|_| EncodeError("timing"))?;
    let config = w::WebPConfig::new_with_preset(w::WebPPreset::WEBP_PRESET_DEFAULT, LOOP_QUALITY)
        .map_err(|()| EncodeError("config"))?;
    // SAFETY: every pointer passed to libwebp is valid for the call: the
    // options and config live on this stack frame, each picture is
    // initialised by WebPPictureInit before use and freed by its guard, the
    // RGB buffer holds width*height*3 bytes (checked in `dims`), and the
    // assembled data is copied then released with WebPDataClear once.
    unsafe {
        if w::WebPValidateConfig(&config) == 0 {
            return Err(EncodeError("config"));
        }
        let mut opts = std::mem::MaybeUninit::<w::WebPAnimEncoderOptions>::zeroed();
        if w::WebPAnimEncoderOptionsInitInternal(opts.as_mut_ptr(), w::WEBP_MUX_ABI_VERSION as i32)
            == 0
        {
            return Err(EncodeError("options"));
        }
        let mut opts = opts.assume_init();
        opts.anim_params.loop_count = 0; // forever
        let enc = Encoder(w::WebPAnimEncoderNewInternal(
            cw,
            ch,
            &opts,
            w::WEBP_MUX_ABI_VERSION as i32,
        ));
        if enc.0.is_null() {
            return Err(EncodeError("encoder"));
        }
        let mut t = 0i32;
        for f in frames
            .iter()
            .take_while(|f| (f.width, f.height) == (first.width, first.height))
        {
            let (fw, fh) = dims(f)?;
            let mut pic = Picture(w::WebPPicture::new().map_err(|()| EncodeError("picture"))?);
            pic.0.use_argb = 1;
            pic.0.width = fw;
            pic.0.height = fh;
            if w::WebPPictureImportRGB(&mut pic.0, f.rgb.as_ptr(), fw * 3) == 0 {
                return Err(EncodeError("import"));
            }
            if w::WebPAnimEncoderAdd(enc.0, &mut pic.0, t, &config) == 0 {
                return Err(EncodeError("add"));
            }
            t = t.saturating_add(step);
        }
        // A last, empty frame sets the final frame's duration.
        if w::WebPAnimEncoderAdd(enc.0, std::ptr::null_mut(), t, std::ptr::null()) == 0 {
            return Err(EncodeError("add"));
        }
        let mut data = w::WebPData::default();
        if w::WebPAnimEncoderAssemble(enc.0, &mut data) == 0 || data.bytes.is_null() {
            return Err(EncodeError("assemble"));
        }
        let bytes = std::slice::from_raw_parts(data.bytes, data.size).to_vec();
        w::WebPDataClear(&mut data);
        Ok(bytes)
    }
}

/// The loop, the still and their size.
pub struct Clip {
    pub animation: Vec<u8>,
    pub still: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// `None` when no frame is usable (black or a single colour throughout).
/// Both start at the first usable frame (a segment often opens on black); the
/// loop keeps every frame from there.
pub fn encode_clip(frames: &[Frame], frame_ms: u32) -> Result<Option<Clip>, EncodeError> {
    let Some(start) = frames.iter().position(usable) else {
        return Ok(None);
    };
    let poster = &frames[start];
    Ok(Some(Clip {
        animation: animation(&frames[start..], frame_ms)?,
        still: still(poster)?,
        width: poster.width,
        height: poster.height,
    }))
}

/// The canvas size of a WebP file, read from its header (`VP8X`, `VP8L` or
/// `VP8 ` chunk); `None` when it isn't one.
pub fn webp_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.get(0..4)? != b"RIFF" || b.get(8..12)? != b"WEBP" {
        return None;
    }
    let u24 = |i: usize| -> Option<u32> {
        let p = b.get(i..i + 3)?;
        Some(u32::from(p[0]) | u32::from(p[1]) << 8 | u32::from(p[2]) << 16)
    };
    let u16le = |i: usize| -> Option<u32> {
        let p = b.get(i..i + 2)?;
        Some(u32::from(u16::from_le_bytes([p[0], p[1]])))
    };
    match b.get(12..16)? {
        b"VP8X" => Some((u24(24)? + 1, u24(27)? + 1)),
        b"VP8L" => {
            if *b.get(20)? != 0x2f {
                return None;
            }
            let p = b.get(21..25)?;
            let bits = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
            Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
        }
        b"VP8 " => {
            if b.get(23..26)? != [0x9d, 0x01, 0x2a] {
                return None;
            }
            Some((u16le(26)? & 0x3fff, u16le(28)? & 0x3fff))
        }
        _ => None,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn webp_size_reads_the_header() {
        let clip = encode_clip(&[stripes(64, 36, 0), stripes(64, 36, 4)], 100)
            .unwrap()
            .unwrap();
        assert_eq!(webp_size(&clip.animation), Some((64, 36)));
        assert_eq!(webp_size(&clip.still), Some((64, 36)));
        assert_eq!(webp_size(b"RIFF\0\0\0\0WEBPVP8X"), None);
        assert_eq!(webp_size(b"not a webp at all"), None);
        assert_eq!(webp_size(&[]), None);
    }

    fn solid(w: u32, h: u32, v: u8) -> Frame {
        Frame {
            width: w,
            height: h,
            rgb: vec![v; (w * h * 3) as usize].into(),
        }
    }

    /// Vertical stripes, moved `shift` pixels to the right.
    fn stripes(w: u32, h: u32, shift: u32) -> Frame {
        let mut rgb = Vec::new();
        for _y in 0..h {
            for x in 0..w {
                let v = if ((x + shift) / 8).is_multiple_of(2) {
                    230
                } else {
                    40
                };
                rgb.extend([v, v / 2, 255 - v]);
            }
        }
        Frame {
            width: w,
            height: h,
            rgb: rgb.into(),
        }
    }

    #[test]
    fn black_and_flat_frames_are_skipped() {
        assert!(!usable(&solid(64, 36, 0)));
        assert!(!usable(&solid(64, 36, 8)));
        // Bright but a single colour (a slate or blank card).
        assert!(!usable(&solid(64, 36, 180)));
        assert!(usable(&stripes(64, 36, 0)));
        assert!(
            encode_clip(&[solid(8, 8, 0), solid(8, 8, 255)], 100)
                .unwrap()
                .is_none()
        );
        assert!(encode_clip(&[], 100).unwrap().is_none());
    }

    /// Frame count, canvas and loop count of an animated WebP, read back with
    /// libwebp's own decoder.
    pub fn anim_info(data: &[u8]) -> (u32, u32, u32, u32) {
        use libwebp_sys as w;
        // SAFETY: test-only; `data` outlives the decoder, deleted once.
        unsafe {
            let d = w::WebPData {
                bytes: data.as_ptr(),
                size: data.len(),
            };
            let dec = w::WebPAnimDecoderNew(&d, std::ptr::null());
            assert!(!dec.is_null());
            let mut info = w::WebPAnimInfo::default();
            assert_ne!(w::WebPAnimDecoderGetInfo(dec, &mut info), 0);
            w::WebPAnimDecoderDelete(dec);
            (
                info.frame_count,
                info.canvas_width,
                info.canvas_height,
                info.loop_count,
            )
        }
    }

    #[test]
    fn encodes_loop_and_still() {
        let mut frames: Vec<Frame> = (0..30).map(|i| stripes(640, 360, i * 4)).collect();
        frames.insert(0, solid(640, 360, 0)); // a black first frame
        let clip = encode_clip(&frames, 100).unwrap().unwrap();
        assert_eq!(&clip.still[..4], b"RIFF");
        assert_eq!(&clip.still[8..12], b"WEBP");
        assert_eq!(&clip.animation[8..12], b"WEBP");
        assert_eq!((clip.width, clip.height), (640, 360));
        let (n, w, h, loops) = anim_info(&clip.animation);
        // The black opening frame is left out of both.
        assert_eq!((n, w, h, loops), (30, 640, 360, 0));
        // A size change ends the loop there.
        frames.push(stripes(320, 180, 0));
        frames.push(stripes(640, 360, 0));
        assert_eq!(anim_info(&animation(&frames[1..], 100).unwrap()).0, 30);
        assert!(
            still(&Frame {
                width: 2,
                height: 2,
                rgb: vec![0; 3].into()
            })
            .is_err()
        );
        assert!(animation(&[], 100).is_err());
    }
}
