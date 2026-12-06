//! A PipeWire video source whose frame `n` is one solid colour,
//! `flaxative_video::check::PALETTE[n % 7]`, or with `rows`, a
//! `flaxative_video::check::RowCounter` frame (every row carries `n`): the synthetic screen of
//! `tools/capture-consistency/run.sh` (#589).
//!
//! ```text
//! solid_source <width> <height> <fps> <node-id-file> [rows]
//! ```
//!
//! A plain `pw_stream` producer that drives its own graph: each tick it dequeues a buffer,
//! fills all of it, and only then queues it, so every buffer a consumer receives is one
//! complete picture (GStreamer's `pipewiresink`, tried first, hands over buffers whose pixels
//! still change for a few milliseconds and cannot serve as a reference). It connects to the
//! PipeWire daemon of `PIPEWIRE_RUNTIME_DIR`, which `run.sh` makes private.

#[cfg(target_os = "linux")]
fn main() {
    linux::run();
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("solid_source: Linux only");
}

#[cfg(target_os = "linux")]
mod linux {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Duration;

    use flaxative_video::check::{PALETTE, RowCounter, SolidSequence};
    use pipewire as pw;
    use pw::spa;
    use pw::spa::pod::{Pod, Property, Value};

    fn pod(object: spa::pod::Object) -> Vec<u8> {
        spa::pod::serialize::PodSerializer::serialize(
            std::io::Cursor::new(Vec::new()),
            &Value::Object(object),
        )
        .expect("a valid pod")
        .0
        .into_inner()
    }

    pub fn run() {
        let args: Vec<String> = std::env::args().collect();
        let (width, height, fps, node_file, rows_pattern) = match &args[..] {
            [_, w, h, f, n] => (w, h, f, n, false),
            [_, w, h, f, n, pattern] if pattern == "rows" => (w, h, f, n, true),
            _ => panic!("usage: solid_source <width> <height> <fps> <node-id-file> [rows]"),
        };
        let (width, height, fps): (u32, u32, u32) = (
            width.parse().expect("width"),
            height.parse().expect("height"),
            fps.parse().expect("fps"),
        );
        let stride = width * 4;
        let size = stride * height;
        pw::init();
        let mainloop = pw::main_loop::MainLoopRc::new(None).expect("main loop");
        let context = pw::context::ContextRc::new(&mainloop, None).expect("context");
        let core = context
            .connect_rc(None)
            .expect("the private PipeWire daemon");
        let stream = pw::stream::StreamRc::new(
            core,
            "fluxer-consistency",
            pw::properties::properties! {
                *pw::keys::MEDIA_CLASS => "Video/Source",
                *pw::keys::NODE_NAME => "fluxer-consistency",
            },
        )
        .expect("stream");
        // One row per colour, copied row by row (fast even in a debug build).
        let rows: Vec<Vec<u8>> = PALETTE
            .iter()
            .map(|&[r, g, b]| [b, g, r, 255].repeat(width as usize))
            .collect();
        let frame = Rc::new(Cell::new(0u32));
        let counter = Rc::clone(&frame);
        let node_file = node_file.clone();
        let _listener = stream
            .add_local_listener_with_user_data(())
            .state_changed(move |stream, _, _, new| {
                if matches!(new, pw::stream::StreamState::Paused) {
                    let _ = std::fs::write(&node_file, stream.node_id().to_string());
                }
            })
            .param_changed(move |stream, _, id, param| {
                if id != spa::param::ParamType::Format.as_raw() || param.is_none() {
                    return;
                }
                let buffers = pod(spa::pod::Object {
                    type_: spa::utils::SpaTypes::ObjectParamBuffers.as_raw(),
                    id: spa::param::ParamType::Buffers.as_raw(),
                    properties: vec![
                        Property::new(spa::sys::SPA_PARAM_BUFFERS_buffers, Value::Int(8)),
                        Property::new(spa::sys::SPA_PARAM_BUFFERS_blocks, Value::Int(1)),
                        Property::new(spa::sys::SPA_PARAM_BUFFERS_size, Value::Int(size as i32)),
                        Property::new(
                            spa::sys::SPA_PARAM_BUFFERS_stride,
                            Value::Int(stride as i32),
                        ),
                        Property::new(
                            spa::sys::SPA_PARAM_BUFFERS_dataType,
                            Value::Int(1 << spa::sys::SPA_DATA_MemFd),
                        ),
                    ],
                });
                let mut params = [Pod::from_bytes(&buffers).expect("pod")];
                let _ = stream.update_params(&mut params);
            })
            .process(move |stream, _| {
                let Some(mut buffer) = stream.dequeue_buffer() else {
                    return;
                };
                let n = counter.get();
                let datas = buffer.datas_mut();
                let Some(data) = datas.get_mut(0) else {
                    return;
                };
                let counter_row;
                let row = if rows_pattern {
                    counter_row = RowCounter { width, height }.bgra_row(n);
                    &counter_row
                } else {
                    &rows[SolidSequence::colour_of(n)]
                };
                if let Some(bytes) = data.data() {
                    let len = (size as usize).min(bytes.len());
                    for line in bytes[..len].chunks_mut(row.len()) {
                        line.copy_from_slice(&row[..line.len()]);
                    }
                }
                let chunk = data.chunk_mut();
                *chunk.offset_mut() = 0;
                *chunk.size_mut() = size;
                *chunk.stride_mut() = stride as i32;
                counter.set(n.wrapping_add(1));
            })
            .register()
            .expect("listener");

        let format = pod(spa::pod::object!(
            spa::utils::SpaTypes::ObjectParamFormat,
            spa::param::ParamType::EnumFormat,
            spa::pod::property!(
                spa::param::format::FormatProperties::MediaType,
                Id,
                spa::param::format::MediaType::Video
            ),
            spa::pod::property!(
                spa::param::format::FormatProperties::MediaSubtype,
                Id,
                spa::param::format::MediaSubtype::Raw
            ),
            spa::pod::property!(
                spa::param::format::FormatProperties::VideoFormat,
                Id,
                spa::param::video::VideoFormat::BGRx
            ),
            spa::pod::property!(
                spa::param::format::FormatProperties::VideoSize,
                Rectangle,
                spa::utils::Rectangle { width, height }
            ),
            spa::pod::property!(
                spa::param::format::FormatProperties::VideoFramerate,
                Fraction,
                spa::utils::Fraction { num: 0, denom: 1 }
            ),
            spa::pod::property!(
                spa::param::format::FormatProperties::VideoMaxFramerate,
                Choice,
                Range,
                Fraction,
                spa::utils::Fraction { num: fps, denom: 1 },
                spa::utils::Fraction { num: 1, denom: 1 },
                spa::utils::Fraction { num: fps, denom: 1 }
            ),
        ));
        let mut params = [Pod::from_bytes(&format).expect("pod")];
        stream
            .connect(
                spa::utils::Direction::Output,
                None,
                pw::stream::StreamFlags::DRIVER | pw::stream::StreamFlags::MAP_BUFFERS,
                &mut params,
            )
            .expect("connect");

        let ticker = stream.clone();
        let timer = mainloop.loop_().add_timer(move |_| {
            // `Stream::trigger_process` is behind a `pipewire` feature this workspace does
            // not enable; the C call is the same.
            // SAFETY: the stream outlives the main loop that runs this timer.
            unsafe {
                pw::sys::pw_stream_trigger_process(ticker.as_raw_ptr());
            }
        });
        let interval = Duration::from_secs(1) / fps.max(1);
        let _ = timer.update_timer(Some(interval), Some(interval));
        drop(frame);
        mainloop.run();
    }
}
