//! Material instances: the `IMaterial` objects the library creates through
//! the component manager, here boxed [`Material`] values in an arena with
//! generational handles and the reference count the reference keeps on each
//! object.
//!
//! The reference's materials are COM objects: `AddRef` and `Release` count
//! references, the last `Release` destroys the object. The library and the
//! batcher call `AddRef` and `Release` at fixed points, and callers that
//! receive a material (`FindOrCreate`, `FindMaterialByCrc`,
//! `EnumGroupMaterial`) receive a reference they must release. The arena
//! keeps that count: [`Materials::add_ref`] and [`Materials::release`]
//! stand for the two calls, and the last release calls
//! [`Material::destroy`] and frees the slot. A handle to a freed slot names
//! nothing (divergence D303).
//!
//! The 22 material kinds ([`super::kinds::ShadingMaterial`]) and
//! `BatchedMaterial` ([`super::batched::BatchedMaterial`]) implement
//! [`Material`]; a [`MaterialFactory`] makes them by type name, as the
//! component manager does for the factories `Shading.cpp` registers
//! (divergence D301; [`super::factory::ShadingFactory`]).

use neuron_core::material_data::{LeafWrite, PropertyValue};
use neuron_core::vfs::FileSystem;

use super::batcher::{DrawArgs, SubmitContext};
use super::{GR_GENERIC, GR_OK};

/// A material in [`Materials`]: a slot index and the generation of the
/// slot's current occupant. Handles are ordered by creation, also when a
/// slot is reused: the batcher's queue goes by that order where the
/// reference goes by address (divergence D305).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MaterialId {
    /// Which material of the arena this was, counted from its first; the
    /// first field, so the derived order goes by it.
    created: u64,
    index: u32,
    generation: u32,
}

impl MaterialId {
    /// The slot index. Slots are taken in creation order and reused after
    /// a material is freed.
    #[must_use]
    pub fn index(self) -> u32 {
        self.index
    }
}

/// The `IMaterial` and `IBatchedMaterial` slots the library and the batcher
/// call. `S` is what the materials draw and load with (the device, the
/// texture library, the global records), handed to every call that may
/// need it; the reference's materials hold those as interface pointers.
///
/// Results are `GENRESULT` values: 0 or above succeeds.
pub trait Material<S: ?Sized> {
    /// `IMaterial::Initialize(Outer)`.
    fn initialize(&mut self, services: &mut S) -> i32;

    /// `IMaterial::SetName`.
    fn set_name(&mut self, name: &[u8]) -> i32;

    /// `IMaterial::LoadFromFileSystem`, with the material's node current.
    fn load(&mut self, services: &mut S, fs: &mut dyn FileSystem) -> i32;

    /// `IMaterial::ApplyVerify` (both arguments are null at every call
    /// site).
    fn apply_verify(&mut self, services: &mut S) -> i32;

    /// `IMaterial::ResolveTextures`.
    fn resolve_textures(&mut self, services: &mut S, delta: f32) -> i32;

    /// `IMaterial::GetRenderFlags` as the batcher calls it on a queued
    /// material. A batched material queues its inner material, whose flags
    /// these are.
    fn render_flags(&mut self, services: &mut S) -> u32;

    /// `QueryInterface(IID_IBatchedMaterial)` succeeds: the material has
    /// the batched face (`BatchedMaterial`, and the inner materials it
    /// aggregates).
    fn is_batched(&self) -> bool {
        false
    }

    /// `IBatchedMaterial::CreateInnerMaterial`: the material of type
    /// `type_name` a batched material draws with, made with `factory`.
    fn create_inner_material(
        &mut self,
        services: &mut S,
        factory: &mut dyn MaterialFactory<S>,
        type_name: &[u8],
    ) -> i32 {
        let _ = (services, factory, type_name);
        super::GR_INTERFACE_UNSUPPORTED
    }

    /// `IMaterial::Submit`: draws now.
    fn submit(&mut self, services: &mut S, context: &SubmitContext<'_>, args: &DrawArgs) -> i32;

    /// `IMaterial::Bind`; `None` is the null context.
    fn bind(&mut self, services: &mut S, context: Option<&SubmitContext<'_>>) -> i32 {
        let _ = (services, context);
        GR_OK
    }

    /// `IMaterial::Teardown`; `None` is the null context.
    fn teardown(&mut self, services: &mut S, context: Option<&SubmitContext<'_>>) -> i32 {
        let _ = (services, context);
        GR_OK
    }

    /// `IMaterial::GetRenderFlags` as the material answers it (a batched
    /// material adds 0x10 to its inner material's flags).
    ///
    /// # Errors
    ///
    /// The material's result.
    fn flags(&mut self, services: &mut S) -> Result<u32, i32> {
        Ok(self.render_flags(services))
    }

    /// `IMaterial::GetName`: the name `SetName` kept.
    ///
    /// # Errors
    ///
    /// `GR_GENERIC` without a name.
    fn name(&self) -> Result<Vec<u8>, i32> {
        Err(GR_GENERIC)
    }

    /// `IMaterial::ClassName`.
    fn class_name(&self) -> &'static str {
        ""
    }

    /// `IMaterial::GetPassCount`.
    ///
    /// # Errors
    ///
    /// The material's result.
    fn pass_count(&self) -> Result<i32, i32> {
        Ok(1)
    }

    /// `IMaterial::GetParameterCount`.
    ///
    /// # Errors
    ///
    /// The material's result.
    fn parameter_count(&self) -> Result<u32, i32> {
        Ok(0)
    }

    /// `IMaterial::GetParameterValue(index)`.
    ///
    /// # Errors
    ///
    /// `GR_GENERIC` past the schema.
    fn parameter(&self, index: u32) -> Result<PropertyValue, i32> {
        let _ = index;
        Err(GR_GENERIC)
    }

    /// `IMaterial::GetParameterDescriptor(index)`: the record's leaf name
    /// (`None` for a null one).
    ///
    /// # Errors
    ///
    /// `GR_GENERIC` past the schema.
    fn parameter_tag(&self, index: u32) -> Result<Option<Vec<u8>>, i32> {
        let _ = index;
        Err(GR_GENERIC)
    }
    /// `IMaterial::SetParameterValue(index, value)`: stored when it has the
    /// property's type and lies in its declared range.
    fn set_parameter(&mut self, services: &mut S, index: u32, value: &PropertyValue) -> i32 {
        let _ = (services, index, value);
        GR_GENERIC
    }

    /// `IMaterial::SaveProperties`: the leaves it writes below the
    /// material's node, in order (a later write of a leaf replaces an
    /// earlier one); `fs` is read for the packed address-mode words, as the
    /// reference reads them back before it writes them.
    ///
    /// # Errors
    ///
    /// The material's result.
    fn save(&mut self, fs: &dyn FileSystem) -> Result<Vec<LeafWrite>, i32> {
        let _ = fs;
        Err(GR_GENERIC)
    }

    /// `FBatchedMaterial::Submit` up to its call into the batcher: `None`
    /// for a material that is no batched material (it draws through
    /// [`Material::submit`]), else the bin to select and what to submit
    /// with, or the failure. [`super::MaterialBatcher::submit_material`]
    /// does the rest.
    fn batch_route(
        &mut self,
        context: &SubmitContext<'_>,
        args: &DrawArgs,
    ) -> Option<Result<BatchRoute, i32>> {
        let _ = (context, args);
        None
    }

    /// `IBatchedMaterial::Bind`.
    fn batch_bind(&mut self, services: &mut S, context: &SubmitContext<'_>) -> i32 {
        let _ = (services, context);
        super::GR_GENERIC
    }

    /// `IBatchedMaterial::Teardown`.
    fn batch_teardown(&mut self, services: &mut S, context: &SubmitContext<'_>) -> i32 {
        let _ = (services, context);
        super::GR_GENERIC
    }

    /// `IBatchedMaterial::Submit`.
    fn batch_submit(
        &mut self,
        services: &mut S,
        context: &SubmitContext<'_>,
        args: &DrawArgs,
    ) -> i32 {
        let _ = (services, context, args);
        super::GR_GENERIC
    }

    /// What the reference's destructor does beyond freeing memory
    /// (releasing texture references), called by the last release.
    fn destroy(&mut self, services: &mut S) {
        let _ = services;
    }
}

/// What a batched material hands the batcher (`SelectBin(bin)`, then
/// `Submit(inner, ..., depth, flags)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BatchRoute {
    /// The bin (`IBatchedMaterial::GetBatchBin`, `0xFFFF_FFFF` for none).
    pub bin: u32,
    /// The submission flags, 0x20 added when the material computed the
    /// depth (flag 0x40).
    pub flags: u32,
    /// The depth as `f32` bits, 0 without flag 0x40.
    pub depth_bits: u32,
}

/// Makes materials by type name (`ICOManager::CreateInstance` with a
/// `FMaterialAggregateDesc` naming the type): the factories `Shading.cpp`
/// and `surfacematerials` register. An error is the `GENRESULT` the
/// manager returns, also for a component that is not a material.
pub trait MaterialFactory<S: ?Sized> {
    /// A new material of type `type_name` (the exact name).
    fn create(&mut self, services: &mut S, type_name: &[u8]) -> Result<Box<dyn Material<S>>, i32>;
}

struct Entry<S: ?Sized> {
    /// [`MaterialId`]'s `created`.
    created: u64,
    refs: u32,
    /// `None` while [`Materials::take`] has it out.
    object: Option<Box<dyn Material<S>>>,
}

struct Slot<S: ?Sized> {
    generation: u32,
    entry: Option<Entry<S>>,
}

/// The material arena.
pub struct Materials<S: ?Sized> {
    slots: Vec<Slot<S>>,
    free: Vec<u32>,
    /// The materials made so far.
    created: u64,
}

impl<S: ?Sized> Default for Materials<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S: ?Sized> std::fmt::Debug for Materials<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Materials")
            .field("live", &self.live().count())
            .finish()
    }
}

impl<S: ?Sized> Materials<S> {
    /// An empty arena.
    #[must_use]
    pub fn new() -> Materials<S> {
        Materials {
            slots: Vec::new(),
            free: Vec::new(),
            created: 0,
        }
    }

    /// Takes `object` with `refs` references (the reference's object
    /// starts with one, held by whoever created it).
    pub fn insert(&mut self, object: Box<dyn Material<S>>, refs: u32) -> MaterialId {
        let created = self.created;
        self.created += 1;
        let entry = Some(Entry {
            created,
            refs,
            object: Some(object),
        });
        if let Some(index) = self.free.pop() {
            let slot = &mut self.slots[index as usize];
            slot.entry = entry;
            return MaterialId {
                created,
                index,
                generation: slot.generation,
            };
        }
        let index = self.slots.len() as u32;
        self.slots.push(Slot {
            generation: 0,
            entry,
        });
        MaterialId {
            created,
            index,
            generation: 0,
        }
    }

    fn entry(&self, id: MaterialId) -> Option<&Entry<S>> {
        self.slots
            .get(id.index as usize)
            .filter(|s| s.generation == id.generation)
            .and_then(|s| s.entry.as_ref())
    }

    fn entry_mut(&mut self, id: MaterialId) -> Option<&mut Entry<S>> {
        self.slots
            .get_mut(id.index as usize)
            .filter(|s| s.generation == id.generation)
            .and_then(|s| s.entry.as_mut())
    }

    /// Whether `id` names a live material.
    #[must_use]
    pub fn contains(&self, id: MaterialId) -> bool {
        self.entry(id).is_some()
    }

    /// The reference count of a live material.
    #[must_use]
    pub fn refs(&self, id: MaterialId) -> Option<u32> {
        self.entry(id).map(|e| e.refs)
    }

    /// The material.
    #[must_use]
    pub fn get(&self, id: MaterialId) -> Option<&dyn Material<S>> {
        self.entry(id).and_then(|e| e.object.as_deref())
    }

    /// The material, mutably.
    pub fn get_mut(&mut self, id: MaterialId) -> Option<&mut (dyn Material<S> + 'static)> {
        self.entry_mut(id).and_then(|e| e.object.as_deref_mut())
    }

    /// Takes a live material out of its slot while a call into it runs
    /// with services that hold the arena; the handle stays live and keeps
    /// its count, and [`Materials::get`] finds nothing until
    /// [`Materials::restore`]. `None` for a freed handle or one already
    /// out.
    pub fn take(&mut self, id: MaterialId) -> Option<Box<dyn Material<S>>> {
        self.entry_mut(id).and_then(|e| e.object.take())
    }

    /// Puts a taken material back. When its last reference went while it
    /// was out, the slot is gone and the material is handed back for its
    /// destruction.
    pub fn restore(
        &mut self,
        id: MaterialId,
        object: Box<dyn Material<S>>,
    ) -> Option<Box<dyn Material<S>>> {
        match self.entry_mut(id) {
            Some(entry) if entry.object.is_none() => {
                entry.object = Some(object);
                None
            }
            _ => Some(object),
        }
    }

    /// `AddRef`; the new count, 0 for a freed handle.
    pub fn add_ref(&mut self, id: MaterialId) -> u32 {
        match self.entry_mut(id) {
            Some(entry) => {
                entry.refs = entry.refs.wrapping_add(1);
                entry.refs
            }
            None => 0,
        }
    }

    /// `Release`: the count drops (it stays at 0 if it is there), and at 0
    /// the material is destroyed and its slot freed. The new count, 0 for a
    /// freed handle.
    pub fn release(&mut self, id: MaterialId, services: &mut S) -> u32 {
        let Some(entry) = self.entry_mut(id) else {
            return 0;
        };
        entry.refs = entry.refs.saturating_sub(1);
        if entry.refs != 0 {
            return entry.refs;
        }
        let slot = &mut self.slots[id.index as usize];
        if let Some(mut object) = slot.entry.take().and_then(|e| e.object) {
            object.destroy(services);
        }
        slot.generation = slot.generation.wrapping_add(1);
        self.free.push(id.index);
        0
    }

    /// The live materials in slot order.
    pub fn live(&self) -> impl Iterator<Item = MaterialId> + '_ {
        self.slots.iter().enumerate().filter_map(|(index, slot)| {
            slot.entry.as_ref().map(|e| MaterialId {
                created: e.created,
                index: index as u32,
                generation: slot.generation,
            })
        })
    }
}

/// Whether a `GENRESULT` succeeds (0 or above).
#[must_use]
pub fn succeeded(result: i32) -> bool {
    result >= GR_OK
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Plain;

    impl Material<()> for Plain {
        fn initialize(&mut self, _: &mut ()) -> i32 {
            GR_OK
        }
        fn set_name(&mut self, _: &[u8]) -> i32 {
            GR_OK
        }
        fn load(&mut self, _: &mut (), _: &mut dyn FileSystem) -> i32 {
            GR_OK
        }
        fn apply_verify(&mut self, _: &mut ()) -> i32 {
            GR_OK
        }
        fn resolve_textures(&mut self, _: &mut (), _: f32) -> i32 {
            GR_OK
        }
        fn render_flags(&mut self, _: &mut ()) -> u32 {
            0
        }
        fn submit(&mut self, _: &mut (), _: &SubmitContext<'_>, _: &DrawArgs) -> i32 {
            GR_OK
        }
    }

    /// Handles are ordered by creation, also in slots that earlier
    /// materials left, whatever order those were freed in (D305): a room
    /// entered after others keeps its materials in its file's order.
    #[test]
    fn handles_are_ordered_by_creation_in_reused_slots() {
        let mut arena: Materials<()> = Materials::new();
        let first: Vec<MaterialId> = (0..4).map(|_| arena.insert(Box::new(Plain), 1)).collect();
        for id in [first[1], first[2], first[3]] {
            assert_eq!(arena.release(id, &mut ()), 0);
        }
        let later: Vec<MaterialId> = (0..3).map(|_| arena.insert(Box::new(Plain), 1)).collect();
        assert_eq!(
            later.iter().map(|m| m.index()).collect::<Vec<_>>(),
            [3, 2, 1]
        );
        assert!(first[0] < later[0] && later[0] < later[1] && later[1] < later[2]);
        let mut live: Vec<MaterialId> = arena.live().collect();
        live.sort_unstable();
        assert_eq!(live, [first[0], later[0], later[1], later[2]]);
    }
}
