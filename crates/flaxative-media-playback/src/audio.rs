//! Audio: the decoder, `swresample` to 48 kHz stereo `i16` (`flaxative-audio`'s format), and an
//! `atempo` filter for playback rates other than 1 (pitch kept, as the browser does).

use std::ffi::CString;
use std::ptr;
use std::time::Duration;

use rsmpeg::avcodec::{AVCodec, AVCodecContext, AVCodecParameters, AVPacket};
use rsmpeg::avutil::AVFrame;
use rsmpeg::error::RsmpegError;
use rsmpeg::ffi;

use crate::demux::codec_name;
use crate::error::{PlaybackError, av_error};

/// The output sample rate.
pub(crate) const RATE: u32 = 48_000;
/// Interleaved values per second of output.
pub(crate) const VALUES_PER_SECOND: u64 = RATE as u64 * 2;
/// Consecutive undecodable packets before playback fails.
const MAX_DECODE_ERRORS: u32 = 30;

/// The duration of `values` interleaved stereo values.
pub(crate) fn duration_of(values: usize) -> Duration {
    Duration::from_micros(values as u64 * 1_000_000 / VALUES_PER_SECOND)
}

/// The interleaved stereo values in `d`, rounded down to whole frames. Saturates: `d` can be
/// the distance to a seek target in a file that claims an absurd duration.
pub(crate) fn values_in(d: Duration) -> usize {
    // In u128 the product cannot overflow: `Duration::MAX` is under 2^65 microseconds.
    let values = d.as_micros() * u128::from(VALUES_PER_SECOND) / 1_000_000;
    usize::try_from(values).unwrap_or(usize::MAX) & !1
}

fn stereo() -> ffi::AVChannelLayout {
    // SAFETY: a zeroed layout is the documented "unset" state that the call fills.
    let mut layout: ffi::AVChannelLayout = unsafe { std::mem::zeroed() };
    unsafe { ffi::av_channel_layout_default(&mut layout, 2) };
    layout
}

/// `swresample` from one input format to 48 kHz stereo `i16`.
struct Resampler {
    swr: *mut ffi::SwrContext,
    /// Sample format, rate and channel count of the input it was made for.
    input: (i32, i32, i32),
}

impl Drop for Resampler {
    fn drop(&mut self) {
        // SAFETY: owned context, freed once.
        unsafe { ffi::swr_free(&mut self.swr) };
    }
}

impl Resampler {
    fn new(frame: &ffi::AVFrame) -> Option<Self> {
        // SAFETY: a zeroed layout is the documented "unset" state.
        let mut layout: ffi::AVChannelLayout = unsafe { std::mem::zeroed() };
        // SAFETY: copying a valid layout into a zeroed one; unspecified layouts get the default
        // for their channel count.
        unsafe {
            if frame.ch_layout.order == ffi::AV_CHANNEL_ORDER_UNSPEC
                || frame.ch_layout.nb_channels == 0
            {
                ffi::av_channel_layout_default(&mut layout, frame.ch_layout.nb_channels.max(1));
            } else if ffi::av_channel_layout_copy(&mut layout, &frame.ch_layout) < 0 {
                return None;
            }
        }
        let out = stereo();
        let mut swr = ptr::null_mut();
        // SAFETY: valid layouts; `swr` receives a new context or stays null.
        let ret = unsafe {
            ffi::swr_alloc_set_opts2(
                &mut swr,
                &out,
                ffi::AV_SAMPLE_FMT_S16,
                RATE as i32,
                &layout,
                frame.format,
                frame.sample_rate,
                0,
                ptr::null_mut(),
            )
        };
        // SAFETY: both layouts were initialised above.
        unsafe { ffi::av_channel_layout_uninit(&mut layout) };
        if ret < 0 || swr.is_null() {
            return None;
        }
        let resampler = Resampler {
            swr,
            input: (frame.format, frame.sample_rate, frame.ch_layout.nb_channels),
        };
        // SAFETY: a configured context.
        (unsafe { ffi::swr_init(resampler.swr) } >= 0).then_some(resampler)
    }

    fn matches(&self, frame: &ffi::AVFrame) -> bool {
        self.input == (frame.format, frame.sample_rate, frame.ch_layout.nb_channels)
    }

    /// Converts `frame` (or drains at the end, with `None`), appending to `out`.
    fn convert(&mut self, frame: Option<&ffi::AVFrame>, out: &mut Vec<i16>) {
        let in_samples = frame.map_or(0, |f| f.nb_samples);
        // SAFETY: valid context.
        let room = unsafe { ffi::swr_get_out_samples(self.swr, in_samples) };
        if room <= 0 {
            return;
        }
        let start = out.len();
        out.resize(start + room as usize * 2, 0);
        let dst = out[start..].as_mut_ptr() as *mut u8;
        let (src, n) = match frame {
            Some(f) => (f.extended_data as *const *const u8, f.nb_samples),
            None => (ptr::null(), 0),
        };
        // SAFETY: `dst` has room for `room` stereo samples; `src` holds `n` input samples.
        let got = unsafe { ffi::swr_convert(self.swr, &dst, room, src, n) };
        out.truncate(start + got.max(0) as usize * 2);
    }
}

/// `abuffer → atempo → aformat → abuffersink` on 48 kHz stereo `i16`.
struct Tempo {
    graph: *mut ffi::AVFilterGraph,
    src: *mut ffi::AVFilterContext,
    sink: *mut ffi::AVFilterContext,
    pts: i64,
}

impl Drop for Tempo {
    fn drop(&mut self) {
        // SAFETY: owned graph, freed once (it frees its filters).
        unsafe { ffi::avfilter_graph_free(&mut self.graph) };
    }
}

impl Tempo {
    fn new(rate: f32) -> Option<Self> {
        // SAFETY: graph construction with FFmpeg's own filters; every failure frees the graph.
        unsafe {
            let graph = ffi::avfilter_graph_alloc();
            if graph.is_null() {
                return None;
            }
            let mut tempo = Tempo {
                graph,
                src: ptr::null_mut(),
                sink: ptr::null_mut(),
                pts: 0,
            };
            let create = |name: &std::ffi::CStr, label: &std::ffi::CStr, args: Option<&str>| {
                let filter = ffi::avfilter_get_by_name(name.as_ptr());
                if filter.is_null() {
                    return None;
                }
                let args = args.map(|a| CString::new(a).ok()).unwrap_or(None);
                let mut ctx = ptr::null_mut();
                let ret = ffi::avfilter_graph_create_filter(
                    &mut ctx,
                    filter,
                    label.as_ptr(),
                    args.as_ref().map_or(ptr::null(), |a| a.as_ptr()),
                    ptr::null_mut(),
                    graph,
                );
                (ret >= 0).then_some(ctx)
            };
            tempo.src = create(
                c"abuffer",
                c"in",
                Some(&format!(
                    "sample_rate={RATE}:sample_fmt=s16:channel_layout=stereo:time_base=1/{RATE}"
                )),
            )?;
            let atempo = create(c"atempo", c"tempo", Some(&format!("tempo={rate}")))?;
            // `process` reads the sink's frames as interleaved stereo `i16`: pin that format
            // rather than rely on what `atempo` negotiates (it also takes planar formats).
            let format = create(
                c"aformat",
                c"format",
                Some(&format!(
                    "sample_fmts=s16:channel_layouts=stereo:sample_rates={RATE}"
                )),
            )?;
            tempo.sink = create(c"abuffersink", c"out", None)?;
            if ffi::avfilter_link(tempo.src, 0, atempo, 0) < 0
                || ffi::avfilter_link(atempo, 0, format, 0) < 0
                || ffi::avfilter_link(format, 0, tempo.sink, 0) < 0
                || ffi::avfilter_graph_config(graph, ptr::null_mut()) < 0
            {
                return None;
            }
            Some(tempo)
        }
    }

    /// Runs `input` (interleaved values; `None` drains) through the filter into `out`.
    fn process(&mut self, input: Option<&[i16]>, out: &mut Vec<i16>) {
        // SAFETY: frames are allocated for the graph's input format and released by `AVFrame`.
        unsafe {
            match input {
                Some(values) if values.len() >= 2 => {
                    let samples = values.len() / 2;
                    let mut frame = AVFrame::new();
                    let f = frame.as_mut_ptr();
                    (*f).format = ffi::AV_SAMPLE_FMT_S16;
                    (*f).sample_rate = RATE as i32;
                    (*f).nb_samples = samples as i32;
                    (*f).ch_layout = stereo();
                    (*f).pts = self.pts;
                    self.pts += samples as i64;
                    if frame.get_buffer(0).is_err() {
                        return;
                    }
                    ptr::copy_nonoverlapping(
                        values.as_ptr(),
                        (*frame.as_mut_ptr()).data[0] as *mut i16,
                        samples * 2,
                    );
                    if ffi::av_buffersrc_add_frame(self.src, frame.as_mut_ptr()) < 0 {
                        return;
                    }
                }
                Some(_) => return,
                None => {
                    ffi::av_buffersrc_add_frame(self.src, ptr::null_mut());
                }
            }
            loop {
                let mut frame = AVFrame::new();
                if ffi::av_buffersink_get_frame(self.sink, frame.as_mut_ptr()) < 0 {
                    return;
                }
                // `aformat` guarantees it; a frame in any other layout is skipped, never read.
                if frame.format != ffi::AV_SAMPLE_FMT_S16
                    || frame.ch_layout.nb_channels != 2
                    || frame.data[0].is_null()
                {
                    continue;
                }
                let n = frame.nb_samples.max(0) as usize * 2;
                let data = std::slice::from_raw_parts(frame.data[0] as *const i16, n);
                out.extend_from_slice(data);
            }
        }
    }
}

/// Decodes one audio stream into 48 kHz stereo `i16` at the playback rate.
pub(crate) struct AudioPipeline {
    ctx: AVCodecContext,
    resampler: Option<Resampler>,
    tempo: Option<Tempo>,
    rate: f32,
    errors: u32,
}

impl AudioPipeline {
    pub(crate) fn open(params: &AVCodecParameters, rate: f32) -> Result<Self, PlaybackError> {
        let name = codec_name(params.codec_id);
        let codec = AVCodec::find_decoder(params.codec_id)
            .ok_or_else(|| PlaybackError::Unsupported(format!("no decoder for {name}")))?;
        let mut ctx = AVCodecContext::new(&codec);
        ctx.apply_codecpar(params)
            .map_err(|e| PlaybackError::Unsupported(format!("{name}: {e}")))?;
        ctx.open(None)
            .map_err(|e| PlaybackError::Unsupported(format!("{name}: {e}")))?;
        let mut pipeline = AudioPipeline {
            ctx,
            resampler: None,
            tempo: None,
            rate: 1.0,
            errors: 0,
        };
        pipeline.set_rate(rate);
        Ok(pipeline)
    }

    /// Changes the rate for what is decoded from now on.
    pub(crate) fn set_rate(&mut self, rate: f32) {
        self.rate = rate;
        self.tempo = if (rate - 1.0).abs() < f32::EPSILON {
            None
        } else {
            let tempo = Tempo::new(rate);
            if tempo.is_none() {
                tracing::warn!(rate, "no atempo filter; playing audio at normal speed");
            }
            tempo
        };
    }

    /// Forgets everything buffered (a seek).
    pub(crate) fn reset(&mut self) {
        self.ctx.flush_buffers();
        self.resampler = None;
        let rate = self.rate;
        self.set_rate(rate);
    }

    fn failed(&mut self, code: i32) -> Result<(), PlaybackError> {
        self.errors += 1;
        if self.errors > MAX_DECODE_ERRORS {
            return Err(PlaybackError::Decode(av_error(code)));
        }
        tracing::debug!(error = %av_error(code), "skipping an undecodable audio packet");
        Ok(())
    }

    /// Decodes `packet` (`None` drains at the end) and appends the output to `out`.
    /// `media_time` turns a frame's timestamp into media time; with `trim`, output before that
    /// media time is dropped (the exact seek target).
    pub(crate) fn decode(
        &mut self,
        packet: Option<&AVPacket>,
        media_time: &dyn Fn(i64) -> Option<Duration>,
        trim: &mut Option<Duration>,
        out: &mut Vec<i16>,
    ) -> Result<(), PlaybackError> {
        match self.ctx.send_packet(packet) {
            Ok(()) | Err(RsmpegError::DecoderFlushedError) => {}
            Err(RsmpegError::DecoderFullError) => {
                // Output is waiting: take it, then the packet goes in.
                self.receive(packet, media_time, trim, out)?;
                if let Err(e) = self.ctx.send_packet(packet) {
                    self.failed(e.raw_error().unwrap_or(ffi::AVERROR_INVALIDDATA))?;
                }
            }
            Err(e) => self.failed(e.raw_error().unwrap_or(ffi::AVERROR_INVALIDDATA))?,
        }
        self.receive(packet, media_time, trim, out)
    }

    /// Takes every frame the decoder has; `packet` is `None` only when draining at the end.
    fn receive(
        &mut self,
        packet: Option<&AVPacket>,
        media_time: &dyn Fn(i64) -> Option<Duration>,
        trim: &mut Option<Duration>,
        out: &mut Vec<i16>,
    ) -> Result<(), PlaybackError> {
        loop {
            match self.ctx.receive_frame() {
                Ok(frame) => {
                    self.errors = 0;
                    self.convert(&frame, media_time, trim, out);
                }
                Err(RsmpegError::DecoderDrainError) => return Ok(()),
                Err(RsmpegError::DecoderFlushedError) => {
                    if packet.is_none() {
                        self.drain(out);
                        self.ctx.flush_buffers();
                    }
                    return Ok(());
                }
                Err(e) => return self.failed(e.raw_error().unwrap_or(ffi::AVERROR_INVALIDDATA)),
            }
        }
    }

    fn convert(
        &mut self,
        frame: &AVFrame,
        media_time: &dyn Fn(i64) -> Option<Duration>,
        trim: &mut Option<Duration>,
        out: &mut Vec<i16>,
    ) {
        let f: &ffi::AVFrame = frame;
        if f.nb_samples <= 0 || f.sample_rate <= 0 {
            return;
        }
        if !self.resampler.as_ref().is_some_and(|r| r.matches(f)) {
            self.resampler = Resampler::new(f);
        }
        let Some(resampler) = self.resampler.as_mut() else {
            return;
        };
        let mut converted = Vec::new();
        resampler.convert(Some(f), &mut converted);
        if let Some(target) = *trim {
            let ts = if f.best_effort_timestamp != ffi::AV_NOPTS_VALUE {
                f.best_effort_timestamp
            } else {
                f.pts
            };
            let at = media_time(ts).unwrap_or(target);
            let skip = target.saturating_sub(at);
            let skip_values = values_in(skip);
            if skip_values >= converted.len() {
                return;
            }
            converted.drain(..skip_values);
            *trim = None;
        }
        match self.tempo.as_mut() {
            Some(tempo) => tempo.process(Some(&converted), out),
            None => out.extend_from_slice(&converted),
        }
    }

    fn drain(&mut self, out: &mut Vec<i16>) {
        let mut rest = Vec::new();
        if let Some(resampler) = self.resampler.as_mut() {
            resampler.convert(None, &mut rest);
        }
        match self.tempo.as_mut() {
            Some(tempo) => {
                tempo.process(Some(&rest), out);
                tempo.process(None, out);
            }
            None => out.extend_from_slice(&rest),
        }
        // A drained graph takes no more input: the next epoch gets a fresh one.
        let rate = self.rate;
        self.set_rate(rate);
        self.resampler = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_in_saturates_on_absurd_skips() {
        let cases = [
            (Duration::ZERO, 0),
            (Duration::from_millis(10), 960),
            (Duration::from_secs(1), 96_000),
            // A file claiming an absurd duration, then a seek into it.
            (Duration::from_secs(200_000_000), 19_200_000_000_000),
            (Duration::MAX, usize::MAX & !1),
        ];
        for (skip, expected) in cases {
            assert_eq!(values_in(skip), expected, "{skip:?}");
        }
    }

    #[test]
    fn tempo_two_halves_the_samples() {
        let mut tempo = Tempo::new(2.0).expect("the atempo filter is built in");
        let input: Vec<i16> = (0..RATE as usize * 2)
            .map(|i| ((i as f64 / 2.0 * 0.05).sin() * 8000.0) as i16)
            .collect();
        let mut out = Vec::new();
        tempo.process(Some(&input), &mut out);
        tempo.process(None, &mut out);
        let ratio = out.len() as f64 / input.len() as f64;
        assert!((0.45..=0.55).contains(&ratio), "{ratio}");
    }

    /// `process` reads the sink's frames as interleaved stereo `i16`: the graph must
    /// guarantee that format, whatever `atempo` would negotiate on its own.
    #[test]
    fn tempo_sink_is_pinned_to_interleaved_stereo_s16() {
        for rate in [0.75, 1.5, 2.0] {
            let tempo = Tempo::new(rate).expect("the atempo filter is built in");
            // SAFETY: the sink of a configured graph, alive as long as `tempo`.
            let (format, rate_hz, channels) = unsafe {
                (
                    ffi::av_buffersink_get_format(tempo.sink),
                    ffi::av_buffersink_get_sample_rate(tempo.sink),
                    ffi::av_buffersink_get_channels(tempo.sink),
                )
            };
            assert_eq!(format, ffi::AV_SAMPLE_FMT_S16, "rate {rate}");
            assert_eq!(rate_hz, RATE as i32, "rate {rate}");
            assert_eq!(channels, 2, "rate {rate}");
            // SAFETY: a lookup by name in the graph `tempo` owns.
            let format_filter =
                unsafe { ffi::avfilter_graph_get_filter(tempo.graph, c"format".as_ptr()) };
            assert!(!format_filter.is_null(), "rate {rate}: no aformat filter");
        }
    }
}
