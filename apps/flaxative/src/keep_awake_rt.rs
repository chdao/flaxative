//! Keeping the display awake while the own screen share runs, a stream is watched or a
//! camera is shown (#913); the last two only while the window is shown (#916).
//!
//! `flaxative-core` decides (`selectors::keep_awake_demand`: the reasons, and what they are
//! about) for the call's account (`ClientView::call_app`, multi-instance spec §8: the call, its
//! share, watched streams and cameras are that account's, whichever account is in front; #1397)
//! and the window; [`follow`] watches the published client snapshots and hands every change of
//! the demand to a
//! thread of its own, which holds a `flaxative_platform::keep_awake::Inhibition` while the display
//! must stay awake: acquiring and releasing block (a D-Bus round trip on Linux), so they stay
//! off the runtime's threads. One inhibition at most is held, acquired once per stretch and
//! released once.
//!
//! The snapshots are seen only now and then: several states can pass between two looks, so a
//! share stopped and started again may never show the display as free in between. The rules
//! therefore follow the latest demand, never the steps:
//!
//! - the display free: release what is held (the last look always wins, so a release cannot be
//!   missed and a hold cannot outlive the demand);
//! - the display wanted and nothing held: ask the system when the demand is new (a new
//!   generation: the reasons, the share's stage or the watched streams changed), and when the
//!   last refusal's wait is over: [`RETRY_AFTER`], 5 s, 15 s, then every 60 s, so that an
//!   inhibitor that was not up yet (a portal starting after the client at login) is taken
//!   once it is;
//! - the display wanted and an inhibition held: keep it, whatever changes.
//!
//! The inhibition is released when the demand ends, and on every way out of the runtime: the
//! task is aborted at shutdown, or ends when the snapshots' sender goes (the runtime task
//! ended, a panic included); either way the thread's channel closes and it drops the
//! inhibition. A process that dies takes its bus connection or power request handle with it,
//! which ends the inhibition too.

use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use flaxative_core::selectors::{KeepAwakeDemand, keep_awake_demand};
use flaxative_platform::keep_awake::{Inhibition, KeepAwake};
use tokio::sync::watch;

use flaxative_core::ClientSnapshot;

/// How long a refused or failed inhibition waits before it is asked for again, by the number
/// of refusals so far; the last wait repeats.
pub const RETRY_AFTER: [Duration; 3] = [
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(60),
];

/// Keeps the display awake with `keeper` while the snapshots say so, until they end. A refused
/// inhibition is asked for again after the waits of `retry` (the last one repeats; empty:
/// [`RETRY_AFTER`]).
pub(crate) async fn follow(
    keeper: Arc<dyn KeepAwake>,
    retry: Vec<Duration>,
    mut snapshots: watch::Receiver<Arc<ClientSnapshot>>,
) {
    let Some(holder) = Holder::start(keeper, retry) else {
        return;
    };
    let mut last: Option<KeepAwakeDemand> = None;
    let mut generation = 0;
    loop {
        let demand = demand_of(&snapshots.borrow_and_update());
        if last.as_ref() != Some(&demand) {
            generation += 1;
            let wish = Wish {
                awake: demand.awake(),
                generation,
            };
            if !holder.send(wish) {
                return;
            }
            last = Some(demand);
        }
        if snapshots.changed().await.is_err() {
            return;
        }
    }
}

/// What keeps the display awake in `client`: the call's account's voice (its owner, else the
/// account on its way into a call, else the one shown) and the window.
fn demand_of(client: &ClientSnapshot) -> KeepAwakeDemand {
    let view = client.view();
    let call = view
        .call_app()
        .map_or_else(|| &**client.shown().1, |(_, app)| app);
    keep_awake_demand(&call.voice, &client.machine.shell.window)
}

/// The latest demand, as the holder needs it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Wish {
    /// The display must stay awake.
    awake: bool,
    /// Counts the demands: a new one is asked for at once even after a refusal.
    generation: u64,
}

/// The thread holding the inhibition. Dropping this closes its channel: it releases what it
/// holds and ends.
struct Holder {
    wishes: mpsc::Sender<Wish>,
}

impl Holder {
    fn start(keeper: Arc<dyn KeepAwake>, retry: Vec<Duration>) -> Option<Self> {
        let (wishes, received) = mpsc::channel::<Wish>();
        let spawned = std::thread::Builder::new()
            .name("fluxer-keep-awake".to_owned())
            .spawn(move || hold(keeper.as_ref(), Hold::new(retry), &received));
        match spawned {
            Ok(_) => Some(Self { wishes }),
            Err(error) => {
                tracing::warn!(%error, "cannot start the keep-awake thread; the display may sleep");
                None
            }
        }
    }

    /// Whether the thread is still there.
    fn send(&self, wish: Wish) -> bool {
        self.wishes.send(wish).is_ok()
    }
}

fn hold(keeper: &dyn KeepAwake, mut state: Hold, wishes: &mpsc::Receiver<Wish>) {
    loop {
        let received = match state.retry_at {
            Some(at) => wishes.recv_timeout(at.saturating_duration_since(Instant::now())),
            None => wishes
                .recv()
                .map_err(|mpsc::RecvError| mpsc::RecvTimeoutError::Disconnected),
        };
        match received {
            Ok(mut wish) => {
                // Only the latest wish counts.
                while let Ok(later) = wishes.try_recv() {
                    wish = later;
                }
                state.wish = wish;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            // The runtime is gone: what is held is released with `state`.
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
        state.settle(keeper, Instant::now());
    }
}

/// What the holder thread knows; the time is given, so that tests drive it without waiting.
struct Hold {
    held: Option<Box<dyn Inhibition>>,
    wish: Wish,
    /// The generation last asked for.
    tried: Option<u64>,
    /// Refusals since the display was last free.
    refusals: usize,
    /// When to ask again after a refusal.
    retry_at: Option<Instant>,
    retry: Vec<Duration>,
}

impl Hold {
    fn new(retry: Vec<Duration>) -> Self {
        Self {
            held: None,
            wish: Wish::default(),
            tried: None,
            refusals: 0,
            retry_at: None,
            retry: if retry.is_empty() {
                RETRY_AFTER.to_vec()
            } else {
                retry
            },
        }
    }

    /// Brings the inhibition in line with the latest wish at `now`.
    fn settle(&mut self, keeper: &dyn KeepAwake, now: Instant) {
        if !self.wish.awake {
            self.held = None;
            self.tried = None;
            self.refusals = 0;
            self.retry_at = None;
            return;
        }
        if self.held.is_some() {
            return;
        }
        let new_demand = self.tried != Some(self.wish.generation);
        let wait_over = self.retry_at.is_some_and(|at| now >= at);
        if !new_demand && !wait_over {
            return;
        }
        self.tried = Some(self.wish.generation);
        match keeper.acquire() {
            Ok(inhibition) => {
                self.held = Some(inhibition);
                self.refusals = 0;
                self.retry_at = None;
            }
            Err(error) => {
                let wait = self.retry[self.refusals.min(self.retry.len() - 1)];
                self.refusals += 1;
                self.retry_at = Some(now + wait);
                tracing::warn!(%error, ?wait, "cannot keep the display awake; trying again later");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use flaxative_core::voice::SourceChoice;
    use flaxative_core::voice::stream::GoLive;
    use flaxative_core::{AccountKey, App, CoreConfig, Machine, TimerId};
    use flaxative_platform::keep_awake::fake::FakeKeepAwake;

    use super::*;

    const S: Duration = Duration::from_secs(1);

    fn awake(generation: u64) -> Wish {
        Wish {
            awake: true,
            generation,
        }
    }

    fn free(generation: u64) -> Wish {
        Wish {
            awake: false,
            generation,
        }
    }

    /// The wishes, one after the other at `now`.
    fn settle(state: &mut Hold, fake: &FakeKeepAwake, now: Instant, wishes: &[Wish]) {
        for wish in wishes {
            state.wish = *wish;
            state.settle(fake, now);
        }
    }

    #[test]
    fn a_refusal_is_retried_for_a_new_demand_without_a_free_display_between() {
        // #913, CI run 392: refused, then the share stopped and started again between two
        // looks at the state; the display never showed as free.
        let fake = FakeKeepAwake::new();
        let mut state = Hold::new(Vec::new());
        let now = Instant::now();
        fake.refuse(true);
        settle(&mut state, &fake, now, &[awake(1)]);
        assert_eq!((fake.attempts(), fake.held()), (1, 0));
        fake.refuse(false);
        // The same demand looked at again: not before its wait.
        settle(&mut state, &fake, now + S, &[awake(1)]);
        assert_eq!(fake.attempts(), 1);
        // A new demand: at once.
        settle(&mut state, &fake, now + S, &[awake(3)]);
        assert_eq!((fake.attempts(), fake.held()), (2, 1));
        // Held: kept whatever the demand becomes.
        settle(&mut state, &fake, now + 2 * S, &[awake(4), awake(5)]);
        assert_eq!((fake.acquired(), fake.held()), (1, 1));
        settle(&mut state, &fake, now + 2 * S, &[free(6)]);
        assert_eq!((fake.acquired(), fake.released()), (1, 1));
    }

    #[test]
    fn a_refusal_is_retried_after_5_15_then_every_60_seconds() {
        let fake = FakeKeepAwake::new();
        let mut state = Hold::new(Vec::new());
        let start = Instant::now();
        fake.refuse(true);
        settle(&mut state, &fake, start, &[awake(1)]);
        let mut at = start;
        for (wait, attempts) in [(5, 2), (15, 3), (60, 4), (60, 5)] {
            // Not a moment before the wait is over.
            state.settle(
                &fake,
                at + Duration::from_secs(wait) - Duration::from_millis(1),
            );
            assert_eq!(fake.attempts(), attempts - 1, "before {wait} s");
            at += Duration::from_secs(wait);
            assert_eq!(state.retry_at, Some(at));
            state.settle(&fake, at);
            assert_eq!(fake.attempts(), attempts, "after {wait} s");
        }
        // The inhibitor comes up (a portal started after the client): taken at the next try.
        fake.refuse(false);
        at += Duration::from_secs(60);
        state.settle(&fake, at);
        assert_eq!(fake.held(), 1);
        assert_eq!(state.retry_at, None);
    }

    #[test]
    fn a_free_display_releases_and_forgets_the_refusals() {
        let fake = FakeKeepAwake::new();
        let mut state = Hold::new(Vec::new());
        let now = Instant::now();
        fake.refuse(true);
        settle(&mut state, &fake, now, &[awake(1)]);
        settle(&mut state, &fake, now, &[free(2)]);
        assert_eq!(state.retry_at, None);
        // No retry timer runs while the display is free.
        state.settle(&fake, now + 120 * S);
        assert_eq!(fake.attempts(), 1);
        // The next demand starts the waits from 5 s again.
        settle(&mut state, &fake, now + 120 * S, &[awake(3)]);
        assert_eq!(fake.attempts(), 2);
        assert_eq!(state.retry_at, Some(now + 125 * S));
    }

    fn app() -> App {
        App::new(CoreConfig::new(
            url::Url::parse("https://fluxer.example.org").expect("url"),
        ))
    }

    fn sharing(since: u64) -> App {
        let mut app = app();
        app.voice.streams.outgoing = GoLive::Starting {
            source: SourceChoice::SystemPicker,
            since: TimerId(since),
        };
        app
    }

    /// One account, in front.
    fn client(app: App) -> Arc<ClientSnapshot> {
        Arc::new(
            ClientSnapshot::from_parts(
                Arc::new(Machine::default()),
                vec![(AccountKey::FIRST, Arc::new(app))],
                Some(AccountKey::FIRST),
                None,
            )
            .expect("an account"),
        )
    }

    /// Two accounts: the first shares its screen in a call it owns, the second is in front
    /// (#1397).
    #[test]
    fn the_call_account_keeps_it_not_the_front_one() {
        let second = AccountKey::from_stored(2).expect("a key");
        let snapshot = |front: AccountKey, owner: Option<AccountKey>| {
            let mut machine = Machine::default();
            machine.voice.owner = owner;
            ClientSnapshot::from_parts(
                Arc::new(machine),
                vec![
                    (AccountKey::FIRST, Arc::new(sharing(1))),
                    (second, Arc::new(app())),
                ],
                Some(front),
                None,
            )
            .expect("accounts")
        };
        let in_front = demand_of(&snapshot(AccountKey::FIRST, Some(AccountKey::FIRST)));
        assert!(in_front.awake());
        let behind = demand_of(&snapshot(second, Some(AccountKey::FIRST)));
        assert_eq!(behind, in_front, "the call's account, not the front one");
        // Without an owner the account on its way into the call counts, else the front one:
        // the second account's idle store keeps nothing awake.
        assert!(!demand_of(&snapshot(second, None)).awake());
    }

    /// Polls `condition` for up to 30 s: only a bound against a hang, never a timing claim.
    async fn until(what: &str, condition: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !condition() {
            assert!(Instant::now() < deadline, "timed out waiting for: {what}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_inhibition_always_ends_as_the_last_snapshot_says() {
        // Bursts of snapshots the follower sees in any grouping; after each burst the holder
        // must end where the last snapshot says, whatever it skipped.
        let fake = FakeKeepAwake::new();
        let (snapshots, receiver) = watch::channel(client(app()));
        let task = tokio::spawn(follow(Arc::new(fake.clone()), vec![S], receiver));
        let bursts: [&[u64]; 6] = [
            &[1, 0, 2, 0, 3],
            &[0, 4, 0],
            &[5, 6, 0, 7],
            &[7, 0, 0, 8, 0],
            &[9],
            &[0],
        ];
        for burst in bursts {
            for &step in burst {
                let next = if step == 0 { app() } else { sharing(step) };
                snapshots.send_replace(client(next));
            }
            let want = usize::from(burst.last().copied() != Some(0));
            until("the holder follows the last snapshot", || {
                fake.held() == want
            })
            .await;
            assert!(fake.most_held() <= 1);
        }
        task.abort();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_refused_share_is_retried_when_the_next_one_comes_unseen() {
        let fake = FakeKeepAwake::new();
        fake.refuse(true);
        let (snapshots, receiver) = watch::channel(client(app()));
        // A long wait: only the new demand can bring the retry in time.
        let task = tokio::spawn(follow(
            Arc::new(fake.clone()),
            vec![Duration::from_secs(3600)],
            receiver,
        ));
        snapshots.send_replace(client(sharing(1)));
        until("the first share is refused", || fake.attempts() == 1).await;
        fake.refuse(false);
        // Stopped and started again in one step: the follower never sees a free display.
        snapshots.send_replace(client(sharing(2)));
        until("the next share keeps the display awake", || {
            fake.held() == 1
        })
        .await;
        task.abort();
        until("released when the follower ends", || fake.held() == 0).await;
    }
}
