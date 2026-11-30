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
//! - The room's lights: one [`GfLightWrapper`] per room light
//!   (`GfLightWrapperCreate` with the light's frame, `D3DLIGHT8`,
//!   direction and group).
//! - The camera: `RoomCameraCreate` over the render surface, then
//!   `InstallRoomDataCamera` with the room's camera (`RoomData::fixup`'s
//!   `setup_Camera`: the camera of the room's `[Camera]` name, one of the
//!   three debug poses, or the default).
//! - The character placements (`BuildCharacterPlacements`): every
//!   placement whose posture is not 3.
//!
//! The props' meshes and scripts, the animations, the flash lights, and
//! the fade, letterbox and cursor calls are the runtime's next
//! increments.

use game_sim::data::Reports;
use game_sim::data::config::GameData;
use game_sim::data::goods::GoodCategory;
use neuron_core::diag::{self, DumpFlags};
use neuron_core::id::make_location_id;

use neuron_client::engine::camera::ViewCamera;

use super::market::{ClientMarket, collect_category};
use super::room_data::{Frame, RoomCamera, RoomData};
use crate::gf_light::GfLightWrapper;

/// `RoomControlHotspot.cpp`, for the unknown-behaviour report.
const ROOM_CONTROL_HOTSPOT_CPP: &str = "Client\\Gf\\RoomControlHotspot.cpp";

/// A room prop as `RoomControlLoadProps` made it (`FObjectProp` and its
/// `FRoomObject` flags).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeProp {
    /// `+0x38`: the prop's name.
    pub name: Vec<u8>,
    /// The record's template (`FPropData::Template`).
    pub template: Vec<u8>,
    /// `ResolveTemplate`'s id (0 for an unknown indirection, and for a
    /// category `Load` does not handle).
    pub id: u32,
    /// The PetalDB record or archetype of that id was found.
    pub found: bool,
    /// The mesh it names (the record's mesh, or the archetype's
    /// `DA_archetype`); `None` when not found.
    pub mesh: Option<Vec<u8>>,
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
#[derive(Clone, Debug, PartialEq)]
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
    /// `+0xe4`, `+0x2e4`.
    pub lights: Vec<GfLightWrapper>,
    /// `+0x500`.
    pub camera: ViewCamera,
    /// `+0x504`: the placements' names.
    pub placements: Vec<Option<Vec<u8>>>,
}

/// What `CreateRoomRuntime`'s data side reads besides the room.
pub struct RuntimeInputs<'a> {
    /// The game data: the RtcSlider, the goods (the packages' categories),
    /// the universe (the base's ship and terrain nicknames), the PetalDB
    /// and the archetypes (the props' templates).
    pub game: &'a GameData,
    /// The base's market (`GetClientLocationBaseMarket`); `None` holds no
    /// packages.
    pub market: Option<&'a ClientMarket>,
    /// `GetPlayerShipArchetypeId`: 0 without a ship.
    pub player_ship_archetype: u32,
    /// The render surface's width and height (`RoomCameraCreate`'s
    /// viewport).
    pub surface: (u32, u32),
}

/// `ResetRoomCamera`: at the origin, identity, 35 degrees, 0.25 to 1e6.
fn default_camera() -> RoomCamera {
    RoomCamera {
        name: None,
        frame: Frame::IDENTITY,
        fov: 35.0,
        near: 0.25,
        far: 1_000_000.0,
    }
}

/// A debug pose's camera: the position and the 3x3 row by row, as bits.
fn debug_camera(pos: [u32; 3], orient: [u32; 9]) -> RoomCamera {
    RoomCamera {
        name: None,
        frame: Frame {
            pos: pos.map(f32::from_bits),
            orient: orient.map(f32::from_bits),
        },
        ..default_camera()
    }
}

/// `RoomData::setup_Camera`: the default without a camera name; the three
/// debug names (any case) install their fixed poses; any other name takes
/// the first camera of that name (any case), or keeps the default.
#[must_use]
pub fn setup_camera(room: &RoomData) -> RoomCamera {
    let Some(name) = room.camera_name.as_deref() else {
        return default_camera();
    };
    if name.eq_ignore_ascii_case(b"debug_detailtest") {
        return debug_camera(
            [0xbf80_4189, 0x3fb5_8106, 0x4033_a5e3],
            [
                0x3f7c_28f6,
                0xbcfc_5048,
                0x3e2d_ab9f,
                0xbaaa_64c3,
                0x3f7b_8bac,
                0x3e3d_bf48,
                0xbe30_89a0,
                0xbe3b_2fec,
                0x3f77_c84b,
            ],
        );
    }
    if name.eq_ignore_ascii_case(b"debug_straight_up") {
        return RoomCamera {
            frame: Frame {
                pos: [0.0; 3],
                orient: [1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 1.0, 0.0],
            },
            ..default_camera()
        };
    }
    if name.eq_ignore_ascii_case(b"debug_anim") {
        // The 3x3 is built from three columns.
        return debug_camera(
            [0xc034_3958, 0x3f98_51ec, 0x409f_f7cf],
            [
                0x3d25_2157,
                0xbe33_3db0,
                0x3f7b_d662,
                0xbdd2_dcb1,
                0x3f7a_8390,
                0x3e36_9ec3,
                0xbf7e_6e44,
                0xbdde_2ac3,
                0x3caf_8bdf,
            ],
        );
    }
    room.cameras
        .iter()
        .find(|c| {
            c.name
                .as_deref()
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
        })
        .map_or_else(default_camera, Clone::clone)
}

/// `RoomCameraCreate`, then `InstallRoomDataCamera` with `camera`.
#[must_use]
pub fn room_camera(surface: (u32, u32), camera: &RoomCamera) -> ViewCamera {
    let mut view = ViewCamera::new(surface, 35.0, 0.25, 1_000_000.0);
    let mut transform = [0.0; 12];
    transform[..9].copy_from_slice(&camera.frame.orient);
    transform[9..].copy_from_slice(&camera.frame.pos);
    view.set_transform(&transform);
    view.set_half_fov_x(camera.fov);
    view.set_z_near(camera.near);
    view.set_z_far(camera.far);
    view
}

/// `ObjectProp.cpp`, for the props' reports.
const OBJECT_PROP_CPP: &str = "Client\\Gf\\ObjectProp.cpp";

/// A base's ship or terrain nickname.
type BaseSlot = fn(&game_sim::data::universe::Base) -> u32;

/// `FObjectProp::ResolveTemplate`: an ordinary name is its id; a `$...`
/// name (any case) is one of the base's ship and terrain nicknames; any
/// other `$...` name is reported and resolves to 0.
fn resolve_template(template: &[u8], base: u32, game: &GameData) -> u32 {
    if template.first() != Some(&b'$') {
        return neuron_core::id::create_id(template);
    }
    let b = game.universe.bases.get(&base);
    let slot = |f: BaseSlot| b.map_or(0, f);
    let names: [(&[u8], BaseSlot); 15] = [
        (b"$ship_sml_01", |b| b.ship_sml[0]),
        (b"$ship_sml_02", |b| b.ship_sml[1]),
        (b"$ship_sml_03", |b| b.ship_sml[2]),
        (b"$ship_mdm_01", |b| b.ship_mdm[0]),
        (b"$ship_mdm_02", |b| b.ship_mdm[1]),
        (b"$ship_mdm_03", |b| b.ship_mdm[2]),
        (b"$ship_lrg_01", |b| b.ship_lrg[0]),
        (b"$ship_lrg_02", |b| b.ship_lrg[1]),
        (b"$ship_lrg_03", |b| b.ship_lrg[2]),
        (b"$terrain_tiny", |b| b.terrain_tiny),
        (b"$terrain_sml", |b| b.terrain_sml),
        (b"$terrain_mdm", |b| b.terrain_mdm),
        (b"$terrain_lrg", |b| b.terrain_lrg),
        (b"$terrain_dyna_01", |b| b.terrain_dyna_01),
        (b"$terrain_dyna_02", |b| b.terrain_dyna_02),
    ];
    if let Some((_, f)) = names.iter().find(|(n, _)| n.eq_ignore_ascii_case(template)) {
        return slot(*f);
    }
    diag::dump(
        DumpFlags::ERROR,
        &format!(
            "{OBJECT_PROP_CPP}(216) : *** ERROR: Invalid indirection template name {} in prop\n",
            String::from_utf8_lossy(template)
        ),
    );
    0
}

/// `FObjectProp::Load`'s resolution: the template's id, then the PetalDB
/// record (categories 0, 5, 6) or the ship, solar, asteroid or equipment
/// archetype (1 to 4) and the mesh it names; a missing one reported.
fn resolve_prop(
    template: &[u8],
    category: i32,
    base: u32,
    game: &GameData,
) -> (u32, bool, Option<Vec<u8>>) {
    let shown = String::from_utf8_lossy(template).into_owned();
    match category {
        0 | 5 | 6 => {
            let id = resolve_template(template, base, game);
            let record = usize::try_from(category)
                .ok()
                .and_then(|c| game.petals.find(c, id));
            if record.is_none() {
                diag::dump(
                    DumpFlags::ERROR,
                    &format!(
                        "{OBJECT_PROP_CPP}(134) : *** ERROR: No valid PetalDB archetype for prop {shown}\n"
                    ),
                );
            }
            (id, record.is_some(), record.map(|r| r.mesh.clone()))
        }
        1..=4 => {
            let id = resolve_template(template, base, game);
            let a = &game.archetypes;
            let root = match category {
                1 => a.ships.get(&id).map(|s| &s.eq_obj.root),
                2 => a.solars.get(&id).map(|s| &s.eq_obj.root),
                3 => a.asteroids.get(&id).map(|s| &s.root),
                _ => a.equipment.get(&id).map(|s| &s.root),
            };
            if root.is_none() {
                diag::dump(
                    DumpFlags::ERROR,
                    &format!(
                        "{OBJECT_PROP_CPP}(105) : *** ERROR: No valid archetype for prop {shown}\n"
                    ),
                );
            }
            (
                id,
                root.is_some(),
                root.map(|r| game.strings.get(r.da_archetype).to_vec()),
            )
        }
        _ => (0, false, None),
    }
}

/// `RoomControlLoadProps`'s props, each resolved as `FObjectProp::Load`
/// resolves it.
fn props(room: &RoomData, base: u32, game: &GameData, reports: &mut Reports) -> Vec<RuntimeProp> {
    room.props
        .iter()
        .filter(|p| game.rtc_slider.is_enabled_id(p.priority, reports))
        .map(|p| {
            let template = p.template.clone().unwrap_or_default();
            let (id, found, mesh) = resolve_prop(&template, p.category, base, game);
            RuntimeProp {
                name: p.name.clone().unwrap_or_default(),
                template,
                id,
                found,
                mesh,
                category: p.category,
                main: p.room_main,
                visible: p.visible,
                lit: p.lit,
                fog: p.fog,
                running_lights: p.running_lights,
                light_group: p.light_group,
                layer: p.layer,
                render: p.render_type.cast_signed(),
            }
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
        && inputs.game.rtc_slider.is_enabled(b"player_ship", reports)
    {
        pads[i].player = true;
    }
    let packages = inputs
        .market
        .map(|m| collect_category(m, &inputs.game.goods, GoodCategory::Ship))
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
    let props = props(room, base_id, inputs.game, reports);
    let room_camera_info = setup_camera(room);
    let lights = room
        .lights
        .iter()
        .map(|l| GfLightWrapper::create(&l.frame.words(), &l.d3d, l.direction, l.light_group))
        .collect();
    let camera = room_camera(inputs.surface, &room_camera_info);
    let placements = room
        .characters
        .iter()
        .filter(|c| c.posture != 3)
        .map(|c| c.name.clone())
        .collect();
    let pads = ship_pads(room, inputs, reports);
    let buttons = buttons(room, base_id);
    RoomRuntime {
        room: room_id,
        base: base_id,
        props,
        buttons,
        pads,
        lights,
        camera,
        placements,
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
    fn the_camera_is_the_named_one_a_debug_pose_or_the_default() {
        let mut room = RoomData::default();
        assert_eq!(setup_camera(&room).fov, 35.0);
        room.cameras.push(RoomCamera {
            name: Some(b"Cam_Bar".to_vec()),
            frame: Frame::IDENTITY,
            fov: 20.0,
            near: 0.5,
            far: 100.0,
        });
        room.camera_name = Some(b"cam_bar".to_vec());
        assert_eq!(setup_camera(&room).fov, 20.0, "names compare in any case");
        room.camera_name = Some(b"DEBUG_STRAIGHT_UP".to_vec());
        assert_eq!(setup_camera(&room).frame.orient[5], -1.0);
        room.camera_name = Some(b"missing".to_vec());
        assert_eq!(setup_camera(&room).near, 0.25);
        let view = room_camera((1024, 768), &setup_camera(&room));
        assert_eq!((view.z_near, view.z_far), (0.25, 1_000_000.0));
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
        let mut game = GameData::default();
        game.rtc_slider.settings.insert(
            disabled,
            game_sim::data::rtc_slider::Setting {
                name_id: disabled,
                threshold: 1.0,
                compare_mode: 0,
            },
        );
        let inputs = RuntimeInputs {
            game: &game,
            market: None,
            player_ship_archetype: 5,
            surface: (1024, 768),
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
