//! What `HudTargetableObjects::Render`'s draw reads of each object it
//! marks (`hud_targetable_objects.cpp`): its type, colours, attitude,
//! bars, lead position and direction from the listener camera, read once
//! per frame from the shared world ([`LookScene::read`]) where the C++
//! asks the objects as it draws.

use std::collections::BTreeMap;

use game_sim::ai::world::AiWorld;
use game_sim::equip::{EquipKind, types};
use game_sim::object::{KindData, ObjHandle, Object, World, class};
use neuron_client::ui::camera::Camera;
use neuron_client::ui::widescreen::Surface;
use neuron_core::math::{Vector, inverse_transform};

use super::draw::{Bars, r, target_marker_colour};
use super::targeting::{Projection, project_contact_writes};
use crate::hud::known::is_watched_type;
use crate::hud::reputation::hud_reputation_colour;
use crate::objects::{ClientObjectKind, ClientObjects};

/// `G_ShieldlessShipId`: the ship whose shields the HUD never samples.
const SHIELDLESS_SHIP: &[u8] = b"Or07_02";

/// One object as the draw reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ObjectLook {
    /// `get_id`.
    pub id: u32,
    /// `get_type`; `None` where the call fails (no `CSimple`).
    pub type_bits: Option<u32>,
    /// `get_position`.
    pub position: Vector,
    /// `get_physical_radius_r` of its `CObject` (0 without one).
    pub radius: f32,
    /// `ProjectContact` of its centre of mass with that radius.
    pub projection: Projection,
    /// A ship (class 0x503).
    pub ship: bool,
    /// A ship whose vibe has an affiliation (`GetAffiliation == 0`).
    pub affiliated: bool,
    /// A `CSimple` (class & 3).
    pub simple: bool,
    /// A player's ship (`CShip::bIsPlayer`).
    pub player_ship: bool,
    /// The client object's +0xa8 byte (`bWatchListed`).
    pub watch_listed: bool,
    /// `GetAttitudeClass(player, object) == -1`.
    pub hostile: bool,
    /// `HudReputationColor(player, object)` when the player's object sits
    /// in the client's ship bucket; `None` otherwise.
    pub reputation: Option<u32>,
    /// `get_attitude_towards(player)`, 0 when it fails.
    pub attitude: f32,
    /// Its target (`get_target`) is the player's object.
    pub targets_player: bool,
    /// A munition of hp type 0xa (`hp_torpedo`; the missile alert's voice).
    pub torpedo: bool,
    /// Its centre of mass in the listener camera's frame
    /// (`InverseTransform`).
    pub local: Vector,
    /// The health and shield bars.
    pub bars: Bars,
    /// The player's ship's lead position on it (`get_tgt_lead_fire_pos`)
    /// and that projected through the listener camera (zero where the
    /// projection fails).
    pub lead: Option<(Vector, Vector)>,
}

impl ObjectLook {
    /// `HudTargetMarkerColor(object)`.
    #[must_use]
    pub fn marker_colour(&self) -> u32 {
        target_marker_colour(self.type_bits, self.reputation)
    }

    /// The type gate of `DrawOnScreenTarget` and `DrawOffScreenContact`:
    /// a ship-typed record (0x7f0000) needs a ship with an affiliation.
    #[must_use]
    pub fn passes_ship_gate(&self, record_type: u32) -> bool {
        record_type & 0x7f_0000 == 0 || (self.ship && self.affiliated)
    }
}

/// What the draw reads of the frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LookScene {
    /// The player's object (`GetPlayerObjRW`), its id and whether it is a
    /// ship.
    pub player: Option<u32>,
    pub player_ship: bool,
    /// The player's ship has a scanner.
    pub scanner: bool,
    /// The player's ship is in a trade lane or cruising.
    pub lane_or_cruise: bool,
    /// The ship's target.
    pub target: Option<(ObjHandle, ObjectLook)>,
    /// One look per scan entry, `None` for a gone object.
    pub scans: Vec<Option<ObjectLook>>,
    /// The HUD waypoint's object position (`GetHudWaypoint`), while one is
    /// live and targeted ([`crate::hud::waypoint::live_position`]).
    pub hud_waypoint: Option<Vector>,
    /// The scanned players' ships by id, for their name labels: the ids of
    /// the short name of the vibe's affiliation (0 without one) and the
    /// pilot's name (`CShip::get_pilot_name`).
    pub pilots: BTreeMap<u32, (u32, Vec<u16>)>,
}

/// `HudSampleShieldHitPoints(object)` with its active flag: the summed
/// spare capacity above each shield's offline floor and the functioning
/// shields' hit points above it ([`crate::hud::shield::sample`]), and
/// whether any shield is active; nothing for `Or07_02`.
#[must_use]
pub fn sample_shields(o: &Object) -> (f32, f32, bool) {
    if o.simple.id == neuron_core::id::create_id(SHIELDLESS_SHIP) {
        return (0.0, 0.0, false);
    }
    let Some(eq) = o.as_equipped() else {
        return (0.0, 0.0, false);
    };
    let (max, cur) = crate::hud::shield::sample(o.simple.id, eq);
    let active = eq
        .equipment
        .traverse(types::SHIELD, false)
        .into_iter()
        .filter_map(|slot| eq.equipment.get(slot))
        .any(|item| matches!(item.kind, EquipKind::Shield(_)) && item.is_active());
    (max, cur, active)
}

/// The bars of an object: a health bar for a `CSimple` that is not a solar
/// of an indestructible archetype and has no type bit 1 or 2; its relative
/// health; for a `CEqObj` the shields' fraction (only above a positive
/// maximum) and whether one is active.
fn bars_of(world: &World, o: &Object) -> Bars {
    let mut bars = Bars::default();
    if !o.is(class::SIMPLE) {
        return bars;
    }
    let indestructible = o.is(class::SOLAR)
        && world
            .data()
            .archetypes
            .solars
            .get(&o.archetype)
            .is_some_and(|s| !s.destructible);
    bars.health_bar = !indestructible && o.simple.type_bits & 3 == 0;
    bars.health = r(o.simple.relative_health());
    if o.is(class::EQ_OBJ) {
        let (max, cur, active) = sample_shields(o);
        bars.shield_active = active;
        if max > 0.0 {
            bars.shield_fraction = r(f64::from(cur) / f64::from(max));
        }
    }
    bars
}

/// The frame's reading around the player's ship `ship`.
pub struct LookReader<'a> {
    pub world: &'a mut World,
    pub ship: Option<ObjHandle>,
    pub listener: &'a Camera,
    pub surface: Surface,
    pub objects: &'a ClientObjects,
}

impl LookReader<'_> {
    /// One object's look.
    pub fn look(&mut self, h: ObjHandle) -> Option<ObjectLook> {
        let world: &World = &*self.world;
        let o = world.get(h)?;
        let player = self.ship.filter(|&p| world.get(p).is_some());
        let player_pos = player
            .and_then(|p| world.get(p))
            .map_or(Vector::ZERO, |p| p.engine.position);
        // `ManagerKind == 1`: the player's object is in the client's ship
        // bucket.
        let in_ships = player.is_some()
            && self
                .objects
                .bucket(ClientObjectKind::Ship)
                .any(|(_, c)| c.handle == player);
        let id = o.simple.id;
        let ship = o.is(class::SHIP);
        let simple = o.is(class::SIMPLE);
        let type_bits = simple.then_some(o.simple.type_bits);
        let position = o.engine.position;
        let ship_data = o.as_ship();
        let player_ship = ship && ship_data.is_some_and(|s| s.is_player);
        let vibe = o.as_equipped().map(|q| q.vibe);
        let bars = bars_of(world, o);
        let target = match &o.data {
            KindData::Guided(g) => g.target,
            _ => world.inspect(h).and_then(|i| i.ship).and_then(|s| s.target),
        };
        let targets_player = target.is_some_and(|t| Some(t) == player);
        let torpedo = world
            .data()
            .archetypes
            .equipment
            .get(&o.archetype)
            .is_some_and(|a| {
                matches!(
                    &a.kind,
                    game_sim::data::archetype::equipment::EquipmentKind::Munition(m)
                        if m.hp_type == 0xa
                )
            });
        let attitude = player.and_then(|p| world.attitude(h, p));
        let hostile = crate::hud::contact_list::source::attitude_class(world, h, player) == -1;
        let reputation = in_ships.then(|| hud_reputation_colour(world, player, Some(h)));
        let center = world.center_of_mass(h);
        let world = &mut *self.world;
        let affiliated = ship && vibe.is_some_and(|v| world.vibes().0.affiliation(v, false).0 == 0);
        let (radius, _) = world.physical_radius_r(h);
        let projection =
            project_contact_writes(self.listener, self.surface, center, radius, player_pos);
        let local = inverse_transform(&self.listener.world_transform(), center);
        let lead = player
            .filter(|&p| world.get(p).is_some_and(|p| p.is(class::SHIP)))
            .and_then(|p| world.ship_lead_fire_position_at(p, h))
            .map(|lead| {
                let screen = self
                    .listener
                    .project(lead)
                    .map_or(Vector::ZERO, |(x, y, z)| Vector::new(x, y, z));
                (lead, screen)
            });
        Some(ObjectLook {
            id,
            type_bits,
            position,
            radius,
            projection,
            ship,
            affiliated,
            simple,
            player_ship,
            watch_listed: type_bits.is_some_and(is_watched_type)
                && self.objects.watch_listed.contains(&id),
            hostile,
            reputation,
            attitude: attitude.unwrap_or(0.0),
            targets_player,
            torpedo,
            local,
            bars,
            lead,
        })
    }

    /// The faction's short name and the pilot's name of a ship's label.
    fn pilot(&mut self, h: ObjHandle) -> (u32, Vec<u16>) {
        let vibe = self.world.get(h).and_then(|o| o.as_equipped());
        let vibe = vibe.map_or(0, |e| e.vibe);
        let (result, group) = self.world.vibes().0.affiliation(vibe, false);
        let faction = if result == 0 {
            self.world.reputation().get_short_name(group)
        } else {
            0
        };
        let names = crate::hud::target_view::vibe_names(self.world, vibe);
        (faction, names.map(|n| n.display_name).unwrap_or_default())
    }

    /// The frame's scene: the player, its ship's scanner, trade lane and
    /// cruise, its target's look and one look per scan entry.
    pub fn read(&mut self) -> LookScene {
        let mut scene = LookScene::default();
        let Some(ship) = self.ship.filter(|&h| self.world.get(h).is_some()) else {
            return scene;
        };
        let o = self.world.get(ship).expect("checked");
        scene.player = Some(o.simple.id);
        scene.player_ship = o.is(class::SHIP);
        let scans = o
            .as_equipped()
            .and_then(|e| e.equipment.first(types::SCANNER))
            .map(|s| match &s.kind {
                EquipKind::Scanner(sc) => sc.scans.clone(),
                _ => Vec::new(),
            });
        scene.scanner = scans.is_some();
        let cruise = self
            .world
            .inspect(ship)
            .and_then(|i| i.ship)
            .is_some_and(|s| s.cruise);
        scene.lane_or_cruise = self.world.is_using_tradelane(ship) || cruise;
        let target = self
            .world
            .inspect(ship)
            .and_then(|i| i.ship)
            .and_then(|s| s.target)
            .filter(|&t| self.world.get(t).is_some());
        scene.target = target.and_then(|t| self.look(t).map(|l| (t, l)));
        for h in scans.unwrap_or_default() {
            let look = self.look(h);
            if let Some(look) = look.filter(|l| l.player_ship) {
                scene.pilots.insert(look.id, self.pilot(h));
            }
            scene.scans.push(look);
        }
        scene
    }
}
