// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! One open audio file or network stream: FFmpeg demuxing and decoding, then swresample to the
//! output format (interleaved f32). FFmpeg is the only decoder (SPEC §4).

use std::ffi::{CStr, CString};
use std::path::Path;
use std::time::Duration;

use ffmpeg::format::Sample;
use ffmpeg::format::sample::Type as SampleType;
use ffmpeg::software::resampling;
use ffmpeg::{ChannelLayout, frame, media};
use ffmpeg_next as ffmpeg;

/// The format everything is converted to: what the output device wants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutFormat {
    pub rate: u32,
    pub channels: u16,
}

/// What the file says about itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrackInfo {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration: Option<Duration>,
    pub codec: String,
    pub rate: u32,
    pub channels: u16,
    /// Internet radio: no length, no place to go to. `title` is then what
    /// is on air (artist included), and changes.
    pub live: bool,
    /// What the station calls itself.
    pub station: Option<String>,
}

/// An entry of FFmpeg's metadata, if there is anything in it. Read by hand:
/// ffmpeg-next takes the text for UTF-8, and stations send what they like.
fn text(metadata: &ffmpeg::DictionaryRef<'_>, key: &str) -> Option<String> {
    let key = CString::new(key).ok()?;
    // SAFETY: the dictionary lives as long as the reference to it; an entry's
    // value is a C string.
    let value = unsafe {
        let e = ffmpeg::ffi::av_dict_get(metadata.as_ptr(), key.as_ptr(), std::ptr::null(), 0);
        if e.is_null() {
            return None;
        }
        CStr::from_ptr((*e).value).to_bytes().to_vec()
    };
    let value = decode_text(value);
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

/// UTF-8, or else the system's own 8-bit encoding.
fn decode_text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| {
        #[cfg(windows)]
        return crate::win32::decode_ansi(e.as_bytes());
        #[cfg(not(windows))]
        String::from_utf8_lossy(e.as_bytes()).into_owned()
    })
}

/// Tags: container first, then the audio stream (Ogg/Opus keep them there).
fn tag(
    input: &ffmpeg::format::context::Input,
    stream: &ffmpeg::Stream<'_>,
    key: &str,
) -> Option<String> {
    text(&input.metadata(), key).or_else(|| text(&stream.metadata(), key))
}

/// What a station plays now. Some send dashes and spaces when they have
/// nothing to say.
fn on_air(input: &ffmpeg::format::context::Input, stream: &ffmpeg::Stream<'_>) -> Option<String> {
    let sent = text(&input.metadata(), "StreamTitle").or_else(|| {
        let title = tag(input, stream, "title")?;
        Some(match tag(input, stream, "artist") {
            Some(a) => format!("{a} - {title}"),
            None => title,
        })
    });
    sent.filter(|t| t.chars().any(char::is_alphanumeric))
}

/// Options for every connection. FFmpeg gives up when the server is silent
/// for `silence`.
fn network_options(silence: Duration) -> ffmpeg::Dictionary<'static> {
    let mut options = ffmpeg::Dictionary::new();
    options.set("rw_timeout", &silence.as_micros().to_string());
    options.set("user_agent", concat!("Lama/", env!("CARGO_PKG_VERSION")));
    options
}

/// The start of what is at a network address, at most `limit` bytes.
pub fn fetch(
    address: &str,
    limit: usize,
    silence: Duration,
    mut interrupt: impl FnMut() -> bool,
) -> Result<Vec<u8>, ffmpeg::Error> {
    use ffmpeg::ffi;
    use std::ffi::{c_int, c_void};

    unsafe extern "C" fn ask<F: FnMut() -> bool>(f: *mut c_void) -> c_int {
        // SAFETY: `f` is the closure below, which outlives the connection.
        c_int::from(unsafe { (*f.cast::<F>())() })
    }
    fn callback<F: FnMut() -> bool>(f: &mut F) -> ffi::AVIOInterruptCB {
        ffi::AVIOInterruptCB {
            callback: Some(ask::<F>),
            opaque: std::ptr::from_mut(f).cast(),
        }
    }

    let url = CString::new(address).map_err(|_| ffmpeg::Error::InvalidData)?;
    let callback = callback(&mut interrupt);
    let mut data = vec![0; limit];
    let mut len = 0;
    // SAFETY: all pointers are valid for the calls; `options` goes back to
    // its owner; the connection is closed before `interrupt` ends.
    unsafe {
        let mut io = std::ptr::null_mut();
        let mut options = network_options(silence).disown();
        let flags = ffi::AVIO_FLAG_READ;
        let opened = ffi::avio_open2(&mut io, url.as_ptr(), flags, &callback, &mut options);
        drop(ffmpeg::Dictionary::own(options));
        if opened < 0 {
            return Err(opened.into());
        }
        let mut error = ffmpeg::Error::Eof;
        while len < limit {
            let room = (limit - len).min(4096) as c_int;
            let n = ffi::avio_read_partial(io, data.as_mut_ptr().add(len), room);
            if n <= 0 {
                if n < 0 {
                    error = n.into();
                }
                break;
            }
            len += n as usize;
        }
        ffi::avio_closep(&mut io);
        // Without a length FFmpeg calls every end an error.
        if len == 0 {
            return Err(error);
        }
    }
    data.truncate(len);
    Ok(data)
}

/// Tags and duration without decoding (fallback for `crate::tags`).
pub fn probe(path: &Path) -> Result<TrackInfo, ffmpeg::Error> {
    let input = ffmpeg::format::input(path)?;
    let stream = input
        .streams()
        .best(media::Type::Audio)
        .ok_or(ffmpeg::Error::StreamNotFound)?;
    let ctx = ffmpeg::codec::context::Context::from_parameters(stream.parameters())?;
    let decoder = ctx.decoder().audio()?;
    let tag = |key: &str| tag(&input, &stream, key);
    Ok(TrackInfo {
        title: tag("title"),
        artist: tag("artist").or_else(|| tag("album_artist")),
        album: tag("album"),
        duration: (input.duration() > 0).then(|| Duration::from_micros(input.duration() as u64)),
        codec: decoder
            .codec()
            .map(|c| c.name().to_owned())
            .unwrap_or_default(),
        rate: decoder.rate(),
        channels: decoder.channels(),
        live: false,
        station: None,
    })
}

pub struct Decoder {
    input: ffmpeg::format::context::Input,
    stream_index: usize,
    /// Stream time base, to turn frame timestamps into time.
    time_base: f64,
    decoder: ffmpeg::decoder::Audio,
    resampler: Option<(resampling::Context, (Sample, ChannelLayout, u32))>,
    out: OutFormat,
    out_layout: ChannelLayout,
    info: TrackInfo,
    /// After a seek: drop audio before this point, for a sample-exact start.
    skip_until: Option<Duration>,
    eof_sent: bool,
    flushed: bool,
    /// Reading ended early with this; reported after the last audio.
    broken: Option<ffmpeg::Error>,
    frame: frame::Audio,
}

const OUT_SAMPLE: Sample = Sample::F32(SampleType::Packed);

impl Decoder {
    pub fn open(path: &Path, out: OutFormat) -> Result<Self, ffmpeg::Error> {
        Self::new(ffmpeg::format::input(path)?, out, false)
    }

    /// Opens a network address. Gives up when the server is silent for
    /// `silence`, or as soon as `interrupt` says so.
    pub fn open_address(
        address: &str,
        out: OutFormat,
        silence: Duration,
        interrupt: impl FnMut() -> bool + Send + 'static,
    ) -> Result<Self, ffmpeg::Error> {
        let mut options = network_options(silence);
        // Titles within the stream.
        options.set("icy", "1");
        let input =
            ffmpeg::format::input_with_interrupt_and_dictionary(address, interrupt, options)?;
        Self::new(input, out, true)
    }

    fn new(
        input: ffmpeg::format::context::Input,
        out: OutFormat,
        network: bool,
    ) -> Result<Self, ffmpeg::Error> {
        let stream = input
            .streams()
            .best(media::Type::Audio)
            .ok_or(ffmpeg::Error::StreamNotFound)?;
        let stream_index = stream.index();
        let time_base = f64::from(stream.time_base());
        let ctx = ffmpeg::codec::context::Context::from_parameters(stream.parameters())?;
        let decoder = ctx.decoder().audio()?;

        let tag = |key: &str| tag(&input, &stream, key);
        let duration =
            (input.duration() > 0).then(|| Duration::from_micros(input.duration() as u64));
        let live = network && duration.is_none();
        let info = TrackInfo {
            title: if live {
                on_air(&input, &stream)
            } else {
                tag("title")
            },
            artist: tag("artist")
                .or_else(|| tag("album_artist"))
                .filter(|_| !live),
            album: tag("album").filter(|_| !live),
            duration,
            codec: decoder
                .codec()
                .map(|c| c.name().to_owned())
                .unwrap_or_default(),
            rate: decoder.rate(),
            channels: decoder.channels(),
            live,
            station: text(&input.metadata(), "icy-name")
                .filter(|n| live && n.chars().any(char::is_alphanumeric)),
        };

        Ok(Self {
            input,
            stream_index,
            time_base,
            decoder,
            resampler: None,
            out,
            out_layout: ChannelLayout::default(i32::from(out.channels)),
            info,
            skip_until: None,
            eof_sent: false,
            flushed: false,
            broken: None,
            frame: frame::Audio::empty(),
        })
    }

    pub fn info(&self) -> &TrackInfo {
        &self.info
    }

    /// Jumps to `pos`. Decoding resumes at the key frame before it and the
    /// audio up to `pos` is dropped, so playback starts exactly there.
    pub fn seek(&mut self, pos: Duration) -> Result<(), ffmpeg::Error> {
        if pos.is_zero() {
            return Ok(());
        }
        let ts = pos.as_micros() as i64;
        self.input.seek(ts, ..ts)?;
        self.decoder.flush();
        self.resampler = None;
        self.skip_until = Some(pos);
        Ok(())
    }

    /// Appends the next piece of audio to `out` (interleaved f32).
    /// Returns `false` once the file is finished, and an error once it has
    /// broken off (a drive pulled out, a connection lost).
    pub fn decode_more(&mut self, out: &mut Vec<f32>) -> Result<bool, ffmpeg::Error> {
        loop {
            // Drain decoded frames first.
            if self.decoder.receive_frame(&mut self.frame).is_ok() {
                self.convert(out)?;
                return Ok(true);
            }
            if self.eof_sent {
                // Decoder drained; flush what swresample still holds.
                if !self.flushed {
                    self.flushed = true;
                    self.flush_resampler(out);
                }
                return self.broken.map_or(Ok(false), Err);
            }
            // Feed one more packet of our stream.
            let mut packet = ffmpeg::Packet::empty();
            match packet.read(&mut self.input) {
                Ok(()) if packet.stream() == self.stream_index => {
                    // A broken packet is skipped, not fatal.
                    let _ = self.decoder.send_packet(&packet);
                    self.refresh_title();
                }
                Ok(()) | Err(ffmpeg::Error::InvalidData) => {}
                Err(e) => {
                    self.broken = (e != ffmpeg::Error::Eof).then_some(e);
                    self.decoder.send_eof()?;
                    self.eof_sent = true;
                }
            }
        }
    }

    /// The title on air comes with the packets.
    fn refresh_title(&mut self) {
        if !self.info.live {
            return;
        }
        if let Some(stream) = self.input.stream(self.stream_index) {
            let title = on_air(&self.input, &stream);
            // Nothing sent does not mean that the song is over.
            if title.is_some() && title != self.info.title {
                self.info.title = title;
            }
        }
    }

    fn convert(&mut self, out: &mut Vec<f32>) -> Result<(), ffmpeg::Error> {
        // "Unspecified order, N channels" (16-bit WAV, AIFF, WMA): swresample
        // would turn it into the default layout and then reject every frame
        // as a format change. Give the frame that layout up front.
        let mut layout = self.frame.channel_layout();
        if layout.bits() == 0 {
            layout = ChannelLayout::default(i32::from(self.frame.channels()));
            self.frame.set_channel_layout(layout);
        }
        // Built from real frames, rebuilt when the input format changes.
        let key = (self.frame.format(), layout, self.frame.rate());
        if self.resampler.as_ref().is_none_or(|(_, k)| *k != key) {
            let r = resampling::Context::get(
                key.0,
                key.1,
                key.2,
                OUT_SAMPLE,
                self.out_layout,
                self.out.rate,
            )?;
            self.resampler = Some((r, key));
        }
        let (resampler, _) = self.resampler.as_mut().expect("just set");
        // Room for upsampling (e.g. 44.1 -> 48 kHz): ffmpeg-next would size
        // the output like the input and keep the rest pending.
        let capacity = (self.frame.samples() as u64 * u64::from(self.out.rate))
            .div_ceil(u64::from(key.2.max(1))) as usize
            + 256;
        let mut resampled = frame::Audio::new(OUT_SAMPLE, capacity, self.out_layout);
        resampler.run(&self.frame, &mut resampled)?;

        let skip = self.frames_to_skip(self.frame.pts(), resampled.samples());
        append(&resampled, skip, self.out.channels, out);
        Ok(())
    }

    /// Output frames at the start of this frame that lie before the seek target.
    fn frames_to_skip(&mut self, pts: Option<i64>, available: usize) -> usize {
        let Some(target) = self.skip_until else {
            return 0;
        };
        let Some(pts) = pts else {
            self.skip_until = None;
            return 0;
        };
        let start = pts as f64 * self.time_base;
        let gap = target.as_secs_f64() - start;
        if gap <= 0.0 {
            self.skip_until = None;
            return 0;
        }
        let frames = (gap * f64::from(self.out.rate)).round() as usize;
        if frames < available {
            self.skip_until = None;
        }
        frames.min(available)
    }

    fn flush_resampler(&mut self, out: &mut Vec<f32>) {
        if let Some((r, _)) = self.resampler.as_mut() {
            loop {
                let mut rest = frame::Audio::new(OUT_SAMPLE, 4096, self.out_layout);
                match r.flush(&mut rest) {
                    Ok(_) if rest.samples() > 0 => append(&rest, 0, self.out.channels, out),
                    _ => break,
                }
            }
        }
    }
}

/// Turns stereo f32 samples of one rate into the output format.
pub struct Converter {
    rate: u32,
    out: OutFormat,
    resampler: Option<resampling::Context>,
}

impl Converter {
    pub fn new(rate: u32, out: OutFormat) -> Self {
        Self {
            rate,
            out,
            resampler: None,
        }
    }

    /// Appends `stereo` to `out`.
    pub fn convert(&mut self, stereo: &[f32], out: &mut Vec<f32>) -> Result<(), ffmpeg::Error> {
        if (self.rate, 2) == (self.out.rate, self.out.channels) {
            out.extend_from_slice(stereo);
            return Ok(());
        }
        if stereo.is_empty() {
            return Ok(());
        }
        let layout = ChannelLayout::default(i32::from(self.out.channels));
        let resampler = match &mut self.resampler {
            Some(r) => r,
            none => none.insert(resampling::Context::get(
                OUT_SAMPLE,
                ChannelLayout::STEREO,
                self.rate,
                OUT_SAMPLE,
                layout,
                self.out.rate,
            )?),
        };
        let frames = stereo.len() / 2;
        let mut input = frame::Audio::new(OUT_SAMPLE, frames, ChannelLayout::STEREO);
        input.set_rate(self.rate);
        for (to, v) in input
            .data_mut(0)
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(stereo)
        {
            *to = v.to_le_bytes();
        }
        let capacity = (frames as u64 * u64::from(self.out.rate)).div_ceil(u64::from(self.rate))
            as usize
            + 256;
        let mut resampled = frame::Audio::new(OUT_SAMPLE, capacity, layout);
        resampler.run(&input, &mut resampled)?;
        append(&resampled, 0, self.out.channels, out);
        Ok(())
    }
}

/// Appends interleaved f32 samples of `frame`, minus `skip` leading frames.
fn append(frame: &frame::Audio, skip: usize, channels: u16, out: &mut Vec<f32>) {
    let ch = usize::from(channels);
    let n = frame.samples() * ch;
    let bytes = &frame.data(0)[skip * ch * 4..n * 4];
    out.extend(
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b)),
    );
}
