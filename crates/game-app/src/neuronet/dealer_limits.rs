//! How many of a market good the player can buy (`NnDealer::GetMaxBuyCount`,
//! `nn_dealer.cpp`), and the reason when none: a pure function of what the
//! dealer reads of the client ([`BuyLimitInput`]).
//!
//! The reasons are the ones the dealer's update turns into its error line
//! (`ShowErrorText`): 1 no hold space, 2 not enough money, 3 no ship, 9 and
//! 10 the nanobot and shield battery limits, 11 the ammunition limit.

use neuron_core::num::trunc_to_i32;

/// `ShowErrorText`'s reasons [`max_buy_count`] gives.
pub mod reason {
    /// The hold has no room for one.
    pub const NO_HOLD_SPACE: i32 = 1;
    /// The credits do not pay for one package.
    pub const NOT_ENOUGH_MONEY: i32 = 2;
    /// The player has no ship.
    pub const NO_SHIP: i32 = 3;
    /// The ship carries its nanobot limit.
    pub const NANOBOT_LIMIT: i32 = 9;
    /// The ship carries its shield battery limit.
    pub const SHIELD_BATTERY_LIMIT: i32 = 10;
    /// The ammunition limit (`MAX_PLAYER_AMMO`) is carried.
    pub const AMMO_LIMIT: i32 = 11;
}

/// A packed good's limit under the cargo filter: the nanobots' or the
/// shield batteries' (`Archetype::Ship +0x140`, `+0x144`; a negative limit
/// caps nothing) and how many the partner's loadout already carries
/// (`find_matching_cargo(arch, 0, 1.0f)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackedLimit {
    pub limit: i32,
    pub carried: i32,
    /// [`reason::NANOBOT_LIMIT`] or [`reason::SHIELD_BATTERY_LIMIT`].
    pub reason: i32,
}

/// What `GetMaxBuyCount` reads.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BuyLimitInput {
    /// `GetPlayerShipArchetypeIdbaseline()`.
    pub ship_arch_id: u32,
    /// The good's market entry (`ClientMarketFindEntry`): its stock and
    /// its package price (`GetMarketPackagePrice`); `None` for good 0 or no
    /// entry.
    pub entry: Option<(i32, u32)>,
    /// `GetPlayerCreditsbaseline()`.
    pub credits: u32,
    /// The partner's hardpoint hint (`+0x394`) names a hardpoint: one at a
    /// time.
    pub hint_hardpoint: bool,
    /// The good's equipment volume (`Equipment +0x5c`) when the archetype
    /// and its equipment answer and it is not 0.
    pub volume: Option<f32>,
    /// `GetPlayerShipHoldSizebaseline()`.
    pub hold_size: f32,
    /// The player's list's `get_cargo_space_occupied()`.
    pub cargo_used: f32,
    /// The partner's filter (`+0x32c`).
    pub partner_mode: i32,
    /// The good is the nanobots or the shield batteries (`G_NanobotArchId`,
    /// `G_ShieldBatteryArchId`), which the cargo filter does not take one
    /// at a time.
    pub packed_good: bool,
    /// Their limit, when the player's ship archetype is known
    /// (`Archetype::GetShip`); `None` caps nothing.
    pub packed: Option<PackedLimit>,
    /// Under the ammunition filter: `MAX_PLAYER_AMMO` and the count the
    /// partner's loadout carries of the good.
    pub ammo: (i32, i32),
}

/// `GetMaxBuyCount(good, &reason)`: the count and the reason (0 when the
/// count is positive, or when nothing set one).
#[must_use]
pub fn max_buy_count(input: &BuyLimitInput) -> (i32, i32) {
    if input.ship_arch_id == 0 {
        return (0, reason::NO_SHIP);
    }
    let Some((stock, package_price)) = input.entry else {
        return (0, 0);
    };
    if stock <= 0 {
        return (0, 0);
    }
    // `credits / price` (unsigned; a zero price faults in the reference:
    // none here, D1148).
    let Some(affordable) = input.credits.checked_div(package_price) else {
        return (0, reason::NOT_ENOUGH_MONEY);
    };
    let mut count = affordable.cast_signed();
    if count <= 0 {
        return (0, reason::NOT_ENOUGH_MONEY);
    }
    if input.hint_hardpoint {
        let cap = stock.min(1);
        return (count.min(cap), 0);
    }
    // The hold cap: the free hold over the volume, else the stock (`ftol`).
    let hold = match input.volume {
        Some(volume) => {
            (f64::from(input.hold_size) - f64::from(input.cargo_used)) / f64::from(volume)
        }
        None => f64::from(stock),
    };
    let hold_cap = trunc_to_i32(hold);
    if count >= hold_cap {
        count = hold_cap;
    }
    if count >= stock {
        count = stock;
    }
    if count < 0 {
        count = 0;
    }
    let mut why = 0;
    if matches!(input.partner_mode, 0 | 2 | 3) {
        let packed_good = input.partner_mode == 3 && input.packed_good;
        if !packed_good && count > 1 {
            count = 1;
        }
        if packed_good && let Some(p) = input.packed {
            let room = p.limit - p.carried;
            if count > room && p.limit >= 0 {
                count = room;
            }
            if count <= 0 {
                why = p.reason;
                count = 0;
            }
        }
    }
    if input.partner_mode == 1 {
        if why != 0 {
            return (count, why);
        }
        let (max_ammo, carried) = input.ammo;
        let room = max_ammo - carried;
        if count > room {
            count = room;
        }
        if count <= 0 {
            return (0, reason::AMMO_LIMIT);
        }
    }
    if why != 0 || hold_cap > 0 {
        return (count, why);
    }
    (0, reason::NO_HOLD_SPACE)
}

#[cfg(test)]
mod tests;
