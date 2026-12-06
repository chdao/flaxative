//! `camera_probe`: lists the cameras of this machine, their modes, and captures from one for a
//! few seconds, printing what came out (Camera 1, *spikes §1*; Camera spec §14, "Manual
//! tool"). **Run by Charles only**: agents never run it (Camera plan, Global Constraints).
//!
//! ```text
//! cargo run -p flaxative-capture --example camera_probe -- list
//! cargo run -p flaxative-capture --example camera_probe -- modes <n>
//! cargo run -p flaxative-capture --example camera_probe -- capture <n> [seconds] [FOURCC] [WIDTHxHEIGHT]
//! cargo run -p flaxative-capture --example camera_probe -- pair [--inputs <file>]
//! ```
//!
//! - `list` reads sysfs and `/dev/v4l/by-id` only and opens no device: every `video<N>` node
//!   with its sysfs `index` and name, whether the listing counts it as a camera, then the
//!   cameras numbered from 0 (the `<n>` of the other commands), each by-id link as a short
//!   hash (it carries the serial number).
//! - `modes <n>` opens the camera (no streaming: the light stays off on every camera known to
//!   us), prints `VIDIOC_QUERYCAP`'s driver, card, bus and device capabilities, every pixel
//!   format with its frame sizes and frame rates, and the current format and rate, then
//!   closes it.
//! - `capture <n> [seconds] [FOURCC] [WIDTHxHEIGHT]` opens it, sets the format if one is
//!   given (else keeps the driver's current one), streams for `seconds` (default 5, at most
//!   60) through memory-mapped buffers, and prints the format the driver gave, the time to
//!   the first frame, the measured frame rate, frames the driver skipped, the mean
//!   brightness of the last frame (uncompressed formats only) and how long closing took.
//! - `pair [--inputs <file>]` (capture card spec §5.1, §12 Q8) lists the cameras as the app
//!   does (Linux and Windows; nothing is opened) and prints, for each, the audio input it
//!   pairs with ([`flaxative_capture::camera::pair`]). The inputs come from `<file>`, one
//!   `id<TAB>name` line per input, as the app's audio device list names them (on Linux
//!   `pw-dump` gives the PipeWire node names: an id is `pipewire:<node.name>`; on the ALSA
//!   host `alsa:sysdefault:CARD=<id>`; on Windows `wasapi:<endpoint id>`). Without a file it
//!   prints the video half of the key instead, to compare by eye: on Linux the udev string
//!   (which may carry the serial number: remove it before pasting) and the ALSA cards on the
//!   same USB device; on Windows the container id.
//!
//! It writes no file and prints no picture data: names, modes, counts and timings only
//! (spec §13.4, §13.5). With `FLUXER_CAMERA_FORBID` set to anything but empty or `0` it opens
//! nothing (spec §5.2): `modes` and `capture` are refused, so a test run can never reach a
//! camera through it; `list` and `pair` open no device and still run.
//!
//! `list`, `modes` and `capture` are Linux only (the Windows probe is `camera_probe_win`);
//! `pair` runs on both.

use std::process::ExitCode;

/// The switch that forbids real cameras (Camera spec §5.2).
const FORBID_ENV: &str = "FLUXER_CAMERA_FORBID";
const DEFAULT_SECONDS: u64 = 5;
const MAX_SECONDS: u64 = 60;
const USAGE: &str = "usage: camera_probe list | modes <n> | capture <n> [seconds] [FOURCC] \
     [WIDTHxHEIGHT] | pair [--inputs <file>]";

#[derive(Debug, PartialEq, Eq)]
enum Command {
    List,
    Modes(usize),
    Capture {
        camera: usize,
        seconds: u64,
        fourcc: Option<[u8; 4]>,
        size: Option<(u32, u32)>,
    },
    /// Pairs every camera with an audio input from the `--inputs` file, if any.
    Pair {
        inputs: Option<String>,
    },
}

impl Command {
    /// Whether the command opens a device (and is refused under [`FORBID_ENV`]).
    fn opens_a_device(&self) -> bool {
        matches!(self, Command::Modes(_) | Command::Capture { .. })
    }
}

/// Why the probe refuses to run, given the value of [`FORBID_ENV`]; `None` to run.
fn refusal(forbid: Option<&str>) -> Option<String> {
    match forbid {
        None | Some("" | "0") => None,
        Some(_) => Some(format!(
            "camera_probe: refused, {FORBID_ENV} is set; this tool opens real cameras and is \
             run by hand only"
        )),
    }
}

fn parse(args: &[String]) -> Result<Command, String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["list"] => Ok(Command::List),
        ["pair"] => Ok(Command::Pair { inputs: None }),
        ["pair", "--inputs", file] => Ok(Command::Pair {
            inputs: Some((*file).to_string()),
        }),
        ["modes", n] => Ok(Command::Modes(camera_number(n)?)),
        ["capture", n, rest @ ..] if rest.len() <= 3 => {
            let camera = camera_number(n)?;
            let mut rest = rest.iter().peekable();
            let mut seconds = DEFAULT_SECONDS;
            if let Some(value) = rest.peek().and_then(|arg| arg.parse::<u64>().ok()) {
                seconds = value;
                rest.next();
            }
            if seconds == 0 || seconds > MAX_SECONDS {
                return Err(format!("seconds must be 1 to {MAX_SECONDS}\n{USAGE}"));
            }
            let mut fourcc = None;
            let mut size = None;
            for arg in rest {
                if let Some(parsed) = parse_size(arg) {
                    size = Some(parsed);
                } else if let (Ok(code), None) = (<[u8; 4]>::try_from(arg.as_bytes()), fourcc)
                    && arg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b' ')
                {
                    fourcc = Some(code);
                } else {
                    return Err(format!("unexpected argument {arg:?}\n{USAGE}"));
                }
            }
            Ok(Command::Capture {
                camera,
                seconds,
                fourcc,
                size,
            })
        }
        _ => Err(USAGE.to_string()),
    }
}

fn camera_number(arg: &str) -> Result<usize, String> {
    arg.parse()
        .map_err(|_| format!("not a camera number: {arg:?}\n{USAGE}"))
}

fn parse_size(arg: &str) -> Option<(u32, u32)> {
    let (width, height) = arg.split_once(['x', 'X'])?;
    let size = (width.parse().ok()?, height.parse().ok()?);
    (size.0 > 0 && size.1 > 0).then_some(size)
}

fn main() -> ExitCode {
    let forbid = std::env::var_os(FORBID_ENV).map(|value| value.to_string_lossy().into_owned());
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = match parse(&args) {
        Ok(command) => command,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    if command.opens_a_device()
        && let Some(reason) = refusal(forbid.as_deref())
    {
        eprintln!("{reason}");
        return ExitCode::from(2);
    }
    match command {
        Command::Pair { inputs } => pair::run(inputs.as_deref()),
        command => run(command),
    }
}

/// `pair`: the cameras as the app lists them, each with its paired audio input. Opens
/// nothing, on any OS.
mod pair {
    use std::process::ExitCode;

    use flaxative_capture::camera::{self, CameraDevice};

    pub fn run(inputs_file: Option<&str>) -> ExitCode {
        let inputs = match inputs_file.map(std::fs::read_to_string) {
            None => None,
            Some(Ok(text)) => Some(parse_inputs(&text)),
            Some(Err(error)) => {
                eprintln!("camera_probe: cannot read the inputs file: {error}");
                return ExitCode::FAILURE;
            }
        };
        let mut capturer = camera::default_camera();
        let cameras = match capturer.list() {
            Ok(cameras) => cameras,
            Err(error) => {
                eprintln!("camera_probe: cannot list the cameras: {error}");
                return ExitCode::FAILURE;
            }
        };
        if let Some(inputs) = &inputs {
            println!("audio inputs read: {}", inputs.len());
        }
        println!("cameras (nothing opened):");
        if cameras.is_empty() {
            println!("  none");
        }
        for (n, device) in cameras.iter().enumerate() {
            match &inputs {
                Some(inputs) => println!(
                    "  {n}: {:?} -> {}",
                    device.name,
                    paired_name(device, inputs)
                ),
                None => println!("  {n}: {:?}  {}", device.name, video_key(device)),
            }
        }
        ExitCode::SUCCESS
    }

    /// `id<TAB>name` lines; blank lines and lines without a tab are skipped.
    pub fn parse_inputs(text: &str) -> Vec<(String, String)> {
        text.lines()
            .filter_map(|line| {
                let (id, name) = line.trim_end_matches('\r').split_once('\t')?;
                let id = id.trim();
                (!id.is_empty()).then(|| (id.to_string(), name.trim().to_string()))
            })
            .collect()
    }

    /// The paired input's name, quoted, or `none`.
    pub fn paired_name(device: &CameraDevice, inputs: &[(String, String)]) -> String {
        camera::pair::paired_input(device, inputs)
            .and_then(|id| inputs.iter().find(|(input, _)| *input == id))
            .map_or_else(|| "none".to_string(), |(_, name)| format!("{name:?}"))
    }

    /// The video half of the pairing key, to compare with the system's audio list by eye.
    #[cfg(target_os = "linux")]
    fn video_key(device: &CameraDevice) -> String {
        let udev = camera::pair::udev_key(&device.id).unwrap_or("none");
        let cards = camera::pair::usb_sound_cards(std::path::Path::new("/"), &device.id);
        let cards = if cards.is_empty() {
            "none".to_string()
        } else {
            cards.join(", ")
        };
        format!("udev key {udev:?}, ALSA cards on the same USB device: {cards}")
    }

    #[cfg(windows)]
    fn video_key(device: &CameraDevice) -> String {
        use camera::pair::ContainerIds;
        let container = camera::pair::win::SystemContainers
            .of_video(&device.id)
            .unwrap_or_else(|| "none".to_string());
        format!("container id {container}")
    }

    #[cfg(not(any(target_os = "linux", windows)))]
    fn video_key(_device: &CameraDevice) -> String {
        "no pairing on this system".to_string()
    }
}

#[cfg(target_os = "linux")]
fn run(command: Command) -> ExitCode {
    linux::run(command)
}

#[cfg(not(target_os = "linux"))]
fn run(command: Command) -> ExitCode {
    // The Windows half of the probe is Camera 2's.
    match command {
        Command::List | Command::Modes(_) | Command::Pair { .. } => {}
        Command::Capture {
            camera,
            seconds,
            fourcc,
            size,
        } => {
            let _ = (camera, seconds, fourcc, size);
        }
    }
    eprintln!("camera_probe: Linux only in this build");
    ExitCode::FAILURE
}

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    use std::io;
    use std::path::{Path, PathBuf};
    use std::process::ExitCode;
    use std::time::{Duration, Instant};

    use flaxative_capture::camera::v4l2_sysfs;
    use v4l::buffer::Type;
    use v4l::format::description::Flags as FormatFlags;
    use v4l::frameinterval::FrameIntervalEnum;
    use v4l::framesize::FrameSizeEnum;
    use v4l::io::traits::{CaptureStream, Stream};
    use v4l::prelude::MmapStream;
    use v4l::video::Capture;
    use v4l::{Device, FourCC, Fraction, v4l_sys, v4l2};

    use super::Command;

    /// How long `capture` waits for any one frame, the first included.
    const FRAME_TIMEOUT: Duration = Duration::from_secs(5);

    pub fn run(command: Command) -> ExitCode {
        match command {
            Command::List => list(),
            Command::Modes(camera) => modes(camera),
            Command::Capture {
                camera,
                seconds,
                fourcc,
                size,
            } => capture(camera, Duration::from_secs(seconds), fourcc, size),
            // Handled before `run`, on every OS.
            Command::Pair { inputs } => super::pair::run(inputs.as_deref()),
        }
    }

    fn list() -> ExitCode {
        let root = Path::new("/");
        println!("video4linux nodes (sysfs only, nothing opened):");
        let nodes = v4l2_sysfs::nodes(root);
        if nodes.is_empty() {
            println!("  none");
        }
        for node in &nodes {
            let index = node
                .index
                .map_or_else(|| "-".to_string(), |index| index.to_string());
            let verdict = if node.is_capture() {
                "camera"
            } else {
                "skipped"
            };
            println!(
                "  {:<9} index {:<3} {:<8} {:?}",
                node.node, index, verdict, node.name
            );
        }
        println!("cameras:");
        let cameras = v4l2_sysfs::list(root);
        if cameras.is_empty() {
            println!("  none");
        }
        for (n, (name, node, by_id)) in cameras.iter().enumerate() {
            let by_id = by_id
                .as_ref()
                .map_or_else(|| "none".to_string(), |link| short_hash(link));
            println!("  {n}: {name:?}  {}  by-id {by_id}", node.display());
        }
        ExitCode::SUCCESS
    }

    fn modes(camera: usize) -> ExitCode {
        let Some((_, _, device)) = open(camera) else {
            return ExitCode::FAILURE;
        };
        match query_caps(&device) {
            Ok(caps) => {
                println!(
                    "driver {:?}, card {:?}, bus {:?}",
                    caps.driver, caps.card, caps.bus
                );
                println!("device caps: {}", caps_names(caps.device_caps));
            }
            Err(error) => println!("VIDIOC_QUERYCAP: {}", describe(&error)),
        }
        match device.enum_formats() {
            Ok(formats) if formats.is_empty() => println!("no capture formats"),
            Ok(formats) => {
                for format in formats {
                    let compressed = if format.flags.contains(FormatFlags::COMPRESSED) {
                        ", compressed"
                    } else {
                        ""
                    };
                    println!(
                        "{} ({:?}{compressed})",
                        fourcc(format.fourcc),
                        format.description
                    );
                    print_sizes(&device, format.fourcc);
                }
            }
            Err(error) => println!("VIDIOC_ENUM_FMT: {}", describe(&error)),
        }
        match get_format(&device) {
            Ok(format) => println!("current format: {}", format_line(&format)),
            Err(error) => println!("VIDIOC_G_FMT: {}", describe(&error)),
        }
        match device.params() {
            Ok(params) => println!("current rate: {} fps", fps(params.interval)),
            Err(error) => println!("VIDIOC_G_PARM: {}", describe(&error)),
        }
        close(device, Instant::now());
        ExitCode::SUCCESS
    }

    fn print_sizes(device: &Device, code: FourCC) {
        let sizes = match device.enum_framesizes(code) {
            Ok(sizes) => sizes,
            Err(error) => {
                println!("  VIDIOC_ENUM_FRAMESIZES: {}", describe(&error));
                return;
            }
        };
        for size in sizes {
            match size.size {
                FrameSizeEnum::Discrete(discrete) => {
                    let rates = rates(device, code, discrete.width, discrete.height);
                    println!("  {}x{}: {rates}", discrete.width, discrete.height);
                }
                FrameSizeEnum::Stepwise(step) => {
                    // Never expanded: a continuous range is millions of sizes.
                    let rates = rates(device, code, step.max_width, step.max_height);
                    println!(
                        "  {}x{} to {}x{} in steps of {}x{} (rates at the largest: {rates})",
                        step.min_width,
                        step.min_height,
                        step.max_width,
                        step.max_height,
                        step.step_width,
                        step.step_height
                    );
                }
            }
        }
    }

    fn rates(device: &Device, code: FourCC, width: u32, height: u32) -> String {
        match device.enum_frameintervals(code, width, height) {
            Ok(intervals) => intervals
                .iter()
                .map(|interval| match &interval.interval {
                    FrameIntervalEnum::Discrete(fraction) => format!("{} fps", fps(*fraction)),
                    FrameIntervalEnum::Stepwise(step) => {
                        format!("{} to {} fps", fps(step.max), fps(step.min))
                    }
                })
                .collect::<Vec<_>>()
                .join(", "),
            Err(error) => format!("VIDIOC_ENUM_FRAMEINTERVALS: {}", describe(&error)),
        }
    }

    fn capture(
        camera: usize,
        duration: Duration,
        code: Option<[u8; 4]>,
        size: Option<(u32, u32)>,
    ) -> ExitCode {
        let Some((_, _, device)) = open(camera) else {
            return ExitCode::FAILURE;
        };
        let format = match set_format(&device, code, size) {
            Ok(format) => format,
            Err(error) => {
                println!("VIDIOC_G_FMT / VIDIOC_S_FMT: {}", describe(&error));
                close(device, Instant::now());
                return ExitCode::FAILURE;
            }
        };
        println!("format: {}", format_line(&format));
        match device.params() {
            Ok(params) => println!("asked rate: {} fps", fps(params.interval)),
            Err(error) => println!("VIDIOC_G_PARM: {}", describe(&error)),
        }
        let started = Instant::now();
        let mut stream = match MmapStream::with_buffers(&device, Type::VideoCapture, 4) {
            Ok(stream) => stream,
            Err(error) => {
                println!("VIDIOC_REQBUFS / mmap: {}", describe(&error));
                close(device, Instant::now());
                return ExitCode::FAILURE;
            }
        };
        stream.set_timeout(FRAME_TIMEOUT);
        let mut stats = Stats::default();
        let mut last_frame = Instant::now();
        loop {
            match CaptureStream::next(&mut stream) {
                Ok((buffer, meta)) => {
                    last_frame = Instant::now();
                    let used = (meta.bytesused as usize).min(buffer.len());
                    stats.frame(
                        started.elapsed(),
                        meta.sequence,
                        used,
                        brightness(&format, &buffer[..used]),
                    );
                }
                Err(error) => {
                    println!(
                        "after {} frames: VIDIOC_STREAMON / VIDIOC_QBUF / VIDIOC_DQBUF: {}",
                        stats.frames,
                        describe(&error)
                    );
                    break;
                }
            }
            if stats
                .first
                .is_some_and(|first| started.elapsed() >= first + duration)
            {
                break;
            }
        }
        stats.print();
        if let Err(error) = Stream::stop(&mut stream) {
            println!("VIDIOC_STREAMOFF: {}", describe(&error));
        }
        drop(stream);
        close(device, last_frame);
        ExitCode::SUCCESS
    }

    #[derive(Default)]
    struct Stats {
        frames: u64,
        first: Option<Duration>,
        last: Duration,
        first_sequence: u32,
        last_sequence: u32,
        bytes: (usize, usize),
        brightness: Option<f64>,
    }

    impl Stats {
        fn frame(&mut self, at: Duration, sequence: u32, used: usize, brightness: Option<f64>) {
            if self.first.is_none() {
                self.first = Some(at);
                self.first_sequence = sequence;
                self.bytes = (used, used);
            }
            self.frames += 1;
            self.last = at;
            self.last_sequence = sequence;
            self.bytes = (self.bytes.0.min(used), self.bytes.1.max(used));
            self.brightness = brightness;
        }

        fn print(&self) {
            let Some(first) = self.first else {
                println!("no frame");
                return;
            };
            println!("time to first frame: {} ms", first.as_millis());
            println!("frames: {}", self.frames);
            let span = self.last.saturating_sub(first).as_secs_f64();
            if self.frames > 1 && span > 0.0 {
                println!("measured rate: {:.2} fps", (self.frames - 1) as f64 / span);
            }
            let sequences = u64::from(self.last_sequence.wrapping_sub(self.first_sequence)) + 1;
            println!(
                "skipped by the driver (sequence gaps): {}",
                sequences.saturating_sub(self.frames)
            );
            println!("bytes per frame: {} to {}", self.bytes.0, self.bytes.1);
            match self.brightness {
                Some(mean) => println!("mean brightness of the last frame (Y, 0-255): {mean:.1}"),
                None => println!("mean brightness: n/a for this format"),
            }
        }
    }

    /// The camera `n` of the sysfs listing, opened.
    fn open(camera: usize) -> Option<(String, PathBuf, Device)> {
        let cameras = v4l2_sysfs::list(Path::new("/"));
        let count = cameras.len();
        let Some((name, node, _)) = cameras.into_iter().nth(camera) else {
            eprintln!("no camera {camera}: `camera_probe list` shows {count}");
            return None;
        };
        let started = Instant::now();
        match Device::with_path(&node) {
            Ok(device) => {
                println!(
                    "opened {name:?} ({}) in {} ms",
                    node.display(),
                    started.elapsed().as_millis()
                );
                Some((name, node, device))
            }
            Err(error) => {
                println!("open {}: {}", node.display(), describe(&error));
                None
            }
        }
    }

    fn close(device: Device, since: Instant) {
        drop(device);
        println!(
            "closed, {} ms after the last frame or command",
            since.elapsed().as_millis()
        );
    }

    struct Caps {
        driver: String,
        card: String,
        bus: String,
        device_caps: u32,
    }

    /// `VIDIOC_QUERYCAP` through the raw ioctl: `Device::query_caps` panics on a card name
    /// that is not UTF-8 (a product string cut inside a character), *spikes §1*.
    fn query_caps(device: &Device) -> io::Result<Caps> {
        // SAFETY: `v4l2_capability` is a C struct of integers and byte arrays, for which all
        // zeroes is a valid value.
        let mut caps: v4l_sys::v4l2_capability = unsafe { std::mem::zeroed() };
        // SAFETY: the descriptor is open for the life of `device`; VIDIOC_QUERYCAP writes one
        // `v4l2_capability`, and the pointer is to a live, writable one.
        unsafe {
            v4l2::ioctl(
                device.handle().fd(),
                v4l2::vidioc::VIDIOC_QUERYCAP,
                (&raw mut caps).cast(),
            )?;
        }
        let device_caps =
            if caps.capabilities & v4l_sys::V4L2_CAP_DEVICE_CAPS != 0 && caps.device_caps != 0 {
                caps.device_caps
            } else {
                caps.capabilities
            };
        Ok(Caps {
            driver: c_string(&caps.driver),
            card: c_string(&caps.card),
            bus: c_string(&caps.bus_info),
            device_caps,
        })
    }

    fn caps_names(caps: u32) -> String {
        let known = [
            (v4l_sys::V4L2_CAP_VIDEO_CAPTURE, "VIDEO_CAPTURE"),
            (
                v4l_sys::V4L2_CAP_VIDEO_CAPTURE_MPLANE,
                "VIDEO_CAPTURE_MPLANE",
            ),
            (v4l_sys::V4L2_CAP_VIDEO_OUTPUT, "VIDEO_OUTPUT"),
            (v4l_sys::V4L2_CAP_VIDEO_M2M, "VIDEO_M2M"),
            (v4l_sys::V4L2_CAP_META_CAPTURE, "META_CAPTURE"),
            (v4l_sys::V4L2_CAP_STREAMING, "STREAMING"),
            (v4l_sys::V4L2_CAP_READWRITE, "READWRITE"),
        ];
        let names: Vec<&str> = known
            .iter()
            .filter(|(bit, _)| caps & bit != 0)
            .map(|(_, name)| *name)
            .collect();
        format!("{caps:#010x} {}", names.join(" "))
    }

    /// The `pix` member of a `VIDIOC_G_FMT` / `VIDIOC_S_FMT` answer, read through the raw
    /// ioctl: `v4l::Format::from` panics on a colour space it does not know (it lacks
    /// `V4L2_COLORSPACE_BT878`, 4), *spikes §1*.
    struct PixFormat {
        width: u32,
        height: u32,
        code: [u8; 4],
        bytes_per_line: u32,
        size_image: u32,
    }

    fn format_line(format: &PixFormat) -> String {
        format!(
            "{} {}x{}, {} bytes per line, {} bytes per frame at most",
            fourcc(FourCC::new(&format.code)),
            format.width,
            format.height,
            format.bytes_per_line,
            format.size_image
        )
    }

    fn raw_format(
        device: &Device,
        request: v4l2::vidioc::_IOC_TYPE,
        format: &mut v4l_sys::v4l2_format,
    ) -> io::Result<()> {
        // SAFETY: the descriptor is open for the life of `device`; VIDIOC_G_FMT and
        // VIDIOC_S_FMT read and write one `v4l2_format`, and the pointer is to a live,
        // writable one whose `type_` says which union member is meant.
        unsafe {
            v4l2::ioctl(
                device.handle().fd(),
                request,
                std::ptr::from_mut(format).cast(),
            )
        }
    }

    fn empty_format() -> v4l_sys::v4l2_format {
        // SAFETY: `v4l2_format` is a C struct of integers and a union of such structs, for
        // which all zeroes is a valid value.
        let mut format: v4l_sys::v4l2_format = unsafe { std::mem::zeroed() };
        format.type_ = Type::VideoCapture as u32;
        format
    }

    fn pix(format: &v4l_sys::v4l2_format) -> PixFormat {
        // SAFETY: `type_` is VIDEO_CAPTURE, for which the kernel fills the `pix` member; every
        // bit pattern is a valid `v4l2_pix_format` (integers only).
        let pix = unsafe { format.fmt.pix };
        PixFormat {
            width: pix.width,
            height: pix.height,
            code: pix.pixelformat.to_le_bytes(),
            bytes_per_line: pix.bytesperline,
            size_image: pix.sizeimage,
        }
    }

    fn get_format(device: &Device) -> io::Result<PixFormat> {
        let mut format = empty_format();
        raw_format(device, v4l2::vidioc::VIDIOC_G_FMT, &mut format)?;
        Ok(pix(&format))
    }

    /// The current format with the asked pixel format and size put in, set; or the current
    /// format when nothing is asked. Returns what the driver gave.
    fn set_format(
        device: &Device,
        code: Option<[u8; 4]>,
        size: Option<(u32, u32)>,
    ) -> io::Result<PixFormat> {
        let mut format = empty_format();
        raw_format(device, v4l2::vidioc::VIDIOC_G_FMT, &mut format)?;
        if code.is_none() && size.is_none() {
            return Ok(pix(&format));
        }
        // SAFETY: as in `pix`; the member is written back whole.
        let mut asked = unsafe { format.fmt.pix };
        if let Some(code) = code {
            asked.pixelformat = u32::from_le_bytes(code);
        }
        if let Some((width, height)) = size {
            asked.width = width;
            asked.height = height;
        }
        asked.bytesperline = 0;
        asked.sizeimage = 0;
        format.fmt.pix = asked;
        raw_format(device, v4l2::vidioc::VIDIOC_S_FMT, &mut format)?;
        Ok(pix(&format))
    }

    /// The mean of the luma samples of an uncompressed frame (every 16th sample is enough);
    /// `None` for compressed or unknown formats.
    fn brightness(format: &PixFormat, data: &[u8]) -> Option<f64> {
        let pixels = (format.width as usize).checked_mul(format.height as usize)?;
        let luma: Box<dyn Iterator<Item = u8> + '_> = match &format.code {
            b"YUYV" | b"YVYU" => Box::new(data.iter().step_by(2).copied()),
            b"UYVY" | b"VYUY" => Box::new(data.iter().skip(1).step_by(2).copied()),
            b"NV12" | b"NV21" | b"YU12" | b"YV12" | b"GREY" => {
                Box::new(data.iter().take(pixels).copied())
            }
            _ => return None,
        };
        let (sum, count) = luma.step_by(16).fold((0u64, 0u64), |(sum, count), y| {
            (sum + u64::from(y), count + 1)
        });
        (count > 0).then(|| sum as f64 / count as f64)
    }

    fn fourcc(code: FourCC) -> String {
        String::from_utf8_lossy(&code.repr).into_owned()
    }

    fn fps(interval: Fraction) -> String {
        if interval.numerator == 0 {
            return "?".to_string();
        }
        let fps = f64::from(interval.denominator) / f64::from(interval.numerator);
        if fps.fract() == 0.0 {
            format!("{fps:.0}")
        } else {
            format!("{fps:.2}")
        }
    }

    fn c_string(bytes: &[u8]) -> String {
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        String::from_utf8_lossy(&bytes[..end]).into_owned()
    }

    /// A short, stable stand-in for a by-id path, which carries the serial number (spec
    /// §13.5): the same camera shows the same hash from run to run of one build.
    fn short_hash(path: &Path) -> String {
        let mut hasher = DefaultHasher::new();
        path.hash(&mut hasher);
        format!("#{:08x}", hasher.finish() & 0xffff_ffff)
    }

    /// The `errno` by name, then the OS's text: what Camera 10's `errno` table maps.
    fn describe(error: &io::Error) -> String {
        let name = match error.raw_os_error() {
            Some(1) => "EPERM",
            Some(2) => "ENOENT",
            Some(4) => "EINTR",
            Some(5) => "EIO",
            Some(6) => "ENXIO",
            Some(11) => "EAGAIN",
            Some(12) => "ENOMEM",
            Some(13) => "EACCES",
            Some(16) => "EBUSY",
            Some(19) => "ENODEV",
            Some(22) => "EINVAL",
            Some(25) => "ENOTTY",
            Some(28) => "ENOSPC",
            Some(32) => "EPIPE",
            Some(67) => "ENOLINK",
            Some(_) => "errno",
            None => "error",
        };
        format!("{name}: {error}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Vec<String> {
        line.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn probe_refuses_when_forbidden() {
        assert!(refusal(Some("1")).is_some());
        assert!(refusal(Some("yes")).is_some());
        assert!(refusal(Some("1")).unwrap().contains("FLUXER_CAMERA_FORBID"));
        assert_eq!(refusal(None), None);
        assert_eq!(refusal(Some("")), None);
        assert_eq!(refusal(Some("0")), None);
    }

    #[test]
    fn commands_parse() {
        assert_eq!(parse(&args("list")), Ok(Command::List));
        assert_eq!(parse(&args("modes 2")), Ok(Command::Modes(2)));
        assert_eq!(
            parse(&args("capture 0")),
            Ok(Command::Capture {
                camera: 0,
                seconds: DEFAULT_SECONDS,
                fourcc: None,
                size: None,
            })
        );
        assert_eq!(
            parse(&args("capture 1 10 MJPG 1280x720")),
            Ok(Command::Capture {
                camera: 1,
                seconds: 10,
                fourcc: Some(*b"MJPG"),
                size: Some((1280, 720)),
            })
        );
        assert_eq!(
            parse(&args("capture 0 YUYV")),
            Ok(Command::Capture {
                camera: 0,
                seconds: DEFAULT_SECONDS,
                fourcc: Some(*b"YUYV"),
                size: None,
            })
        );
    }

    #[test]
    fn pair_parses_and_opens_nothing() {
        assert_eq!(parse(&args("pair")), Ok(Command::Pair { inputs: None }));
        assert_eq!(
            parse(&args("pair --inputs inputs.tsv")),
            Ok(Command::Pair {
                inputs: Some("inputs.tsv".into())
            })
        );
        // `list` and `pair` open nothing and run under FLUXER_CAMERA_FORBID; `modes` and
        // `capture` open a device and are refused.
        assert!(!Command::List.opens_a_device());
        assert!(!Command::Pair { inputs: None }.opens_a_device());
        assert!(Command::Modes(0).opens_a_device());
        assert!(parse(&args("capture 0")).unwrap().opens_a_device());
    }

    #[test]
    fn inputs_file_lines() {
        let inputs = pair::parse_inputs(
            "pipewire:alsa_input.usb-X-02.analog-stereo\tUSB Video\r\n\nno tab here\n\tno id\nalsa:sysdefault:CARD=X\tX\n",
        );
        assert_eq!(
            inputs,
            vec![
                (
                    "pipewire:alsa_input.usb-X-02.analog-stereo".to_string(),
                    "USB Video".to_string()
                ),
                ("alsa:sysdefault:CARD=X".to_string(), "X".to_string()),
            ]
        );
        let card = flaxative_capture::camera::CameraDevice {
            id: "/dev/v4l/by-id/usb-X-video-index0".into(),
            name: "USB Video".into(),
        };
        // Linux: the udev rule; Windows: the name rule (no container for this id).
        let expected = if cfg!(any(target_os = "linux", windows)) {
            "\"USB Video\""
        } else {
            "none"
        };
        assert_eq!(pair::paired_name(&card, &inputs), expected);
    }

    #[test]
    fn bad_commands_are_refused() {
        for line in [
            "",
            "list extra",
            "modes",
            "modes x",
            "capture",
            "capture 0 0",
            "capture 0 61",
            "capture 0 5 MJPEG",
            "capture 0 5 MJPG YUYV",
            "capture 0 5 MJPG 0x720",
            "capture 0 5 MJPG 640x480 extra",
            "open /dev/video0",
            "pair extra",
            "pair --inputs",
        ] {
            assert!(parse(&args(line)).is_err(), "{line:?} parsed");
        }
    }
}
