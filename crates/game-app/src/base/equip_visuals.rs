//! `FEquipVisualSet` (`equip_visual_set.cpp`): the equipment models a
//! room's ship shows on its hardpoints. `Populate` takes the hardpoints of
//! the ship's model, `AttachAll` loads each external item's attachment
//! model (its good's `attachment_archetype` with the item's companion
//! materials) and joins it on the item's hardpoint, by the good's
//! `HP_child` when it has one, else with a fixed joint at the hardpoint;
//! `Clear` releases the materials and destroys the models.

use game_sim::data::Reports;
use game_sim::data::config::GameData;
use game_sim::data::equip_desc::EquipDesc;
use game_sim::object::bounds::HardpointSummary;
use game_sim::protocol::records::EquipRecord;
use neuron_client::engine::MaterialEntry;
use neuron_core::scene::{InstanceId, JointPayload};

use crate::engine_instance::InstanceEngine;

/// An item of a loadout as `AttachAll` reads it: the equipment archetype
/// and its hardpoint, `None` for an internal item (the cargo bay).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadoutItem {
    /// `ArchId`.
    pub arch_id: u32,
    /// `Hardpoint`, `None` when `is_internal`.
    pub hardpoint: Option<Vec<u8>>,
}

impl LoadoutItem {
    /// An item of the player's list (`G_PlayerEquipDescList`): a record
    /// without a hardpoint is in the cargo bay; the record's terminator
    /// is dropped.
    #[must_use]
    pub fn from_record(record: &EquipRecord) -> Self {
        let name = record
            .hardpoint
            .split(|&b| b == 0)
            .next()
            .unwrap_or_default();
        Self {
            arch_id: record.arch_id,
            hardpoint: (!name.is_empty()).then(|| name.to_vec()),
        }
    }

    /// An item of a good's addon list.
    #[must_use]
    pub fn from_desc(desc: &EquipDesc, game: &GameData) -> Self {
        Self {
            arch_id: desc.arch_id,
            hardpoint: (!desc.is_internal(&game.strings))
                .then(|| game.strings.get(desc.hardpoint).to_vec()),
        }
    }
}

/// `FEquipVisualSet`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EquipVisuals {
    /// `Summary`: the ship model's hardpoints.
    pub summary: HardpointSummary,
    /// `Instances`: per hardpoint, its item's model.
    pub instances: Vec<Option<InstanceId>>,
    /// `ArchIds`: per hardpoint, the item's archetype (0 for none).
    pub arch_ids: Vec<u32>,
    /// `MaterialEntries`: the models' companion materials.
    pub entries: Vec<Option<MaterialEntry>>,
    /// `FlashLights`: the always-on lights `AddFlashLights` added, each
    /// with its hardpoint and the two draws of its constructor (the blink
    /// period's jitter, then its phase).
    pub flash_lights: Vec<FlashSeed>,
    /// The set's lights (`FFlashLight(companion)`), one per seed when
    /// their light companions are known ([`EquipVisuals::make_flash_lights`]).
    pub lights: Vec<crate::flash_light::FlashLight>,
}

/// One light of the set (`FFlashLightSet::Add`): its hardpoint index, its
/// archetype and the `rand()` values `FFlashLight`'s constructor drew.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlashSeed {
    /// The hardpoint index (`HpIndex`).
    pub hardpoint: usize,
    /// The light's equipment archetype.
    pub arch_id: u32,
    /// The period's jitter draw.
    pub period_rand: i32,
    /// The phase draw.
    pub phase_rand: i32,
}

impl EquipVisuals {
    /// `Populate(root)`: the hardpoints of the model under `root`, none
    /// attached.
    pub fn populate(&mut self, engine: &mut (dyn InstanceEngine + '_), root: InstanceId) {
        self.summary = engine.hardpoints(Some(root));
        let count = self.summary.entries.len();
        self.instances = vec![None; count];
        self.arch_ids = vec![0; count];
    }

    /// `AttachAll(list)`: each external item in the list's order on its
    /// hardpoint (the last of that name), when the hardpoint is there.
    /// An item whose archetype is not equipment is passed over (the
    /// reference reads through the null archetype).
    pub fn attach_all(
        &mut self,
        items: &[LoadoutItem],
        game: &GameData,
        engine: &mut (dyn InstanceEngine + '_),
        reports: &mut Reports,
    ) {
        for item in items {
            let Some(hardpoint) = &item.hardpoint else {
                continue;
            };
            let Some(index) = self.summary.find_name(hardpoint) else {
                continue;
            };
            if !game.archetypes.equipment.contains_key(&item.arch_id) {
                continue;
            }
            self.attach(index, item.arch_id, game, engine, reports);
        }
    }

    /// `AddFlashLights(list)`: each external item in the list's order whose
    /// hardpoint is there and whose archetype is an always-on light
    /// (`AClassLight`, `always_on`) is added to the set
    /// (`FFlashLightSet::Add`), whose `FFlashLight` draws `rand()` for the
    /// blink period's jitter, then for its phase (`flash_light.cpp:147`,
    /// `:162`). The draws come from the shared CRT state in single player
    /// (D1421).
    pub fn add_flash_lights(
        &mut self,
        items: &[LoadoutItem],
        game: &GameData,
        rand: &mut neuron_core::rng::CrtRand,
    ) {
        use game_sim::data::archetype::equipment::EquipmentKind;
        for item in items {
            let Some(hardpoint) = &item.hardpoint else {
                continue;
            };
            let Some(index) = self.summary.find_name(hardpoint) else {
                continue;
            };
            let Some(arch) = game.archetypes.equipment.get(&item.arch_id) else {
                continue;
            };
            if !matches!(
                arch.kind,
                EquipmentKind::Light {
                    always_on: true,
                    ..
                }
            ) {
                continue;
            }
            let period_rand = rand.rand();
            let phase_rand = rand.rand();
            self.flash_lights.push(FlashSeed {
                hardpoint: index,
                arch_id: item.arch_id,
                period_rand,
                phase_rand,
            });
        }
    }

    /// `FFlashLightSet::Add`'s lights: each seed's `FFlashLight` built from
    /// its archetype's light companion (the defaults for one the
    /// companions lack) and the draws it made.
    pub fn make_flash_lights(&mut self, archs: &crate::equip_light::LightArchDb) {
        self.lights = self
            .flash_lights
            .iter()
            .map(|seed| {
                let arch = archs
                    .records
                    .get(&seed.arch_id)
                    .copied()
                    .unwrap_or_default();
                crate::flash_light::FlashLight::from_companion(
                    &arch,
                    seed.period_rand,
                    seed.phase_rand,
                )
            })
            .collect();
    }

    /// `UpdateFlashLights(delta)` (`FFlashLightSet::Update`): each light
    /// placed at its hardpoint's frame (the hardpoint's transform in its
    /// instance's world transform), then its blink advanced.
    pub fn update_flash_lights(&mut self, engine: &mut (dyn InstanceEngine + '_), delta: f32) {
        for (seed, light) in self.flash_lights.iter().zip(&mut self.lights) {
            let Some(entry) = self.summary.entries.get(seed.hardpoint) else {
                continue;
            };
            let world = engine.instance_transform(entry.instance);
            let local = neuron_core::math::Transform {
                rotation: entry.info.orientation(),
                translation: entry.info.position(),
            };
            light.set_frame(&neuron_core::math::mul_transform(&world, &local));
            light.update(delta);
        }
    }

    /// `Attach(index, equipment)`: false when the hardpoint holds a model
    /// already, or the item's good has no attachment. The archetype is
    /// recorded before the good is looked up.
    pub fn attach(
        &mut self,
        index: usize,
        arch_id: u32,
        game: &GameData,
        engine: &mut (dyn InstanceEngine + '_),
        reports: &mut Reports,
    ) -> bool {
        if self.instances[index].is_some() {
            return false;
        }
        self.arch_ids[index] = arch_id;
        let Some(good) = game.goods.find_by_archetype(arch_id) else {
            return false;
        };
        if !good.has_visual_attachment() {
            return false;
        }
        let materials: Vec<Vec<u8>> = game
            .archetypes
            .equipment
            .get(&arch_id)
            .map(|e| {
                e.root
                    .material_paths
                    .iter()
                    .map(|&(p, _)| game.strings.get(p).to_vec())
                    .collect()
            })
            .unwrap_or_default();
        let model = engine
            .load_instance(
                game.strings.get(good.attachment_archetype),
                None,
                &materials,
                Some(&mut self.entries),
                reports,
            )
            .instance;
        self.instances[index] = model;
        let entry = &self.summary.entries[index];
        let parent = entry.instance;
        if !good.hp_child.is_empty() {
            // `IHardpoint::ConnectHardpoints(parent, name, model, HP_child)`.
            let name = entry.name.clone();
            let child = game.strings.get(good.hp_child).to_vec();
            engine.connect_hardpoints(parent, &name, model, &child);
            return true;
        }
        // `CreateJoint(parent, model, payload)`: a fixed joint (type 0) at
        // the hardpoint's position (dwords 4 to 6) and orientation (7 to
        // 15); the dwords the reference leaves unwritten are zero.
        let mut payload = JointPayload::zeroed(0);
        let position = entry.info.position();
        let orientation = entry.info.orientation();
        payload.0[4..7].copy_from_slice(&[
            position.x.to_bits(),
            position.y.to_bits(),
            position.z.to_bits(),
        ]);
        for (word, value) in payload.0[7..16].iter_mut().zip(orientation.to_words()) {
            *word = value.to_bits();
        }
        engine.create_joint(parent, model, &payload);
        true
    }

    /// `FObjectProp::AttachEquipment` of each item in the loadout's order,
    /// but for its lights ([`EquipVisuals::add_flash_lights`]): an attached
    /// equipment's own model loaded with its companion's materials, whose
    /// entries the prop keeps, and joined by its `HP_child` to the item's
    /// hardpoint, when it names one and the hardpoint is there (left on its
    /// own otherwise). The loads, for the oracle's records, in order; the
    /// models go on [`EquipVisuals::instances`]. An item whose archetype is
    /// not equipment is passed over (the reference reads through the null
    /// archetype).
    pub fn attach_equipment(
        &mut self,
        items: &[LoadoutItem],
        game: &GameData,
        engine: &mut (dyn InstanceEngine + '_),
        lods: Option<&crate::arch_lod::ArchLods>,
        kept: &mut Vec<Option<MaterialEntry>>,
        reports: &mut Reports,
    ) -> Vec<(Vec<u8>, crate::engine_instance::LoadedInstance)> {
        let mut loads = Vec::new();
        for item in items {
            let Some(arch) = game.archetypes.equipment.get(&item.arch_id) else {
                continue;
            };
            let Some(attached) = arch.attached() else {
                continue;
            };
            let mesh = game.strings.get(arch.root.da_archetype).to_vec();
            let materials: Vec<Vec<u8>> = arch
                .root
                .material_paths
                .iter()
                .map(|&(p, _)| game.strings.get(p).to_vec())
                .collect();
            let loaded = engine.load_instance(&mesh, None, &materials, Some(kept), reports);
            // `CliObjRecomputeLodPickExplicit` on the child's archetype.
            if let Some(lods) = lods {
                lods.apply(engine, loaded.archetype, item.arch_id);
            }
            let model = loaded.instance;
            self.instances.push(model);
            loads.push((mesh, loaded));
            if attached.hp_child.is_empty() {
                continue;
            }
            if let Some(hardpoint) = &item.hardpoint
                && let Some(entry) = self
                    .summary
                    .find_name(hardpoint)
                    .and_then(|index| self.summary.entries.get(index))
                && entry.instance.is_some()
            {
                let child = game.strings.get(attached.hp_child).to_vec();
                engine.connect_hardpoints(entry.instance, hardpoint, model, &child);
            }
        }
        loads
    }

    /// `Detach(index)`: the hardpoint's model destroyed, its item
    /// forgotten.
    pub fn detach(&mut self, index: usize, engine: &mut (dyn InstanceEngine + '_)) {
        if let Some(model) = self.instances[index].take() {
            engine.destroy_instance(model);
        }
        self.arch_ids[index] = 0;
    }

    /// `Clear`: the materials released, each model destroyed, the
    /// flashlights and the hardpoints forgotten.
    pub fn clear(&mut self, engine: &mut (dyn InstanceEngine + '_)) {
        for entry in self.entries.drain(..).flatten() {
            engine.release_material_entry(entry);
        }
        for instance in self.instances.drain(..).flatten() {
            engine.destroy_instance(instance);
        }
        self.arch_ids.clear();
        self.flash_lights.clear();
        self.lights.clear();
        self.summary = HardpointSummary::default();
    }

    /// The attached models, in hardpoint order.
    pub fn models(&self) -> impl Iterator<Item = InstanceId> + '_ {
        self.instances.iter().flatten().copied()
    }
}
