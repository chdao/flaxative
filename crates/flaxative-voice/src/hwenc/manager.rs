//! The hardware encoders of this process (#888): found in the background, self-tested in the
//! background, never waited for beyond a bound.
//!
//! - **Discovery** (`Backend::discover`: DXGI adapters, the GPUs' kinds, the encoder
//!   transforms) runs once, on its own thread, the first time a share asks
//!   ([`Manager::prepare`]); never at start-up. One that has not finished within
//!   [`DISCOVERY_TIMEOUT`] counts as "no hardware encoder" for the rest of the run.
//! - **Self-tests** run one at a time on a tester thread, each bounded by
//!   `selftest::TIMEOUT`, for the encoder and resolution class a share asked for; the verdict
//!   is kept for the run and on disk (`cache`), keyed by adapter, driver and client version,
//!   so it runs once, not at every share.
//! - **A share** ([`Manager::plan`]) waits at most its bound for discovery, then takes the
//!   encoders whose verdict at its class passed, in the GPU order of
//!   `flaxative_core::voice::encoder_order`. One not tested yet is tested in the background and
//!   used from the next share on; the share in hand goes to software.
//! - **Mid-share**, a new size is checked against the verdicts only ([`Manager::verifier`]);
//!   an encoder given up during a share is not used again in the run.

#![cfg_attr(not(all(windows, feature = "mf-encoder")), allow(dead_code))]

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use flaxative_core::voice::{EncoderGpu, encoder_order};

use super::cache::{Cached, Key, Store};
use crate::gpu::LocalGpu;
use crate::rtc::pre_encoded::{EncoderConfig, EncoderStep, Fallback, Verifier};
use crate::selftest::{self, Verdict};

/// How long discovery may take before the hardware encoders count as absent for the run.
pub const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(15);

/// One hardware encoder: a transform of one GPU.
#[derive(Clone)]
pub(crate) struct Candidate {
    pub step: EncoderStep,
    /// `EncoderGpu::id` of its GPU.
    pub gpu: String,
    /// PCI ids, `10de:2484`, and the driver version: the disk cache's key.
    pub adapter: String,
    pub driver: String,
    /// The transform's friendly name.
    pub transform: String,
    /// What opens it, for a self-test in a child process (`None` in the tests' fakes).
    pub spec: Option<flaxative_mf::EncoderSpec>,
}

/// What discovery found.
#[derive(Clone, Default)]
pub(crate) struct Inventory {
    pub gpus: Vec<LocalGpu>,
    pub candidates: Vec<Candidate>,
    /// For the diagnostic.
    pub details: super::Details,
}

/// What finds and tests encoders: the Windows one, or the tests' fakes.
pub(crate) trait Backend: Send + Sync {
    /// Blocking; bounded by the caller.
    fn discover(&self) -> Inventory;
    /// Blocking; bounded by `selftest::run`.
    fn self_test(&self, candidate: &Candidate, config: EncoderConfig) -> Verdict;
}

/// A verdict as the run knows it: from a self-test of this run, or from the disk.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Known {
    pub passed: bool,
    pub summary: String,
    /// The numbers, when the test ran in this process.
    pub verdict: Option<Verdict>,
}

enum Phase {
    Idle,
    Running { since: Instant },
    Done(Arc<Inventory>),
}

struct State {
    phase: Phase,
    known: HashMap<(String, u8), Known>,
    broken: HashMap<String, String>,
    queue: VecDeque<(String, EncoderConfig)>,
    tester: bool,
    /// Configurations asked for before discovery finished.
    wanted: Vec<EncoderConfig>,
    listener: Option<Arc<dyn Fn() + Send + Sync>>,
}

struct Inner {
    backend: Arc<dyn Backend>,
    store: Option<Store>,
    discovery_timeout: Duration,
    state: Mutex<State>,
    changed: Condvar,
}

/// The hardware encoders of the process.
#[derive(Clone)]
pub(crate) struct Manager(Arc<Inner>);

/// The steps a share starts with, and why others are not among them.
#[derive(Debug, Default)]
pub(crate) struct Plan {
    pub steps: Vec<EncoderStep>,
    /// Encoders left out because their self-test failed or they were given up.
    pub skipped: Vec<Fallback>,
    /// Why no hardware encoder is in the plan when none is, for the log.
    pub reason: Option<String>,
}

impl Manager {
    pub(crate) fn new(backend: Arc<dyn Backend>, store: Option<Store>) -> Self {
        Self::with_timeout(backend, store, DISCOVERY_TIMEOUT)
    }

    pub(crate) fn with_timeout(
        backend: Arc<dyn Backend>,
        store: Option<Store>,
        discovery_timeout: Duration,
    ) -> Self {
        Self(Arc::new(Inner {
            backend,
            store,
            discovery_timeout,
            state: Mutex::new(State {
                phase: Phase::Idle,
                known: HashMap::new(),
                broken: HashMap::new(),
                queue: VecDeque::new(),
                tester: false,
                wanted: Vec::new(),
                listener: None,
            }),
            changed: Condvar::new(),
        }))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Called when a self-test passes (the codecs this process can encode in hardware
    /// changed). Replaces the previous one.
    pub(crate) fn set_listener(&self, listener: Option<Arc<dyn Fn() + Send + Sync>>) {
        self.lock().listener = listener;
    }

    /// Starts discovery if it has not, and the self-tests `config` needs once it is done.
    /// Never blocks.
    pub(crate) fn prepare(&self, config: EncoderConfig) {
        let mut state = self.lock();
        match &state.phase {
            Phase::Idle => {
                state.phase = Phase::Running {
                    since: Instant::now(),
                };
                state.wanted.push(config);
                drop(state);
                self.spawn_discovery();
            }
            Phase::Running { .. } => state.wanted.push(config),
            Phase::Done(inventory) => {
                let inventory = inventory.clone();
                self.enqueue(&mut state, &inventory, config);
            }
        }
    }

    fn spawn_discovery(&self) {
        let manager = self.clone();
        let spawned = std::thread::Builder::new()
            .name("fluxer-hwenc-discovery".to_owned())
            .spawn(move || {
                let started = Instant::now();
                let inventory = Arc::new(manager.0.backend.discover());
                tracing::info!(
                    took_ms = started.elapsed().as_millis(),
                    gpus = inventory.gpus.len(),
                    encoders = ?inventory.candidates.iter().map(|c| c.step.label.as_str()).collect::<Vec<_>>(),
                    "voice: hardware encoders found"
                );
                let mut state = manager.lock();
                state.phase = Phase::Done(inventory.clone());
                for config in std::mem::take(&mut state.wanted) {
                    manager.enqueue(&mut state, &inventory, config);
                }
                drop(state);
                manager.0.changed.notify_all();
            });
        if let Err(error) = spawned {
            tracing::warn!(%error, "voice: no thread to find the hardware encoders");
            self.lock().phase = Phase::Done(Arc::new(Inventory::default()));
            self.0.changed.notify_all();
        }
    }

    /// The verdict of `key` at `class`: its own, or a pass at a higher class (a larger or
    /// faster stream).
    fn known_at(state: &State, key: &str, class: u8) -> Option<Known> {
        if let Some(reason) = state.broken.get(key) {
            return Some(Known {
                passed: false,
                summary: format!("given up earlier in this run: {reason}"),
                verdict: None,
            });
        }
        if let Some(known) = state.known.get(&(key.to_owned(), class)) {
            return Some(known.clone());
        }
        state
            .known
            .iter()
            .find(|((other, tested), known)| other == key && *tested > class && known.passed)
            .map(|(_, known)| known.clone())
    }

    /// Queues the self-tests `config` needs and starts the tester.
    fn enqueue(&self, state: &mut State, inventory: &Inventory, config: EncoderConfig) {
        let class = selftest::class(config);
        for candidate in &inventory.candidates {
            let key = &candidate.step.key;
            if Self::known_at(state, key, class).is_some()
                || state
                    .queue
                    .iter()
                    .any(|(queued, c)| queued == key && selftest::class(*c) == class)
            {
                continue;
            }
            state.queue.push_back((key.clone(), config));
        }
        if !state.queue.is_empty() && !state.tester {
            state.tester = true;
            let manager = self.clone();
            let inventory = Arc::new(inventory.clone());
            let spawned = std::thread::Builder::new()
                .name("fluxer-hwenc-selftest".to_owned())
                .spawn(move || manager.test_queue(&inventory));
            if spawned.is_err() {
                state.tester = false;
            }
        }
    }

    fn cache_key<'a>(
        &'a self,
        candidate: &'a Candidate,
        class: u8,
    ) -> Option<(&'a Store, Key<'a>)> {
        let store = self.0.store.as_ref()?;
        Some((
            store,
            Key {
                client: &store.client,
                adapter: &candidate.adapter,
                driver: &candidate.driver,
                transform: &candidate.transform,
                class,
            },
        ))
    }

    /// The tester thread: one self-test at a time until the queue is empty. The test in
    /// progress stays at the front of the queue until its verdict is recorded, so a share
    /// asking meanwhile does not queue it again (#1542).
    fn test_queue(&self, inventory: &Inventory) {
        loop {
            let next = {
                let mut state = self.lock();
                match state.queue.front() {
                    Some(next) => next.clone(),
                    None => {
                        state.tester = false;
                        return;
                    }
                }
            };
            let (key, config) = next;
            let Some(candidate) = inventory.candidates.iter().find(|c| c.step.key == key) else {
                self.lock().queue.pop_front();
                continue;
            };
            let known = self.test_one(candidate, config);
            let passed = known.passed;
            let listener = {
                let mut state = self.lock();
                state.queue.pop_front();
                state.known.insert((key, selftest::class(config)), known);
                state.listener.clone()
            };
            self.0.changed.notify_all();
            if passed && let Some(listener) = listener {
                listener();
            }
        }
    }

    /// The verdict of `candidate` at `config`: from the disk, else a self-test (saved).
    pub(crate) fn test_one(&self, candidate: &Candidate, config: EncoderConfig) -> Known {
        let class = selftest::class(config);
        if let Some((store, key)) = self.cache_key(candidate, class)
            && let Some(cached) = store.load().get(&key)
        {
            tracing::info!(
                encoder = %candidate.step.label,
                class,
                passed = cached.passed,
                summary = %cached.summary,
                "voice: hardware encoder self-test verdict from the cache"
            );
            return Known {
                passed: cached.passed,
                summary: cached.summary.clone(),
                verdict: None,
            };
        }
        let verdict = self.0.backend.self_test(candidate, config);
        let summary = super::report::verdict_line(&verdict);
        if verdict.passed() {
            tracing::info!(encoder = %candidate.step.label, class, %summary, "voice: hardware encoder self-test passed");
        } else {
            tracing::warn!(encoder = %candidate.step.label, class, %summary, "voice: hardware encoder self-test failed; not used");
        }
        // A stuck test says nothing about the next start (the driver may have been busy):
        // not saved, tested again next run.
        let stuck = verdict
            .failures
            .iter()
            .any(|failure| matches!(failure, selftest::Failure::Timeout { .. }));
        if !stuck && let Some((store, key)) = self.cache_key(candidate, class) {
            store.save(
                &key,
                Cached {
                    passed: verdict.passed(),
                    summary: summary.clone(),
                },
            );
        }
        Known {
            passed: verdict.passed(),
            summary,
            verdict: Some(verdict),
        }
    }

    /// The inventory, waiting at most `wait` for discovery; `None` when it is not done (or
    /// stuck past its timeout).
    pub(crate) fn inventory(&self, wait: Duration) -> Option<Arc<Inventory>> {
        let deadline = Instant::now() + wait;
        let mut state = self.lock();
        loop {
            match &state.phase {
                Phase::Done(inventory) => return Some(inventory.clone()),
                Phase::Idle => return None,
                Phase::Running { since } => {
                    // Whichever comes first: the caller's bound, or discovery's own.
                    let until = deadline.min(*since + self.0.discovery_timeout);
                    let now = Instant::now();
                    if now >= until {
                        return None;
                    }
                    state = self
                        .0
                        .changed
                        .wait_timeout(state, until - now)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                }
            }
        }
    }

    /// The steps of a share at `config` with the "Encoding GPU" `picked`: never waits more
    /// than `wait` (see the module).
    pub(crate) fn plan(&self, config: EncoderConfig, picked: Option<&str>, wait: Duration) -> Plan {
        self.prepare(config);
        let Some(inventory) = self.inventory(wait) else {
            return Plan {
                reason: Some(format!(
                    "the hardware encoders are not found yet (waited {} ms); found in the \
                     background for the next share",
                    wait.as_millis()
                )),
                ..Plan::default()
            };
        };
        if inventory.candidates.is_empty() {
            return Plan {
                reason: Some("no hardware H.264 encoder transform".to_owned()),
                ..Plan::default()
            };
        }
        let gpus = crate::gpu::with_captured_display(inventory.gpus.clone());
        let public: Vec<EncoderGpu> = gpus.iter().map(|local| local.gpu.clone()).collect();
        let order = encoder_order(&public, picked);
        let class = selftest::class(config);
        let state = self.lock();
        let mut plan = Plan::default();
        let mut untested = Vec::new();
        for (index, _) in &order.steps {
            let gpu = &gpus[*index].gpu.id;
            for candidate in inventory.candidates.iter().filter(|c| &c.gpu == gpu) {
                match Self::known_at(&state, &candidate.step.key, class) {
                    Some(known) if known.passed => plan.steps.push(candidate.step.clone()),
                    Some(known) => plan.skipped.push(Fallback {
                        key: candidate.step.key.clone(),
                        from: candidate.step.label.clone(),
                        reason: format!("self-test failed: {}", known.summary),
                        to: None,
                    }),
                    None => untested.push(candidate.step.label.clone()),
                }
            }
        }
        // Each skipped step hands over to the next usable one, or to software.
        let first = plan.steps.first().map(|step| step.label.clone());
        for fallback in &mut plan.skipped {
            fallback.to.clone_from(&first);
        }
        if plan.steps.is_empty() {
            plan.reason = Some(if untested.is_empty() {
                "no hardware encoder passed its self-test".to_owned()
            } else {
                format!(
                    "not self-tested at this size yet ({}); tested in the background for the \
                     next share",
                    untested.join(", ")
                )
            });
        }
        plan
    }

    /// The check of a step at a new size mid-share: the verdicts only, never a test inline.
    pub(crate) fn verifier(&self) -> Verifier {
        let manager = self.clone();
        Box::new(move |step: &EncoderStep, config: EncoderConfig| {
            let known = Self::known_at(&manager.lock(), &step.key, selftest::class(config));
            match known {
                Some(known) if known.passed => Ok(()),
                Some(known) => Err(known.summary),
                None => {
                    manager.prepare(config);
                    Err("not self-tested at this size yet".to_owned())
                }
            }
        })
    }

    /// `key` failed during a share: not used again in this run.
    pub(crate) fn mark_broken(&self, key: &str, reason: &str) {
        self.lock().broken.insert(key.to_owned(), reason.to_owned());
    }

    /// Whether some hardware encoder passed a self-test and was not given up since.
    pub(crate) fn any_passed(&self) -> bool {
        let state = self.lock();
        state
            .known
            .iter()
            .any(|((key, _), known)| known.passed && !state.broken.contains_key(key))
    }

    /// The GPUs, once discovery is done (never waits).
    pub(crate) fn gpus(&self) -> Vec<LocalGpu> {
        match &self.lock().phase {
            Phase::Done(inventory) => inventory.gpus.clone(),
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests;
