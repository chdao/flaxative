//! What `--check-hardware-encoder` and `--debug-info` print about the hardware encoders
//! (#888). Pure: built from plain data, tested on every OS. No personal data: build and
//! driver numbers, PCI ids, adapter and transform names, measurements.

use std::fmt::Write as _;

use super::cache::Cached;
use crate::selftest::{self, Verdict};

/// The size, frame rate and bitrate of one test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TestSize {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_bps: u32,
}

/// An adapter as reported.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AdapterLine {
    pub name: String,
    pub vendor: u32,
    pub device: u32,
    pub driver: Option<String>,
    /// "discrete", "integrated", "unknown", or "software".
    pub kind: String,
    pub display: bool,
}

/// An encoder transform as reported.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TransformLine {
    pub name: String,
    pub vendor: Option<String>,
    pub hardware: bool,
    pub asynchronous: bool,
    /// `vendor:device` of the adapter it was listed for.
    pub adapter: Option<String>,
}

/// What became of one candidate at one size.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Tested(Box<Verdict>),
    Cached(Cached),
    /// Not run: the check's time was up, or the candidate was stuck before.
    Skipped(String),
}

/// One hardware encoder and its results.
#[derive(Clone, Debug, PartialEq)]
pub struct CandidateLine {
    pub label: String,
    pub results: Vec<(TestSize, Outcome)>,
}

/// The whole report.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub client: String,
    pub windows: Option<String>,
    pub adapters: Vec<AdapterLine>,
    pub transforms: Vec<TransformLine>,
    pub candidates: Vec<CandidateLine>,
    /// What "Automatic" uses for a share, and what "Prefer hardware" would.
    pub automatic: String,
    pub prefer_hardware: String,
    pub notes: Vec<String>,
    pub total_ms: Option<u64>,
}

fn kbit(bps: u64) -> u64 {
    (bps + 500) / 1000
}

/// One verdict on one line: PASS or FAIL, then every number measured, then the failures.
#[must_use]
pub fn verdict_line(verdict: &Verdict) -> String {
    let m = &verdict.measurement;
    let mut parts: Vec<String> = Vec::new();
    let opt_ms = |value: Option<u64>| value.map_or("-".to_owned(), |ms| format!("{ms} ms"));
    parts.push(format!("open {}", opt_ms(m.open_ms)));
    parts.push(format!("first output {}", opt_ms(m.first_output_ms)));
    parts.push(format!(
        "{} fps sustained",
        m.fps.map_or("-".to_owned(), |fps| format!("{fps:.1}"))
    ));
    if let Some(config) = m.config {
        let target = u64::from(config.bitrate_bps);
        let rate = |label: &str, value: Option<u64>| match value {
            Some(bps) => format!(
                "{label} {} of {} kbit/s ({:.0} %)",
                kbit(bps),
                kbit(target),
                bps as f64 * 100.0 / target.max(1) as f64
            ),
            None => format!("{label} -"),
        };
        parts.push(rate("bitrate", m.bitrate_a));
        parts.push(rate("at half fps", m.bitrate_b));
        parts.push(format!(
            "PSNR {} (floor {:.1} dB)",
            m.psnr_db
                .map_or("-".to_owned(), |psnr| format!("{psnr:.1} dB")),
            selftest::psnr_floor(config)
        ));
    }
    parts.push(format!("keyframe {}", opt_ms(m.keyframe_ms)));
    if !m.encoder.is_empty() {
        parts.push(format!("[{}]", m.encoder));
    }
    let head = if verdict.passed() { "PASS" } else { "FAIL" };
    let mut line = format!("{head}: {}", parts.join(", "));
    if !verdict.passed() {
        let _ = write!(line, " -- {}", verdict.summary());
    }
    line
}

impl Report {
    /// The report as printed.
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "Flaxative hardware encoder check (client {})",
            self.client
        );
        let _ = writeln!(
            out,
            "windows: {}",
            self.windows.as_deref().unwrap_or("not Windows")
        );
        if self.adapters.is_empty() {
            let _ = writeln!(out, "adapters: none found");
        }
        for (index, adapter) in self.adapters.iter().enumerate() {
            let _ = writeln!(
                out,
                "adapter {index}: {} [{:04x}:{:04x}] {}, driver {}{}",
                adapter.name,
                adapter.vendor,
                adapter.device,
                adapter.kind,
                adapter.driver.as_deref().unwrap_or("unknown"),
                if adapter.display { ", display" } else { "" }
            );
        }
        if self.transforms.is_empty() {
            let _ = writeln!(out, "H.264 encoder transforms: none found");
        }
        for transform in &self.transforms {
            let _ = writeln!(
                out,
                "H.264 encoder transform: {} ({}) {}, {}{}",
                transform.name,
                transform.vendor.as_deref().unwrap_or("no vendor id"),
                if transform.hardware {
                    "hardware"
                } else {
                    "software"
                },
                if transform.asynchronous {
                    "asynchronous"
                } else {
                    "synchronous"
                },
                transform
                    .adapter
                    .as_deref()
                    .map(|adapter| format!(", adapter {adapter}"))
                    .unwrap_or_default()
            );
        }
        for candidate in &self.candidates {
            let _ = writeln!(out, "candidate: {}", candidate.label);
            for (size, outcome) in &candidate.results {
                let what = match outcome {
                    Outcome::Tested(verdict) => verdict_line(verdict),
                    Outcome::Cached(cached) => format!(
                        "{} (saved verdict): {}",
                        if cached.passed { "PASS" } else { "FAIL" },
                        cached.summary
                    ),
                    Outcome::Skipped(reason) => format!("NOT RUN: {reason}"),
                };
                let _ = writeln!(
                    out,
                    "  {}x{} {} fps {} kbit/s: {what}",
                    size.width,
                    size.height,
                    size.fps,
                    size.bitrate_bps / 1000
                );
            }
        }
        let _ = writeln!(out, "automatic uses: {}", self.automatic);
        let _ = writeln!(out, "prefer hardware uses: {}", self.prefer_hardware);
        for note in &self.notes {
            let _ = writeln!(out, "note: {note}");
        }
        if let Some(total) = self.total_ms {
            let _ = writeln!(out, "took: {:.1} s", total as f64 / 1000.0);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rtc::pre_encoded::EncoderConfig;
    use crate::selftest::{Failure, Measurement};

    const CONFIG: EncoderConfig = EncoderConfig {
        width: 1920,
        height: 1080,
        fps: 60,
        bitrate_bps: 6_000_000,
    };

    fn measured() -> Measurement {
        Measurement {
            config: Some(CONFIG),
            open_ms: Some(120),
            first_output_ms: Some(31),
            fps: Some(212.44),
            bitrate_a: Some(5_990_000),
            bitrate_b: Some(2_700_000),
            psnr_db: Some(33.14),
            keyframe_ms: Some(17),
            encoder: "asynchronous, D3D11".to_owned(),
            ..Measurement::default()
        }
    }

    #[test]
    fn a_verdict_line_has_every_number() {
        let verdict = Verdict {
            failures: vec![Failure::Bitrate {
                phase: "half frame rate",
                produced: 2_700_000,
                target: 6_000_000,
            }],
            measurement: measured(),
        };
        let line = verdict_line(&verdict);
        assert!(line.starts_with("FAIL: open 120 ms, first output 31 ms, 212.4 fps sustained, bitrate 5990 of 6000 kbit/s (100 %), at half fps 2700 of 6000 kbit/s (45 %), PSNR 33.1 dB (floor"), "{line}");
        assert!(
            line.contains("keyframe 17 ms, [asynchronous, D3D11]"),
            "{line}"
        );
        assert!(line.ends_with("-- bitrate: half frame rate produced 2700 kbit/s for a target of 6000 kbit/s (45 %)"), "{line}");
        let passed = Verdict {
            failures: Vec::new(),
            measurement: measured(),
        };
        assert!(verdict_line(&passed).starts_with("PASS: "));
        // Nothing measured (did not open): dashes, no panic.
        let empty = Verdict {
            failures: vec![Failure::Encoder("did not open: E_FAIL".to_owned())],
            measurement: Measurement::default(),
        };
        assert_eq!(
            verdict_line(&empty),
            "FAIL: open -, first output -, - fps sustained, keyframe - -- encoder error: did not open: E_FAIL"
        );
    }

    #[test]
    fn the_report_lists_adapters_transforms_candidates_and_the_choice() {
        let size = TestSize {
            width: 1920,
            height: 1080,
            fps: 60,
            bitrate_bps: 6_000_000,
        };
        let report = Report {
            client: "2026.1121.400 (abc123)".to_owned(),
            windows: Some("10.0.22631.4460 (23H2)".to_owned()),
            adapters: vec![AdapterLine {
                name: "NVIDIA GeForce RTX 4070".to_owned(),
                vendor: 0x10de,
                device: 0x2786,
                driver: Some("32.0.15.6094".to_owned()),
                kind: "discrete".to_owned(),
                display: true,
            }],
            transforms: vec![TransformLine {
                name: "NVIDIA H.264 Encoder MFT".to_owned(),
                vendor: Some("VEN_10DE".to_owned()),
                hardware: true,
                asynchronous: true,
                adapter: Some("10de:2786".to_owned()),
            }],
            candidates: vec![CandidateLine {
                label: "NVIDIA H.264 Encoder MFT on NVIDIA GeForce RTX 4070".to_owned(),
                results: vec![
                    (
                        size,
                        Outcome::Cached(Cached {
                            passed: true,
                            summary: "PASS: ...".to_owned(),
                        }),
                    ),
                    (
                        size,
                        Outcome::Skipped("stuck: no answer after 20000 ms".to_owned()),
                    ),
                ],
            }],
            automatic: "software".to_owned(),
            prefer_hardware: "NVIDIA H.264 Encoder MFT on NVIDIA GeForce RTX 4070".to_owned(),
            notes: vec!["n".to_owned()],
            total_ms: Some(23_456),
        };
        let text = report.render();
        assert_eq!(
            text,
            "Flaxative hardware encoder check (client 2026.1121.400 (abc123))\n\
             windows: 10.0.22631.4460 (23H2)\n\
             adapter 0: NVIDIA GeForce RTX 4070 [10de:2786] discrete, driver 32.0.15.6094, display\n\
             H.264 encoder transform: NVIDIA H.264 Encoder MFT (VEN_10DE) hardware, asynchronous, adapter 10de:2786\n\
             candidate: NVIDIA H.264 Encoder MFT on NVIDIA GeForce RTX 4070\n\
             \x20 1920x1080 60 fps 6000 kbit/s: PASS (saved verdict): PASS: ...\n\
             \x20 1920x1080 60 fps 6000 kbit/s: NOT RUN: stuck: no answer after 20000 ms\n\
             automatic uses: software\n\
             prefer hardware uses: NVIDIA H.264 Encoder MFT on NVIDIA GeForce RTX 4070\n\
             note: n\n\
             took: 23.5 s\n"
        );
        let nothing = Report::default().render();
        assert!(nothing.contains("adapters: none found"));
        assert!(nothing.contains("H.264 encoder transforms: none found"));
    }
}
