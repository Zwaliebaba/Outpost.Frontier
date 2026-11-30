//! A room's runtime, its data side (`room_control.cpp`, work package P5.9):
//! what `CreateRoomRuntime` builds from the room's data before it draws or
//! runs anything.
//!
//! - The props (`RoomControlLoadProps`): one per room prop whose priority
//!   the RtcSlider enables, with the flags the record gives it; the main
//!   prop marked.
//! - The buttons (`RoomControlBuildButtons`): one per hotspot whose
//!   behaviour makes one (1 to 6), with the location of its `room_switch`
//!   in the room's base; behaviours 7 to 12 make none, any other is
//!   reported and makes none.
//! - The ship pads (`FRoomShipPadTable::Build`): the player's pad (the
//!   first player placement) gets the player's ship when there is one and
//!   `player_ship` is enabled; then each ship package of the base's market
//!   goes on the first free for-sale pad.
//!
//! The props' meshes and scripts, the animations, the room's lights and
//! camera, the character placements, the flash lights, and the fade,
//! letterbox and cursor calls are the runtime's next increments.

use game_sim::data::Reports;
use game_sim::data::goods::{GoodCategory, GoodList};
use game_sim::data::rtc_slider::RtcSlider;
use neuron_core::diag::{self, DumpFlags};
use neuron_core::id::make_location_id;

use super::market::{ClientMarket, collect_category};
use super::room_data::RoomData;

/// `RoomControlHotspot.cpp`, for the unknown-behaviour report.
const ROOM_CONTROL_HOTSPOT_CPP: &str = "Client\\Gf\\RoomControlHotspot.cpp";

/// A room prop as `RoomControlLoadProps` made it (`FObjectProp` and its
/// `FRoomObject` flags).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeProp {
    /// `+0x38`: the prop's name.
    pub name: Vec<u8>,
    /// `+0x34`: the record's category.
    pub category: i32,
    /// `+0x49`: the room's main prop.
    pub main: bool,
    /// `+0x10`.
    pub visible: bool,
    /// `+0x11`.
    pub lit: bool,
    /// `+0x12`.
    pub fog: bool,
    /// `+0x14`: the record's running lights.
    pub running_lights: bool,
    /// `+0x15`.
    pub light_group: u8,
    /// `+0x16`.
    pub layer: u8,
    /// `+0x18`: the record's render type.
    pub render: i32,
}

/// A room button (`RoomButton`'s location and behaviour).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoomButton {
    /// `+0x08`: the hotspot's behaviour.
    pub behavior: i32,
    /// `+0x04`: the `room_switch` as a location of the room's base, 0
    /// without one.
    pub location: u32,
}

/// A ship pad (`FRoomShipPad`): which ship went on it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShipPad {
    /// `+0x08`: the player's ship.
    pub player: bool,
    /// The ship package whose dealer ship is on it (`+0x0c`), 0 for none.
    pub sale: u32,
}

/// The ship-pad table (`FRoomShipPadTable`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShipPads {
    /// `+0x14`: the player's pad, -1 for none.
    pub player_pad: i32,
    /// One per ship placement, in order.
    pub pads: Vec<ShipPad>,
}

/// A room's runtime, its data side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomRuntime {
    /// `+0x38`.
    pub room: u32,
    /// `+0x34`.
    pub base: u32,
    /// `+0x618`, `+0x818`.
    pub props: Vec<RuntimeProp>,
    /// `+0x1134`, `+0x1334`.
    pub buttons: Vec<RoomButton>,
    /// `+0x1020`.
    pub pads: ShipPads,
}

/// What `CreateRoomRuntime`'s data side reads besides the room.
pub struct RuntimeInputs<'a> {
    /// `RtcSlider`.
    pub rtc: &'a RtcSlider,
    /// The base's market (`GetClientLocationBaseMarket`); `None` holds no
    /// packages.
    pub market: Option<&'a ClientMarket>,
    /// The goods list (the packages' categories).
    pub goods: &'a GoodList,
    /// `GetPlayerShipArchetypeId`: 0 without a ship.
    pub player_ship_archetype: u32,
}

/// `RoomControlLoadProps`'s props.
fn props(room: &RoomData, rtc: &RtcSlider, reports: &mut Reports) -> Vec<RuntimeProp> {
    room.props
        .iter()
        .filter(|p| rtc.is_enabled_id(p.priority, reports))
        .map(|p| RuntimeProp {
            name: p.name.clone().unwrap_or_default(),
            category: p.category,
            main: p.room_main,
            visible: p.visible,
            lit: p.lit,
            fog: p.fog,
            running_lights: p.running_lights,
            light_group: p.light_group,
            layer: p.layer,
            render: p.render_type.cast_signed(),
        })
        .collect()
}

/// `RoomControlBuildButtons`'s buttons.
fn buttons(room: &RoomData, base: u32) -> Vec<RoomButton> {
    let mut out = Vec::new();
    for hotspot in &room.hotspots {
        match hotspot.behavior {
            1..=6 => out.push(RoomButton {
                behavior: hotspot.behavior,
                location: hotspot
                    .room_switch
                    .as_deref()
                    .map_or(0, |name| make_location_id(base, name)),
            }),
            7..=12 => {}
            other => diag::dump(
                DumpFlags::WARNING,
                &format!(
                    "{ROOM_CONTROL_HOTSPOT_CPP}(91) : *** WARNING: Unknown button behavior type [{other}]"
                ),
            ),
        }
    }
    out
}

/// `FRoomShipPadTable::Build`.
fn ship_pads(room: &RoomData, inputs: &RuntimeInputs<'_>, reports: &mut Reports) -> ShipPads {
    let mut pads = vec![ShipPad::default(); room.ships.len()];
    let free = |pads: &[ShipPad], i: usize| !pads[i].player && pads[i].sale == 0;
    let player_pad = (0..pads.len()).find(|&i| free(&pads, i) && room.ships[i].player_ship);
    if let Some(i) = player_pad
        && inputs.player_ship_archetype != 0
        && inputs.rtc.is_enabled(b"player_ship", reports)
    {
        pads[i].player = true;
    }
    let packages = inputs
        .market
        .map(|m| collect_category(m, inputs.goods, GoodCategory::Ship))
        .unwrap_or_default();
    for good in packages {
        if let Some(i) = (0..pads.len()).find(|&i| free(&pads, i) && room.ships[i].for_sale) {
            pads[i].sale = good;
        }
    }
    ShipPads {
        player_pad: player_pad.map_or(-1, |i| i32::try_from(i).unwrap_or(-1)),
        pads,
    }
}

/// `CreateRoomRuntime`'s data side for `room` (its ids `room_id` in
/// `base_id`), in the reference's order: the props, the ship pads, the
/// buttons.
#[must_use]
pub fn create(
    room_id: u32,
    base_id: u32,
    room: &RoomData,
    inputs: &RuntimeInputs<'_>,
    reports: &mut Reports,
) -> RoomRuntime {
    let props = props(room, inputs.rtc, reports);
    let pads = ship_pads(room, inputs, reports);
    let buttons = buttons(room, base_id);
    RoomRuntime {
        room: room_id,
        base: base_id,
        props,
        buttons,
        pads,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::room_data::{Frame, Hotspot, RoomProp, ShipPlacement};

    fn prop(name: &str, priority: u32, main: bool) -> RoomProp {
        RoomProp {
            template: None,
            name: Some(name.as_bytes().to_vec()),
            category: 2,
            frame: Frame::IDENTITY,
            visible: true,
            lit: false,
            fog: true,
            room_main: main,
            light_group: 3,
            layer: 1,
            render_type: 2,
            loadout: Vec::new(),
            priority,
            running_lights: true,
        }
    }

    fn hotspot(behavior: i32, room_switch: Option<&str>) -> Hotspot {
        Hotspot {
            name: None,
            room_switch: room_switch.map(|s| s.as_bytes().to_vec()),
            virtual_room: None,
            set_virtual_room: None,
            behavior,
            state_send: 0,
            state_read: 0,
            state_transitions: [None, None, None, None],
        }
    }

    fn ship(player: bool, for_sale: bool) -> ShipPlacement {
        ShipPlacement {
            nickname: None,
            frame: Frame::IDENTITY,
            player_ship: player,
            for_sale,
            landing_script: None,
            launching_script: None,
        }
    }

    #[test]
    fn props_buttons_and_pads_follow_the_room() {
        let mut room = RoomData::default();
        let disabled = neuron_core::id::create_id(b"disabled_prop");
        room.props = vec![prop("a", 0, false), prop("b", disabled, true)];
        room.hotspots = vec![
            hotspot(1, Some("Bar")),
            hotspot(7, Some("Deck")),
            hotspot(4, None),
            hotspot(99, None),
        ];
        room.ships = vec![ship(false, true), ship(true, false), ship(true, false)];
        let mut rtc = RtcSlider::default();
        rtc.settings.insert(
            disabled,
            game_sim::data::rtc_slider::Setting {
                name_id: disabled,
                threshold: 1.0,
                compare_mode: 0,
            },
        );
        let goods = GoodList::default();
        let inputs = RuntimeInputs {
            rtc: &rtc,
            market: None,
            goods: &goods,
            player_ship_archetype: 5,
        };
        let mut reports = Reports::default();
        let r = create(70, 7, &room, &inputs, &mut reports);
        assert_eq!(r.props.len(), 1, "the slider disables the second prop");
        assert_eq!(r.props[0].name, b"a");
        assert!(r.props[0].running_lights && r.props[0].fog && !r.props[0].lit);
        assert_eq!(
            r.buttons,
            [
                RoomButton {
                    behavior: 1,
                    location: make_location_id(7, b"Bar")
                },
                RoomButton {
                    behavior: 4,
                    location: 0
                },
            ],
            "7 makes no button, 99 is reported"
        );
        assert_eq!(r.pads.player_pad, 1);
        assert_eq!(
            r.pads.pads,
            [
                ShipPad::default(),
                ShipPad {
                    player: true,
                    sale: 0
                },
                ShipPad::default()
            ]
        );
        // Without a ship the player's pad is found but stays empty.
        let inputs = RuntimeInputs {
            player_ship_archetype: 0,
            ..inputs
        };
        let r = create(70, 7, &room, &inputs, &mut reports);
        assert_eq!(r.pads.player_pad, 1);
        assert!(!r.pads.pads[1].player);
    }
}
