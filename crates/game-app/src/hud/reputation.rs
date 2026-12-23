//! `HudReputationColor` (`hud_target.cpp:1247-1323`): the colour of an
//! object by its attitude towards the player, which the targetable
//! objects' markers, the contact list's rows and the target panel's labels
//! share, read from single player's shared world.

use game_sim::ai::world::AiWorld;
use game_sim::object::{ObjHandle, Object, World};
use neuron_client::ui::pulse::palette;

/// `HudReputationColor`'s rule: pink for a player's ship in the player's
/// own group; else by the other's attitude towards the player (white when
/// the query fails): red at or below -0.6, white at or below -0.2 or
/// below 0.6, green at or above 0.6. The client ship's +0x18c bit 2
/// (purple) is never set in the reference.
#[must_use]
#[allow(clippy::neg_cmp_op_on_partial_ord)]
pub fn reputation_colour(attitude: Option<f32>, same_group_player: bool) -> u32 {
    if same_group_player {
        return palette::PINK;
    }
    let Some(a) = attitude else {
        return palette::WHITE;
    };
    if a <= -0.6 {
        palette::RED
    } else if a <= -0.2 || !(a >= 0.6) {
        palette::WHITE
    } else {
        palette::GREEN
    }
}

/// `HudReputationColor(player, other)` over the world: white without
/// either; a ship whose player asks for a trade purple; a player's ship (the client's ship bucket holds every ship)
/// with a non-zero group the player's ship shares is pink; else
/// [`reputation_colour`] of the other's attitude towards the player.
#[must_use]
pub fn hud_reputation_colour(
    world: &World,
    player: Option<ObjHandle>,
    other: Option<ObjHandle>,
) -> u32 {
    let exists = |h: &ObjHandle| world.get(*h).is_some();
    let (Some(player), Some(other)) = (player.filter(exists), other.filter(exists)) else {
        return palette::WHITE;
    };
    if world
        .get(other)
        .and_then(Object::as_ship)
        .is_some_and(|s| s.asks_for_trade)
    {
        return palette::PURPLE;
    }
    let group = |h: ObjHandle| {
        world
            .get(h)
            .and_then(Object::as_ship)
            .map_or(0, |s| s.group_id)
    };
    let same_group = world
        .get(other)
        .and_then(Object::as_ship)
        .is_some_and(|s| s.is_player && s.group_id != 0 && group(player) == s.group_id);
    reputation_colour(world.attitude(other, player), same_group)
}
