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
//!   goes on the first free for-sale pad. Each ship on a pad is a room
//!   object ([`RoomShip`]: `FObjectShip`, `FDealerShipObject`): the ship
//!   archetype's model with its companion's materials, placed with its
//!   `HpMount` on the pad (`GfShipPlaceOnMount`).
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
use game_sim::protocol::base_props::CharacterProperties;
use neuron_core::diag::{self, DumpFlags};
use neuron_core::id::make_location_id;

use game_sim::object::bounds::HardpointSummary;
use game_sim::object::csys::csys_interpolate;
use neuron_client::engine::MaterialEntry;
use neuron_client::engine::camera::ViewCamera;
use neuron_core::math::{Matrix, Transform, Vector, mul_transform, transpose_transform};
use neuron_core::scene::InstanceId;

use super::character_object::SharedCharacter;
use super::equip_visuals::{EquipVisuals, LoadoutItem};
use super::market::{ClientMarket, collect_category};
use super::room_data::{Frame, RoomCamera, RoomData};
use crate::engine_instance::{InstanceEngine, LoadedInstance, ScriptSet, instance_matrix};
use crate::flash_light::FlashLight;
use crate::gf_light::GfLightWrapper;

/// `RoomControlHotspot.cpp`, for the unknown-behaviour report.
/// The room animation slots (`+0x64`).
const ROOM_ANIMATIONS: usize = 0x20;

/// The source file `RoomControlStartAnimations`' reports name.
const ROOM_CONTROL_CPP: &str = "Client\\gf\\RoomControl.cpp";

/// The source file `FlashLightSetInfo::fixup`'s reports name.
const ROOM_DATA_CPP: &str = "Common\\RoomData.cpp";

const ROOM_CONTROL_HOTSPOT_CPP: &str = "Client\\Gf\\RoomControlHotspot.cpp";

/// `G_RoomObjects`' order: `FRoomObject`'s constructor appends each room
/// object (prop, ship, script prop or character) to the one list, which
/// `RoomControlDraw` walks layer by layer. Each takes the next number as
/// it is made.
static NEXT_ROOM_OBJECT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The next room object's place in `G_RoomObjects`.
#[must_use]
pub fn next_room_object() -> u64 {
    NEXT_ROOM_OBJECT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// A room prop as `RoomControlLoadProps` made it (`FObjectProp` and its
/// `FRoomObject` flags).
#[derive(Clone, Debug, PartialEq)]
pub struct RuntimeProp {
    /// Its place in `G_RoomObjects` ([`next_room_object`]).
    pub order: u64,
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
    /// The extra material files its engine instance loads with the mesh:
    /// the PetalDB record's extras, or the archetype companion's
    /// `material_library` files.
    pub materials: Vec<Vec<u8>>,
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
    /// `+0x13`: the archetype companion's `envmap_material` is not empty
    /// (a prop of an archetype, a ship on a pad), so that
    /// `RoomControlDrawObject` draws it environment-mapped while perf
    /// slot 0 is above 0.
    pub env_map: bool,
    /// Its engine instance's load (`+0x30`), when the prop was found and
    /// the runtime had an engine.
    pub loaded: Option<LoadedInstance>,
    /// `+0x4c`: the instance's script set.
    pub scripts: ScriptSet,
    /// The material entries the load kept (`FRoomObject`'s).
    pub entries: Vec<Option<MaterialEntry>>,
    /// `+0x0c` (`AmbientSource`): the scene of the script that made it
    /// (`SetScene`, for a compound's own prop), whose ambient overrides
    /// the room's; `None` for a room's own prop.
    pub ambient_source: Option<super::character_object::AmbientSource>,
    /// `+0x64`, `+0x68` and `+0x74`: a ship's loadout, its hardpoints, the
    /// attached equipment's models and its always-on lights
    /// ([`RuntimeProp::load_loadout`]).
    pub loadout: EquipVisuals,
    /// The attached equipment's loads, for the oracle's records.
    pub loadout_loads: Vec<(Vec<u8>, LoadedInstance)>,
}

/// What a prop's loadout is made from beside the game data.
pub struct LoadoutInputs<'a> {
    /// The light archetypes' client companions; `None` makes no light.
    pub light_archs: Option<&'a crate::equip_light::LightArchDb>,
    /// The archetypes' level of detail companions, whose ranges go onto the
    /// models as they load; `None` leaves the models' own.
    pub lods: Option<&'a crate::arch_lod::ArchLods>,
    /// The C runtime's `rand`, which each light draws twice; without it
    /// there are no lights.
    pub rand: Option<&'a mut neuron_core::rng::CrtRand>,
}

impl RuntimeProp {
    /// `FObjectProp::Load`'s `LoadLoadout`: a ship's named loadout, while
    /// the `ship_loadouts` slider is on. Its hardpoints taken, each item
    /// attached (`AttachEquipment`) and the ship placed at `frame` with
    /// what hangs on it. Without an engine nothing is made.
    pub fn load_loadout(
        &mut self,
        name: &[u8],
        frame: &Frame,
        game: &GameData,
        engine: Option<&mut (dyn InstanceEngine + '_)>,
        inputs: LoadoutInputs<'_>,
        reports: &mut Reports,
    ) {
        if self.category != 1
            || name.is_empty()
            || !game.rtc_slider.is_enabled(b"ship_loadouts", reports)
        {
            return;
        }
        let Some(loadout) = game.loadouts.get(neuron_core::id::create_id(name)) else {
            diag::dump(
                DumpFlags::ERROR,
                &format!(
                    "{OBJECT_PROP_CPP}(344) : *** ERROR: Failed to find loadout {}\n",
                    String::from_utf8_lossy(name)
                ),
            );
            return;
        };
        let Some(engine) = engine else {
            return;
        };
        let items: Vec<LoadoutItem> = loadout
            .items
            .iter()
            .map(|d| LoadoutItem::from_desc(d, game))
            .collect();
        self.loadout.summary = engine.hardpoints(self.instance());
        self.loadout_loads = self.loadout.attach_equipment(
            &items,
            game,
            engine,
            inputs.lods,
            &mut self.entries,
            reports,
        );
        if let Some(rand) = inputs.rand {
            self.loadout.add_flash_lights(&items, game, rand);
        }
        if let Some(archs) = inputs.light_archs {
            self.loadout.make_flash_lights(archs);
        }
        engine.place_instance(self.instance(), &instance_matrix(frame.pos, frame.orient));
    }

    /// `FObjectProp::DrawTranslucent`'s flashlights: with `on` (the
    /// options), the running lights' flag and its type shown, at most 32 of
    /// its lights (`FFlashLightSet::Draw`).
    #[must_use]
    pub fn flares(&self, on: bool) -> Vec<neuron_client::engine::RoomFlare> {
        if !on || !self.running_lights {
            return Vec::new();
        }
        self.loadout
            .lights
            .iter()
            .take(32)
            .map(crate::flash_light::FlashLight::flare)
            .collect()
    }

    /// `FObjectProp::Update`: its flashlights, while the running lights'
    /// flag is set, at their hardpoints and `dt` on.
    pub fn update_flash_lights(&mut self, engine: &mut (dyn InstanceEngine + '_), dt: f32) {
        if self.running_lights {
            self.loadout.update_flash_lights(engine, dt);
        }
    }

    /// The engine instance, if one was made.
    #[must_use]
    pub fn instance(&self) -> Option<InstanceId> {
        self.loaded.as_ref().and_then(|l| l.instance)
    }
}

/// A room button (`RoomButton`'s location and behaviour; an
/// `ExitDoorButton` or `LaunchButton`'s state).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RoomButton {
    /// `+0x08`: the hotspot's behaviour.
    pub behavior: i32,
    /// `+0x04`: the `room_switch` as a location of the room's base, 0
    /// without one.
    pub location: u32,
    /// `+0x0c`: a door's state, 0 idle, 1 fading out, 2 faded.
    pub state: u8,
    /// `+0x14`: the time the fade has run.
    pub elapsed: f32,
}

/// What a room button's activation and update do to the rest of the
/// client (`room_control_hotspot.cpp`).
pub trait RoomButtonHost {
    /// `GetFadeDuration`.
    fn fade_duration(&self) -> f32;
    /// `SetFadeTarget`.
    fn set_fade_target(&mut self, target: f32, speed: f32);
    /// `SetFadeImmediate`.
    fn set_fade_immediate(&mut self, level: f32);
    /// `SetClientMouseCursorDrawFlag`.
    fn cursor_draw(&mut self, on: bool);
    /// `ApplyClientLocationAudio(location)`.
    fn apply_location_audio(&mut self, location: u32);
    /// `QueueClientLocationChange(location, 0, false)`.
    fn queue_location_change(&mut self, location: u32);
    /// `GfObjectShip()->PlayLaunchScript()`.
    fn play_launch_script(&mut self);
    /// `WinFactoryCreate(name, name, 0, 0)`, the news closing one already
    /// up first (`close_first`).
    fn open_vendor_window(&mut self, name: &[u8], close_first: bool);
}

impl RoomButton {
    /// A door (behaviour 1, `ExitDoorButton`) or the launch (4,
    /// `LaunchButton`).
    fn is_door(&self) -> bool {
        matches!(self.behavior, 1 | 4)
    }

    /// `Activate`: a door from idle starts fading out, the software cursor
    /// off and the location's audio applied. The news vendor (2) closes a
    /// news window already up and opens one; the mission vendor (3) opens
    /// its window and draws the cursor; the others do nothing.
    pub fn activate(&mut self, host: &mut dyn RoomButtonHost) {
        match self.behavior {
            2 => {
                host.open_vendor_window(crate::neuronet::news::CLASS, true);
                return;
            }
            3 => {
                host.open_vendor_window(crate::neuronet::mission_vendor::CLASS, false);
                host.cursor_draw(true);
                return;
            }
            _ => {}
        }
        if !self.is_door() || self.state != 0 {
            return;
        }
        self.state = 1;
        self.elapsed = 0.0;
        let duration = host.fade_duration();
        host.set_fade_target(1.0, (1.0 / f64::from(duration)) as f32);
        host.cursor_draw(false);
        host.apply_location_audio(self.location);
    }

    /// `Update(Delta)`: a fading door, once the fade's duration has run (the
    /// unrounded sum compared), shows the cursor and holds the fade at
    /// black; a faded door queues its location (a door) or plays the
    /// ship's launch script (the launch), then is idle.
    pub fn update(&mut self, delta: f32, host: &mut dyn RoomButtonHost) {
        if !self.is_door() {
            return;
        }
        match self.state {
            1 => {
                let sum = f64::from(delta) + f64::from(self.elapsed);
                self.elapsed = sum as f32;
                // Still fading below the duration, or with a NaN on either
                // side (the C0 test of the unordered compare).
                if sum
                    .partial_cmp(&f64::from(host.fade_duration()))
                    .is_none_or(std::cmp::Ordering::is_lt)
                {
                    return;
                }
                self.state = 2;
                host.cursor_draw(true);
                host.set_fade_immediate(1.0);
            }
            2 => {
                if self.behavior == 1 {
                    host.queue_location_change(self.location);
                } else {
                    host.play_launch_script();
                }
                self.state = 0;
            }
            _ => {}
        }
    }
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

/// A ship on a pad as `FRoomShipPad::CreatePlayerShip` (`FObjectShip`) or
/// `CreateForSaleShip` (`FDealerShipObject`) made it: the ship archetype's
/// model and the `FRoomObject` flags its `Load` leaves (light group 3,
/// layer 0, render 0).
#[derive(Clone, Debug, PartialEq)]
pub struct RoomShip {
    /// The pad it stands on.
    pub pad: usize,
    /// The player's ship (`FObjectShip`); else a package's
    /// (`FDealerShipObject`).
    pub player: bool,
    /// The ship archetype.
    pub archetype: u32,
    /// The shadow's height (`SetFloat1C`): the pad's `y`, a dealer ship's
    /// less 1.6.
    pub shadow_height: f32,
    /// `+0x34`, `+0x40`: the pad's frame, which the model is placed on.
    pub frame: Frame,
    /// `Equipment` (`+0x6c`): the player's ship's own copy of the player's
    /// list, which `SetEquipment` replaces and `RebuildModel` attaches.
    pub loadout: Vec<LoadoutItem>,
    /// The model and the room object's flags, as a prop carries them.
    pub object: RuntimeProp,
    /// The loadout's models on its hardpoints (`Visuals`): the player's
    /// equipment while the `ship_loadouts` slider is on, a package's
    /// addons always.
    pub equipment: EquipVisuals,
    /// `EngineFx` (`+0xa0`): the engine flames `StartEngineEffects` made,
    /// by hardpoint (the Gf ship's).
    pub flames: Vec<EngineFlame>,
}

/// `FObjectShipEngineFx`: one hardpoint's engine flame, its particle
/// system the client's (by `serial`); the hardpoint's frame in its
/// instance, whether it is stopping (`+0x3c`) and its lifetime (`+0x40`,
/// below 0 for endless).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EngineFlame {
    pub hardpoint: usize,
    pub serial: u32,
    pub instance: Option<InstanceId>,
    pub local: Transform,
    pub stopping: bool,
    pub lifetime: f32,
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
    /// The ships on the pads (`FRoomShipPad` `+0x08` and `+0x0c`): the
    /// player's first, then the packages' in pad order, as `Build` makes
    /// them.
    pub ships: Vec<RoomShip>,
    /// `+0xe4`, `+0x2e4`.
    pub lights: Vec<GfLightWrapper>,
    /// `+0x2e8`, `+0x4e8`: the frame's lights (`CollectRoomLights`).
    pub frame_lights: Vec<super::room_lights::FrameLight>,
    /// `+0x4ec`: the frame's ambient (`CollectRoomLights`).
    pub frame_ambient: [f32; 3],
    /// `+0x4f8` with `+0x4fc`: single-light mode's room light (`None`: the
    /// mode is off, as nothing in the reference turns it on).
    pub single_light: Option<usize>,
    /// The room's ambient colour (`RoomData` `+0xd8`), which
    /// `CollectRoomLights` reads.
    pub room_ambient: [f32; 3],
    /// The room's shadow light is on (`RoomData` `+0xe4`,
    /// `bShadowLight`), which `RoomControlDrawShadow` asks.
    pub shadow_light: bool,
    /// The room's glare light (`RoomData` `+0x10c`..`+0x128`:
    /// `bGlareLight`, `bGlareLightWorldSpaceDir`, its position, direction
    /// and colour), which `RoomControlDrawObject` asks.
    pub glare_light: super::room_data::NamedLight,
    /// `+0x500`.
    pub camera: ViewCamera,
    /// `+0x1338` to `+0x13a4`: the camera's move.
    pub camera_move: super::room_camera::CameraMove,
    /// `+0x504`.
    pub placements: Vec<RoomPlacement>,
    /// `+0x518`: the room's characters, 0x40 slots.
    pub characters: [Option<RoomCharacter>; CHARACTER_SLOTS],
    /// The character objects of those slots.
    pub character_objects: Vec<Option<SharedCharacter>>,
    /// The main prop's instance (`MainInstance`), -1 for none.
    pub main_instance: Option<InstanceId>,
    /// `+0x81c`: the room's flashlights, each set's lights in order.
    pub flashlights: Vec<FlashLight>,
    /// `+0x4c`: the room's script set, over the main prop's script.
    pub scripts: ScriptSet,
    /// `+0x64`: each room animation's playback, -1 (`None`) for one not
    /// started.
    pub animations: Vec<Option<u32>>,
    /// `+0x514`..`+0x517`: the scenes played, a landing or start script
    /// played, a character start script restarted, the start script run.
    pub scene_flags: [bool; 4],
}

/// The room's character slots (`+0x518`).
pub const CHARACTER_SLOTS: usize = 0x40;

/// A character placement (`FRoomCharPlacement`): its `CharPlaceInfo`'s
/// fields and the character on it.
#[derive(Clone, Debug, PartialEq)]
pub struct RoomPlacement {
    /// `+0x00`.
    pub name: Option<Vec<u8>>,
    /// `+0x04`: its frame.
    pub frame: Frame,
    /// `+0x34`.
    pub char_type: i32,
    /// `+0x38`.
    pub posture: i32,
    /// The key of the character on it (`+0x04`), if any.
    pub character: Option<u32>,
    /// The `CharPlaceInfo`'s start script (`+0x40`).
    pub start_script: Option<Vec<u8>>,
}

/// A room character (`FCharacterObject`'s record key and placement).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoomCharacter {
    /// `Props.Key`.
    pub key: u32,
    /// The placement it stands on; `None` for an unplaced one (the
    /// identity frame).
    pub placement: Option<usize>,
}

/// What `RoomControlUpdateCharacter` did with a record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CharacterUpdate {
    /// The slot's character took the record.
    Updated {
        /// The slot.
        slot: usize,
    },
    /// A new character for the first free slot (`None` when every slot is
    /// taken).
    New {
        /// The slot.
        slot: Option<usize>,
        /// A character was made (none when no placement fits).
        created: bool,
        /// Its placement, if it stands on one.
        placement: Option<usize>,
    },
}

impl RoomRuntime {
    /// `RoomControlUpdateCharacter`: nothing for another room's record or
    /// one without a costume; the slot of the record's key takes it;
    /// otherwise a character for the first free slot
    /// (`CreatePlacedCharacter`): on the free placement named by the record
    /// (any case); for a pc or rpc record (another session's character is
    /// an rpc, 2) on the first free placement of that type and posture
    /// (none fitting makes no character); any other type stands on none.
    /// With every slot taken the character is dropped (D1703).
    pub fn update_character(
        &mut self,
        props: &CharacterProperties,
        player_connection: u32,
    ) -> Option<CharacterUpdate> {
        if props.room_id != self.room {
            return None;
        }
        let c = &props.costume;
        if c.parts.iter().all(|&p| p == 0) && c.accessories.is_empty() {
            return None;
        }
        if let Some(slot) = self
            .characters
            .iter()
            .position(|ch| ch.is_some_and(|ch| ch.key == props.key))
        {
            return Some(CharacterUpdate::Updated { slot });
        }
        let free = self.characters.iter().position(Option::is_none);
        let mut char_type = props.char_type.cast_signed();
        if props.session_id != 0 && props.session_id != player_connection {
            char_type = 2;
        }
        let named = props
            .name_ansi
            .as_deref()
            .filter(|n| !n.is_empty() && n[0] != 0);
        let open = |p: &RoomPlacement| p.character.is_none();
        let character = if let Some(name) = named {
            let name: Vec<u8> = name.iter().copied().take_while(|&b| b != 0).collect();
            self.placements
                .iter()
                .position(|p| {
                    open(p)
                        && p.name
                            .as_deref()
                            .is_some_and(|n| n.eq_ignore_ascii_case(&name))
                })
                .map(|i| RoomCharacter {
                    key: props.key,
                    placement: Some(i),
                })
        } else if char_type == 1 || char_type == 2 {
            self.placements
                .iter()
                .position(|p| {
                    open(p) && p.char_type == char_type && p.posture == props.posture.cast_signed()
                })
                .map(|i| RoomCharacter {
                    key: props.key,
                    placement: Some(i),
                })
        } else {
            Some(RoomCharacter {
                key: props.key,
                placement: None,
            })
        };
        if let Some(RoomCharacter {
            placement: Some(i), ..
        }) = character
        {
            self.placements[i].character = Some(props.key);
        }
        if let Some(slot) = free {
            self.characters[slot] = character;
        }
        Some(CharacterUpdate::New {
            slot: free,
            created: character.is_some(),
            placement: character.and_then(|c| c.placement),
        })
    }
}

/// Which of a room's characters to find.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CharacterFind<'a> {
    /// `RoomControlPlayerCharacter`: the first on a placement of type 1.
    Player,
    /// `RoomControlFindCharacterByName`: the first on a placement whose
    /// setpoint segment is the name (any case).
    Name(&'a [u8]),
    /// `RoomControlFindCharacterByKey`: the first with the record key.
    Key(u32),
}

impl RoomRuntime {
    /// The first character of the slots that `find` names.
    #[must_use]
    pub fn find_character(
        &self,
        find: CharacterFind<'_>,
        reports: &mut Reports,
    ) -> Option<SharedCharacter> {
        self.character_objects.iter().flatten().find_map(|shared| {
            let c = shared.borrow();
            let placement = c.placement.and_then(|i| self.placements.get(i));
            let hit = match find {
                CharacterFind::Player => placement.is_some_and(|p| p.char_type == 1),
                CharacterFind::Name(name) => placement.is_some_and(|p| {
                    let segment = game_sim::data::room::SetpointProps::from_name(
                        p.name.as_deref().unwrap_or_default(),
                        reports,
                    )
                    .segment;
                    neuron_core::hash::eq_ignore_case(&segment, neuron_core::hash::c_str(name))
                }),
                CharacterFind::Key(key) => c.props.key == key,
            };
            hit.then(|| shared.clone())
        })
    }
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
    /// `GetPlayerEquipDescList`: the player's equipment, which the
    /// player's ship on its pad shows.
    pub player_equipment: &'a [LoadoutItem],
    /// `GetPlayerCollisionGroupListbaseline`: the player's collision
    /// groups; the player's ship on its pad has lost the destroyed ones.
    pub player_collision_groups: &'a [game_sim::protocol::records::CollisionGroup],
    /// The render surface's width and height (`RoomCameraCreate`'s
    /// viewport).
    pub surface: (u32, u32),
    /// The light archetypes' client companions, which the running lights
    /// of the player's ship and the ship props are made from; `None` makes
    /// none.
    pub light_archs: Option<&'a crate::equip_light::LightArchDb>,
    /// The archetypes' level of detail companions, whose ranges go onto the
    /// models as they load; `None` leaves the models' own.
    pub lods: Option<&'a crate::arch_lod::ArchLods>,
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
) -> (u32, bool, Option<Vec<u8>>, Vec<Vec<u8>>, bool) {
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
            let materials = record
                .map(|r| {
                    r.extras
                        .iter()
                        .map(|&e| game.strings.get(e).to_vec())
                        .collect()
                })
                .unwrap_or_default();
            (
                id,
                record.is_some(),
                record.map(|r| r.mesh.clone()),
                materials,
                false,
            )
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
            let materials = root
                .map(|r| {
                    r.material_paths
                        .iter()
                        .map(|&(p, _)| game.strings.get(p).to_vec())
                        .collect()
                })
                .unwrap_or_default();
            // `+0x13`: the companion's `envmap_material` is not empty.
            let env_map = root.is_some_and(|r| !game.strings.get(r.envmap_material).is_empty());
            (
                id,
                root.is_some(),
                root.map(|r| game.strings.get(r.da_archetype).to_vec()),
                materials,
                env_map,
            )
        }
        _ => (0, false, None, Vec::new(), false),
    }
}

/// `RoomControlLoadProps`'s props, each resolved as `FObjectProp::Load`
/// resolves it.
fn props(
    room: &RoomData,
    base: u32,
    inputs: &RuntimeInputs<'_>,
    mut engine: Option<&mut (dyn InstanceEngine + '_)>,
    reports: &mut Reports,
    rand: &mut neuron_core::rng::CrtRand,
) -> Vec<RuntimeProp> {
    let game = inputs.game;
    let mut out = Vec::new();
    for p in &room.props {
        if !game.rtc_slider.is_enabled_id(p.priority, reports) {
            continue;
        }
        let mut prop = load_prop(
            p.template.as_deref().unwrap_or_default(),
            p.name.as_deref().unwrap_or_default(),
            p.category,
            &p.frame,
            base,
            game,
            engine.as_deref_mut(),
            inputs.lods,
            reports,
        );
        prop.load_loadout(
            &p.loadout,
            &p.frame,
            game,
            engine.as_deref_mut(),
            LoadoutInputs {
                light_archs: inputs.light_archs,
                lods: inputs.lods,
                rand: Some(&mut *rand),
            },
            reports,
        );
        prop.main = p.room_main;
        prop.visible = p.visible;
        prop.lit = p.lit;
        prop.fog = p.fog;
        prop.running_lights = p.running_lights;
        prop.light_group = p.light_group;
        prop.layer = p.layer;
        prop.render = p.render_type.cast_signed();
        out.push(prop);
    }
    out
}

/// `new FObjectProp(room, data)` and its `Load`: the template resolved by
/// category, its engine instance loaded (with its script set and material
/// entries), given its archetype companion's level of detail ranges and
/// placed at `frame`, when found and there is an engine. The
/// record's flags start as the constructor leaves them (visible, lit,
/// fogged; light group 0, layer 0, render 0); the room's props then take
/// their record's.
#[allow(clippy::too_many_arguments)]
pub fn load_prop(
    template: &[u8],
    name: &[u8],
    category: i32,
    frame: &Frame,
    base: u32,
    game: &GameData,
    engine: Option<&mut (dyn InstanceEngine + '_)>,
    lods: Option<&crate::arch_lod::ArchLods>,
    reports: &mut Reports,
) -> RuntimeProp {
    let (id, found, mesh, materials, env_map) = resolve_prop(template, category, base, game);
    let mut scripts = ScriptSet::default();
    let mut entries = Vec::new();
    let loaded = engine.and_then(|engine| {
        let mesh = mesh.as_deref().filter(|_| found)?;
        let loaded = engine.load_instance(
            mesh,
            Some(&mut scripts),
            &materials,
            Some(&mut entries),
            reports,
        );
        // `RecomputeCompanionLod`, for the props of an archetype.
        if let Some(lods) = lods.filter(|_| matches!(category, 1..=4)) {
            lods.apply(engine, loaded.archetype, id);
        }
        engine.place_instance(loaded.instance, &instance_matrix(frame.pos, frame.orient));
        Some(loaded)
    });
    RuntimeProp {
        order: next_room_object(),
        name: name.to_vec(),
        template: template.to_vec(),
        id,
        found,
        mesh,
        materials,
        category,
        main: false,
        visible: true,
        lit: true,
        fog: true,
        running_lights: false,
        light_group: 0,
        layer: 0,
        render: 0,
        env_map,
        loaded,
        scripts,
        entries,
        ambient_source: None,
        loadout: EquipVisuals::default(),
        loadout_loads: Vec::new(),
    }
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
                ..RoomButton::default()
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

/// The ship models `FRoomShipPadTable::Build` makes on its pads: the
/// player's ship on the player's pad (`CreatePlayerShip`, with the player's
/// ship archetype), then each package's hull ship on its pad
/// (`CreateForSaleShip`: the package's hull good's ship). Each loads the
/// ship's `DA_archetype` with its companion's material files (no script
/// set) and is placed with its `HpMount` on the pad. Without an engine no
/// model is made.
fn ship_objects(
    room: &RoomData,
    pads: &ShipPads,
    inputs: &RuntimeInputs<'_>,
    mut engine: Option<&mut (dyn InstanceEngine + '_)>,
    reports: &mut Reports,
    rand: &mut neuron_core::rng::CrtRand,
) -> Vec<RoomShip> {
    let game = inputs.game;
    let player = pads
        .pads
        .iter()
        .position(|p| p.player)
        .map(|i| (i, true, inputs.player_ship_archetype));
    let sale = pads.pads.iter().enumerate().filter_map(|(i, p)| {
        let package = game.goods.find_by_id(p.sale)?;
        let hull = game.goods.find_by_id(package.hull_good_id)?;
        Some((i, false, hull.ship_arch_id, Some(package)))
    });
    let player = player.map(|(i, player, archetype)| (i, player, archetype, None));
    let mut out = Vec::new();
    for (pad, player, archetype, package) in player.into_iter().chain(sale) {
        let Some(place) = room.ships.get(pad) else {
            continue;
        };
        let mut object = load_ship_model(
            archetype,
            place.nickname.as_deref().unwrap_or_default(),
            game,
            engine.as_deref_mut(),
            reports,
        );
        object.light_group = 3;
        let y = place.frame.pos[1];
        let shadow_height = if player {
            y
        } else {
            // `Height - 1.6f`, evaluated in `f64` and stored to a float.
            (f64::from(y) - f64::from(1.6f32)) as f32
        };
        let mut ship = RoomShip {
            pad,
            player,
            archetype,
            shadow_height,
            frame: place.frame,
            loadout: Vec::new(),
            object,
            equipment: EquipVisuals::default(),
            flames: Vec::new(),
        };
        if let Some(engine) = engine.as_deref_mut() {
            match package {
                // `FDealerShipObject::Load`: the package's first addon
                // list, without the slider.
                Some(package) => {
                    let items: Vec<LoadoutItem> = package
                        .addon_low
                        .iter()
                        .map(|d| LoadoutItem::from_desc(d, game))
                        .collect();
                    if let Some(instance) = ship.object.instance() {
                        place_on_mount(engine, instance, &ship.frame);
                        ship.equipment.populate(engine, instance);
                        ship.equipment.attach_all(&items, game, engine, reports);
                    }
                    ship.apply_lods(inputs.lods, engine);
                }
                None => {
                    ship.loadout = inputs.player_equipment.to_vec();
                    ship.fit_player_model(
                        inputs.player_collision_groups,
                        inputs.light_archs,
                        inputs.lods,
                        game,
                        engine,
                        reports,
                        rand,
                    );
                }
            }
        }
        out.push(ship);
    }
    out
}

impl RoomShip {
    /// `RecomputeShipCompanionLod`: the ship companion's level of detail
    /// ranges onto the loaded model's parts.
    fn apply_lods(
        &self,
        lods: Option<&crate::arch_lod::ArchLods>,
        engine: &mut (dyn InstanceEngine + '_),
    ) {
        if let (Some(lods), Some(loaded)) = (lods, &self.object.loaded) {
            lods.apply(engine, loaded.archetype, self.archetype);
        }
    }

    /// `FObjectShip::RebuildModel` after the model's load: the player's
    /// destroyed collision groups taken from it
    /// (`GfShipApplyCollisionDamage`), the model placed on the pad, its
    /// hardpoints taken (`Visuals.Populate`) and, with the `ship_loadouts`
    /// slider, the ship's list attached and its flashlights added. The
    /// damage meshes are the model's children and go with it.
    #[allow(clippy::too_many_arguments)]
    fn fit_player_model(
        &mut self,
        groups: &[game_sim::protocol::records::CollisionGroup],
        light_archs: Option<&crate::equip_light::LightArchDb>,
        lods: Option<&crate::arch_lod::ArchLods>,
        game: &GameData,
        engine: &mut (dyn InstanceEngine + '_),
        reports: &mut Reports,
        rand: &mut neuron_core::rng::CrtRand,
    ) {
        let Some(instance) = self.object.instance() else {
            return;
        };
        self.apply_lods(lods, engine);
        let damage = crate::ship_damage::ShipDamage::of(game, self.archetype, groups);
        if !damage.is_empty()
            && let Some(scene) = engine.scene_handle()
        {
            crate::ship_damage::apply_collision_damage(
                &scene,
                Some(instance),
                &damage,
                |mesh, materials| {
                    let loaded = engine.load_instance(mesh, None, materials, None, reports);
                    (loaded.instance, None::<()>)
                },
            );
        }
        place_on_mount(engine, instance, &self.frame);
        self.equipment.populate(engine, instance);
        if game.rtc_slider.is_enabled(b"ship_loadouts", reports) {
            self.equipment
                .attach_all(&self.loadout, game, engine, reports);
            self.equipment.add_flash_lights(&self.loadout, game, rand);
            if let Some(archs) = light_archs {
                self.equipment.make_flash_lights(archs);
            }
        }
    }

    /// `FObjectShip::RebuildModel`: the loadout's models and the ship's
    /// destroyed, the archetype's model loaded and fitted as at first
    /// ([`Self::fit_player_model`]). The room object's flags stay; the old
    /// model's material entries are released, where the reference keeps
    /// them until the ship goes. The engine's flames and sounds are the
    /// caller's to drop first.
    #[allow(clippy::too_many_arguments)]
    pub fn rebuild_model(
        &mut self,
        groups: &[game_sim::protocol::records::CollisionGroup],
        light_archs: Option<&crate::equip_light::LightArchDb>,
        lods: Option<&crate::arch_lod::ArchLods>,
        game: &GameData,
        engine: &mut (dyn InstanceEngine + '_),
        reports: &mut Reports,
        rand: &mut neuron_core::rng::CrtRand,
    ) {
        self.equipment.clear(engine);
        if let Some(instance) = self.object.instance() {
            engine.destroy_instance(instance);
        }
        for entry in self.object.entries.drain(..).flatten() {
            engine.release_material_entry(entry);
        }
        let new = load_ship_model(self.archetype, b"", game, Some(&mut *engine), reports);
        let object = &mut self.object;
        object.id = new.id;
        object.found = new.found;
        object.mesh = new.mesh;
        object.materials = new.materials;
        object.loaded = new.loaded;
        object.entries = new.entries;
        if object.instance().is_some() {
            object.env_map = new.env_map;
        }
        self.fit_player_model(groups, light_archs, lods, game, engine, reports, rand);
    }

    /// `FObjectShip::MountEquipment`: the item's model on its hardpoint,
    /// unless the item went into the cargo bay or was folded into another
    /// (`combined`). The ship's own list does not take it.
    pub fn mount_equipment(
        &mut self,
        combined: bool,
        arch_id: u32,
        hardpoint: &[u8],
        game: &GameData,
        engine: &mut (dyn InstanceEngine + '_),
        reports: &mut Reports,
    ) {
        if let Some(index) = self.equipment_hardpoint(hardpoint, 0x275)
            && !combined
            && game.archetypes.equipment.contains_key(&arch_id)
        {
            self.equipment.attach(index, arch_id, game, engine, reports);
        }
    }

    /// `FObjectShip::UnmountEquipment`: the hardpoint's model destroyed
    /// when the item left the player's list (`erased`).
    pub fn unmount_equipment(
        &mut self,
        erased: bool,
        hardpoint: &[u8],
        engine: &mut (dyn InstanceEngine + '_),
    ) {
        if let Some(index) = self.equipment_hardpoint(hardpoint, 0x295)
            && erased
        {
            self.equipment.detach(index, engine);
        }
    }

    /// The model's hardpoint of an item: none for the cargo bay, nor for
    /// one the model lacks, which is reported.
    fn equipment_hardpoint(&self, hardpoint: &[u8], line: u32) -> Option<usize> {
        use crate::receiver::player_equipment::{hardpoint_name, same_hardpoint};
        if same_hardpoint(hardpoint, b"") {
            return None;
        }
        let name = hardpoint_name(hardpoint);
        let index = self.equipment.summary.find_name(name);
        if index.is_none() {
            diag::dump(
                DumpFlags::ERROR,
                &format!(
                    "Client\\Gf\\ObjectShip.cpp({line}) : *** ERROR: missing hardpoint ({})",
                    String::from_utf8_lossy(name)
                ),
            );
        }
        index
    }
}

/// `MiscUtilLoadEngineInstance` on a ship archetype's model, as the ship
/// objects' `Load` makes it: its `DA_archetype` with its companion's
/// material files, no script set, the material entries kept. The flags
/// are the room object's as constructed (lit, fogged), but not `visible`:
/// both ships answer `IsVisible` with false whatever `bVisible` holds
/// (`FObjectShip`, `FDealerShipObject`), so the room's ambient never
/// reaches them (PT309).
pub(super) fn load_ship_model(
    archetype: u32,
    name: &[u8],
    game: &GameData,
    engine: Option<&mut (dyn InstanceEngine + '_)>,
    reports: &mut Reports,
) -> RuntimeProp {
    let root = game
        .archetypes
        .ships
        .get(&archetype)
        .map(|s| &s.eq_obj.root);
    let mesh = root.map(|r| game.strings.get(r.da_archetype).to_vec());
    let materials: Vec<Vec<u8>> = root
        .map(|r| {
            r.material_paths
                .iter()
                .map(|&(p, _)| game.strings.get(p).to_vec())
                .collect()
        })
        .unwrap_or_default();
    let mut entries = Vec::new();
    let loaded = engine.and_then(|engine| {
        let mesh = mesh.as_deref()?;
        Some(engine.load_instance(mesh, None, &materials, Some(&mut entries), reports))
    });
    // `+0x13`: the companion's `envmap_material` is not empty, set once
    // the model loaded.
    let env_map = loaded.as_ref().is_some_and(|l| l.instance.is_some())
        && root.is_some_and(|r| !game.strings.get(r.envmap_material).is_empty());
    RuntimeProp {
        order: next_room_object(),
        name: name.to_vec(),
        template: Vec::new(),
        id: archetype,
        found: root.is_some(),
        mesh,
        materials,
        category: 1,
        main: false,
        visible: false,
        lit: true,
        fog: true,
        running_lights: false,
        light_group: 0,
        layer: 0,
        render: 0,
        env_map,
        loaded,
        scripts: ScriptSet::default(),
        entries,
        ambient_source: None,
        loadout: EquipVisuals::default(),
        loadout_loads: Vec::new(),
    }
}

/// `GfShipPlaceOnMount`: the model placed so that its root archetype's
/// `HpMount` lies on `frame` (the frame times the mount's inverse; a model
/// without the hardpoint at the origin with no turn).
fn place_on_mount(engine: &mut (dyn InstanceEngine + '_), instance: InstanceId, frame: &Frame) {
    let summary = engine.hardpoints(Some(instance));
    let (rotation, position) = summary
        .entries
        .iter()
        .find(|e| e.instance == Some(instance) && e.name.eq_ignore_ascii_case(b"HpMount"))
        .map_or((Matrix::IDENTITY, Vector::ZERO), |e| {
            (e.info.orientation(), e.info.position())
        });
    // `ShipInverseFrame`: the transposed rotation and `-(R^T P)`.
    let rotated = transpose_transform(&rotation, position);
    let mut transposed = Matrix::IDENTITY;
    for row in 0..3 {
        for col in 0..3 {
            transposed.m[row][col] = rotation.m[col][row];
        }
    }
    let inverse = Transform {
        rotation: transposed,
        translation: Vector {
            x: -rotated.x,
            y: -rotated.y,
            z: -rotated.z,
        },
    };
    let placed = mul_transform(&instance_matrix(frame.pos, frame.orient), &inverse);
    engine.place_instance(Some(instance), &placed);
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
    mut engine: Option<&mut (dyn InstanceEngine + '_)>,
    reports: &mut Reports,
    rand: &mut neuron_core::rng::CrtRand,
) -> RoomRuntime {
    let props = props(room, base_id, inputs, engine.as_deref_mut(), reports, rand);
    // The last main prop's instance (`RoomControlLoadProps`).
    let main_instance = props
        .iter()
        .rev()
        .find(|p| p.main)
        .and_then(RuntimeProp::instance);
    let frames = flashlight_frames(room, main_instance, engine.as_deref_mut());
    let flashlights = load_flashlights(room, &frames);
    // The main prop's script into the room's set, then the room's
    // animations started on the main instance.
    let mut scripts = ScriptSet::default();
    if let Some(script) = props
        .iter()
        .rev()
        .find(|p| p.main)
        .and_then(|p| p.scripts.script.clone())
    {
        scripts.load(Some(script));
    }
    let animations = start_animations(room, &scripts, main_instance, engine.as_deref_mut());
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
        .map(|c| RoomPlacement {
            name: c.name.clone(),
            frame: c.frame,
            char_type: c.char_type,
            posture: c.posture,
            character: None,
            start_script: c.start_script.clone(),
        })
        .collect();
    let pads = ship_pads(room, inputs, reports);
    let ships = ship_objects(room, &pads, inputs, engine, reports, rand);
    let buttons = buttons(room, base_id);
    RoomRuntime {
        camera_move: super::room_camera::CameraMove::default(),
        room: room_id,
        base: base_id,
        props,
        buttons,
        pads,
        ships,
        lights,
        frame_lights: Vec::new(),
        frame_ambient: [0.0; 3],
        single_light: None,
        room_ambient: room.ambient_color,
        shadow_light: room.shadow_light.on,
        glare_light: room.glare_light.clone(),
        camera,
        placements,
        characters: [None; CHARACTER_SLOTS],
        character_objects: vec![None; CHARACTER_SLOTS],
        main_instance,
        flashlights,
        scripts,
        animations,
        scene_flags: [false; 4],
    }
}

/// `RoomControlStartAnimations`: each room animation found in the room's
/// set is played on the main instance and evaluated from its start
/// (looping when the room says so); a missing one is reported. Without an
/// engine none plays.
fn start_animations(
    room: &RoomData,
    scripts: &ScriptSet,
    main_instance: Option<InstanceId>,
    mut engine: Option<&mut (dyn InstanceEngine + '_)>,
) -> Vec<Option<u32>> {
    let mut handles = vec![None; ROOM_ANIMATIONS.max(room.animations.len())];
    for (index, (name, looped)) in room.animations.iter().enumerate() {
        let Some(script) = scripts.find(name) else {
            diag::dump(
                DumpFlags::ERROR,
                &format!(
                    "{ROOM_CONTROL_CPP}(237) : *** ERROR: animation name {} is not present in room mesh",
                    String::from_utf8_lossy(name)
                ),
            );
            continue;
        };
        let Some(engine) = engine.as_deref_mut() else {
            continue;
        };
        let playback = scripts.play(engine, main_instance, script);
        handles[index] = playback;
        if let Some(id) = playback {
            let flags = if *looped { 2 } else { 0 };
            engine.eval_playback(id, flags, -2.0, 1.0, 0.0, 1.0, 1.0);
        }
    }
    handles
}

/// `RoomData::fixup`'s flashlight sets (`FlashLightSetInfo::fixup`): each
/// set's resolved frames. A light's frame is its hardpoint's on the main
/// prop's tree (the hardpoint's transform in its instance's world
/// transform), or the room's setpoint of that name (the last one, case
/// ignored), else the identity; each miss is reported. A set gives its
/// lights' frames in order, a line `numlights` frames from its first
/// light's to its second's.
fn flashlight_frames(
    room: &RoomData,
    main_instance: Option<InstanceId>,
    mut engine: Option<&mut (dyn InstanceEngine + '_)>,
) -> Vec<Vec<Transform>> {
    let summary = match (engine.as_deref_mut(), main_instance) {
        (Some(engine), Some(_)) => engine.hardpoints(main_instance),
        _ => HardpointSummary::default(),
    };
    let mut out = Vec::new();
    for set in &room.flashlights {
        let count = set.hardpoints.len().max(set.setpoints.len());
        let mut frames = vec![Transform::IDENTITY; count];
        for (index, frame) in frames.iter_mut().enumerate() {
            if let Some(Some(name)) = set.hardpoints.get(index) {
                if let Some(info) = summary.info_by_name(name) {
                    let local = Transform {
                        rotation: info.orientation(),
                        translation: info.position(),
                    };
                    let at = summary.find_name_instance(name);
                    let world = engine
                        .as_deref_mut()
                        .map_or(Transform::IDENTITY, |e| e.instance_transform(at));
                    *frame = mul_transform(&world, &local);
                } else {
                    diag::dump(
                        DumpFlags::ERROR,
                        &format!(
                            "{ROOM_DATA_CPP}(391) : *** ERROR: Cannot find hardpoint {} in the ONE room object\n",
                            String::from_utf8_lossy(name)
                        ),
                    );
                }
            }
            if let Some(Some(name)) = set.setpoints.get(index) {
                let found = room.setpoints.iter().rev().find(|s| {
                    s.name
                        .as_deref()
                        .is_some_and(|n| n.eq_ignore_ascii_case(name))
                });
                if let Some(setpoint) = found {
                    *frame = instance_matrix(setpoint.frame.pos, setpoint.frame.orient);
                } else {
                    let shown = String::from_utf8_lossy(name);
                    diag::dump(
                        DumpFlags::ERROR,
                        &format!(
                            "{ROOM_DATA_CPP}(1448) : *** ERROR: script  calls for setpoint {shown} which does not exist in room .ini = {}\n",
                            String::from_utf8_lossy(&room.file)
                        ),
                    );
                    diag::dump(
                        DumpFlags::ERROR,
                        &format!(
                            "{ROOM_DATA_CPP}(404) : *** ERROR: Cannot find setpoint {shown}\n"
                        ),
                    );
                }
            }
        }
        out.push(match set.mode {
            1 => frames,
            2 if frames.len() >= 2 => (0..set.num_lights_alt)
                .map(|step| {
                    let t = (f64::from(step) / f64::from(set.num_lights_alt - 1)) as f32;
                    csys_interpolate(&frames[0], &frames[1], t)
                })
                .collect(),
            _ => Vec::new(),
        });
    }
    out
}

/// `RoomControlLoadFlashlights`: per set with resolved frames, its period
/// (the gaps between its lights plus the end pause) and phase step (the
/// gap over the period, 0 without a period), then a light per frame in the
/// set's colour on black, each a step further back in its period, with a
/// bulb a quarter of its scale.
fn load_flashlights(room: &RoomData, frames: &[Vec<Transform>]) -> Vec<FlashLight> {
    let mut out = Vec::new();
    for (set, frames) in room.flashlights.iter().zip(frames) {
        if frames.is_empty() {
            continue;
        }
        let p = &set.params;
        let count = i32::try_from(frames.len()).unwrap_or(i32::MAX);
        let period = (f64::from(count - 1) * f64::from(p[4]) + f64::from(p[6])) as f32;
        let step = if f64::from(period) > 0.0 {
            (f64::from(p[4]) / f64::from(period)) as f32
        } else {
            0.0
        };
        let color = Vector {
            x: p[0],
            y: p[1],
            z: p[2],
        };
        for (index, frame) in frames.iter().enumerate() {
            let index = f64::from(u32::try_from(index).unwrap_or(u32::MAX));
            let phase = (-(index * f64::from(step))) as f32;
            let bulb = (f64::from(p[3]) * 0.25) as f32;
            let mut light = FlashLight::new(color, Vector::ZERO, period, phase, p[5], bulb, p[3]);
            light.set_frame(frame);
            out.push(light);
        }
    }
    out
}

impl RoomRuntime {
    /// `DestroyRoomRuntime`'s props (`~FObjectProp`, `~FRoomObject`): each
    /// prop's instance destroyed, then its material entries released; then
    /// the room's animations ended (`AnimScriptSetStopPlayback`).
    pub fn destroy(&mut self, engine: &mut (dyn InstanceEngine + '_)) {
        for object in self.character_objects.iter_mut().filter_map(Option::take) {
            object.borrow_mut().destroy(engine);
        }
        // `~FDealerShipObject` and `~FObjectShip`: the loadout's models
        // (`Visuals.Clear`) before the ship's.
        for ship in &mut self.ships {
            ship.equipment.clear(engine);
        }
        let ships = self.ships.iter_mut().map(|s| &mut s.object);
        for prop in self.props.iter_mut().chain(ships) {
            // `~FObjectProp`: the attached equipment's models first.
            for model in prop.loadout.instances.drain(..).flatten() {
                engine.destroy_instance(model);
            }
            if let Some(instance) = prop.instance() {
                engine.destroy_instance(instance);
            }
            prop.loaded = None;
            prop.scripts = ScriptSet::default();
            for entry in prop.entries.drain(..).flatten() {
                engine.release_material_entry(entry);
            }
        }
        for playback in self.animations.iter_mut().filter_map(Option::take) {
            engine.end_playback(playback);
        }
        self.scripts = ScriptSet::default();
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

    #[derive(Default)]
    struct Doors(Vec<String>);

    impl RoomButtonHost for Doors {
        fn fade_duration(&self) -> f32 {
            0.5
        }
        fn set_fade_target(&mut self, target: f32, speed: f32) {
            self.0.push(format!("fade {target} {speed}"));
        }
        fn set_fade_immediate(&mut self, level: f32) {
            self.0.push(format!("immediate {level}"));
        }
        fn cursor_draw(&mut self, on: bool) {
            self.0.push(format!("cursor {on}"));
        }
        fn apply_location_audio(&mut self, location: u32) {
            self.0.push(format!("audio {location}"));
        }
        fn queue_location_change(&mut self, location: u32) {
            self.0.push(format!("queue {location}"));
        }
        fn play_launch_script(&mut self) {
            self.0.push("launch".into());
        }
        fn open_vendor_window(&mut self, name: &[u8], close_first: bool) {
            self.0.push(format!(
                "open {} {close_first}",
                String::from_utf8_lossy(name)
            ));
        }
    }

    #[test]
    fn the_vendor_buttons_open_their_windows() {
        let mut host = Doors::default();
        for behavior in [2, 3, 5] {
            let mut b = RoomButton {
                behavior,
                ..RoomButton::default()
            };
            b.activate(&mut host);
        }
        assert_eq!(
            host.0,
            [
                "open NN_News true",
                "open NN_MissionVendor false",
                "cursor true"
            ]
        );
    }

    #[test]
    fn a_door_fades_out_then_queues_its_room() {
        let mut door = RoomButton {
            behavior: 1,
            location: 77,
            ..RoomButton::default()
        };
        let mut host = Doors::default();
        door.activate(&mut host);
        assert_eq!(host.0, ["fade 1 2", "cursor false", "audio 77"]);
        door.activate(&mut host);
        assert_eq!(host.0.len(), 3, "only from idle");
        door.update(0.25, &mut host);
        assert_eq!(door.state, 1, "the fade still runs");
        door.update(0.25, &mut host);
        assert_eq!(
            (door.state, &host.0[3..]),
            (
                2,
                &["cursor true".to_string(), "immediate 1".to_string()][..]
            )
        );
        door.update(0.25, &mut host);
        assert_eq!(
            (door.state, host.0.last().map(String::as_str)),
            (0, Some("queue 77"))
        );
        // The launch plays the ship's script instead; a plain button does
        // nothing.
        let mut launch = RoomButton {
            behavior: 4,
            ..RoomButton::default()
        };
        launch.activate(&mut host);
        launch.update(1.0, &mut host);
        launch.update(0.0, &mut host);
        assert_eq!(host.0.last().map(String::as_str), Some("launch"));
        let mut plain = RoomButton {
            behavior: 5,
            ..RoomButton::default()
        };
        let before = host.0.len();
        plain.activate(&mut host);
        plain.update(1.0, &mut host);
        assert_eq!(host.0.len(), before);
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
            player_equipment: &[],
            player_collision_groups: &[],
            surface: (1024, 768),
            light_archs: None,
            lods: None,
        };
        let mut reports = Reports::default();
        let r = create(
            70,
            7,
            &room,
            &inputs,
            None,
            &mut reports,
            &mut neuron_core::rng::CrtRand::default(),
        );
        assert_eq!(r.props.len(), 1, "the slider disables the second prop");
        assert_eq!(r.props[0].name, b"a");
        assert!(r.props[0].running_lights && r.props[0].fog && !r.props[0].lit);
        assert_eq!(
            r.buttons,
            [
                RoomButton {
                    behavior: 1,
                    location: make_location_id(7, b"Bar"),
                    ..RoomButton::default()
                },
                RoomButton {
                    behavior: 4,
                    location: 0,
                    ..RoomButton::default()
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
            player_equipment: &[],
            ..inputs
        };
        let r = create(
            70,
            7,
            &room,
            &inputs,
            None,
            &mut reports,
            &mut neuron_core::rng::CrtRand::default(),
        );
        assert_eq!(r.pads.player_pad, 1);
        assert!(!r.pads.pads[1].player);
    }

    #[test]
    fn characters_take_their_slot_a_named_or_fitting_placement() {
        let game = GameData::default();
        let inputs = RuntimeInputs {
            game: &game,
            market: None,
            player_ship_archetype: 0,
            player_equipment: &[],
            player_collision_groups: &[],
            surface: (1024, 768),
            light_archs: None,
            lods: None,
        };
        let mut reports = Reports::default();
        let mut r = create(
            70,
            7,
            &RoomData::default(),
            &inputs,
            None,
            &mut reports,
            &mut neuron_core::rng::CrtRand::default(),
        );
        let place = |name: &str, char_type, posture| RoomPlacement {
            name: Some(name.as_bytes().to_vec()),
            frame: Frame::IDENTITY,
            char_type,
            posture,
            character: None,
            start_script: None,
        };
        r.placements = vec![
            place("Bar/Stand", 0, 3),
            place("Pc", 1, 0),
            place("Rpc", 2, 0),
        ];
        let props = |key, char_type, name: Option<&str>| {
            let mut p = CharacterProperties {
                key,
                room_id: 70,
                char_type,
                name_ansi: name.map(|n| n.as_bytes().to_vec()),
                ..CharacterProperties::default()
            };
            p.costume.parts = [1, 0, 0, 0];
            p
        };
        // Another room's record and one without a costume do nothing.
        let mut other = props(1, 0, None);
        other.room_id = 71;
        assert_eq!(r.update_character(&other, 9), None);
        let mut bare = props(1, 0, None);
        bare.costume.parts = [0; 4];
        assert_eq!(r.update_character(&bare, 9), None);
        // The named placement, in any case.
        assert_eq!(
            r.update_character(&props(10, 0, Some("bar/stand\0")), 9),
            Some(CharacterUpdate::New {
                slot: Some(0),
                created: true,
                placement: Some(0)
            })
        );
        // The same key again updates its slot.
        assert_eq!(
            r.update_character(&props(10, 0, None), 9),
            Some(CharacterUpdate::Updated { slot: 0 })
        );
        // Another session's pc is an rpc.
        let mut rpc = props(11, 1, None);
        rpc.session_id = 4;
        assert_eq!(
            r.update_character(&rpc, 9),
            Some(CharacterUpdate::New {
                slot: Some(1),
                created: true,
                placement: Some(2)
            })
        );
        // The player's own pc; a second finds no free placement.
        let mut pc = props(12, 1, None);
        pc.session_id = 9;
        assert_eq!(
            r.update_character(&pc, 9),
            Some(CharacterUpdate::New {
                slot: Some(2),
                created: true,
                placement: Some(1)
            })
        );
        assert_eq!(
            r.update_character(&props(13, 1, None), 9),
            Some(CharacterUpdate::New {
                slot: Some(3),
                created: false,
                placement: None
            })
        );
        // Any other type stands on no placement.
        assert_eq!(
            r.update_character(&props(14, 0, None), 9),
            Some(CharacterUpdate::New {
                slot: Some(3),
                created: true,
                placement: None
            })
        );
        // Every slot taken: dropped (D1703).
        for key in 100..100 + CHARACTER_SLOTS as u32 {
            let _ = r.update_character(&props(key, 0, None), 9);
        }
        assert_eq!(
            r.update_character(&props(999, 0, None), 9),
            Some(CharacterUpdate::New {
                slot: None,
                created: true,
                placement: None
            })
        );
    }
}
