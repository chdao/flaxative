//! Identifiers the store hands to the runtime and gets back in later events.

/// Identifies one [`Effect::Api`](crate::Effect::Api) request. The runtime echoes it in
/// [`CoreEvent::EffectFailed`](crate::CoreEvent::EffectFailed) when the request fails, so
/// the reducer that issued the request can tell which one it was. Ids are unique per
/// [`Client`](crate::Client), across all its accounts, and never reused (one counter for
/// effects and timers, multi-instance plan Task 9); a store on its own
/// ([`App::apply`](crate::App::apply)) counts with a counter of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EffectId(pub u64);

/// Identifies a timer started with [`Effect::Schedule`](crate::Effect::Schedule); the runtime
/// sends it back as [`CoreEvent::Timer`](crate::CoreEvent::Timer) once the delay has passed.
/// What a given id means is up to the reducer that scheduled it. Scheduling an id again
/// before it fired does not cancel the earlier timer; reducers ignore timers that are no
/// longer relevant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TimerId(pub u64);
