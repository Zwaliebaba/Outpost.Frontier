//! Content.dll in game-logic (work package P3.4, decision record 0008,
//! decision O47): the 23 controller kinds of `CreateInstance`
//! (`Content/Content.cpp:94-135`), their process-wide state and their
//! handlers.
//!
//! Content's state is one [`Content`] value in [`Logic`](crate::server::Logic)
//! (record 0006 point 3, record 0008 point 1), in three parts:
//!
//! - [`ContentTables`], what the C++ never changes after loading, built by
//!   GameSupport's constructor and dropped by its destructor, behind an
//!   [`Arc`] that a handler clones to keep a table across a call;
//! - [`ContentState`], the live globals: the unique-id counter with its
//!   five load-time ids ([`counter`]), the game time, the message router
//!   ([`router`]) and the controller ids the C++ keeps as globals;
//! - the instances, each controller's own state by controller id
//!   ([`Instance`]).
//!
//! The bus reaches Content through three calls of the server's
//! [`BusHost`](neuron_server::controller::BusHost):
//!
//! - [`instantiate`]: `CreateInstance`'s factory and the kind's
//!   constructor;
//! - [`destroy_instance`]: `DestroyInstance`, the kind's destructor and,
//!   when the last Content controller goes, the DLL's unload;
//! - [`deliver`]: `IDLL::HandleMessage`, the kind's handler.
//!
//! **The borrow rules** (record 0008 point 1). A borrow of
//! `cx.logic.content` ends before any call that takes `&mut Cx`; what the
//! C++ holds by pointer is held by key and looked up again. An item may be
//! taken out of its slot only for a call that cannot dispatch
//! ([`with_instance_taken`], [`NoDispatch`]): in debug builds the bus
//! counts its deliveries, and the take asserts that the count is
//! unchanged when the item goes back.
//!
//! **What P3.4a ports.** The constructors' and destructors' effects on the
//! bus and on the counter (every heartbeat with its `rand()` draw, the
//! controller-id globals, the router's timer id), GameSupport's heartbeat
//! and the game time, and SpaceSupport's trade-lane case. The tables
//! (P3.4b, [`tables`]), the other loaders (P3.4c: [`bases`],
//! [`system_paths`], [`npc_desc`] with StoryLauncher's specific NPCs,
//! [`encounter_params`], [`zones`], [`patrol_paths`] and [`cargo`]),
//! GameSupport's run time (P3.4d: the player states of [`players`], the
//! system records of [`systems`] with their solar NPCs ([`solar_npcs`]),
//! the gate locks of [`gate_locks`], `LoadGame` and `SaveGame`, the space
//! paths of [`space_paths`]), the missions' constructors and parser (P3.5a,
//! [`mission`]), the rest of the missions (P3.5b, P3.5c) and the story
//! shell with the story missions' overrides (P3.5d, [`story`]), SpaceSupport's
//! other steps, the populators and BaseSupport (P3.6) and the random
//! missions (P3.7) come with their packages. P3.6a brings SpaceSupport's
//! core ([`space_support`]): its handler's order, the dock queues
//! ([`dock_queues`]), the formations ([`formations`]) over Content's ships
//! ([`ships`]), the loot preparation, and the trade-lane requests
//! ([`tradelane_requests`]) moved in from `crate::tradelane`. P3.6c brings
//! the NPC ships ([`npc_ships`]) with their callback handles
//! ([`callbacks`]), directives ([`directives`]), reputation handles
//! ([`rep_handles`]) and guides ([`guides`]). P3.6e brings BaseSupport
//! ([`base_support`]) with the bar characters of the base records
//! ([`bar`]) and the generic bar scripts ([`generic_scripts`]).

/// The bar characters, their offers and the bar scenes (TU17; P3.6e).
pub mod bar;
pub mod base_support;
/// `missions\mBases.ini` (TU17, TU22; P3.4c).
pub mod bases;
/// Content's callback objects as handles (record 0008 point 4; P3.6c).
pub mod callbacks;
/// The faction, archetype and cargo helpers (TU44; P3.4c).
pub mod cargo;
/// The combat reputation (TU56; P3.6c).
pub mod combat_reputation;
pub mod counter;
/// The `[ObjList]` directive objects Content's ships run (TU40, TU50;
/// P3.6c).
pub mod directives;
/// The dock queues (TU53 `DockQueues.cpp`; P3.6a).
pub mod dock_queues;
/// The encounter parameters (TU29; P3.4c).
pub mod encounter_params;
/// The encounters' run time (TU29, TU30; P3.6d).
pub mod encounters;
/// The formation helpers (TU53 `DockQueues.cpp`; P3.6a).
pub mod formations;
pub mod game_support;
/// The gate locks (TU53; P3.4d).
pub mod gate_locks;
/// The comm system, GCS (TU25; P3.6b).
pub mod gcs;
pub mod generic_scripts;
/// The NPC guides (TU37; P3.6c).
pub mod guides;
pub mod mission;
/// The NPC character descriptions and the specific NPCs (TU42; P3.4c).
pub mod npc_desc;
/// The faction name reservations and the default NPC name (TU48, TU42;
/// the part P3.7a needs of P3.6c's name builder).
pub mod npc_names;
/// The NPC ships and their event list (TU43, TU53; P3.6c).
pub mod npc_ships;
/// The patrol paths (TU45; P3.4c).
pub mod patrol_paths;
/// The player states (TU46; P3.4d).
pub mod players;
pub mod population;
/// The random encounters' run time (TU31, TU59, TU60; P3.6d).
pub mod random_encounters;
pub mod random_mission;
/// The reputation handles of Content's space objects (TU19; P3.6c).
pub mod rep_handles;
pub mod router;
/// The RTC scripts of the bar scenes (TU23; P3.5c4).
pub mod rtc_scripts;
/// Content's ships, the ship base of TU50 (P3.6a).
pub mod ships;
/// The solar NPCs (TU24; P3.4d).
pub mod solar_npcs;
/// The space paths (TU53 `SpacePaths.cpp`; P3.4d).
pub mod space_paths;
pub mod space_support;
/// The placement of an encounter spawn (TU53 `SpawnPlacement.cpp`; P3.6d).
pub mod spawn_placement;
pub mod story;
/// The system paths and their `[SystemConnections]` writer (TU41; P3.4c).
pub mod system_paths;
/// The system records (TU58; P3.4d).
pub mod systems;
/// The static tables of `LoadContentGameTables` (`Content/Encounters.cpp:497-591`;
/// P3.4b).
pub mod tables;
/// The trade-lane requests (TU55; P3.3, moved into Content with P3.6a).
pub mod tradelane_requests;
/// The zones of a system record (TU64, TU30; P3.4c).
pub mod zones;

use std::collections::BTreeMap;
use std::sync::Arc;

use game_sim::data::DataSource;
use neuron_server::controller::ControllerId;

use crate::events::ControllerMessage;
use crate::server::{ControllerKind, CreateParams, Cx};

pub use tables::ContentTables;

/// Content's live globals (record 0008 point 1): the namespace-scope
/// state of Content.dll that its handlers change.
#[derive(Clone, Debug, PartialEq)]
pub struct ContentState {
    /// `GContentNextUniqueId` (`Content/Content.cpp:14`).
    pub ids: counter::UniqueIds,
    /// The five ids the DLL's dynamic initialisers take when it loads.
    pub load_ids: counter::LoadTimeIds,
    /// `GGameSupportElapsed` (`Content/GameSupport.cpp:35`): the time
    /// GameSupport's heartbeats have added up, in seconds
    /// ([`game_support::game_time`]).
    pub game_time: f64,
    /// `GMessageRouter` (`Content/ContentMessageRouter.cpp:10`): made by
    /// GameSupport's constructor, dropped by its destructor.
    pub router: Option<router::Router>,
    /// `GSpaceSupportControllerId` (`Content/SpaceSupport.cpp:47`), set by
    /// SpaceSupport's constructor; 0 until then. The router and Content's
    /// timers are set on it.
    pub space_support: ControllerId,
    /// `GSpacePopControllerId` (`Content/Populators.cpp:53`), set by
    /// SpacePop's constructor; 0 until then.
    pub space_pop: ControllerId,
    /// `GBasePopInstance` (`Content/Populators.cpp:794`): the BasePop that
    /// was created last; never cleared (D771, D772).
    pub base_pop: Option<ControllerId>,
    /// `GStoryMissionController` (`Content/Story.cpp:32`): the campaign
    /// mission Story created last (P3.5d, [`story`]); 0 until then.
    pub story_mission: ControllerId,
    /// The Tier B story trace (P3.5d, [`story::trace`]), off unless a
    /// session turns it on.
    pub story_trace: Option<story::trace::StoryTrace>,
    /// `GSpecificNpcs` (`Content/NpcShips.cpp:26`): StoryLauncher's
    /// constructor reads them, its destructor empties them; nothing changes
    /// them in between ([`npc_desc`]).
    pub specific_npcs: Arc<npc_desc::SpecificNpcs>,
    /// `GContentBases` (`Content/BaseDB.cpp:38`): rebuilt on `LoadGame`
    /// (P3.4d), a base's rooms loaded by BaseSupport (P3.6e), emptied by
    /// GameSupport's destructor ([`bases`]).
    pub bases: bases::ContentBases,
    /// `GSystemPathsAll`, `GSystemPathsGate` and `GSystemPathsHole`
    /// (`Content/SystemConnections.cpp:20-22`): rebuilt on `LoadGame`
    /// (P3.4d) ([`system_paths`]).
    pub system_paths: system_paths::SystemPaths,
    /// `GContentPlayerStates` (`Content/PlayerState.cpp:37`): made on
    /// `PlayerLoad`, dropped on `PlayerLogout` ([`players`]).
    pub players: players::PlayerStates,
    /// `GSystemInfos` (`Content/SystemInfo.cpp:32`): rebuilt on `LoadGame`,
    /// loaded on `SystemLoaded`, emptied by GameSupport's destructor
    /// ([`systems`]).
    pub systems: systems::SystemInfos,
    /// `GContentGateLocks` and `GContentNpcGateLocks`
    /// (`Content/SpaceSupport.cpp:70`, `:1184`; [`gate_locks`]).
    pub gate_locks: gate_locks::GateLocks,
    /// `GFp7SystemId` (`Content/PlayerState.cpp:40`): the system
    /// `OnSystemChange` does not count as visited, looked up on every call
    /// (a miss keeps the last value).
    pub relay_seven_system: u32,
    /// `GSpacePopExclusionSpheres` (`Content/Populators.cpp`): the spheres
    /// the missions keep free of random encounters, `[x, y, z, radius]`
    /// (P3.5c1, [`population::add_exclusion_sphere`]).
    pub exclusion_spheres: Vec<[f32; 4]>,
    /// `GSpacePopSolarDetection` (`Content/Populators.cpp:47`, true),
    /// stored in single player only ([`population::set_solar_detection`]).
    pub solar_detection: bool,
    /// `GMissionDialogs` (`Content/MissionDialogs.cpp:17`): the `[Dialog]`
    /// sections of the missions loaded, by `CreateID` of their nickname
    /// (first id wins); a script mission's end empties it (P3.5c), its
    /// destructor does not ([`mission::dialog`]).
    pub mission_dialogs: BTreeMap<u32, mission::dialog::MissionDialog>,
    /// `GObjectiveTimerRunning` (`Content/MissionObject.cpp:1332`, true):
    /// the missions' objective timer runs; the mission player's
    /// `BaseExit` stops it and `SpaceEnter` restarts it (P3.5c5,
    /// [`mission::objectives`]).
    pub objective_timer_running: bool,
    /// The six clamps the missions save and restore (P3.5b;
    /// [`mission::save::Clamps`]): `GSpacePopAttackClamp`,
    /// `GSpacePopEncounterEnabled` (`Populators.cpp:44-56`),
    /// `GMissionScanClamp` (`MissionScript.cpp:43`),
    /// `G_bContentGcsClampDisabled` (`Content.cpp:19`),
    /// `GSpacePopHostileClamp` and `GSpacePopPopulationEnabled`.
    pub clamps: mission::save::Clamps,
    /// `GStoryDebugFlag` (`Story.cpp:29`): `[StoryInfo]`'s `debug`, shared by
    /// every Story (P3.5b).
    pub story_debug: u8,
    /// The dock lists, the terminal states and the launch queues of TU53
    /// (`Content/DockQueues.cpp:35-39`; P3.6a, [`dock_queues`]).
    pub dock_queues: dock_queues::DockQueues,
    /// `GLastFormationId` (`Content/GameSupport.cpp:770`): the last
    /// formation id handed out (P3.6a, [`formations::allocate_id`]).
    pub last_formation_id: u32,
    /// The random-mission counters and destination systems (P3.7a,
    /// [`random_mission::RmState`]).
    pub rm: random_mission::RmState,
    /// The faction name reservations, by faction (`FFactionNames`'s use
    /// lists; P3.7a, [`npc_names`]).
    pub faction_name_uses: npc_names::FactionNameUses,
    /// The NPC ships (`FContentNpcShip`, P3.6c, [`npc_ships`]), by key.
    pub npc_ships: BTreeMap<crate::events::NpcShipKey, npc_ships::NpcShip>,
    /// The random encounter whose ships are being made: its parameters are
    /// out of the mission's record until they are.
    pub encounter_spawn: Option<random_encounters::EncounterSpawn>,
    /// The last NPC ship key handed out.
    pub next_npc_ship: u32,
    /// The callback handles (record 0008 point 4, [`callbacks`]).
    pub callbacks: callbacks::CallbackHandles,
    /// The reputation handles of the NPC ships ([`rep_handles`]).
    pub rep_handles: rep_handles::RepHandles,
    /// The directive objects of Content's ships ([`directives`]).
    pub directives: directives::DirectiveArena,
    /// `GNpcShipEvents` (`Content/NpcShip.cpp:950`, [`npc_ships`]).
    pub npc_ship_events: npc_ships::NpcShipEvents,
    /// The guides of the NPC ships ([`guides`]).
    pub guides: guides::GuideArena,
    /// `GSpaceSupportGuidedShips` (`Content/SpaceSupport.cpp:50`): the ships
    /// whose guides hear SpaceSupport's messages, `None` for an entry
    /// unregistered during the walk.
    pub guided_ships: Vec<Option<crate::events::NpcShipKey>>,
    /// The load-time draw trace (P3.6d, the `load_rand.jsonl` comparison):
    /// `None` (off) unless a test sets it; each full load of a system
    /// record then marks where its steps start
    /// ([`systems::DrawMark`]).
    pub draw_marks: Option<Vec<systems::DrawMark>>,
    /// `GBaseVisits` (`Content/BaseSupport.cpp:487`): the players in a base,
    /// their news and mission vendor offers (P3.6e, [`base_support`]).
    pub base_visits: base_support::BaseVisits,
    /// `GGenericScripts` (`Content/GenericScripts.cpp:28`): loaded by
    /// BaseSupport's constructor, emptied by its destructor (P3.6e,
    /// [`generic_scripts`]).
    pub generic_scripts: generic_scripts::GenericScripts,
    /// `GBarSceneNextId` (`Content/BaseDB.cpp:617`, 1): the next bar scene
    /// id ([`bar::create_bar_scene`]).
    pub next_bar_scene: i32,
    /// `GBarSceneBases` (`Content/BaseDB.cpp:611`): the base of each bar
    /// scene, by scene id; nothing reads it.
    pub bar_scene_bases: BTreeMap<i32, u32>,
    /// The comm system (TU25's admission tables, `GGcsHandlers` and
    /// `GGcsConversations`; P3.6b, [`gcs`]).
    pub gcs: gcs::Gcs,
    /// The live mission trace of a `+oracle` run (`mission.jsonl`, the
    /// C++'s `OracleMissionTraceLive`): every script mission's records in
    /// the engine's order since the client last took them; off when none
    /// ([`mission::trace::start_live`]).
    pub mission_live: Option<Vec<mission::trace::TraceRecord>>,
}

impl ContentState {
    /// The state of a freshly loaded Content.dll: the counter at 1, then
    /// the dynamic initialisers that take its five load-time ids
    /// ([`counter::LoadTimeIds::take`]).
    #[must_use]
    pub fn load() -> Self {
        let mut ids = counter::UniqueIds::default();
        let load_ids = counter::LoadTimeIds::take(&mut ids);
        Self {
            ids,
            load_ids,
            game_time: 0.0,
            router: None,
            space_support: ControllerId::BROADCAST,
            space_pop: ControllerId::BROADCAST,
            base_pop: None,
            story_mission: ControllerId::BROADCAST,
            story_trace: None,
            specific_npcs: Arc::default(),
            bases: bases::ContentBases::new(),
            system_paths: system_paths::SystemPaths::default(),
            players: players::PlayerStates::new(),
            systems: systems::SystemInfos::new(),
            gate_locks: gate_locks::GateLocks::default(),
            relay_seven_system: 0,
            exclusion_spheres: Vec::new(),
            solar_detection: true,
            mission_dialogs: BTreeMap::new(),
            objective_timer_running: true,
            clamps: mission::save::Clamps::default(),
            story_debug: 0,
            dock_queues: dock_queues::DockQueues::default(),
            last_formation_id: 0,
            rm: random_mission::RmState::default(),
            faction_name_uses: npc_names::FactionNameUses::new(),
            npc_ships: BTreeMap::new(),
            encounter_spawn: None,
            next_npc_ship: 0,
            callbacks: callbacks::CallbackHandles::default(),
            rep_handles: rep_handles::RepHandles::default(),
            directives: directives::DirectiveArena::default(),
            npc_ship_events: npc_ships::NpcShipEvents::default(),
            guides: guides::GuideArena::default(),
            guided_ships: Vec::new(),
            draw_marks: None,
            base_visits: base_support::BaseVisits::new(),
            generic_scripts: generic_scripts::GenericScripts::default(),
            next_bar_scene: bar::FIRST_SCENE_ID,
            bar_scene_bases: BTreeMap::new(),
            gcs: gcs::Gcs::default(),
            mission_live: None,
        }
    }
}

impl Default for ContentState {
    fn default() -> Self {
        Self::load()
    }
}

/// One controller's own state (record 0008 point 2). The support
/// controllers are facades over the globals and carry nothing.
#[derive(Clone, Debug, PartialEq)]
pub enum Instance {
    /// `FGameSupport` ([`game_support`]).
    GameSupport,
    /// `FSpaceSupport` ([`space_support`]).
    SpaceSupport,
    /// `FBaseSupport` ([`base_support`]).
    BaseSupport,
    /// `FSpacePop` ([`population`]).
    SpacePop,
    /// `FBasePop` ([`population::BasePop`]).
    BasePop(population::BasePop),
    /// `FStoryLauncher` ([`story`]).
    StoryLauncher,
    /// `FStory` ([`story::Story`]).
    Story(story::Story),
    /// The script missions: `Mission_01a` to `Mission_13` and
    /// `GenericMission` ([`mission::MissionScript`]).
    Mission(Box<mission::MissionScript>),
    /// `DestroyMission` ([`random_mission::RandomMission`]).
    RandomMission(Box<random_mission::RandomMission>),
}

/// Content's state in the server (record 0008 point 1).
#[derive(Clone, Debug)]
pub struct Content {
    /// The tables the C++ never changes after loading.
    pub tables: Arc<ContentTables>,
    /// The random-mission generator's tables and tree, loaded with the DLL
    /// (P3.7a, [`random_mission::RmData`]).
    pub rm: Arc<random_mission::RmData>,
    /// Whether the DLL's static initialisers have run since the last load
    /// (the generator's load).
    rm_loaded: bool,
    /// The live globals.
    pub state: ContentState,
    /// What a load without encounters reads of each system's file, kept for
    /// the next one ([`systems::load`]); no part of the live globals.
    system_files: BTreeMap<u32, Arc<systems::SystemFile>>,
    /// Each controller's own state, by controller id.
    pub instances: BTreeMap<ControllerId, Instance>,
    /// The Tier B traces of the missions the bus tore down while a session
    /// recorded them (a test seam; empty in a game run, where no mission
    /// has a trace): the session reads the last records here (P3.5c2).
    pub finished_traces: Vec<(ControllerId, mission::trace::Trace)>,
    /// The bus's deliveries so far (debug builds): a take of an item out
    /// of its slot asserts that this does not change before it is put back.
    #[cfg(debug_assertions)]
    deliveries: u64,
}

impl Default for Content {
    fn default() -> Self {
        Self::new()
    }
}

impl Content {
    /// Reads each system's file again at its next load. Only tests need it:
    /// the files don't change while the server runs.
    pub fn forget_system_files(&mut self) {
        self.system_files.clear();
    }

    /// Content.dll as it loads: no tables, the load-time state, no
    /// controllers.
    #[must_use]
    pub fn new() -> Self {
        Self {
            tables: Arc::new(ContentTables::default()),
            rm: Arc::new(random_mission::RmData::default()),
            rm_loaded: false,
            system_files: BTreeMap::new(),
            state: ContentState::load(),
            instances: BTreeMap::new(),
            finished_traces: Vec::new(),
            #[cfg(debug_assertions)]
            deliveries: 0,
        }
    }

    /// The instance of controller `id`.
    #[must_use]
    pub fn instance(&self, id: ControllerId) -> Option<&Instance> {
        self.instances.get(&id)
    }

    /// The instance of controller `id`, to change between call-outs.
    pub fn instance_mut(&mut self, id: ControllerId) -> Option<&mut Instance> {
        self.instances.get_mut(&id)
    }

    /// Counts one delivery of the bus (debug builds; nothing in a release
    /// build). [`Cx`]'s `deliver` calls it before every handler.
    pub fn count_delivery(&mut self) {
        #[cfg(debug_assertions)]
        {
            self.deliveries += 1;
        }
    }

    /// The deliveries counted so far; 0 in a release build.
    #[must_use]
    pub fn deliveries(&self) -> u64 {
        #[cfg(debug_assertions)]
        {
            self.deliveries
        }
        #[cfg(not(debug_assertions))]
        {
            0
        }
    }

    /// Content.dll's unload (`FreeLibrary` once its last controller is torn
    /// down): the next load starts from the static initialisers again, so
    /// the tables, the globals and the counter are those of a fresh load.
    /// The delivery count is the bus's and stays.
    fn unload(&mut self) {
        self.tables = Arc::new(ContentTables::default());
        self.rm = Arc::new(random_mission::RmData::default());
        self.rm_loaded = false;
        self.state = ContentState::load();
        self.instances.clear();
    }
}

/// A take of a Content item out of its slot for a call that cannot
/// dispatch (record 0008 point 1): made before the take, checked when the
/// item goes back. In a debug build [`NoDispatch::end`] asserts that the
/// bus delivered nothing in between.
#[derive(Clone, Copy, Debug)]
#[must_use = "a take is checked when its item goes back"]
pub struct NoDispatch {
    deliveries: u64,
}

impl NoDispatch {
    /// Starts a take.
    pub fn begin(content: &Content) -> Self {
        Self {
            deliveries: content.deliveries(),
        }
    }

    /// Ends a take: the bus must not have delivered a message since
    /// [`NoDispatch::begin`].
    pub fn end(self, content: &Content) {
        debug_assert_eq!(
            content.deliveries(),
            self.deliveries,
            "a message was delivered while a Content item was out of its slot"
        );
    }
}

/// Takes controller `id`'s instance out of its slot, runs `call`, which
/// must not dispatch, and puts the instance back (record 0008 point 1).
/// `None`, without a call, when the controller has no instance.
pub fn with_instance_taken<R>(
    cx: &mut Cx<'_>,
    id: ControllerId,
    call: impl FnOnce(&mut Cx<'_>, &mut Instance) -> R,
) -> Option<R> {
    let mut instance = cx.logic.content.instances.remove(&id)?;
    let take = NoDispatch::begin(&cx.logic.content);
    let result = call(cx, &mut instance);
    take.end(&cx.logic.content);
    cx.logic.content.instances.insert(id, instance);
    Some(result)
}

/// `CreateInstance(ControllerId, Name, Parms)` (`Content/Content.cpp:123-134`):
/// the factory's kind for `name` (`_stricmp`, first match), its
/// constructor run, its instance stored under `id`; `None` for a name the
/// factory does not know (a null interface), with nothing done.
pub fn instantiate(
    cx: &mut Cx<'_>,
    id: ControllerId,
    name: &[u8],
    params: &CreateParams,
) -> Option<ControllerKind> {
    let kind = ControllerKind::from_instance_name(name)?;
    load_statics(cx);
    let instance = match kind {
        ControllerKind::GameSupport => game_support::construct(cx, id),
        ControllerKind::SpaceSupport => space_support::construct(cx, id),
        ControllerKind::BaseSupport => base_support::construct(cx, id),
        ControllerKind::SpacePop => population::construct_space_pop(cx, id),
        ControllerKind::BasePop => population::construct_base_pop(cx, id),
        ControllerKind::StoryLauncher => story::construct_launcher(cx, id),
        ControllerKind::Story => story::construct_story(cx, id, params),
        ControllerKind::Mission01a
        | ControllerKind::Mission01b
        | ControllerKind::Mission(_)
        | ControllerKind::GenericMission => mission::construct(cx, id, kind, params),
        ControllerKind::DestroyMission => random_mission::construct(cx, id, params),
    };
    cx.logic.content.instances.insert(id, instance);
    Some(kind)
}

/// `DestroyInstance(Instance)` (`Content/Content.cpp:137-141`), called by
/// the bus's teardown after the node has left its list: the kind's
/// destructor, then the instance is dropped. When no Content controller
/// is left, Content.dll unloads (the bus's `FreeLibrary` drops its last
/// reference), and the next create finds a freshly loaded DLL.
pub fn destroy_instance(cx: &mut Cx<'_>, id: ControllerId, kind: ControllerKind) {
    match kind {
        ControllerKind::GameSupport => game_support::destruct(cx, id),
        ControllerKind::BaseSupport => base_support::destruct(cx, id),
        ControllerKind::StoryLauncher => story::destruct_launcher(cx, id),
        ControllerKind::DestroyMission => random_mission::destruct(cx, id),
        ControllerKind::Mission01a
        | ControllerKind::Mission01b
        | ControllerKind::Mission(_)
        | ControllerKind::GenericMission => mission::engine::destruct(cx, id),
        // No destructor body: SpaceSupport, SpacePop and BasePop have none,
        // Story's is the default one.
        ControllerKind::SpaceSupport
        | ControllerKind::SpacePop
        | ControllerKind::BasePop
        | ControllerKind::Story => {}
    }
    let content = &mut cx.logic.content;
    if let Some(Instance::Mission(script)) = content.instances.remove(&id)
        && let Some(trace) = script.trace
    {
        content.finished_traces.push((id, trace));
    }
    if cx.logic.content.instances.is_empty() {
        // The DLL's static destructors: `~FGcsHandlerSet` deletes the dock
        // hail handler, whose destructor destroys every system's phantoms
        // (`Gcs.cpp:3716-3721`).
        gcs::on_system_unloaded(cx, 0);
        cx.logic.content.unload();
    }
}

/// `IDLL::HandleMessage` of controller `id` of `kind`: the kind's handler.
/// The kinds without a ported handler ignore the message for now; the
/// script missions' handler came with P3.5c1 ([`mission::engine`], with the
/// story missions' overrides of P3.5d, [`mission::story_missions`]),
/// BaseSupport's with P3.6e ([`base_support`]), `DestroyMission`'s with
/// P3.7b ([`random_mission::runtime`]) and StoryLauncher's and Story's with
/// P3.5d ([`story`]).
pub fn deliver(
    cx: &mut Cx<'_>,
    id: ControllerId,
    kind: ControllerKind,
    message: &mut ControllerMessage<'_>,
) {
    match kind {
        ControllerKind::GameSupport => game_support::handle_message(cx, id, message),
        ControllerKind::SpaceSupport => space_support::handle_message(cx, id, message),
        ControllerKind::BaseSupport => base_support::handle_message(cx, id, message),
        ControllerKind::Mission01a
        | ControllerKind::Mission01b
        | ControllerKind::Mission(_)
        | ControllerKind::GenericMission => mission::engine::handle_message(cx, id, message),
        ControllerKind::DestroyMission => random_mission::runtime::handle_message(cx, id, message),
        ControllerKind::SpacePop => population::handle_space_pop(cx, id, message),
        ControllerKind::BasePop => population::handle_base_pop(cx, id, message),
        ControllerKind::StoryLauncher => story::handle_launcher_message(cx, id, message),
        ControllerKind::Story => story::handle_message(cx, id, message),
    }
}

/// The static initialisers of a freshly loaded Content.dll that read data:
/// the random-mission generator object (`GRandomMissionGeneratorInstance`,
/// `RandomMissionGen.cpp:1090`), whose constructor loads its tables and
/// the vignette tree. They run once per load, before the first controller.
fn load_statics(cx: &mut Cx<'_>) {
    if cx.logic.content.rm_loaded {
        return;
    }
    cx.logic.content.rm_loaded = true;
    let source = data_source(cx);
    let rm = random_mission::RmData::load(cx, &*source);
    cx.logic.content.rm = Arc::new(rm);
}

/// A data source that has no files: a world without a data root.
struct NoFiles;

impl DataSource for NoFiles {
    fn read(&self, _path: &[u8]) -> Option<Vec<u8>> {
        None
    }
}

/// The world's data root for a loader that changes the context while it
/// reads (`OpenContentDataIni`, `pub::BuildSystemReader`); a source without
/// files when the world has none.
pub(crate) fn data_source(cx: &Cx<'_>) -> Box<dyn DataSource> {
    match cx.world.data_host() {
        Some(host) => Box::new(host),
        None => Box::new(NoFiles),
    }
}

/// `pub::Controller::SetHeartbeatInterval(id, interval)` from a
/// constructor. The id is the controller being made, which the bus has
/// listed already, so the call cannot fail; it draws one `rand()`.
pub(crate) fn set_heartbeat(cx: &mut Cx<'_>, id: ControllerId, interval: f32) {
    let _ = crate::api::controller::set_heartbeat_interval(cx, id, interval);
}
