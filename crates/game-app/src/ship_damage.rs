//! A ship model's collision damage (`GfShipApplyCollisionDamage`,
//! `gf_object_ship.cpp`): the parts of the destroyed collision groups
//! removed from the model and their damage meshes (`dmg_obj`) hung in their
//! place.
//!
//! [`ShipDamage::of`] resolves what the game data says of the destroyed
//! groups; [`apply_collision_damage`] does it to an instance of any scene,
//! the caller loading the damage meshes (the ship view through its mesh
//! loader, a room's ship through the engine) and keeping them.

use game_sim::data::config::GameData;
use game_sim::object::bounds::HardpointSummary;
use game_sim::protocol::records::CollisionGroup;
use neuron_client::engine::SceneHandle;
use neuron_core::hash::{eq_ignore_case, name_crc32};
use neuron_core::scene::InstanceId;

/// A damage mesh of a destroyed group: the model's hardpoint it hangs on
/// (`dmg_hp`) and the simple archetype's mesh with its companion's
/// material files (`dmg_obj`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DamagePart {
    pub hardpoint: Vec<u8>,
    pub mesh: Vec<u8>,
    pub materials: Vec<Vec<u8>>,
}

/// A destroyed collision group: its part's name (`obj`) and its damage
/// meshes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DamagedGroup {
    pub obj: Vec<u8>,
    pub parts: Vec<DamagePart>,
}

/// The destroyed groups of a ship, in the group list's order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShipDamage {
    pub groups: Vec<DamagedGroup>,
}

impl ShipDamage {
    /// The groups of `groups` whose health is exactly 0, looked up in the
    /// ship archetype `ship_arch` (`get_group_by_id`), with their damage
    /// objects' simple archetypes (`GetSimple`). The reference reads
    /// through a null pointer for a group the archetype lacks or a damage
    /// archetype that is not loaded; the port skips them.
    #[must_use]
    pub fn of(game: &GameData, ship_arch: u32, groups: &[CollisionGroup]) -> Self {
        let Some(ship) = game.archetypes.ships.get(&ship_arch) else {
            return Self::default();
        };
        let strings = &game.strings;
        let groups = groups
            .iter()
            .filter(|g| g.health == 0.0)
            .filter_map(|g| ship.eq_obj.group_by_id(g.id))
            .map(|group| DamagedGroup {
                obj: strings.get(group.obj).to_vec(),
                parts: group
                    .dmg_objs
                    .iter()
                    .filter_map(|dmg| {
                        let root = game.archetypes.simples.get(&dmg.arch)?;
                        Some(DamagePart {
                            hardpoint: strings.get(dmg.hardpoint).to_vec(),
                            mesh: strings.get(root.da_archetype).to_vec(),
                            materials: root
                                .material_paths
                                .iter()
                                .map(|&(p, _)| strings.get(p).to_vec())
                                .collect(),
                        })
                    })
                    .collect(),
            })
            .collect();
        Self { groups }
    }

    /// No group is destroyed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }
}

/// `CompoundInstanceList`: the instance, then each child's subtree in
/// sibling order, parents first.
fn compound_instances(scene: &SceneHandle, root: InstanceId) -> Vec<InstanceId> {
    scene.with_scene(|engine| {
        let mut out = Vec::new();
        let mut stack = vec![root];
        while let Some(node) = stack.pop() {
            out.push(node);
            let mut children = Vec::new();
            let mut cursor = None;
            while let Some(child) = engine.related_instance(Some(node), 1, cursor) {
                children.push(child);
                cursor = Some(child);
            }
            stack.extend(children.into_iter().rev());
        }
        out
    })
}

/// `GfShipApplyCollisionDamage(instance)` with the player's destroyed
/// groups `damage`: for each group, every instance of the model whose
/// part name is the group's `obj` (case ignored) destroyed; then the
/// model's hardpoints analysed and each group's damage meshes loaded by
/// `load` (its instance and what keeps it), its `DpConnect` joined to the
/// `dmg_hp` hardpoint (unchecked, as the reference's). What `load` kept,
/// in order.
pub fn apply_collision_damage<P>(
    scene: &SceneHandle,
    root: Option<InstanceId>,
    damage: &ShipDamage,
    mut load: impl FnMut(&[u8], &[Vec<u8>]) -> (Option<InstanceId>, Option<P>),
) -> Vec<P> {
    let mut kept = Vec::new();
    let Some(root) = root else {
        return kept;
    };
    let mut parts: Vec<Option<InstanceId>> = compound_instances(scene, root)
        .into_iter()
        .map(Some)
        .collect();
    for group in &damage.groups {
        for slot in &mut parts {
            let Some(part) = *slot else {
                continue;
            };
            let matches = scene.with_scene(|engine| {
                eq_ignore_case(
                    engine.instance_name(Some(part)).0.unwrap_or(b""),
                    &group.obj,
                )
            });
            if matches {
                scene.destroy_instance(part);
                *slot = None;
            }
        }
    }
    let mut summary = HardpointSummary::default();
    scene.with_scene(|engine| summary.analyze_instance(engine, Some(root)));
    for group in &damage.groups {
        for part in &group.parts {
            let (child, keep) = load(&part.mesh, &part.materials);
            let parent = summary.find_name_instance(&part.hardpoint);
            scene.connect_hardpoints(
                parent,
                name_crc32(&part.hardpoint),
                child,
                name_crc32(b"DpConnect"),
            );
            kept.extend(keep);
        }
    }
    kept
}
