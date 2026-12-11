//! The card's memory as one budget for the whole layer: what the system
//! allows, what the layer aims to stay under, and what each pool may be
//! asked to give up for it.
//!
//! The system accounts a budget of the card's own memory to the process and
//! does not refuse what goes past it: it moves the excess to the PC's
//! memory, the card then reads it from there, and frames take seconds until
//! the device is removed (two release runs on a card with a budget of
//! 7.1 GB, as a Series S: 11.8 and 13.6 GB in use at the removal). Nothing
//! of the title's sizes itself by the host's card (its budgets are constants
//! by console), so the bound is the layer's to keep. `crate::hostmem` is
//! the account of what each pool holds; this module is what is done with it.
//!
//! **The figures.** The system's budget and use ([`figures`]) are asked once
//! a frame and held: every reader in a frame goes by the same figures, and
//! a copy made on a title thread costs no call into the system. The launch
//! may name a lower budget (`larp run --card-budget`, [`ask`]): for a
//! card other programs share, and for a run on a large card that is to
//! behave as a small one.
//!
//! **The target** is the budget less a margin ([`Figures::target`]): the
//! system's budget moves by hundreds of MB while a title runs, and what no
//! pool names (the runtime's and the driver's own) grows with it. The layer
//! aims to keep the use at or under the target.
//!
//! **The classes.** A pool is of one class ([`Class`]), which says what is
//! done with it when the use nears the target, in this order:
//! - a cache is dropped (the kept mip textures, `crate::mips` `Store::trim`;
//!   free space of the layer's heaps);
//! - what can be placed in the PC's memory instead is placed there
//!   ([`may_place`], asked when a copy is made);
//! - the title's own demand is left to the title, which bounds it by its
//!   stream budget: that budget stepped down while the world ran had the
//!   title retry refused loads tens of thousands of times a frame and shed
//!   slowly, so nothing here moves it; the player can ask for coarser
//!   streamed textures (the texture detail, [`ask_texture_drop`]), and the
//!   streaming pressure ([`Pressure`]) thins far textures first while the
//!   pool refuses or the card is past its target, which the title then
//!   streams by its own level choice;
//! - the rest is required and is never refused.
//!
//! What was given up is counted in every build and said with the account's
//! line ([`line`]).

use std::sync::Mutex;
use std::sync::atomic::{
    AtomicU64,
    Ordering::{self, Relaxed},
};
use std::time::{Duration, Instant};

use crate::hostmem::Pool;

/// What may be done with a pool's memory when the use nears the target
/// (module comment), in the order it is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Class {
    /// Held to save work, made again from what the title or the layer still
    /// has: dropped first.
    Cache = 0,
    /// On the card for speed, with a variant in the PC's memory.
    Placeable,
    /// What the title streams, bounded by its own stream budget.
    TitleDemand,
    /// What the title's frame cannot do without.
    Required,
}

/// Every class, in [`Class`]'s order, with its name in the line.
pub(crate) const CLASSES: [(Class, &str); 4] = [
    (Class::Cache, "cache"),
    (Class::Placeable, "placeable"),
    (Class::TitleDemand, "the title's streaming"),
    (Class::Required, "required"),
];

/// The class of `pool`'s memory on the card. The streamed textures are two
/// classes in one pool: the kept ones are a cache, counted apart by the
/// caller (`crate::mips::kept_bytes`).
pub(crate) fn class(pool: Pool) -> Class {
    match pool {
        Pool::Streamed | Pool::Geometry => Class::TitleDemand,
        Pool::Copies | Pool::Bind => Class::Placeable,
        Pool::Textures
        | Pool::FedHeap
        | Pool::RayTracing
        | Pool::FrameGen
        | Pool::Sharpen
        | Pool::Upload
        | Pool::ReadBack
        | Pool::Diagnostics
        | Pool::AliasPool => Class::Required,
    }
}

/// The budget the launch asked for, in bytes; 0: the system's.
static ASKED: AtomicU64 = AtomicU64::new(0);

/// The launch names a budget of the card's memory (`larp run
/// --card-budget`), in bytes: it takes the place of the system's where it
/// is lower. Call before the title runs.
pub fn ask(budget: Option<u64>) {
    ASKED.store(budget.unwrap_or(0), Relaxed);
    if let Some(b) = budget {
        tracing::info!("card memory: budget {} MB (--card-budget); the lower of it and the system's holds", b >> 20);
    }
}

/// The card's memory as the layer goes by it, in bytes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Figures {
    /// The budget: the system's, or the launch's where that is lower.
    pub(crate) budget: u64,
    /// The system's own budget.
    pub(crate) system: u64,
    /// The card's own memory in use, by the system's count.
    pub(crate) used: u64,
}

impl Figures {
    /// What the layer aims to stay under: the budget less a thirty-second
    /// of it, at least [`MARGIN_LEAST`].
    pub(crate) fn target(&self) -> u64 {
        self.budget.saturating_sub((self.budget / 32).max(MARGIN_LEAST))
    }

    /// The free space the streamed textures' heaps are held at while the
    /// use is near the target (`crate::mips` `Store::trim`): what the
    /// textures of the next frames take with no heap made. A sixteenth of
    /// the budget, between [`RESERVE_LEAST`] and [`RESERVE_MOST`].
    pub(crate) fn reserve(&self) -> u64 {
        (self.budget / 16).clamp(RESERVE_LEAST, RESERVE_MOST)
    }
}

/// The least margin between the budget and the target. (A sixteenth of the
/// budget, at least 256 MB, held a 6 GB card at 4.7-4.8 GB of a budget of
/// 5226 MB that never moved, with streamed textures thinned for want of
/// room.)
const MARGIN_LEAST: u64 = 160 << 20;
/// The bounds of [`Figures::reserve`].
const RESERVE_LEAST: u64 = 256 << 20;
const RESERVE_MOST: u64 = 1 << 30;

/// How long figures are held when no frame begins (a load).
const HELD: Duration = Duration::from_millis(50);

/// The last look at the system: the frame and the time of it, what it
/// gave, and the bytes of the streamed textures' heaps then.
struct Look {
    frame: u64,
    at: Option<Instant>,
    figures: Option<Figures>,
    heaps: u64,
}

static LOOK: Mutex<Look> = Mutex::new(Look { frame: 0, at: None, figures: None, heaps: 0 });

/// The figures of this frame and the streamed textures' heaps' bytes at the
/// look that gave them; the system is asked at the first call of a frame
/// (and after [`HELD`] where none begins). `None`: the system reports none,
/// or no host is made yet (the frame line's telemetry asks too, and must
/// not make one).
fn look() -> (Option<Figures>, u64) {
    // Before the look is kept: a later caller with a host gets its own.
    let Some(host) = crate::host::host_if_initialized() else {
        return (None, 0);
    };
    let frame = crate::frame::current();
    let mut l = LOOK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if l.at.is_some_and(|at| l.frame == frame && at.elapsed() < HELD) {
        return (l.figures, l.heaps);
    }
    let asked = ASKED.load(Relaxed);
    l.figures = host.video_memory().map(|[system, used, ..]| Figures {
        budget: if asked == 0 { system } else { system.min(asked) },
        system,
        used,
    });
    l.heaps = crate::texheap::bytes().map_or(0, |[heaps, _]| heaps);
    PLACED_SINCE.reset();
    (l.frame, l.at) = (frame, Some(Instant::now()));
    add(LOOKS, 1);
    if l.figures.is_some_and(|f| f.used > f.target()) {
        add(LOOKS_OVER, 1);
    }
    (l.figures, l.heaps)
}

/// The card's memory as the layer goes by it this frame; `None`: the
/// system reports no figures.
pub(crate) fn figures() -> Option<Figures> {
    look().0
}

/// Last available sample for logging. Calling look here could refresh the
/// budget and reset the allocation counters just to produce a report.
pub(crate) fn last_figures() -> Option<Figures> {
    LOOK.try_lock().ok()?.figures
}

/// The texture detail the player asked for (`larp_game` `settings.rs`
/// `Target::TextureDetail`): how many levels below the title's choice every
/// streamed texture is asked for, 0 to 2. The title's own band choice is
/// replaced whole by one that takes this many bands off its answer
/// (`apps/larp` `hooks.rs` `stream_band`); the title then drops the
/// levels through its own jobs and sets its own views. Textures loaded
/// whole with their resource have no bands and keep every level.
static TEXTURE_DROP: AtomicU64 = AtomicU64::new(0);

/// Whether the title's band choice is the layer's (`stream_band` placed).
static TEXTURE_DROP_PLACED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The player's texture detail: `levels` below the title's choice.
pub fn ask_texture_drop(levels: u32) {
    let levels = levels.min(MOST_TEXTURE_DROP);
    if TEXTURE_DROP.swap(u64::from(levels), Relaxed) != u64::from(levels) {
        tracing::info!("card memory: streamed textures {levels} levels below the title's choice");
    }
}

/// The most levels [`ask_texture_drop`] takes: the bands are four, and the
/// coarsest stays.
const MOST_TEXTURE_DROP: u32 = 2;

/// The levels below the title's choice; read at every band the title
/// chooses.
pub fn texture_drop() -> u32 {
    TEXTURE_DROP.load(Relaxed) as u32
}

/// The levels below the title's choice for a texture the title put in
/// `band` (0 the coarsest, 3 the finest and nearest): the player's texture
/// detail, or the streaming pressure's where that asks for more
/// ([`Pressure`]). Called at every band the title chooses; the pressure is
/// stepped by the frame ([`pressure_tick`]), not here: the title chooses
/// bands only when it looks at a texture again, which may be seldom.
pub fn band_drop(band: u32) -> u32 {
    BAND_CALLS.fetch_add(1, Relaxed);
    texture_drop().max(adaptive_drop(PRESSURE_LEVEL.load(Relaxed) as u32, band))
}

/// Bands chosen since the start, for the pressure's periodic line.
static BAND_CALLS: AtomicU64 = AtomicU64::new(0);

/// The levels the streaming pressure `level` takes off a texture in `band`:
/// the farthest bands first, the nearest last, so what is in front of the
/// camera keeps its detail longest.
///
/// | level | bands 0-1 (far) | band 2 | band 3 (near) |
/// |-------|-----------------|--------|---------------|
/// | 0     | 0               | 0      | 0             |
/// | 1     | 1               | 0      | 0             |
/// | 2     | 1               | 1      | 0             |
/// | 3     | 2               | 1      | 1             |
/// | 4     | 2               | 2      | 2             |
pub(crate) fn adaptive_drop(level: u32, band: u32) -> u32 {
    let far = band <= 1;
    match level {
        0 => 0,
        1 => u32::from(far),
        2 => u32::from(band <= 2),
        3 => 1 + u32::from(far),
        _ => MOST_TEXTURE_DROP,
    }
}

/// The streaming pressure: how far the streamed textures are thinned below
/// the title's choice, by distance ([`adaptive_drop`]), so the title's
/// streamed pool and the card hold what is near and needed now.
///
/// The title's streaming is sized for a console's memory. On a small card
/// its pool fills, and the title then retries the loads refused at the
/// pool's budget without end: tens of millions of refusals a minute, each
/// under its pager's lock, the CPU spent on them and the refused models
/// (roads, faces) and their lighting left out (#3080). Thinning far textures
/// gives that room back to what is near, which the title then streams by its
/// own jobs; its own priorities and prefetch by motion stay its own.
///
/// Stepped once a frame: up one level after [`RAISE_FRAMES`] frames in a row
/// with refusals at the pool's budget or the card's use past its target;
/// down one after a calm of [`LOWER_FRAMES`] frames (no refusals, the pool
/// under nine tenths of its budget, the card under its target), the calm
/// asked for doubling each time a lowering is undone soon after
/// ([`BOUNCE_FRAMES`]), up to [`MOST_BOUNCES`] doublings. A card with room
/// stays at level 0: nothing changes there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pressure {
    pub(crate) level: u32,
    /// Frames in a row under pressure, and calm.
    hot: u32,
    calm: u32,
    /// Lowerings undone soon after, which lengthen the calm asked for.
    bounces: u32,
    /// Frames since the last lowering (saturating).
    since_lower: u32,
}

/// One frame's figures for [`Pressure::step`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sample {
    /// Hand-outs refused at the pool's budget or for room since the last step.
    pub(crate) refused: u64,
    /// The pool's use in thousandths of its budget.
    pub(crate) pool_milli: u64,
    /// The card's use is past the layer's target.
    pub(crate) card_over: bool,
}

pub(crate) const MOST_PRESSURE: u32 = 4;
/// The most the card past its target raises the pressure to (far and middle
/// bands thinned, the nearest whole).
const CARD_OVER_MOST: u32 = 2;
const RAISE_FRAMES: u32 = 8;
const LOWER_FRAMES: u32 = 450;
const BOUNCE_FRAMES: u32 = 300;
const MOST_BOUNCES: u32 = 3;

impl Default for Pressure {
    fn default() -> Self {
        Self::NEW
    }
}

impl Pressure {
    /// At level 0, with no lowering behind it.
    const NEW: Pressure = Pressure { level: 0, hot: 0, calm: 0, bounces: 0, since_lower: u32::MAX };

    /// Steps by one frame's figures; the new level if it changed.
    pub(crate) fn step(&mut self, s: Sample) -> Option<u32> {
        self.since_lower = self.since_lower.saturating_add(1);
        // The card past its target raises only to CARD_OVER_MOST and holds
        // there: much of its use is no streamed texture's (the runtime's,
        // the title's targets and geometry), and thinning the near ones for
        // it would leave them blurred for good. Refusals raise to the top.
        let card_pressed = s.card_over && self.level < CARD_OVER_MOST;
        let pressed = s.refused > 0 || card_pressed;
        if pressed {
            self.calm = 0;
            self.hot += 1;
            if self.hot >= RAISE_FRAMES && self.level < MOST_PRESSURE {
                self.hot = 0;
                if self.since_lower <= BOUNCE_FRAMES {
                    self.bounces = (self.bounces + 1).min(MOST_BOUNCES);
                }
                self.level += 1;
                return Some(self.level);
            }
            return None;
        }
        self.hot = 0;
        if s.pool_milli >= 900 || (s.card_over && self.level <= CARD_OVER_MOST) {
            // Full but taking what it asks: hold.
            self.calm = 0;
            return None;
        }
        self.calm += 1;
        if self.level > 0 && self.calm >= LOWER_FRAMES << self.bounces {
            self.calm = 0;
            self.level -= 1;
            self.since_lower = 0;
            if self.level == 0 {
                self.bounces = self.bounces.saturating_sub(1);
            }
            return Some(self.level);
        }
        None
    }
}

/// [`Pressure::level`], read at every band.
static PRESSURE_LEVEL: AtomicU64 = AtomicU64::new(0);
/// The frame the pressure was last stepped in.
static PRESSURE_FRAME: AtomicU64 = AtomicU64::new(u64::MAX);
/// The pressure and the refusal count at its last step.
static PRESSURE: Mutex<(Pressure, u64)> = Mutex::new((Pressure::NEW, 0));

/// Steps the pressure once for the title's frame `frame`; called as the
/// frame begins (`crate::frame`). A second call for the same frame does
/// nothing.
pub(crate) fn pressure_tick(frame: u64) {
    let last = PRESSURE_FRAME.load(Relaxed);
    if last == frame || PRESSURE_FRAME.compare_exchange(last, frame, Relaxed, Relaxed).is_err() {
        return;
    }
    let Some((refused_total, used, budget)) = crate::pager::pressure_sample() else { return };
    let Ok(mut g) = PRESSURE.try_lock() else { return };
    let (p, seen) = &mut *g;
    let refused = refused_total.saturating_sub(*seen);
    *seen = refused_total;
    let card_over = figures().is_some_and(|f| f.used > f.target());
    let pool_milli = if budget == 0 { 0 } else { (u128::from(used) * 1000 / u128::from(budget)) as u64 };
    if frame % 600 == 0 {
        tracing::debug!(
            level = p.level,
            pool_mb = used >> 20,
            budget_mb = budget >> 20,
            refused,
            card_over,
            bands = BAND_CALLS.load(Relaxed),
            "streaming pressure"
        );
    }
    if let Some(level) = p.step(Sample { refused, pool_milli, card_over }) {
        PRESSURE_LEVEL.store(u64::from(level), Relaxed);
        tracing::info!(
            level,
            pool_mb = used >> 20,
            budget_mb = budget >> 20,
            refused,
            card_over,
            "streaming pressure: far streamed textures thinned to level {level} of {MOST_PRESSURE} (0: as the title \
             chooses); the nearest keep their detail longest"
        );
    }
}

/// The streaming pressure's level now, for the menu and the panel.
pub fn pressure_level() -> u32 {
    PRESSURE_LEVEL.load(Relaxed) as u32
}

/// The title's band choice is the layer's: [`ask_texture_drop`] reaches it.
pub fn texture_drop_placed() {
    TEXTURE_DROP_PLACED.store(true, Relaxed);
}

/// The texture detail's line for the menu: empty when it takes effect.
pub fn texture_drop_status() -> String {
    if TEXTURE_DROP_PLACED.load(Relaxed) {
        String::new()
    } else {
        larp_core::i18n::text("status.texture_drop_inactive").to_owned()
    }
}

/// Whether the streamed textures' heaps may grow by `bytes`: the use, with
/// what those heaps grew by since the frame's look, stays at or under the
/// target. With no figures, they may.
pub(crate) fn may_grow(bytes: u64) -> bool {
    let (Some(f), at_look) = look() else { return true };
    let grown = crate::texheap::bytes().map_or(0, |[heaps, _]| heaps.saturating_sub(at_look));
    f.used + grown + bytes <= f.target()
}

/// Whether a copy of title memory of `bytes` may be made in the card's
/// memory instead of the PC's (`crate::shadow`): with it the use stays
/// under four fifths of the budget. Copies are made as the world loads,
/// before its textures and targets are on the card: the fifth is theirs.
/// With no figures, it may. What was allowed since the frame's look is
/// counted with the use: a load makes many copies between two looks.
pub(crate) fn may_place(bytes: u64) -> bool {
    let Some(f) = figures() else { return true };
    PLACED_SINCE.try_add(bytes, |cur| f.used.saturating_add(cur).saturating_add(bytes) <= f.budget / 10 * 8)
}

/// Lock-free accounting of bytes placed since the last [`look`] refresh.
/// `admitted` is the one figure every admission compares and updates, so
/// [`may_place`] and [`reserve_under_target`] cannot both pass while each
/// reads the other path's bytes as zero. `committed` (finished allocations
/// from `may_place` or [`PlacedGuard::commit`]) and `in_flight` (live
/// [`PlacedGuard`] reservations whose D3D12 allocation has not yet finished)
/// split that total only to tell [`reset`](Self::reset) what the new DXGI
/// sample already includes.
///
/// Keeping `in_flight` separate from `committed` makes all operations lock-free
/// (no global mutex on `may_place` or `reserve_under_target`) and closes both
/// interval-reset races:
/// - [`reset`](Self::reset) subtracts only `committed` from `admitted`;
///   `in_flight` reservations survive the refresh because DXGI may have been
///   sampled before those allocations completed.
/// - [`PlacedGuard::commit`] adds to `committed` *before* subtracting from
///   `in_flight`, so a reservation that spans a `reset()` is transferred into
///   the new interval and the accounted volume never dips below what was
///   reserved.
/// - [`PlacedGuard::drop`] subtracts from `in_flight` and `admitted`, so a
///   failed allocation never erases another guard's reservation even across a
///   reset.
struct PlacedCounter {
    admitted: AtomicU64,
    committed: AtomicU64,
    in_flight: AtomicU64,
}

impl PlacedCounter {
    const fn new() -> Self {
        Self { admitted: AtomicU64::new(0), committed: AtomicU64::new(0), in_flight: AtomicU64::new(0) }
    }

    fn reset(&self) {
        // Close the old interval: what completed before this look is in the
        // DXGI sample (or older), while in-flight reservations may still land
        // after it and stay accounted for the new one.
        let committed = self.committed.swap(0, Ordering::AcqRel);
        self.admitted.fetch_sub(committed, Ordering::AcqRel);
    }

    /// Takes `bytes` through the one admission gate. Both the `may_place`
    /// path ([`try_add`](Self::try_add)) and the reservation path
    /// ([`try_reserve`](Self::try_reserve)) compare-exchange `admitted`, so
    /// concurrent admissions see each other's bytes and only the requests that
    /// fit together succeed.
    fn try_admit(&self, bytes: u64, fits: impl Fn(u64) -> bool) -> bool {
        let mut cur = self.admitted.load(Ordering::Acquire);
        loop {
            if !fits(cur) {
                return false;
            }
            let next = cur.saturating_add(bytes);
            match self.admitted.compare_exchange_weak(cur, next, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => return true,
                Err(actual) => cur = actual,
            }
        }
    }

    fn try_add(&self, bytes: u64, fits: impl Fn(u64) -> bool) -> bool {
        if !self.try_admit(bytes, fits) {
            return false;
        }
        // Bookkeeping for `reset` only; the admission itself is already in
        // `admitted`.
        self.committed.fetch_add(bytes, Ordering::AcqRel);
        true
    }

    fn try_reserve(&self, bytes: u64, fits: impl Fn(u64) -> bool) -> bool {
        if !self.try_admit(bytes, fits) {
            return false;
        }
        self.in_flight.fetch_add(bytes, Ordering::AcqRel);
        true
    }

    fn commit(&self, bytes: u64) {
        // Add to `committed` before releasing `in_flight` so a reservation
        // that spans a reset is transferred into the new interval.
        self.committed.fetch_add(bytes, Ordering::AcqRel);
        self.in_flight.fetch_sub(bytes, Ordering::AcqRel);
    }

    fn release_in_flight(&self, bytes: u64) {
        self.in_flight.fetch_sub(bytes, Ordering::AcqRel);
        self.admitted.fetch_sub(bytes, Ordering::AcqRel);
    }

    #[cfg(test)]
    fn bytes(&self) -> u64 {
        self.admitted.load(Ordering::Acquire)
    }

    #[cfg(test)]
    fn in_flight(&self) -> u64 {
        self.in_flight.load(Ordering::Acquire)
    }

    #[cfg(test)]
    fn committed(&self) -> u64 {
        self.committed.load(Ordering::Acquire)
    }
}

/// Lock-free RAII reservation against `PLACED_SINCE` held while a D3D12
/// allocation is in flight.
/// - [`PlacedGuard::commit`] transfers the reserved bytes from `in_flight` to
///   `committed` so allocations that finish after a concurrent [`look`] reset
///   remain accounted in the new interval.
/// - Dropping without committing subtracts only from `in_flight`, preventing
///   failed allocations from leaving phantom reservations or eroding other
///   guards' reservations.
pub(crate) struct PlacedGuard<'a> {
    counter: &'a PlacedCounter,
    bytes: u64,
}

impl PlacedGuard<'_> {
    /// Commits the reservation into the current accounting interval.
    pub(crate) fn commit(mut self) {
        if self.bytes > 0 {
            let bytes = std::mem::take(&mut self.bytes);
            self.counter.commit(bytes);
        }
    }
}

impl Drop for PlacedGuard<'_> {
    fn drop(&mut self) {
        if self.bytes > 0 {
            self.counter.release_in_flight(self.bytes);
        }
    }
}

/// Pure predicate for [`over_target`]: whether `figures` reports usage past
/// [`Figures::target`]. `false` when no figures are reported.
fn is_over_target(figures: Option<Figures>) -> bool {
    figures.is_some_and(|f| f.used > f.target())
}

/// Pure non-mutating check of whether `bytes` fits within
/// `figures.target() - margin` given `placed_since`.
#[cfg(test)]
fn fits_target(figures: Option<Figures>, placed_since: u64, bytes: u64, margin: u64) -> bool {
    let Some(f) = figures else { return true };
    let ceiling = f.target().saturating_sub(margin);
    f.used.saturating_add(placed_since).saturating_add(bytes) <= ceiling
}

/// Attempts to reserve `bytes` in `placed_since` within
/// `figures.target() - margin`. Returns `Some(PlacedGuard)` if admitted (which
/// automatically rolls back on drop unless committed), or `None` if denied.
fn reserve_under_target_in<'a>(
    figures: Option<Figures>,
    placed_since: &'a PlacedCounter,
    bytes: u64,
    margin: u64,
) -> Option<PlacedGuard<'a>> {
    let Some(f) = figures else {
        return Some(PlacedGuard { counter: placed_since, bytes: 0 });
    };
    let ceiling = f.target().saturating_sub(margin);
    if placed_since.try_reserve(bytes, |cur| f.used.saturating_add(cur).saturating_add(bytes) <= ceiling) {
        Some(PlacedGuard { counter: placed_since, bytes })
    } else {
        None
    }
}

/// Reserves `bytes` for a transient card-resident buffer (`crate::host` list
/// scratch chunks) if card memory use stays within [`Figures::target`] with
/// `margin` bytes of hysteresis below it. Unlike [`may_place`] (80% of budget),
/// this keeps hot per-draw scratch buffers in card memory whenever VRAM has
/// headroom below target, only spilling to PC upload memory near/over target.
/// Call [`PlacedGuard::commit`] once the allocation succeeds; dropping the
/// guard rolls back the reservation on allocation failure.
pub(crate) fn reserve_under_target(bytes: u64, margin: u64) -> Option<PlacedGuard<'static>> {
    reserve_under_target_in(figures(), &PLACED_SINCE, bytes, margin)
}

/// Non-mutating check of whether `bytes` would currently be admitted by
/// [`reserve_under_target`].
#[cfg(test)]
pub(crate) fn would_fit_target(bytes: u64, margin: u64) -> bool {
    fits_target(figures(), PLACED_SINCE.bytes(), bytes, margin)
}

/// Forces the next [`figures`] call to re-query DXGI and [`ASKED`].
#[cfg(test)]
pub(crate) fn refresh_for_test() {
    LOOK.lock().unwrap_or_else(std::sync::PoisonError::into_inner).at = None;
}

/// Whether the card's memory use is currently past [`Figures::target`].
/// `false` when the system reports no figures.
pub(crate) fn over_target() -> bool {
    is_over_target(figures())
}

/// Whether the host copies of the title's alias pool share memory as the
/// title's resources share pages (`crate::poolheap`): on a card whose
/// budget is under [`SHARE_UNDER`]. Sharing saves memory and nothing else,
/// so a card with room keeps a host copy of its own for each resource.
/// `LARP_ALIAS_SHARE=1` or `0` (also `true`/`on`/`yes` or `false`/`off`/`no`)
/// says it for the run, whatever the card.
pub(crate) fn share_pool() -> bool {
    static ASKED: std::sync::LazyLock<Option<bool>> =
        std::sync::LazyLock::new(|| parse_alias_share_override(std::env::var_os("LARP_ALIAS_SHARE").as_deref()));
    // By the first figures there are, and then for the run: the budget
    // moves while the title runs, and a pool laid out is not taken apart.
    static BY_BUDGET: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    ASKED.unwrap_or_else(|| match BY_BUDGET.get() {
        Some(&share) => share,
        None => figures().is_some_and(|f| *BY_BUDGET.get_or_init(|| f.budget < SHARE_UNDER)),
    })
}

/// Whether the small host copies are packed into heaps they share
/// (`crate::copyheaps`): on an AMD card whose budget is under
/// [`SHARE_UNDER`], on Windows ([`packs_on`]), where a committed buffer of
/// 64 KiB takes 256 KiB. Packing saves memory and nothing else, so other
/// cards make each copy committed. `LARP_PACK_COPIES=1` or `0` says it for
/// the run, whatever the card.
pub(crate) fn pack_copies() -> bool {
    static ASKED: std::sync::LazyLock<Option<bool>> =
        std::sync::LazyLock::new(|| match std::env::var("LARP_PACK_COPIES").as_deref() {
            Ok("1") => Some(true),
            Ok("0") => Some(false),
            _ => None,
        });
    // By the first figures there are, and then for the run, as
    // [`share_pool`].
    static BY_CARD: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    ASKED.unwrap_or_else(|| match BY_CARD.get() {
        Some(&pack) => pack,
        None => figures().is_some_and(|f| {
            *BY_CARD.get_or_init(|| {
                packs_on(crate::host::host().is_some_and(|h| h.is_amd()), crate::host::on_wine(), f.budget)
            })
        }),
    })
}

/// [`pack_copies`]' rule by the card: an AMD card's, with a budget under
/// [`SHARE_UNDER`], on Windows' own driver. Under Wine the calls go to
/// vkd3d-proton, whose small committed buffers were not measured, so there
/// each copy stays committed (`LARP_PACK_COPIES=1` still packs them).
fn packs_on(amd: bool, wine: bool, budget: u64) -> bool {
    amd && !wine && budget < SHARE_UNDER
}

/// Parses `LARP_ALIAS_SHARE` using the shared switch words (case-insensitive,
/// surrounding whitespace ignored). Blank or unrecognised values return `None`
/// so the automatic `< 10 GiB` budget rule applies.
fn parse_alias_share_override(value: Option<&std::ffi::OsStr>) -> Option<bool> {
    match larp_core::switch::word_in("LARP_ALIAS_SHARE", value, &["1", "true", "on", "yes", "0", "false", "off", "no"]) {
        Some("1" | "true" | "on" | "yes") => Some(true),
        Some("0" | "false" | "off" | "no") => Some(false),
        _ => None,
    }
}

/// The budget under which the alias pool's host copies share memory
/// ([`share_pool`]): as a Series S, with a host copy each, the layer held
/// 9.4 to 9.7 GB on the card. (The system's budget is under the card's
/// size: a card of 10 GB has about 9.)
const SHARE_UNDER: u64 = 10 << 30;

/// The bytes [`may_place`] and [`reserve_under_target`] allowed since the last
/// look at the system, split into lock-free `committed` and `in_flight`
/// atomics.
static PLACED_SINCE: PlacedCounter = PlacedCounter::new();

// What was given up and what went past the target, since the last line.
const LOOKS: usize = 0;
const LOOKS_OVER: usize = 1;
/// Kept textures dropped for the target, and their bytes.
pub(crate) const KEPT_DROPPED: usize = 2;
pub(crate) const KEPT_DROPPED_BYTES: usize = 3;
/// Textures placed in a heap made past the target (no room in the heaps
/// there were), and textures larger than a heap, given one of their own.
pub(crate) const PAST_TARGET: usize = 4;
pub(crate) const OWN_HEAP: usize = 5;
/// Streamed textures placed; those of them placed on 4 KiB, and the bytes
/// that took less than the default alignment would have
/// (`crate::texheap`).
pub(crate) const PLACED: usize = 6;
pub(crate) const PLACED_SMALL: usize = 7;
pub(crate) const PLACED_SMALL_SAVED: usize = 8;
const COUNTS: usize = 9;

static COUNT: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

/// Counts `n` of `what` (one of the constants above).
pub(crate) fn add(what: usize, n: u64) {
    COUNT[what].fetch_add(n, Relaxed);
}

/// The budget's part of the account's line (`crate::hostmem` `line`), with
/// `kept` bytes of kept textures and the account `a`; the counts are since
/// the last call.
pub(crate) fn line(a: &crate::hostmem::Account, kept: u64) -> String {
    let c: [u64; COUNTS] = std::array::from_fn(|i| COUNT[i].swap(0, Relaxed));
    let mb = |b: u64| b >> 20;
    let Some(f) = figures() else {
        return "; the card's budget: the system reports no figures, so nothing is bounded".to_owned();
    };
    let mut by = [0u64; CLASSES.len()];
    for (pool, bytes) in a.largest(crate::hostmem::Place::Card) {
        by[class(pool) as usize] += bytes;
    }
    // The kept textures are the streamed pool's cache; the heaps' free
    // space is nobody's.
    let kept = kept.min(by[Class::TitleDemand as usize]);
    by[Class::TitleDemand as usize] -= kept;
    by[Class::Cache as usize] += kept + a.free[crate::hostmem::Place::Card as usize];
    let named: u64 = by.iter().sum();
    by[Class::Required as usize] += f.used.saturating_sub(named);
    let classes = CLASSES.iter().map(|&(class, name)| format!("{name} {}", mb(by[class as usize]))).collect::<Vec<_>>().join(", ");
    let heaps = crate::texheap::blocks().map_or(String::new(), |[blocks, pooled, all]| {
        format!(
            "; the streamed textures' heaps: {blocks} of {} MB, {} MB in heaps of one texture",
            mb(crate::texheap::block()),
            mb(all.saturating_sub(pooled))
        )
    });
    format!(
        "; the card's budget: target {} of a budget of {}{}, the use {} it by {}; by class: {classes} (what no pool names \
         is with the required){heaps}; since the last line: {} of {} looks over the target, {} kept textures dropped for \
         it ({} MB), {} textures placed in a heap made past it, {} given a heap of their own; of {} streamed textures \
         placed {} on 4 KiB, {} MB less than at 64 KiB",
        mb(f.target()),
        mb(f.budget),
        if f.budget < f.system { " (--card-budget)" } else { "" },
        if f.used > f.target() { "over" } else { "under" },
        mb(f.used.abs_diff(f.target())),
        c[LOOKS_OVER],
        c[LOOKS],
        c[KEPT_DROPPED],
        mb(c[KEPT_DROPPED_BYTES]),
        c[PAST_TARGET],
        c[OWN_HEAP],
        c[PLACED],
        c[PLACED_SMALL],
        mb(c[PLACED_SMALL_SAVED]),
    )
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::*;

    const MIB: u64 = 1 << 20;

    fn sample(budget_mb: u64, used_mb: u64) -> Figures {
        Figures { budget: budget_mb * MIB, system: budget_mb * MIB, used: used_mb * MIB }
    }

    #[test]
    fn copies_are_packed_only_on_an_amd_card_short_of_memory() {
        let gb = |n: u64| n << 30;
        // An 8 GB AMD card (a budget of about 6.5 to 7.4 GB): packed.
        assert!(packs_on(true, false, gb(6) + (512 << 20)));
        assert!(packs_on(true, false, gb(10) - 1));
        // A larger AMD card, and any other vendor's: as before.
        assert!(!packs_on(true, false, gb(10)));
        assert!(!packs_on(true, false, gb(15)));
        assert!(!packs_on(false, false, gb(6)));
        assert!(!packs_on(false, false, gb(23)));
    }

    #[test]
    fn copies_are_not_packed_by_default_under_wine() {
        let gb = |n: u64| n << 30;
        // The same 8 GB AMD card under vkd3d-proton: not measured there, so
        // as before.
        assert!(!packs_on(true, true, gb(6) + (512 << 20)));
        assert!(!packs_on(true, true, gb(10) - 1));
        assert!(!packs_on(false, true, gb(6)));
    }

    #[test]
    fn alias_share_override_accepts_switch_words_and_whitespace() {
        for on in ["1", "true", "TRUE", "on", " yes ", " 1 "] {
            assert_eq!(parse_alias_share_override(Some(OsStr::new(on))), Some(true), "{on:?}");
        }
        for off in ["0", "false", "FALSE", "off", " no ", " 0 "] {
            assert_eq!(parse_alias_share_override(Some(OsStr::new(off))), Some(false), "{off:?}");
        }
        for auto in [None, Some(""), Some("   "), Some("auto"), Some("maybe")] {
            assert_eq!(parse_alias_share_override(auto.map(OsStr::new)), None, "{auto:?}");
        }
    }

    const PRESSED: Sample = Sample { refused: 1000, pool_milli: 1000, card_over: false };
    const CALM: Sample = Sample { refused: 0, pool_milli: 700, card_over: false };

    fn run(p: &mut Pressure, s: Sample, frames: u32) -> Vec<u32> {
        (0..frames).filter_map(|_| p.step(s)).collect()
    }

    #[test]
    fn far_bands_are_thinned_first_and_the_nearest_last() {
        for level in 0..=MOST_PRESSURE {
            for band in 0..3 {
                assert!(adaptive_drop(level, band) >= adaptive_drop(level, band + 1), "level {level} band {band}");
            }
            if level < MOST_PRESSURE {
                for band in 0..=3 {
                    assert!(adaptive_drop(level, band) <= adaptive_drop(level + 1, band));
                }
            }
        }
        assert_eq!((0..=3).map(|b| adaptive_drop(0, b)).collect::<Vec<_>>(), [0, 0, 0, 0]);
        assert_eq!((0..=3).map(|b| adaptive_drop(1, b)).collect::<Vec<_>>(), [1, 1, 0, 0]);
        assert_eq!((0..=3).map(|b| adaptive_drop(MOST_PRESSURE, b)).collect::<Vec<_>>(), [2, 2, 2, 2]);
    }

    #[test]
    fn a_card_with_room_is_never_thinned() {
        let mut p = Pressure::default();
        assert!(run(&mut p, CALM, 10_000).is_empty());
        assert!(run(&mut p, Sample { refused: 0, pool_milli: 950, card_over: false }, 10_000).is_empty());
        assert_eq!(p.level, 0);
    }

    #[test]
    fn refusals_raise_fast_and_calm_lowers_slowly() {
        let mut p = Pressure::default();
        assert_eq!(run(&mut p, PRESSED, RAISE_FRAMES * MOST_PRESSURE), [1, 2, 3, 4]);
        // Held at the most.
        assert!(run(&mut p, PRESSED, 1000).is_empty());
        // A full pool that takes what it asks for holds the level.
        assert!(run(&mut p, Sample { refused: 0, pool_milli: 990, card_over: false }, 10_000).is_empty());
        assert_eq!(run(&mut p, CALM, LOWER_FRAMES - 1), Vec::<u32>::new());
        assert_eq!(run(&mut p, CALM, 1), [3]);
        // The card past its target presses as refusals do.
        let mut q = Pressure::default();
        assert_eq!(run(&mut q, Sample { refused: 0, pool_milli: 500, card_over: true }, RAISE_FRAMES), [1]);
    }

    #[test]
    fn a_small_cards_target_leaves_a_thirty_second_of_its_budget() {
        let f = |budget: u64| Figures { budget, system: budget, used: 0 };
        // A 6 GB laptop's budget: 5226 MB, the target 163 MB under it.
        assert_eq!(f(5226 << 20).target() >> 20, 5226 - 5226 / 32 - 1);
        // A small budget keeps the least margin.
        assert_eq!(f(4096 << 20).target(), (4096 - 160) << 20);
        // A large one a thirty-second.
        assert_eq!(f(16 << 30).target(), (16 << 30) - (512 << 20));
    }

    #[test]
    fn the_card_past_its_target_thins_far_bands_only_and_holds() {
        const OVER: Sample = Sample { refused: 0, pool_milli: 500, card_over: true };
        let mut p = Pressure::default();
        // Raised to the card's most and held there, however long.
        assert_eq!(run(&mut p, OVER, 100_000), (1..=CARD_OVER_MOST).collect::<Vec<_>>());
        // Refusals raise past it; the card past its target alone then
        // lowers back to its most, not below.
        let hot = Sample { refused: 5, pool_milli: 1000, card_over: true };
        assert_eq!(run(&mut p, hot, RAISE_FRAMES * 2), [3, 4]);
        let levels = run(&mut p, OVER, 1_000_000);
        assert_eq!(levels.last(), Some(&CARD_OVER_MOST));
        assert!(levels.iter().all(|&l| l >= CARD_OVER_MOST));
    }

    #[test]
    fn a_lowering_undone_soon_after_asks_for_a_longer_calm() {
        let mut p = Pressure::default();
        run(&mut p, PRESSED, RAISE_FRAMES * 2);
        assert_eq!(p.level, 2);
        assert_eq!(run(&mut p, CALM, LOWER_FRAMES), [1]);
        // Pressed again at once: a bounce.
        assert_eq!(run(&mut p, PRESSED, RAISE_FRAMES), [2]);
        assert_eq!(p.bounces, 1);
        assert!(run(&mut p, CALM, LOWER_FRAMES * 2 - 1).is_empty());
        assert_eq!(run(&mut p, CALM, 1), [1]);
        // Bounces are bounded.
        for _ in 0..10 {
            run(&mut p, PRESSED, RAISE_FRAMES);
            run(&mut p, CALM, LOWER_FRAMES << MOST_BOUNCES);
        }
        assert!(p.bounces <= MOST_BOUNCES);
    }

    #[test]
    fn reserve_under_target_admits_commits_denies_and_rolls_back() {
        let placed = PlacedCounter::new();
        // No figures reported: admitted without charging `placed`.
        let g = reserve_under_target_in(None, &placed, 4 * MIB, 64 * MIB).expect("admitted without figures");
        assert_eq!(placed.bytes(), 0);
        g.commit();
        assert_eq!(placed.bytes(), 0);

        // Budget 8192 MiB -> ceiling = target - 64 MiB; start 16 MiB below ceiling.
        let target = sample(8192, 0).target();
        let ceiling = target - 64 * MIB;
        let f = Figures { budget: 8192 * MIB, system: 8192 * MIB, used: ceiling - 16 * MIB };

        // 12 MiB fits (ceiling - 4 MiB <= ceiling); committed reservation persists.
        let g1 = reserve_under_target_in(Some(f), &placed, 12 * MIB, 64 * MIB).expect("fits below ceiling");
        assert_eq!(placed.bytes(), 12 * MIB);
        g1.commit();
        assert_eq!(placed.bytes(), 12 * MIB);

        // Exact boundary: +4 MiB -> 7600 + 16 = 7616 == ceiling -> admitted.
        let g2 = reserve_under_target_in(Some(f), &placed, 4 * MIB, 64 * MIB).expect("fits at exact ceiling");
        assert_eq!(placed.bytes(), 16 * MIB);

        // 1 byte over ceiling while g2 is reserved -> denied, placed unchanged.
        assert!(reserve_under_target_in(Some(f), &placed, 1, 64 * MIB).is_none());
        assert_eq!(placed.bytes(), 16 * MIB);

        // Dropping g2 without commit rolls back its 4 MiB (failed allocation path).
        drop(g2);
        assert_eq!(placed.bytes(), 12 * MIB);
        assert!(fits_target(Some(f), placed.bytes(), 4 * MIB, 64 * MIB));

        // Dropping a guard after a concurrent `look()` reset leaves counter at 0.
        let g3 = reserve_under_target_in(Some(f), &placed, 4 * MIB, 64 * MIB).expect("re-admitted after rollback");
        placed.reset();
        drop(g3);
        assert_eq!(placed.bytes(), 0);
    }

    #[test]
    fn reserve_under_target_stale_guard_drop_after_reset_preserves_new_interval_reservations() {
        let placed = PlacedCounter::new();
        // Budget 8192 MiB -> ceiling = target - 64 MiB; leave 96 MiB of room so
        // both guard A (64 MiB in-flight across reset) and guard B (32 MiB) can
        // overlap concurrently without overshooting the ceiling.
        let ceiling = sample(8192, 0).target() - 64 * MIB;
        let f = Figures { budget: 8192 * MIB, system: 8192 * MIB, used: ceiling - 96 * MIB };

        // 1. Guard A reserves 64 MiB in interval 0.
        let guard_a = reserve_under_target_in(Some(f), &placed, 64 * MIB, 64 * MIB).expect("guard A fits");
        assert_eq!(placed.in_flight(), 64 * MIB);
        assert_eq!(placed.bytes(), 64 * MIB);

        // 2. `look()` refreshes figures and resets committed bytes; in-flight
        // guard A stays accounted because its allocation has not completed.
        placed.reset();
        assert_eq!(placed.committed(), 0);
        assert_eq!(placed.in_flight(), 64 * MIB);
        assert_eq!(placed.bytes(), 64 * MIB);

        // 3. Guard B reserves 32 MiB in the new accounting interval.
        let guard_b = reserve_under_target_in(Some(f), &placed, 32 * MIB, 64 * MIB).expect("guard B fits");
        assert_eq!(placed.in_flight(), 96 * MIB);

        // 4. Guard A fails allocation and drops: must NOT subtract from B's 32 MiB.
        drop(guard_a);
        assert_eq!(placed.in_flight(), 32 * MIB);
        assert_eq!(placed.bytes(), 32 * MIB);

        // A 65 MiB request must still be denied because B's 32 MiB remains accounted (32 + 65 > 96).
        assert!(reserve_under_target_in(Some(f), &placed, 65 * MIB, 64 * MIB).is_none());

        // Dropping guard B rolls back its 32 MiB cleanly.
        drop(guard_b);
        assert_eq!(placed.in_flight(), 0);
        assert_eq!(placed.bytes(), 0);
    }

    #[test]
    fn reserve_under_target_commit_after_reset_remains_accounted_in_new_interval() {
        let placed = PlacedCounter::new();
        // Budget 8192 MiB -> ceiling = target - 64 MiB; leave 96 MiB of room.
        let ceiling = sample(8192, 0).target() - 64 * MIB;
        let f = Figures { budget: 8192 * MIB, system: 8192 * MIB, used: ceiling - 96 * MIB };

        // 1. Guard A reserves 64 MiB before a DXGI refresh.
        let guard_a = reserve_under_target_in(Some(f), &placed, 64 * MIB, 64 * MIB).expect("guard A fits");
        assert_eq!(placed.in_flight(), 64 * MIB);
        assert_eq!(placed.committed(), 0);

        // 2. `look()` samples DXGI before A's allocation completes and calls `reset()`.
        // A is still in-flight, so its 64 MiB must remain accounted.
        placed.reset();
        assert_eq!(placed.committed(), 0);
        assert_eq!(placed.in_flight(), 64 * MIB);
        assert_eq!(placed.bytes(), 64 * MIB);

        // 3. A's D3D12 allocation succeeds and commits into the new interval.
        guard_a.commit();
        assert_eq!(placed.in_flight(), 0);
        assert_eq!(placed.committed(), 64 * MIB);
        assert_eq!(placed.bytes(), 64 * MIB);

        // 4. Subsequent reservation must still see A's 64 MiB: 33 MiB exceeds the
        // 96 MiB room (64 + 33 > 96), whereas 32 MiB fits exactly.
        assert!(reserve_under_target_in(Some(f), &placed, 33 * MIB, 64 * MIB).is_none());
        let guard_b = reserve_under_target_in(Some(f), &placed, 32 * MIB, 64 * MIB).expect("32 MiB fits");
        assert_eq!(placed.bytes(), 96 * MIB);
        drop(guard_b);
        assert_eq!(placed.committed(), 64 * MIB);
        assert_eq!(placed.in_flight(), 0);

        // 5. The next `look()` (now observing A in DXGI `used`) clears `committed`.
        placed.reset();
        assert_eq!(placed.bytes(), 0);
    }

    #[test]
    fn placed_counter_concurrent_reserve_commit_drop_and_reset_preserves_invariants() {
        use std::sync::{Arc, Barrier};

        let placed = Arc::new(PlacedCounter::new());
        let ceiling = sample(8192, 0).target() - 64 * MIB;
        let f = Figures { budget: 8192 * MIB, system: 8192 * MIB, used: ceiling - 128 * MIB };
        let barrier = Arc::new(Barrier::new(5));

        let mut handles = Vec::new();
        for tid in 0..4u64 {
            let placed = Arc::clone(&placed);
            let barrier = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                for i in 0..2_000u64 {
                    if let Some(guard) = reserve_under_target_in(Some(f), &placed, 4 * MIB, 64 * MIB) {
                        if (i + tid) % 2 == 0 {
                            guard.commit();
                        } else {
                            drop(guard);
                        }
                    }
                    if i % 8 == 0 {
                        let _ = placed.try_add(MIB, |cur| f.used.saturating_add(cur).saturating_add(MIB) <= ceiling);
                    }
                }
            }));
        }
        {
            let placed = Arc::clone(&placed);
            let barrier = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                for _ in 0..2_000 {
                    placed.reset();
                    std::thread::yield_now();
                }
            }));
        }

        for h in handles {
            h.join().expect("worker panicked");
        }
        // Once all guards have either committed or dropped, zero bytes may remain in-flight.
        assert_eq!(placed.in_flight(), 0);
        placed.reset();
        assert_eq!(placed.bytes(), 0);
    }

    #[test]
    fn may_place_and_reserve_under_target_share_one_admission_gate() {
        use std::sync::Barrier;
        use std::sync::atomic::AtomicUsize;

        // 100 MiB of room: one 60 MiB placement fits, both together do not.
        let ceiling = sample(8192, 0).target() - 64 * MIB;
        let f = Figures { budget: 8192 * MIB, system: 8192 * MIB, used: ceiling - 100 * MIB };
        let placed = PlacedCounter::new();

        // Both threads load the admission figure, then wait before either may
        // compare-exchange, so neither can see the other's update. The old
        // split counters each passed this check and admitted both, taking
        // 120 MiB out of 100.
        let barrier = Barrier::new(2);
        let waits = AtomicUsize::new(0);
        let fits = |cur: u64| {
            if waits.fetch_add(1, Ordering::SeqCst) < 2 {
                barrier.wait();
            }
            fits_target(Some(f), cur, 60 * MIB, 64 * MIB)
        };
        let (added, reserved) = std::thread::scope(|scope| {
            let add = scope.spawn(|| placed.try_add(60 * MIB, &fits));
            let reserve = scope.spawn(|| placed.try_reserve(60 * MIB, &fits));
            (add.join().expect("may_place thread panicked"), reserve.join().expect("reserve thread panicked"))
        });

        assert_ne!(added, reserved, "both admission paths took the same stale figure");
        assert_eq!(placed.bytes(), 60 * MIB);
        if reserved {
            placed.release_in_flight(60 * MIB);
        }
        placed.reset();
        assert_eq!(placed.bytes(), 0);
    }

    #[test]
    #[ignore = "microbenchmark for lock-free PlacedCounter allocation-path CPU cost"]
    fn bench_placed_counter_lockfree_cost() {
        let placed = PlacedCounter::new();
        let ceiling = sample(8192, 0).target() - 64 * MIB;
        let f = Figures { budget: 8192 * MIB, system: 8192 * MIB, used: ceiling - 512 * MIB };
        const ITERS: u64 = 200_000;

        let t0 = Instant::now();
        for _ in 0..ITERS {
            let g = reserve_under_target_in(Some(f), &placed, 4 * MIB, 64 * MIB).expect("fits");
            g.commit();
            placed.reset();
        }
        let reserve_commit_ns = t0.elapsed().as_nanos() as f64 / ITERS as f64;

        let t1 = Instant::now();
        for _ in 0..ITERS {
            let ok = placed.try_add(4 * MIB, |cur| f.used.saturating_add(cur).saturating_add(4 * MIB) <= ceiling);
            assert!(ok);
            placed.reset();
        }
        let try_add_ns = t1.elapsed().as_nanos() as f64 / ITERS as f64;
        eprintln!(
            "PlacedCounter lock-free ({ITERS} iters): reserve+commit+reset={reserve_commit_ns:.1} ns/op, \
             try_add+reset={try_add_ns:.1} ns/op"
        );
    }

    #[test]
    fn reserve_under_target_handles_saturating_arithmetic() {
        let placed = PlacedCounter::new();
        let f = sample(1024, 512);
        // Margin larger than target -> ceiling saturates to 0 -> denied.
        assert!(reserve_under_target_in(Some(f), &placed, 4 * MIB, u64::MAX).is_none());
        assert_eq!(placed.bytes(), 0);
        // Huge allocation bytes -> saturating add never wraps to pass check.
        assert!(reserve_under_target_in(Some(f), &placed, u64::MAX, 64 * MIB).is_none());
        assert_eq!(placed.bytes(), 0);
    }

    #[test]
    fn is_over_target_checks_strictly_past_target() {
        assert!(!is_over_target(None));
        let budget = 8192 * MIB;
        let target = Figures { budget, system: budget, used: 0 }.target();
        assert!(!is_over_target(Some(Figures { budget, system: budget, used: target - 1 })));
        assert!(!is_over_target(Some(Figures { budget, system: budget, used: target })));
        assert!(is_over_target(Some(Figures { budget, system: budget, used: target + 1 })));
    }
}
