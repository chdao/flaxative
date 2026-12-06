//! How a transform is driven, as Microsoft documents it (#888).
//!
//! Asynchronous transforms ("Asynchronous MFTs",
//! <https://learn.microsoft.com/en-us/windows/win32/medfound/asynchronous-mfts>), which every
//! hardware transform is ("Hardware MFTs must use the new asynchronous processing model",
//! <https://learn.microsoft.com/en-us/windows/win32/medfound/hardware-mfts>):
//!
//! - "For each METransformNeedInput event, the client calls ProcessInput"; a call that does
//!   not answer one "must return MF_E_NOTACCEPTING". So input is queued here and given only
//!   against an event's credit ([`AsyncDriver`]); a queue longer than its bound drops the
//!   oldest frame (a keyframe asked for on it moves to the next one).
//! - "For each METransformHaveOutput event, the client calls ProcessOutput… at any other time,
//!   the method returns E_UNEXPECTED": exactly one `ProcessOutput` per event.
//! - An event whose status is a failure ends the encoder.
//!
//! Synchronous transforms (the software ones; the CI runner's): `ProcessInput`, then
//! `ProcessOutput` until `MF_E_TRANSFORM_NEED_MORE_INPUT`; a transform that answers
//! `MF_E_NOTACCEPTING` is emptied first ([`sync_encode`]).
//!
//! Pure: the Windows transform implements [`Transform`]; the tests fake one that enforces the
//! rules above.

use std::collections::VecDeque;

use crate::Output;

/// `MF_E_NOTACCEPTING`.
pub const MF_E_NOTACCEPTING: i32 = 0xC00D_36B5_u32 as i32;
/// `MF_E_TRANSFORM_NEED_MORE_INPUT`.
pub const MF_E_TRANSFORM_NEED_MORE_INPUT: i32 = 0xC00D_6D72_u32 as i32;
/// `E_UNEXPECTED`.
pub const E_UNEXPECTED: i32 = 0x8000_FFFF_u32 as i32;

/// A failed call: what was called and its `HRESULT`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    pub context: &'static str,
    pub code: i32,
}

/// What one `ProcessOutput` gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pulled {
    Output(Output),
    /// `MF_E_TRANSFORM_NEED_MORE_INPUT` (synchronous transforms).
    NeedMoreInput,
    /// Nothing this time (an empty sample, a format change answered).
    Nothing,
}

/// A frame waiting for the transform, and whether it must be an IDR.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Queued<I> {
    pub input: I,
    pub keyframe: bool,
}

/// The calls of a transform the drivers make.
pub trait Transform {
    type Input;
    /// `ProcessInput`, after `CODECAPI_AVEncVideoForceKeyFrame` when `keyframe`.
    fn process_input(&mut self, input: Queued<Self::Input>) -> Result<(), Fault>;
    /// One `ProcessOutput`.
    fn process_output(&mut self) -> Result<Pulled, Fault>;
}

/// An event of an asynchronous transform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    NeedInput,
    HaveOutput,
    DrainComplete,
    /// Any event whose status is a failure.
    Failed(i32),
    /// Another event type (markers, format changes announced): ignored.
    Other(u32),
}

/// The client side of an asynchronous transform: input credits and the input queue.
#[derive(Debug)]
pub struct AsyncDriver<I> {
    credits: u32,
    queue: VecDeque<Queued<I>>,
    max_queued: usize,
    dropped: u64,
}

impl<I> AsyncDriver<I> {
    /// A driver queueing at most `max_queued` frames (at least one).
    #[must_use]
    pub fn new(max_queued: usize) -> Self {
        Self {
            credits: 0,
            queue: VecDeque::new(),
            max_queued: max_queued.max(1),
            dropped: 0,
        }
    }

    /// Frames dropped because the transform did not ask for them in time.
    #[must_use]
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Frames waiting.
    #[must_use]
    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    /// `METransformNeedInput` events not answered yet.
    #[must_use]
    pub fn credits(&self) -> u32 {
        self.credits
    }

    /// Queues `input` and gives the transform what it asked for.
    pub fn submit<T: Transform<Input = I>>(
        &mut self,
        input: I,
        keyframe: bool,
        transform: &mut T,
    ) -> Result<(), Fault> {
        self.queue.push_back(Queued { input, keyframe });
        while self.queue.len() > self.max_queued {
            if let Some(old) = self.queue.pop_front() {
                self.dropped += 1;
                if old.keyframe
                    && let Some(next) = self.queue.front_mut()
                {
                    next.keyframe = true;
                }
            }
        }
        self.feed(transform)
    }

    fn feed<T: Transform<Input = I>>(&mut self, transform: &mut T) -> Result<(), Fault> {
        while self.credits > 0 {
            let Some(next) = self.queue.pop_front() else {
                break;
            };
            self.credits -= 1;
            transform.process_input(next)?;
        }
        Ok(())
    }

    /// Answers one event; what came out goes to `out`.
    pub fn on_event<T: Transform<Input = I>>(
        &mut self,
        event: Event,
        transform: &mut T,
        out: &mut Vec<Output>,
    ) -> Result<(), Fault> {
        match event {
            Event::NeedInput => {
                self.credits = self.credits.saturating_add(1);
                self.feed(transform)
            }
            Event::HaveOutput => {
                if let Pulled::Output(output) = transform.process_output()? {
                    out.push(output);
                }
                Ok(())
            }
            Event::Failed(code) => Err(Fault {
                context: "encoder event",
                code,
            }),
            Event::DrainComplete | Event::Other(_) => Ok(()),
        }
    }
}

/// The times of the frames given to a transform and not out yet, so that each output carries
/// the time of the frame it encodes even from a transform that shifts its timestamps (Wine's
/// does, by an hour): an output whose time is one given takes it (frames before it were
/// dropped); one whose time is unknown takes the oldest (no B-frames: outputs come in input
/// order).
#[derive(Clone, Debug, Default)]
pub struct PendingTimes {
    times: VecDeque<i64>,
}

impl PendingTimes {
    /// At most this many are remembered.
    const MAX: usize = 64;

    pub fn given(&mut self, time_hns: i64) {
        self.times.push_back(time_hns);
        while self.times.len() > Self::MAX {
            self.times.pop_front();
        }
    }

    pub fn restamp(&mut self, outputs: &mut [Output]) {
        for output in outputs {
            if let Some(index) = self.times.iter().position(|t| *t == output.time_hns) {
                self.times.drain(..=index);
            } else if let Some(oldest) = self.times.pop_front() {
                output.time_hns = oldest;
            }
        }
    }
}

/// One frame through a synchronous transform: what came out.
pub fn sync_encode<T: Transform>(
    transform: &mut T,
    input: Queued<T::Input>,
) -> Result<Vec<Output>, Fault>
where
    T::Input: Clone,
{
    let mut out = Vec::new();
    match transform.process_input(input.clone()) {
        Ok(()) => {}
        Err(fault) if fault.code == MF_E_NOTACCEPTING => {
            // Full: take what is ready, then give the frame again.
            pull_all(transform, &mut out)?;
            transform.process_input(input)?;
        }
        Err(fault) => return Err(fault),
    }
    pull_all(transform, &mut out)?;
    Ok(out)
}

/// `ProcessOutput` until the transform needs input; bounded, in case one never says so.
fn pull_all<T: Transform>(transform: &mut T, out: &mut Vec<Output>) -> Result<(), Fault> {
    for _ in 0..64 {
        match transform.process_output()? {
            Pulled::Output(output) => out.push(output),
            Pulled::NeedMoreInput | Pulled::Nothing => return Ok(()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An asynchronous transform that holds the documented rules: input only against a
    /// `NeedInput` it sent, output only after a `HaveOutput` it sent, `depth` frames in flight.
    struct FakeAsync {
        events: VecDeque<Event>,
        asked: u32,
        ready: VecDeque<Output>,
        announced: u32,
        inputs: Vec<(u32, bool)>,
        violations: Vec<&'static str>,
        /// Frames given and not yet out.
        in_flight: VecDeque<(u32, bool)>,
        depth: usize,
    }

    impl FakeAsync {
        fn new(depth: usize) -> Self {
            let mut fake = Self {
                events: VecDeque::new(),
                asked: 0,
                ready: VecDeque::new(),
                announced: 0,
                inputs: Vec::new(),
                violations: Vec::new(),
                in_flight: VecDeque::new(),
                depth,
            };
            // START_OF_STREAM: it asks for as many frames as its pipeline holds.
            for _ in 0..depth {
                fake.ask();
            }
            fake
        }

        fn ask(&mut self) {
            self.asked += 1;
            self.events.push_back(Event::NeedInput);
        }

        /// The hardware finishes the oldest frame.
        fn finish_one(&mut self) {
            if let Some((n, keyframe)) = self.in_flight.pop_front() {
                self.ready.push_back(Output {
                    data: vec![n as u8],
                    clean_point: keyframe,
                    time_hns: i64::from(n),
                    header: Vec::new(),
                });
                self.announced += 1;
                self.events.push_back(Event::HaveOutput);
                self.ask();
            }
        }
    }

    impl Transform for FakeAsync {
        type Input = u32;
        fn process_input(&mut self, input: Queued<u32>) -> Result<(), Fault> {
            if self.asked == 0 {
                self.violations.push("ProcessInput without NeedInput");
                return Err(Fault {
                    context: "ProcessInput",
                    code: MF_E_NOTACCEPTING,
                });
            }
            self.asked -= 1;
            self.inputs.push((input.input, input.keyframe));
            self.in_flight.push_back((input.input, input.keyframe));
            assert!(self.in_flight.len() <= self.depth);
            Ok(())
        }
        fn process_output(&mut self) -> Result<Pulled, Fault> {
            if self.announced == 0 {
                self.violations.push("ProcessOutput without HaveOutput");
                return Err(Fault {
                    context: "ProcessOutput",
                    code: E_UNEXPECTED,
                });
            }
            self.announced -= 1;
            Ok(self
                .ready
                .pop_front()
                .map_or(Pulled::Nothing, Pulled::Output))
        }
    }

    /// Delivers the fake's pending events to the driver.
    fn pump(driver: &mut AsyncDriver<u32>, fake: &mut FakeAsync, out: &mut Vec<Output>) {
        while let Some(event) = fake.events.pop_front() {
            driver.on_event(event, fake, out).expect("no fault");
        }
    }

    #[test]
    fn input_waits_for_need_input_and_output_follows_have_output() {
        let mut fake = FakeAsync::new(1);
        let mut driver = AsyncDriver::new(2);
        let mut out = Vec::new();
        // A frame before any event: queued, not given.
        driver.submit(0, true, &mut fake).unwrap();
        assert!(fake.inputs.is_empty());
        pump(&mut driver, &mut fake, &mut out);
        assert_eq!(fake.inputs, [(0, true)]);
        for n in 1..10 {
            fake.finish_one();
            pump(&mut driver, &mut fake, &mut out);
            driver.submit(n, false, &mut fake).unwrap();
        }
        assert!(fake.violations.is_empty(), "{:?}", fake.violations);
        let times: Vec<i64> = out.iter().map(|output| output.time_hns).collect();
        assert_eq!(times, (0..9).collect::<Vec<_>>());
        assert!(out[0].clean_point);
        assert_eq!(driver.dropped(), 0);
    }

    #[test]
    fn a_slow_transform_drops_the_oldest_frames_but_keeps_the_keyframe() {
        let mut fake = FakeAsync::new(1);
        let mut driver = AsyncDriver::new(2);
        let mut out = Vec::new();
        pump(&mut driver, &mut fake, &mut out);
        driver.submit(0, false, &mut fake).unwrap();
        // The transform is busy with 0; 1 (a keyframe), 2, 3 arrive.
        driver.submit(1, true, &mut fake).unwrap();
        driver.submit(2, false, &mut fake).unwrap();
        driver.submit(3, false, &mut fake).unwrap();
        assert_eq!(driver.dropped(), 1);
        assert_eq!(driver.queued(), 2);
        fake.finish_one();
        pump(&mut driver, &mut fake, &mut out);
        // 1 was dropped; its keyframe went to 2.
        assert_eq!(fake.inputs, [(0, false), (2, true)]);
        assert!(fake.violations.is_empty(), "{:?}", fake.violations);
    }

    fn output(time_hns: i64) -> Output {
        Output {
            data: vec![1],
            clean_point: false,
            time_hns,
            header: Vec::new(),
        }
    }

    #[test]
    fn outputs_carry_the_times_of_their_frames() {
        let mut pending = PendingTimes::default();
        for t in [0, 10, 20, 30] {
            pending.given(t);
        }
        // Exact times are kept, and frames before one (dropped) are forgotten.
        let mut outs = [output(0), output(20)];
        pending.restamp(&mut outs);
        assert_eq!(outs.map(|o| o.time_hns), [0, 20]);
        // A shifted time takes the oldest frame's.
        let mut outs = [output(36_000_000_000_030)];
        pending.restamp(&mut outs);
        assert_eq!(outs[0].time_hns, 30);
        // Nothing pending: left as it is.
        let mut outs = [output(99)];
        pending.restamp(&mut outs);
        assert_eq!(outs[0].time_hns, 99);
        for t in 0..100 {
            pending.given(t);
        }
        assert_eq!(pending.times.len(), PendingTimes::MAX);
    }

    #[test]
    fn a_failed_event_is_a_fault_and_other_events_are_ignored() {
        let mut fake = FakeAsync::new(1);
        let mut driver: AsyncDriver<u32> = AsyncDriver::new(1);
        let mut out = Vec::new();
        assert!(
            driver
                .on_event(Event::Other(601), &mut fake, &mut out)
                .is_ok()
        );
        assert!(
            driver
                .on_event(Event::DrainComplete, &mut fake, &mut out)
                .is_ok()
        );
        let fault = driver
            .on_event(Event::Failed(0x887A_0005_u32 as i32), &mut fake, &mut out)
            .unwrap_err();
        assert_eq!(fault.code, 0x887A_0005_u32 as i32, "device removed");
    }

    #[test]
    fn credits_accumulate_until_input_comes() {
        let mut fake = FakeAsync::new(3);
        let mut driver = AsyncDriver::new(4);
        let mut out = Vec::new();
        pump(&mut driver, &mut fake, &mut out);
        assert_eq!(driver.credits(), 3);
        for n in 0..3 {
            driver.submit(n, false, &mut fake).unwrap();
        }
        assert_eq!(driver.credits(), 0);
        assert_eq!(fake.inputs.len(), 3);
        driver.submit(3, false, &mut fake).unwrap();
        assert_eq!(driver.queued(), 1, "waits for the next NeedInput");
        assert!(fake.violations.is_empty());
    }

    /// A synchronous transform holding one frame back, refusing input while full.
    struct FakeSync {
        held: VecDeque<u32>,
        capacity: usize,
        refused: u32,
    }

    impl Transform for FakeSync {
        type Input = u32;
        fn process_input(&mut self, input: Queued<u32>) -> Result<(), Fault> {
            if self.held.len() >= self.capacity {
                self.refused += 1;
                return Err(Fault {
                    context: "ProcessInput",
                    code: MF_E_NOTACCEPTING,
                });
            }
            self.held.push_back(input.input);
            Ok(())
        }
        fn process_output(&mut self) -> Result<Pulled, Fault> {
            // Gives a frame only when two are held (one frame of delay).
            if self.held.len() < 2 {
                return Ok(Pulled::NeedMoreInput);
            }
            let n = self.held.pop_front().unwrap_or_default();
            Ok(Pulled::Output(Output {
                data: vec![n as u8],
                clean_point: false,
                time_hns: i64::from(n),
                header: Vec::new(),
            }))
        }
    }

    #[test]
    fn the_synchronous_path_pulls_until_more_input_is_needed() {
        let mut fake = FakeSync {
            held: VecDeque::new(),
            capacity: 2,
            refused: 0,
        };
        let mut times = Vec::new();
        for n in 0..5 {
            let out = sync_encode(
                &mut fake,
                Queued {
                    input: n,
                    keyframe: n == 0,
                },
            )
            .unwrap();
            times.extend(out.iter().map(|output| output.time_hns));
        }
        assert_eq!(times, [0, 1, 2, 3]);
        // Full and never emptied by itself: emptied, then given again.
        let mut full = FakeSync {
            held: VecDeque::from([7, 8]),
            capacity: 2,
            refused: 0,
        };
        // Its outputs come only with two held; it refuses the third.
        let out = sync_encode(
            &mut full,
            Queued {
                input: 9,
                keyframe: false,
            },
        )
        .unwrap();
        assert_eq!(full.refused, 1);
        assert_eq!(
            out.iter().map(|o| o.time_hns).collect::<Vec<_>>(),
            [7, 8],
            "{out:?}"
        );
    }
}
