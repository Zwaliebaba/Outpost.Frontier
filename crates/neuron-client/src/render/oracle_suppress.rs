//! TEMP (PT47 split, never merged): draw classes an oracle script can
//! suppress with `suppress <class> ...`, to find which class whitens
//! ng1's opening-960 shot. Nothing reads the flags outside an oracle run
//! that set them.

use core::sync::atomic::{AtomicU32, Ordering};

/// The Veilborn (Nomad) material's draws (`submit_veilborn`).
pub const VEILBORN: u32 = 1;
/// Every particle effect's draw (`Effect::draw`).
pub const PARTICLES: u32 = 2;
/// The sun effect's draw: the suns' glows, spikes and flares.
pub const LENS_GLOW: u32 = 4;
/// One particle draw context's draws (`AlDrawContextDraw`), context `n`
/// at bit `8 + n` (0 basic, 1 rect, 2 perp, 4 dust, 5 beam).
pub const PARTICLE_CONTEXT0: u32 = 1 << 8;
/// Basic-context draws of at least 100 vertices (f1078's smokecards).
pub const BASIC_LARGE: u32 = 1 << 24;
/// Basic-context draws of fewer than 100 vertices (f1078's flares).
pub const BASIC_SMALL: u32 = 1 << 25;

/// Print a `pt47-small` line per basic-context draw of fewer than 100
/// vertices.
pub const TRACE: u32 = 1 << 26;
/// Suppress only the frame's small basic draw number [`pick`] (from 0).
pub const SMALL_ONE: u32 = 1 << 27;
/// Suppress the frame's small basic draws from number [`pick`] on.
pub const SMALL_FROM: u32 = 1 << 28;

static FLAGS: AtomicU32 = AtomicU32::new(0);
static PICK: AtomicU32 = AtomicU32::new(0);
static ORDINAL: AtomicU32 = AtomicU32::new(0);
static FRAME: AtomicU32 = AtomicU32::new(0);

/// A new oracle frame: the small draws count from 0 again.
pub fn new_frame(frame: u32) {
    ORDINAL.store(0, Ordering::Relaxed);
    FRAME.store(frame, Ordering::Relaxed);
}

/// The oracle frame [`new_frame`] last set.
#[must_use]
pub fn frame() -> u32 {
    FRAME.load(Ordering::Relaxed)
}

/// The next small basic draw's number in the frame.
pub fn next_small() -> u32 {
    ORDINAL.fetch_add(1, Ordering::Relaxed)
}

/// Whether the frame's small basic draw number `k` is suppressed.
#[must_use]
pub fn small_suppressed(k: u32) -> bool {
    let pick = PICK.load(Ordering::Relaxed);
    (on(SMALL_ONE) && k == pick) || (on(SMALL_FROM) && k >= pick)
}

/// Replaces the suppressed classes.
pub fn set(bits: u32) {
    FLAGS.store(bits, Ordering::Relaxed);
}

/// Whether `class` is suppressed.
#[must_use]
pub fn on(class: u32) -> bool {
    FLAGS.load(Ordering::Relaxed) & class != 0
}

/// The bits of a class name, `None` for an unknown one.
#[must_use]
pub fn class(name: &str) -> Option<u32> {
    match name {
        "veilborn" => Some(VEILBORN),
        "particles" => Some(PARTICLES),
        "lensglow" => Some(LENS_GLOW),
        "none" => Some(0),
        "basiclarge" => Some(BASIC_LARGE),
        "basicsmall" => Some(BASIC_SMALL),
        "trace" => Some(TRACE),
        _ if name.starts_with("smallfrom") => name[9..].parse::<u32>().ok().map(|n| {
            PICK.store(n, Ordering::Relaxed);
            SMALL_FROM
        }),
        _ if name.starts_with("small") => name[5..].parse::<u32>().ok().map(|n| {
            PICK.store(n, Ordering::Relaxed);
            SMALL_ONE
        }),
        _ if name.starts_with("pctx") => name[4..]
            .parse::<u32>()
            .ok()
            .filter(|&n| n < 16)
            .map(|n| PARTICLE_CONTEXT0 << n),
        _ => None,
    }
}
