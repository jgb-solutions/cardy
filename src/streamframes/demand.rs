//! Which clips to make, and how many: the cost rule in code.
//!
//! - **Registered channels.** Each app registers the channels that may be
//!   regenerated (`SetChannels`); a wanted mark for any other id is ignored,
//!   so random ids sent to the public route can't queue work.
//! - **Wanted queues.** A stale or missing read (public route or `GetClip`)
//!   queues the channel once. A channel asked for by two clients or more
//!   (distinct IPs, an IPv6 /64 counting as one), or by the app itself
//!   (`GetClip`), moves to the popular queue, which is leased first; then
//!   the others, oldest first. One client marking many channels can't push
//!   ahead of what real viewers watch.
//! - **Leases.** `NextClips` turns wanted channels into leases. A lease is
//!   one regeneration: the app fetches the stream through its egress Worker
//!   (3–5 requests) and calls `ExtractClip` within [`LEASE_OPEN`].
//! - **At least `min_interval` (30 min) between two leases of one channel,**
//!   doubling after repeated failures, up to [`MAX_BACKOFF`].
//! - **A global daily cap** on leases (UTC day), kept in a small file in
//!   `FRAMES_DIR` so a restart doesn't reset it. Over the cap, no lease: the
//!   apps show the logo. It fails closed: a budget file that exists but
//!   can't be read counts as a spent day, and after a failed save no lease
//!   is given until the count is saved.
//! - **Paced** (production): by any hour of the day only that hour's share
//!   of the cap may be spent ([`allowance`]; what isn't used carries over),
//!   so a burst early in the day can't leave the rest of it with nothing.
//!
//! Everything else is in memory and rebuilt after a restart (the app sends
//! its channels again when `NextClips` answers `registered = 0`).

use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::Write,
    net::IpAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Channels one app may register.
pub const MAX_REGISTERED: usize = 20_000;
/// How long a lease stays open for its `ExtractClip`.
pub const LEASE_OPEN: Duration = Duration::from_secs(600);
/// Failures in a row before the interval starts to grow.
const FREE_FAILURES: u32 = 2;
/// Longest wait between two leases of a failing channel.
pub const MAX_BACKOFF: Duration = Duration::from_secs(12 * 3600);
/// Channel states kept before old ones are dropped.
const MAX_CHANNELS: usize = 50_000;
/// Failures older than this are forgotten: a channel that was down yesterday
/// starts again at the normal interval.
const FAILURE_MEMORY: Duration = Duration::from_secs(24 * 3600);

/// Wait between two leases of one channel after `failures` failures in a row:
/// `min`, then doubling from the third failure, up to [`MAX_BACKOFF`].
pub fn interval_for(min: Duration, failures: u32) -> Duration {
    let doublings = failures.saturating_sub(FREE_FAILURES).min(16);
    (min * 2u32.pow(doublings)).min(MAX_BACKOFF.max(min))
}

/// Leases allowed so far today when paced: the cap spread over the hours,
/// one hour's share ahead (so the first hour has some), never above the cap.
pub fn allowance(cap: u32, secs_into_day: u64) -> u32 {
    let share = (u64::from(cap) * (secs_into_day.min(86_400) + 3600)).div_ceil(86_400);
    u32::try_from(share).unwrap_or(u32::MAX).min(cap)
}

fn secs_into_day(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() % 86_400
}

/// The UTC day number of a time.
pub fn utc_day(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() / 86_400
}

#[derive(Default)]
struct AppDemand {
    registered: HashSet<String>,
    /// Asked for by one client so far, oldest first. May hold stale entries
    /// (since promoted, or a repeat); [`Demand::pop_wanted`] skips them.
    wanted: VecDeque<String>,
    /// Asked for by two clients or more, or by the app: leased first.
    popular: VecDeque<String>,
    /// Every queued channel, with the one client that asked (`None` once it
    /// is popular).
    queued: HashMap<String, Option<IpAddr>>,
}

impl AppDemand {
    /// Drops stale and repeated entries once they outnumber the real ones.
    fn compact(&mut self) {
        if self.wanted.len() <= 2 * self.queued.len() + 64 {
            return;
        }
        let mut seen = HashSet::new();
        let queued = &self.queued;
        self.wanted
            .retain(|c| matches!(queued.get(c), Some(Some(_))) && seen.insert(c.clone()));
    }
}

/// A channel taken out of a wanted queue, to lease or put back.
#[derive(Debug, PartialEq, Eq)]
pub struct Wanted {
    pub channel: String,
    /// The one client that asked; `None` when popular.
    pub by: Option<IpAddr>,
}

#[derive(Default)]
struct Channel {
    last_lease: Option<Instant>,
    /// An `ExtractClip` is allowed until then.
    open_until: Option<Instant>,
    failures: u32,
    last_failure: Option<Instant>,
    in_flight: bool,
}

impl Channel {
    /// Failures in a row, or 0 once the last one is [`FAILURE_MEMORY`] old.
    fn failures(&self, now: Instant) -> u32 {
        match self.last_failure {
            Some(t) if now.duration_since(t) < FAILURE_MEMORY => self.failures,
            _ => 0,
        }
    }
}

struct Inner {
    apps: HashMap<String, AppDemand>,
    /// Keyed by the channel's folder (`<app>/<hash>`).
    channels: HashMap<String, Channel>,
    day: u64,
    used: u32,
    /// The last save of the count failed: no lease until one succeeds.
    unsaved: bool,
}

/// Why a channel got no lease.
#[derive(Debug, PartialEq, Eq)]
pub enum NoLease {
    /// Leased less than the interval ago, or being extracted.
    TooSoon,
    /// The daily cap is spent.
    Cap,
    /// This hour's share of the cap is spent ([`allowance`]).
    Paced,
    /// The count could not be saved: leasing waits until it is.
    Unsaved,
}

impl NoLease {
    /// The `reason` label of `speed_streamframes_capped_total`.
    pub fn reason(&self) -> &'static str {
        match self {
            Self::TooSoon => "too_soon",
            Self::Cap => "day",
            Self::Paced => "paced",
            Self::Unsaved => "unsaved",
        }
    }
}

/// What a wanted mark did.
#[derive(Debug, PartialEq, Eq)]
pub enum Mark {
    Queued,
    AlreadyQueued,
    /// Asked for by a second client: moved to the popular queue.
    Popular,
    Unregistered,
}

#[derive(Clone)]
pub struct Demand {
    inner: Arc<Mutex<Inner>>,
    cap: u32,
    paced: bool,
    min_interval: Duration,
    budget_file: Option<PathBuf>,
    /// The last count written to `budget_file`; holding it serialises the
    /// writes, so an older count never overwrites a newer one.
    saved: Arc<tokio::sync::Mutex<(u64, u32)>>,
}

impl Demand {
    /// `budget_file` keeps today's count across restarts (`None` in tests).
    /// Not paced; see [`Demand::paced`].
    pub fn new(cap: u32, min_interval: Duration, budget_file: Option<PathBuf>) -> Self {
        let today = utc_day(SystemTime::now());
        let used = budget_file
            .as_deref()
            .map_or(0, |f| read_budget(f, today, cap));
        Self {
            inner: Arc::new(Mutex::new(Inner {
                apps: HashMap::new(),
                channels: HashMap::new(),
                day: today,
                used,
                unsaved: false,
            })),
            cap,
            paced: false,
            min_interval,
            budget_file,
            saved: Arc::new(tokio::sync::Mutex::new((today, used))),
        }
    }

    /// Spreads the cap through the day ([`allowance`]).
    #[must_use]
    pub fn paced(mut self, on: bool) -> Self {
        self.paced = on;
        self
    }

    /// Whether the app registered this channel (`SetChannels`).
    pub fn is_registered(&self, app: &str, channel: &str) -> bool {
        self.lock()
            .apps
            .get(app)
            .is_some_and(|a| a.registered.contains(channel))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn cap(&self) -> u32 {
        self.cap
    }

    /// Replaces the app's registered channels; returns how many are distinct.
    /// Queued channels no longer registered leave the queue.
    pub fn set_channels(&self, app: &str, ids: Vec<String>) -> usize {
        let mut inner = self.lock();
        let a = inner.apps.entry(app.to_owned()).or_default();
        a.registered = ids.into_iter().collect();
        let AppDemand {
            registered,
            wanted,
            popular,
            queued,
        } = a;
        wanted.retain(|c| registered.contains(c));
        popular.retain(|c| registered.contains(c));
        queued.retain(|c, _| registered.contains(c));
        registered.len()
    }

    pub fn registered(&self, app: &str) -> usize {
        self.lock().apps.get(app).map_or(0, |a| a.registered.len())
    }

    /// Queues a registered channel once. `by` is the client that asked
    /// (its IP, an IPv6 address cut to its /64), or `None` for the app
    /// itself (`GetClip`), which makes the channel popular at once.
    pub fn want(&self, app: &str, channel: &str, by: Option<IpAddr>) -> Mark {
        let mut inner = self.lock();
        let Some(a) = inner.apps.get_mut(app) else {
            return Mark::Unregistered;
        };
        if !a.registered.contains(channel) {
            return Mark::Unregistered;
        }
        match a.queued.get_mut(channel) {
            None => {
                a.queued.insert(channel.to_owned(), by);
                if by.is_some() {
                    a.wanted.push_back(channel.to_owned());
                    a.compact();
                } else {
                    a.popular.push_back(channel.to_owned());
                }
                Mark::Queued
            }
            Some(None) => Mark::AlreadyQueued,
            Some(Some(first)) if by == Some(*first) => Mark::AlreadyQueued,
            Some(first) => {
                *first = None;
                a.popular.push_back(channel.to_owned());
                Mark::Popular
            }
        }
    }

    /// The next channel to lease, out of its queue: popular ones first, then
    /// the oldest of the others.
    pub fn pop_wanted(&self, app: &str) -> Option<Wanted> {
        let mut inner = self.lock();
        let a = inner.apps.get_mut(app)?;
        while let Some(c) = a.popular.pop_front() {
            if a.queued.get(&c) == Some(&None) {
                a.queued.remove(&c);
                return Some(Wanted {
                    channel: c,
                    by: None,
                });
            }
        }
        while let Some(c) = a.wanted.pop_front() {
            if let Some(Some(ip)) = a.queued.get(&c) {
                let by = Some(*ip);
                a.queued.remove(&c);
                return Some(Wanted { channel: c, by });
            }
        }
        None
    }

    /// Puts a channel back at the front of its queue (the cap ran out before
    /// its turn).
    pub fn requeue_front(&self, app: &str, w: Wanted) {
        let mut inner = self.lock();
        if let Some(a) = inner.apps.get_mut(app)
            && a.registered.contains(&w.channel)
            && !a.queued.contains_key(&w.channel)
        {
            a.queued.insert(w.channel.clone(), w.by);
            if w.by.is_some() {
                a.wanted.push_front(w.channel);
            } else {
                a.popular.push_front(w.channel);
            }
        }
    }

    /// Regenerations left today under the cap.
    pub fn left_today(&self) -> u32 {
        let mut inner = self.lock();
        roll_day(&mut inner);
        self.cap.saturating_sub(inner.used)
    }

    /// Leases a channel if its interval has passed and the cap allows.
    /// Returns today's count to save with [`Demand::save_budget`].
    pub fn try_lease(&self, dir: &str) -> Result<(u64, u32), NoLease> {
        self.try_lease_at(dir, secs_into_day(SystemTime::now()))
    }

    /// [`Demand::try_lease`] at a given time of the UTC day (seconds since
    /// midnight), which sets the paced share; tests pass a fixed time.
    fn try_lease_at(&self, dir: &str, secs_into_day: u64) -> Result<(u64, u32), NoLease> {
        let now = Instant::now();
        let mut inner = self.lock();
        roll_day(&mut inner);
        prune(&mut inner, dir, now, self.min_interval);
        let min = self.min_interval;
        let c = inner.channels.entry(dir.to_owned()).or_default();
        if c.in_flight
            || c.last_lease
                .is_some_and(|t| now.duration_since(t) < interval_for(min, c.failures(now)))
        {
            return Err(NoLease::TooSoon);
        }
        if inner.unsaved {
            return Err(NoLease::Unsaved);
        }
        if inner.used >= self.cap {
            return Err(NoLease::Cap);
        }
        if self.paced && inner.used >= allowance(self.cap, secs_into_day) {
            return Err(NoLease::Paced);
        }
        let c = inner.channels.entry(dir.to_owned()).or_default();
        c.last_lease = Some(now);
        c.open_until = Some(now + LEASE_OPEN);
        inner.used += 1;
        Ok((inner.day, inner.used))
    }

    /// Writes today's count, durably: a temp file, synced, renamed over the
    /// old one, then the folder synced. A count older or lower than the one
    /// already saved is skipped, so two calls racing can't move the saved
    /// count back. A failed save is logged as an error and stops leasing
    /// until a save succeeds ([`Demand::flush`]).
    pub async fn save_budget(&self, (day, used): (u64, u32)) {
        let Some(f) = self.budget_file.clone() else {
            return;
        };
        let mut saved = self.saved.lock().await;
        if (day, used) <= *saved {
            return;
        }
        let write = tokio::task::spawn_blocking(move || write_budget(&f, day, used)).await;
        match write {
            Ok(Ok(())) => {
                *saved = (day, used);
                self.lock().unsaved = false;
            }
            Ok(Err(e)) => {
                self.lock().unsaved = true;
                tracing::error!(error = %e, "could not save the regeneration count: leasing stopped");
            }
            Err(e) => {
                self.lock().unsaved = true;
                tracing::error!(error = %e, "regeneration count save task failed: leasing stopped");
            }
        }
    }

    /// After a failed save: tries to save the current count again, which
    /// lets leasing resume.
    pub async fn flush(&self) {
        let pending = {
            let inner = self.lock();
            inner.unsaved.then_some((inner.day, inner.used))
        };
        if let Some(count) = pending {
            // Equal to what's saved (a later save made it): nothing to write.
            if count <= *self.saved.lock().await {
                self.lock().unsaved = false;
                return;
            }
            self.save_budget(count).await;
        }
    }

    /// Starts an extract: needs an open lease, and none running.
    pub fn begin(&self, dir: &str) -> Result<InFlight, Begin> {
        let now = Instant::now();
        let mut inner = self.lock();
        let c = inner.channels.get_mut(dir).ok_or(Begin::NoLease)?;
        if c.in_flight {
            return Err(Begin::InProgress);
        }
        if !c.open_until.is_some_and(|t| now < t) {
            return Err(Begin::NoLease);
        }
        c.in_flight = true;
        c.open_until = None;
        Ok(InFlight {
            demand: self.clone(),
            dir: dir.to_owned(),
        })
    }

    pub fn failed(&self, dir: &str) {
        let mut inner = self.lock();
        let now = Instant::now();
        let c = inner.channels.entry(dir.to_owned()).or_default();
        c.failures = c.failures(now).saturating_add(1);
        c.last_failure = Some(now);
        c.open_until = None;
    }

    /// The extract failed for a reason of ours (disk, spawn, encode,
    /// shutdown), not the stream's: no failure is counted, and the lease
    /// opens again so the app may retry once things are fixed.
    pub fn reopen(&self, dir: &str) {
        if let Some(c) = self.lock().channels.get_mut(dir) {
            c.open_until = Some(Instant::now() + LEASE_OPEN);
        }
    }

    pub fn succeeded(&self, dir: &str) {
        if let Some(c) = self.lock().channels.get_mut(dir) {
            c.failures = 0;
            c.last_failure = None;
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Begin {
    NoLease,
    InProgress,
}

/// Marks a channel's extract as running until dropped.
pub struct InFlight {
    demand: Demand,
    dir: String,
}

impl InFlight {
    /// Re-opens the lease: the extract was refused before it started (a
    /// rate limit or a full queue), so the app may try again.
    pub fn give_back(self) {
        if let Some(c) = self.demand.lock().channels.get_mut(&self.dir) {
            c.open_until = Some(Instant::now() + LEASE_OPEN);
        }
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        if let Some(c) = self.demand.lock().channels.get_mut(&self.dir) {
            c.in_flight = false;
        }
    }
}

fn roll_day(inner: &mut Inner) {
    let today = utc_day(SystemTime::now());
    if today != inner.day {
        inner.day = today;
        inner.used = 0;
    }
}

/// Keeps the channel map bounded: when full, drops channels with nothing to
/// remember (no extract running, interval passed, no failures).
fn prune(inner: &mut Inner, dir: &str, now: Instant, min: Duration) {
    if inner.channels.len() < MAX_CHANNELS || inner.channels.contains_key(dir) {
        return;
    }
    inner.channels.retain(|_, c| {
        c.in_flight
            || c.failures(now) > 0
            || c.last_lease
                .is_some_and(|t| now.duration_since(t) < interval_for(min, c.failures(now)))
    });
}

/// Today's count from the budget file. Missing (first start) or from another
/// day: 0. Present but unreadable or corrupt: the whole cap, so a broken
/// file never hands out a fresh day of leases (fails closed until tomorrow,
/// or until someone fixes the file and restarts).
fn read_budget(f: &Path, today: u64, cap: u32) -> u32 {
    match std::fs::read_to_string(f) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
        Err(e) => {
            tracing::error!(error = %e, file = %f.display(), "budget file unreadable: no regenerations today");
            cap
        }
        Ok(s) => match parse_budget(&s) {
            Some((day, used)) if day == today => used,
            Some(_) => 0,
            None => {
                tracing::error!(file = %f.display(), "budget file corrupt: no regenerations today");
                cap
            }
        },
    }
}

fn write_budget(f: &Path, day: u64, used: u32) -> std::io::Result<()> {
    let tmp = f.with_extension("tmp");
    let mut file = std::fs::File::create(&tmp)?;
    let written = file
        .write_all(format!("{day} {used}\n").as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    if let Err(e) = written.and_then(|()| std::fs::rename(&tmp, f)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    sync_dir(f.parent())
}

/// Syncs a folder, so a rename in it survives a crash.
pub(crate) fn sync_dir(dir: Option<&Path>) -> std::io::Result<()> {
    match dir {
        Some(d) if !d.as_os_str().is_empty() => std::fs::File::open(d)?.sync_all(),
        _ => Ok(()),
    }
}

fn parse_budget(s: &str) -> Option<(u64, u32)> {
    let mut it = s.split_whitespace();
    Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const MIN: Duration = Duration::from_secs(1800);

    #[test]
    fn intervals_back_off() {
        assert_eq!(interval_for(MIN, 0), MIN);
        assert_eq!(interval_for(MIN, 2), MIN);
        assert_eq!(interval_for(MIN, 3), MIN * 2);
        assert_eq!(interval_for(MIN, 4), MIN * 4);
        assert_eq!(interval_for(MIN, 20), MAX_BACKOFF);
        assert_eq!(interval_for(MIN, u32::MAX), MAX_BACKOFF);
    }

    fn ip(n: u8) -> Option<IpAddr> {
        Some(IpAddr::from([203, 0, 113, n]))
    }

    fn pop(d: &Demand) -> Option<String> {
        d.pop_wanted("tvapp").map(|w| w.channel)
    }

    #[test]
    fn only_registered_channels_are_wanted_once() {
        let d = Demand::new(10, MIN, None);
        assert_eq!(d.want("tvapp", "a", ip(1)), Mark::Unregistered);
        assert_eq!(
            d.set_channels("tvapp", vec!["a".into(), "b".into(), "a".into()]),
            2
        );
        assert_eq!(d.want("tvapp", "x", ip(1)), Mark::Unregistered);
        assert_eq!(d.want("other", "a", ip(1)), Mark::Unregistered);
        assert_eq!(d.want("tvapp", "b", ip(1)), Mark::Queued);
        assert_eq!(d.want("tvapp", "a", ip(1)), Mark::Queued);
        assert_eq!(d.want("tvapp", "b", ip(1)), Mark::AlreadyQueued);
        // Oldest first; re-registering drops what is gone.
        assert_eq!(d.set_channels("tvapp", vec!["a".into()]), 1);
        let w = d.pop_wanted("tvapp").unwrap();
        assert_eq!(
            w,
            Wanted {
                channel: "a".into(),
                by: ip(1)
            }
        );
        assert_eq!(pop(&d), None);
        d.requeue_front("tvapp", w);
        d.requeue_front(
            "tvapp",
            Wanted {
                channel: "b".into(),
                by: None,
            },
        ); // unregistered
        assert_eq!(pop(&d).as_deref(), Some("a"));
        assert_eq!(d.want("tvapp", "a", ip(1)), Mark::Queued);
    }

    #[test]
    fn channels_many_clients_ask_for_go_first() {
        let d = Demand::new(10, MIN, None);
        d.set_channels("tvapp", ["a", "b", "c", "d"].map(String::from).to_vec());
        // One client marks a, b, c; a second asks for c; the app asks for d.
        for c in ["a", "b", "c"] {
            assert_eq!(d.want("tvapp", c, ip(1)), Mark::Queued);
        }
        assert_eq!(d.want("tvapp", "c", ip(2)), Mark::Popular);
        assert_eq!(d.want("tvapp", "c", ip(3)), Mark::AlreadyQueued);
        assert_eq!(d.want("tvapp", "d", None), Mark::Queued);
        assert_eq!(d.want("tvapp", "d", ip(1)), Mark::AlreadyQueued);
        // Popular first (in the order they became so), then the rest.
        let c = d.pop_wanted("tvapp").unwrap();
        assert_eq!(
            c,
            Wanted {
                channel: "c".into(),
                by: None
            }
        );
        assert_eq!(pop(&d).as_deref(), Some("d"));
        // Put back in front of its own queue: still ahead of a and b.
        d.requeue_front("tvapp", c);
        assert_eq!(pop(&d).as_deref(), Some("c"));
        assert_eq!(pop(&d).as_deref(), Some("a"));
        assert_eq!(pop(&d).as_deref(), Some("b"));
        assert_eq!(pop(&d), None);
    }

    #[test]
    fn stale_entries_are_skipped_and_compacted() {
        let d = Demand::new(10, MIN, None);
        d.set_channels("tvapp", vec!["a".into(), "b".into()]);
        // a is marked, promoted, leased and marked again, many times over.
        for _ in 0..500 {
            d.want("tvapp", "a", ip(1));
            d.want("tvapp", "a", ip(2));
            assert_eq!(pop(&d).as_deref(), Some("a"));
        }
        d.want("tvapp", "b", ip(1));
        assert_eq!(pop(&d).as_deref(), Some("b"));
        assert_eq!(pop(&d), None);
        let inner = d.lock();
        let a = inner.apps.get("tvapp").unwrap();
        assert!(
            a.wanted.len() <= 2 * a.queued.len() + 65,
            "{}",
            a.wanted.len()
        );
    }

    #[test]
    fn the_cap_is_spread_through_the_day() {
        assert_eq!(allowance(500, 0), 21); // the first hour's share
        assert_eq!(allowance(500, 3600), 42);
        assert_eq!(allowance(500, 43_200), 271);
        assert_eq!(allowance(500, 82_800), 500);
        assert_eq!(allowance(500, 86_399), 500);
        assert_eq!(allowance(1, 0), 1);
        assert_eq!(allowance(0, 50_000), 0);
        // Never ahead of the straight line by more than an hour's share.
        for h in 0..24 {
            let a = allowance(240, h * 3600);
            assert_eq!(a, (10 * (h + 1)) as u32);
        }
    }

    #[test]
    fn paced_leases_stop_at_this_hours_share() {
        // Fixed times of the UTC day, never the clock: the share is the cap in
        // the day's last hour, where the cap is what stops leasing.
        let cap = 24 * 1000;
        for at in [0, 3600, 43_200, 82_000] {
            let d = Demand::new(cap, Duration::ZERO, None).paced(true);
            let share = allowance(cap, at);
            assert!(share < cap);
            for i in 0..share {
                assert!(d.try_lease_at(&format!("a/{i}"), at).is_ok());
            }
            assert_eq!(d.try_lease_at("a/next", at), Err(NoLease::Paced));
            // Unpaced, the same count goes on to the cap.
            let d = Demand::new(cap, Duration::ZERO, None);
            for i in 0..=share {
                assert!(d.try_lease_at(&format!("a/{i}"), at).is_ok());
            }
        }
        // In the last hour the share is the whole cap: leasing stops at the cap.
        for at in [82_800, 86_399] {
            let d = Demand::new(cap, Duration::ZERO, None).paced(true);
            assert_eq!(allowance(cap, at), cap);
            for i in 0..cap {
                assert!(d.try_lease_at(&format!("a/{i}"), at).is_ok());
            }
            assert_eq!(d.try_lease_at("a/next", at), Err(NoLease::Cap));
        }
    }

    #[test]
    fn our_own_errors_reopen_the_lease_without_a_failure() {
        let d = Demand::new(10, MIN, None);
        d.try_lease("a/1").unwrap();
        drop(d.begin("a/1").unwrap());
        d.reopen("a/1");
        assert!(d.begin("a/1").is_ok());
        assert_eq!(d.lock().channels.get("a/1").unwrap().failures, 0);
    }

    #[test]
    fn cap_interval_and_leases() {
        let d = Demand::new(2, MIN, None);
        assert_eq!(d.left_today(), 2);
        assert_eq!(d.begin("app/1").err(), Some(Begin::NoLease));
        assert_eq!(d.try_lease("app/1").unwrap().1, 1);
        // Same channel: not again within the interval, whatever happens.
        assert_eq!(d.try_lease("app/1"), Err(NoLease::TooSoon));
        let f = d.begin("app/1").unwrap();
        assert_eq!(d.begin("app/1").err(), Some(Begin::InProgress));
        f.give_back();
        let f = d.begin("app/1").unwrap();
        drop(f);
        // The lease is used up by the extract.
        assert_eq!(d.begin("app/1").err(), Some(Begin::NoLease));
        assert!(d.try_lease("app/2").is_ok());
        assert_eq!(d.left_today(), 0);
        assert_eq!(d.try_lease("app/3"), Err(NoLease::Cap));
    }

    #[test]
    fn a_zero_interval_still_respects_the_cap() {
        let d = Demand::new(3, Duration::ZERO, None);
        assert!(d.try_lease("a/1").is_ok());
        assert!(d.try_lease("a/1").is_ok());
        d.failed("a/1");
        assert!(d.try_lease("a/1").is_ok());
        assert_eq!(d.try_lease("a/1"), Err(NoLease::Cap));
    }

    #[tokio::test]
    async fn the_count_survives_a_restart_on_the_same_day() {
        let f = std::env::temp_dir().join(format!("speed-budget-{}", std::process::id()));
        let _ = std::fs::remove_file(&f);
        let d = Demand::new(5, MIN, Some(f.clone()));
        let n = d.try_lease("a/1").unwrap();
        d.save_budget(n).await;
        let n = d.try_lease("a/2").unwrap();
        d.save_budget(n).await;
        assert_eq!(Demand::new(5, MIN, Some(f.clone())).left_today(), 3);
        // Yesterday's count doesn't carry over.
        let yesterday = utc_day(SystemTime::now()) - 1;
        std::fs::write(&f, format!("{yesterday} 5\n")).unwrap();
        assert_eq!(Demand::new(5, MIN, Some(f.clone())).left_today(), 5);
        // A corrupt file fails closed: no leases today.
        std::fs::write(&f, "junk").unwrap();
        let d = Demand::new(5, MIN, Some(f.clone()));
        assert_eq!(d.left_today(), 0);
        assert_eq!(d.try_lease("a/9"), Err(NoLease::Cap));
        std::fs::remove_file(&f).unwrap();
        // So does one that exists but can't be read (a folder in its place).
        std::fs::create_dir(&f).unwrap();
        assert_eq!(Demand::new(5, MIN, Some(f.clone())).left_today(), 0);
        std::fs::remove_dir(&f).unwrap();
    }

    #[tokio::test]
    async fn a_lower_count_never_overwrites_a_higher_one() {
        let f = std::env::temp_dir().join(format!("speed-budget-lower-{}", std::process::id()));
        let _ = std::fs::remove_file(&f);
        let d = Demand::new(5, MIN, Some(f.clone()));
        let first = d.try_lease("a/1").unwrap();
        let second = d.try_lease("a/2").unwrap();
        // The later count lands first; the earlier one must not undo it.
        d.save_budget(second).await;
        d.save_budget(first).await;
        assert_eq!(
            parse_budget(&std::fs::read_to_string(&f).unwrap()),
            Some(second)
        );
        assert!(!f.with_extension("tmp").exists());
        std::fs::remove_file(&f).unwrap();
    }

    #[tokio::test]
    async fn a_failed_save_stops_leasing_until_one_succeeds() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("frames");
        let d = Demand::new(5, Duration::ZERO, Some(dir.join(".budget")));
        // The folder doesn't exist: the save fails, leasing stops.
        let n = d.try_lease("a/1").unwrap();
        d.save_budget(n).await;
        assert_eq!(d.try_lease("a/2"), Err(NoLease::Unsaved));
        d.flush().await;
        assert_eq!(d.try_lease("a/2"), Err(NoLease::Unsaved));
        // Fixed: the next flush saves the count and leasing resumes.
        std::fs::create_dir(&dir).unwrap();
        d.flush().await;
        assert_eq!(
            parse_budget(&std::fs::read_to_string(dir.join(".budget")).unwrap()).map(|c| c.1),
            Some(1)
        );
        assert!(d.try_lease("a/2").is_ok());
    }

    #[test]
    fn failures_are_forgotten_after_a_day() {
        let now = Instant::now();
        let mut c = Channel {
            failures: 5,
            last_failure: Some(now),
            ..Channel::default()
        };
        assert_eq!(c.failures(now), 5);
        c.last_failure = now.checked_sub(FAILURE_MEMORY + Duration::from_secs(1));
        if c.last_failure.is_some() {
            assert_eq!(c.failures(now), 0);
        }
    }
}
