//! The Windows backend of the hardware encoders: DXGI adapters, wgpu's view of their kinds,
//! MediaFoundation's H.264 encoder transforms (`flaxative_mf`), and the self-test with FFmpeg's
//! decoder; and the diagnostic built on them.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::isolate;

use flaxative_core::voice::{EncoderGpu, GpuKind, encoder_order};
use flaxative_mf::EncoderSpec;

use super::manager::{Backend, Candidate, Inventory};
use super::report::{AdapterLine, CandidateLine, Outcome, Report, TestSize, TransformLine};
use super::{CHECK_BUDGET, Details, WINDOWS_HARDWARE_BY_DEFAULT, check_sizes, store};
use crate::gpu::rules;
use crate::rtc::pre_encoded::{EncoderConfig, EncoderStep};
use crate::selftest::{self, Verdict};

pub(crate) struct WindowsBackend;

impl Backend for WindowsBackend {
    fn discover(&self) -> Inventory {
        discover()
    }

    /// In a child process of the application when it set one (#888: a crash takes only the
    /// child down); in this process otherwise.
    fn self_test(&self, candidate: &Candidate, config: EncoderConfig) -> Verdict {
        if let (Some(program), Some(spec)) = (isolate::program(), &candidate.spec) {
            let mut command = std::process::Command::new(program);
            command.args(isolate::child_args(spec, config));
            return isolate::run_child(command, config, CHILD_TIMEOUT);
        }
        in_process(&candidate.step, config)
    }
}

/// How long a self-test child may take: the test's own bound, plus starting the process.
const CHILD_TIMEOUT: Duration = Duration::from_secs(selftest::TIMEOUT.as_secs() + 15);

/// The self-test in this process.
fn in_process(step: &EncoderStep, config: EncoderConfig) -> Verdict {
    selftest::run(
        step.factory.clone(),
        config,
        crate::mf_encoder::decoder(),
        selftest::TIMEOUT,
    )
}

/// The self-test child's work (`isolate::CHILD_FLAG`): the self-test of `spec` at `config`
/// in this process, the verdict printed; its exit code.
pub(crate) fn child(spec: EncoderSpec, config: EncoderConfig) -> i32 {
    flaxative_mf::diag::install_crash_reporter();
    // Each encoder step on stdout as it happens: the parent quotes the last ones if this
    // process dies.
    flaxative_mf::diag::set_trace(true);
    let step = crate::mf_encoder::step(spec, "child", "child");
    let verdict = in_process(&step, config);
    print!("{}", isolate::render(&verdict));
    let _ = std::io::Write::flush(&mut std::io::stdout());
    0
}

fn kind_word(kind: GpuKind) -> &'static str {
    kind.word()
}

/// Adapters, transforms, GPUs and the candidates on them. Blocking (loads the transforms'
/// DLLs, makes a DirectX 12 instance): only ever on the discovery thread.
fn discover() -> Inventory {
    let adapters = flaxative_mf::adapters();
    let hardware: Vec<u64> = adapters
        .iter()
        .filter(|adapter| !adapter.software && adapter.vendor != rules::MICROSOFT)
        .map(|adapter| adapter.luid)
        .collect();
    let transforms = flaxative_mf::transforms(&hardware, true);
    let kinds = crate::gpu::windows_kinds();
    let primary = crate::gpu::primary_output();
    let rule_adapters: Vec<rules::Adapter> = adapters
        .iter()
        .map(|adapter| rules::Adapter {
            luid: adapter.luid,
            vendor: adapter.vendor,
            device: adapter.device,
            name: adapter.name.clone(),
            software: adapter.software,
            outputs: adapter.outputs.clone(),
        })
        .collect();
    let rule_transforms: Vec<rules::Transform> = transforms
        .iter()
        .filter(|transform| transform.hardware)
        .map(|transform| rules::Transform {
            name: transform.name.clone(),
            vendor: transform.vendor.clone(),
            luid: transform.luid,
        })
        .collect();
    let display = rules::display_adapter(&rule_adapters, None, primary.as_deref());
    let found = rules::gpus(&rule_adapters, &kinds, display, &rule_transforms);
    let mut candidates = Vec::new();
    for (local, own) in &found {
        let Some(adapter) = adapters.iter().find(|a| Some(a.luid) == local.luid) else {
            continue;
        };
        for transform in own {
            let spec = EncoderSpec {
                luid: transform.luid,
                name: transform.name.clone(),
                hardware: true,
            };
            candidates.push(Candidate {
                step: crate::mf_encoder::step(spec.clone(), &local.gpu.id, &local.gpu.name),
                spec: Some(spec),
                gpu: local.gpu.id.clone(),
                adapter: format!("{:04x}:{:04x}", adapter.vendor, adapter.device),
                driver: adapter
                    .driver_version
                    .clone()
                    .unwrap_or_else(|| "unknown".to_owned()),
                transform: transform.name.clone(),
            });
        }
    }
    let gpus: Vec<_> = found.into_iter().map(|(local, _)| local).collect();
    let details = Details {
        windows: flaxative_mf::windows_build(),
        adapters: adapters
            .iter()
            .map(|adapter| {
                let local = gpus.iter().find(|local| local.luid == Some(adapter.luid));
                AdapterLine {
                    name: adapter.name.clone(),
                    vendor: adapter.vendor,
                    device: adapter.device,
                    driver: adapter.driver_version.clone(),
                    kind: if adapter.software || adapter.vendor == rules::MICROSOFT {
                        "software".to_owned()
                    } else {
                        local
                            .map_or("unknown", |local| kind_word(local.gpu.kind))
                            .to_owned()
                    },
                    display: local.is_some_and(|local| local.gpu.display),
                }
            })
            .collect(),
        transforms: transforms
            .iter()
            .map(|transform| TransformLine {
                name: transform.name.clone(),
                vendor: transform.vendor.clone(),
                hardware: transform.hardware,
                asynchronous: transform.asynchronous,
                adapter: transform.luid.and_then(|luid| {
                    adapters
                        .iter()
                        .find(|adapter| adapter.luid == luid)
                        .map(|adapter| format!("{:04x}:{:04x}", adapter.vendor, adapter.device))
                }),
            })
            .collect(),
    };
    Inventory {
        gpus,
        candidates,
        details,
    }
}

/// The candidate "Prefer hardware" would use: the first in the automatic GPU order that
/// passed at every size of the check.
fn first_passing(inventory: &Inventory, passed: &dyn Fn(&str) -> bool) -> Option<String> {
    let public: Vec<EncoderGpu> = inventory
        .gpus
        .iter()
        .map(|local| local.gpu.clone())
        .collect();
    let order = encoder_order(&public, None);
    order.steps.iter().find_map(|(index, _)| {
        let gpu = &public[*index].id;
        inventory
            .candidates
            .iter()
            .filter(|candidate| &candidate.gpu == gpu)
            .find(|candidate| passed(&candidate.step.key))
            .map(|candidate| candidate.step.label.clone())
    })
}

/// Discovery on its own thread, bounded.
fn discover_bounded(timeout: Duration) -> Option<Inventory> {
    let (done, result) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("fluxer-hwenc-check".to_owned())
        .spawn(move || {
            let _ = done.send(discover());
        });
    spawned.ok()?;
    result.recv_timeout(timeout).ok()
}

/// The diagnostic: with `test`, each candidate self-tested at each size (fresh, saved to the
/// cache); without, the saved verdicts only.
pub(crate) fn check(client: &str, test: bool) -> Report {
    let started = Instant::now();
    let mut report = Report {
        client: client.to_owned(),
        windows: flaxative_mf::windows_build(),
        ..Report::default()
    };
    let Some(inventory) = discover_bounded(super::manager::DISCOVERY_TIMEOUT) else {
        report.notes.push(format!(
            "finding the adapters and encoder transforms did not finish within {} s",
            super::manager::DISCOVERY_TIMEOUT.as_secs()
        ));
        report.automatic = "software".to_owned();
        report.prefer_hardware = "software (nothing found)".to_owned();
        report.total_ms = Some(started.elapsed().as_millis() as u64);
        return report;
    };
    report.windows.clone_from(&inventory.details.windows);
    report.adapters = inventory.details.adapters.clone();
    report.transforms = inventory.details.transforms.clone();
    let deadline = started + CHECK_BUDGET;
    let sizes: Vec<TestSize> = check_sizes();
    let mut passed_all: Vec<String> = Vec::new();
    for candidate in &inventory.candidates {
        let mut line = CandidateLine {
            label: candidate.step.label.clone(),
            results: Vec::new(),
        };
        let mut all = true;
        let mut stuck = false;
        for size in &sizes {
            let config = EncoderConfig {
                width: size.width,
                height: size.height,
                fps: size.fps,
                bitrate_bps: size.bitrate_bps,
            };
            let outcome = if !test {
                cached(candidate, config)
            } else if stuck {
                Outcome::Skipped("stuck at the previous size".to_owned())
            } else if Instant::now() >= deadline {
                Outcome::Skipped(format!(
                    "the check's {} s were used up",
                    CHECK_BUDGET.as_secs()
                ))
            } else {
                let verdict = WindowsBackend.self_test(candidate, config);
                stuck = verdict
                    .failures
                    .iter()
                    .any(|failure| matches!(failure, selftest::Failure::Timeout { .. }));
                // Saved like a share's test would (a stuck one is not).
                if !stuck {
                    save(candidate, config, &verdict);
                }
                Outcome::Tested(Box::new(verdict))
            };
            all &= match &outcome {
                Outcome::Tested(verdict) => verdict.passed(),
                Outcome::Cached(cached) => cached.passed,
                Outcome::Skipped(_) => false,
            };
            line.results.push((*size, outcome));
        }
        if all {
            passed_all.push(candidate.step.key.clone());
        }
        report.candidates.push(line);
    }
    let prefer = first_passing(&inventory, &|key| passed_all.iter().any(|k| k == key));
    report.prefer_hardware = prefer.clone().map_or_else(
        || "software (no hardware encoder passed)".to_owned(),
        |label| format!("{label} (experimental on Windows)"),
    );
    report.automatic = if WINDOWS_HARDWARE_BY_DEFAULT {
        prefer.unwrap_or_else(|| "software".to_owned())
    } else {
        "software (Windows hardware encoding is used only with \"Prefer hardware\" for now)"
            .to_owned()
    };
    if inventory.candidates.is_empty() {
        report
            .notes
            .push("no hardware H.264 encoder transform on this machine".to_owned());
    }
    if !test {
        report.notes.push(
            "saved self-test verdicts only; run `flaxative --check-hardware-encoder` to test"
                .to_owned(),
        );
    }
    report.total_ms = Some(started.elapsed().as_millis() as u64);
    report
}

/// The saved verdict of `candidate` at `config`, if any.
fn cached(candidate: &Candidate, config: EncoderConfig) -> Outcome {
    let Some(store) = store() else {
        return Outcome::Skipped("no saved verdicts".to_owned());
    };
    let key = super::cache::Key {
        client: &store.client,
        adapter: &candidate.adapter,
        driver: &candidate.driver,
        transform: &candidate.transform,
        class: selftest::class(config),
    };
    match store.load().get(&key) {
        Some(cached) => Outcome::Cached(cached.clone()),
        None => Outcome::Skipped("not tested with this client and driver yet".to_owned()),
    }
}

fn save(candidate: &Candidate, config: EncoderConfig, verdict: &Verdict) {
    let Some(store) = store() else {
        return;
    };
    let key = super::cache::Key {
        client: &store.client,
        adapter: &candidate.adapter,
        driver: &candidate.driver,
        transform: &candidate.transform,
        class: selftest::class(config),
    };
    store.save(
        &key,
        super::cache::Cached {
            passed: verdict.passed(),
            summary: super::report::verdict_line(verdict),
        },
    );
}
