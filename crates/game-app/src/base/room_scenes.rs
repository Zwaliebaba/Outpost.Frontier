//! A room's scene scripts (`room_control.cpp`, work package P5.9):
//! `RoomControlPlayScenes` and `RoomControlStartScenes`.
//!
//! On entering a room the client fills three scene lists, ambient,
//! traffic and once: first from the room's `scene =` records whose
//! priority the RtcSlider enables (flag 1), then from the server's
//! ambient-script records of the room (each with its own flag). Each path
//! plays in a sequence of its own (`PlayRoomSceneList`): the ambient ones
//! findable and looping, the traffic ones as kind 5, the once ones plain.
//!
//! Then, unless a room character's behaviour is a start script, the
//! player's ship plays its landing script, the goods cart plays its
//! script while the player has a ship, and every character on a placement
//! with a start script plays it, each letterboxed. When none of those
//! played and the scenes had not run, the start script found runs.
//!
//! The character start scripts' sequences bind their characters
//! (`Mirror.Add`); the start script's behaviour sequence
//! (`StartCharacterBehaviorScript`) binds its own, and the host sends its
//! `GFObjSelect`. The ship's script callback is not the port's yet
//! (divergence D1706).

use game_sim::data::Reports;
use game_sim::data::config::GameData;
use game_sim::data::room::SetpointProps;
use neuron_core::hash::{c_str, eq_ignore_case};

use super::room_camera::CameraDone;
use super::room_data::{Frame, RoomData};
use super::room_runtime::{CharacterFind, RoomRuntime};
use super::script_sequence::{ScriptCx, ScriptManager, SequenceId, kind};
use crate::receiver::location::RoomMirror;

/// One scene list (`char*[0x10]`, its flag bytes and count).
pub type SceneList = Vec<(Vec<u8>, u8)>;

/// The room's three scene lists.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SceneLists {
    /// `+0x1038`: type 1.
    pub ambient: SceneList,
    /// `+0x108c`: type 2.
    pub traffic: SceneList,
    /// `+0x10e0`: type 3.
    pub once: SceneList,
}

impl SceneLists {
    fn push(&mut self, kind: u32, path: &[u8], flag: u8) {
        let list = match kind {
            1 => &mut self.ambient,
            2 => &mut self.traffic,
            3 => &mut self.once,
            _ => return,
        };
        list.push((path.to_vec(), flag));
    }
}

/// Where a sequence `RoomControlStartScenes` made came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneSource {
    Ambient,
    Traffic,
    Once,
    Landing,
    Goodscart,
    /// A character's start script.
    Start,
    /// The start behaviour found (`RoomControlRunStartScript`).
    Behavior,
}

impl SceneSource {
    /// The oracle record's name of the list.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            SceneSource::Ambient => "ambient",
            SceneSource::Traffic => "traffic",
            SceneSource::Once => "once",
            SceneSource::Landing => "landing",
            SceneSource::Goodscart => "goodscart",
            SceneSource::Start => "start",
            SceneSource::Behavior => "behavior",
        }
    }
}

/// What the room's scenes read besides the room.
pub struct SceneInputs<'a> {
    pub game: &'a GameData,
    /// The room's server state (characters, behaviours, ambient scripts).
    pub mirror: Option<&'a RoomMirror>,
    /// `G_RoomControlLandingPending`.
    pub landing_pending: bool,
    /// `GfObjectShip() != nullptr`: the player's ship is placed.
    pub player_ship: bool,
}

/// What `RoomControlPlayScenes` did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlayedScenes {
    pub lists: SceneLists,
    /// The sequences made, in order.
    pub sequences: Vec<(SceneSource, SequenceId)>,
    /// The start script run: the character's key and the behaviour's.
    pub start_script: Option<(u32, i32)>,
}

/// `FCharacterObject`'s role from its placement's setpoint segment: 1
/// bartender, 2 trader, 3 ship dealer, 4 equipment, else 0.
#[must_use]
pub fn character_role(placement: Option<&[u8]>, reports: &mut Reports) -> i32 {
    let Some(name) = placement else {
        return 0;
    };
    let segment = SetpointProps::from_name(name, reports).segment;
    [
        (&b"bartender"[..], 1),
        (b"trader", 2),
        (b"shipdealer", 3),
        (b"equipment", 4),
    ]
    .iter()
    .find(|(n, _)| eq_ignore_case(&segment, n))
    .map_or(0, |(_, r)| *r)
}

impl RoomRuntime {
    /// `RoomControlStartScenes`' lists: the room's `scene =` records the
    /// RtcSlider enables, then the room's ambient-script records.
    pub fn scene_lists(
        &self,
        room: &RoomData,
        inputs: &SceneInputs<'_>,
        reports: &mut Reports,
    ) -> SceneLists {
        let mut lists = SceneLists::default();
        for scene in &room.scenes {
            if !inputs
                .game
                .rtc_slider
                .is_enabled_id(scene.priority, reports)
            {
                continue;
            }
            lists.push(scene.kind.cast_unsigned(), &scene.path, 1);
        }
        if let Some(mirror) = inputs.mirror {
            for script in mirror.ambient_scripts.values() {
                lists.push(
                    script.script_id,
                    script.name.as_deref().unwrap_or_default(),
                    u8::from(script.flag),
                );
            }
        }
        lists
    }

    /// `RoomControlFindStartScript`: the last room character whose
    /// behaviour is a start script, with the behaviour's key. A character
    /// whose behaviour is not listed is passed over (the reference reads
    /// through null).
    #[must_use]
    pub fn find_start_script(mirror: Option<&RoomMirror>) -> Option<(u32, i32)> {
        let mirror = mirror?;
        let mut found = None;
        for character in mirror.characters.values() {
            if character.behavior_id == u32::MAX {
                continue;
            }
            let behavior = mirror
                .script_behaviors
                .values()
                .find(|b| b.behavior_id.cast_unsigned() == character.behavior_id);
            if let Some(b) = behavior
                && b.flag_09
            {
                found = Some((character.key, b.behavior_id));
            }
        }
        found
    }

    /// `RoomControlStartScenes`.
    pub fn start_scenes(
        &mut self,
        room: &RoomData,
        inputs: &SceneInputs<'_>,
        manager: &mut ScriptManager,
        cx: &mut ScriptCx<'_>,
    ) -> PlayedScenes {
        let lists = self.scene_lists(room, inputs, cx.reports);
        let mut played = PlayedScenes::default();
        let groups = [
            (
                &lists.ambient,
                SceneSource::Ambient,
                true,
                kind::PLAIN,
                true,
            ),
            (
                &lists.traffic,
                SceneSource::Traffic,
                false,
                kind::TRAFFIC,
                false,
            ),
            (&lists.once, SceneSource::Once, false, kind::PLAIN, false),
        ];
        // `PlayRoomSceneList`.
        for (list, source, findable, entry_kind, looping) in groups {
            for (path, flag) in list {
                let id = manager.create_sequence(Some(self.room), findable);
                let s = manager.sequence_mut(id).expect("just made");
                s.add_script(path, entry_kind, Frame::IDENTITY, None, cx);
                s.bind_mode = 0;
                s.looping = looping;
                s.letterbox = false;
                s.apply_spatial = true;
                s.restore_camera = false;
                s.priority = 0;
                s.sounds_use_fade = *flag != 0;
                s.play(cx);
                played.sequences.push((source, id));
            }
        }
        played.lists = lists;

        if Self::find_start_script(inputs.mirror).is_some() {
            return played;
        }

        // `FRoomShipPadTable::PlayLanding`: the player pad's landing
        // script on its ship (`FObjectShip::PlayLandingScript`).
        if inputs.landing_pending
            && let Ok(pad) = usize::try_from(self.pads.player_pad)
            && let Some(script) = room
                .ships
                .get(pad)
                .and_then(|s| s.landing_script.as_deref())
            && self.pads.pads.get(pad).is_some_and(|p| p.player)
        {
            cx.host.set_fade_immediate(1.0);
            let rate = (1.0 / f64::from(cx.host.fade_duration())) as f32;
            cx.host.set_fade_target(0.0, rate);
            let id = manager.create_sequence(Some(self.room), false);
            let s = manager.sequence_mut(id).expect("just made");
            s.add_script(script, kind::PLAIN, Frame::IDENTITY, None, cx);
            s.bind_mode = 0;
            s.letterbox = true;
            s.apply_spatial = true;
            s.restore_camera = true;
            s.priority = 1;
            // `FObjectShip::OnScriptStopped` with the ship.
            s.callback = Some(super::room_camera::CameraDone::LandingScriptStopped);
            s.props_to_room = true;
            s.play(cx);
            played.sequences.push((SceneSource::Landing, id));
            self.scene_flags[1] = true;
        }

        if inputs.player_ship
            && let Some(script) = room.goodscart_script.as_deref()
            && inputs
                .game
                .rtc_slider
                .is_enabled_id(room.goodscart_priority, cx.reports)
        {
            let id = manager.create_sequence(Some(self.room), false);
            let s = manager.sequence_mut(id).expect("just made");
            s.add_script(script, kind::PLAIN, Frame::IDENTITY, None, cx);
            s.props_to_room = true;
            s.bind_mode = 0;
            s.letterbox = true;
            s.apply_spatial = true;
            s.restore_camera = true;
            s.priority = 0;
            s.field_16 = true;
            s.play(cx);
            played.sequences.push((SceneSource::Goodscart, id));
            self.scene_flags[1] = true;
        }

        for (slot, character) in self.characters.iter().enumerate() {
            let Some(character) = character else {
                continue;
            };
            let Some(script) = character
                .placement
                .and_then(|p| self.placements.get(p))
                .and_then(|p| p.start_script.as_deref())
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let id = manager.create_sequence(Some(self.room), false);
            let s = manager.sequence_mut(id).expect("just made");
            s.add_script(script, kind::PLAIN, Frame::IDENTITY, None, cx);
            let own = self.character_objects.get(slot).cloned().flatten();
            s.characters.borrow_mut().mirror.push((own, Vec::new()));
            s.bind_mode = 1;
            s.letterbox = true;
            s.apply_spatial = true;
            s.restore_player = false;
            s.restore_camera = true;
            s.priority = 0;
            s.duck_ambient = false;
            s.duck_music = false;
            s.field_16 = true;
            s.play(cx);
            played.sequences.push((SceneSource::Start, id));
            self.scene_flags[1] = true;
        }
        played
    }

    /// `StartCharacterBehaviorScript(character, room, placement, key)`:
    /// the room's behaviour of that key played in a sequence of its
    /// scripts (each with its kind), letterboxed, named after the
    /// character's placement, with the behaviour's dialog, location, skip
    /// rule and RTC id, the ambience and music ducked; `+0x16` for a
    /// dealer's role; `callback` called at its stop (a clicked character's
    /// `OnBehaviorScriptStopped`; none for `RoomControlRunStartScript`).
    /// None when the room lists no such behaviour.
    pub fn start_behavior_script(
        &self,
        character_key: u32,
        behavior_key: u32,
        mirror: Option<&RoomMirror>,
        callback: Option<CameraDone>,
        manager: &mut ScriptManager,
        cx: &mut ScriptCx<'_>,
    ) -> Option<SequenceId> {
        let behavior = mirror?
            .script_behaviors
            .values()
            .find(|b| b.behavior_id.cast_unsigned() == behavior_key)?;
        let placement = self
            .characters
            .iter()
            .flatten()
            .find(|c| c.key == character_key)
            .and_then(|c| c.placement)
            .and_then(|p| self.placements.get(p));
        let placement_name = placement.and_then(|p| p.name.as_deref());
        let role = character_role(placement_name, cx.reports);
        let id = manager.create_sequence(Some(self.room), false);
        let s = manager.sequence_mut(id).expect("just made");
        for (file, entry_kind) in &behavior.words {
            let Some(file) = file.as_deref().filter(|f| !f.is_empty()) else {
                continue;
            };
            s.add_script(file, entry_kind.cast_signed(), Frame::IDENTITY, None, cx);
        }
        s.set_dialog(
            behavior.field_220.cast_signed(),
            behavior.field_224.cast_signed(),
            behavior.field_228.cast_signed(),
            &behavior.name,
            &behavior.description,
        );
        // `+0x14` set: this character alone, bound as the mirror's first;
        // clear: the listed characters by key under their names.
        {
            let mut characters = s.characters.borrow_mut();
            if behavior.flag_14 {
                let own = self.find_character(CharacterFind::Key(character_key), cx.reports);
                characters.mirror.push((own, Vec::new()));
            } else {
                for (key, name) in &behavior.ids {
                    let listed = self.find_character(CharacterFind::Key(*key), cx.reports);
                    let name = name.as_deref().map(c_str).unwrap_or_default().to_vec();
                    characters.mirror.push((listed, name));
                }
            }
        }
        s.bind_mode = if behavior.flag_14 { 1 } else { 2 };
        s.letterbox = true;
        s.apply_spatial = behavior.flag_08;
        s.set_name(placement_name);
        s.priority = 0;
        s.callback = callback;
        s.duck_ambient = true;
        s.duck_music = true;
        s.location = behavior.field_0c;
        s.field_15 = behavior.flag_0a;
        s.rtc_id = behavior.field_25c;
        s.field_16 = matches!(role, 2..=4);
        s.play(cx);
        Some(id)
    }

    /// `RoomControlPlayScenes`: the scenes started; then, unless a landing
    /// or start script played or the scenes had run, the start script
    /// found is run; the scenes have run.
    pub fn play_scenes(
        &mut self,
        room: &RoomData,
        inputs: &SceneInputs<'_>,
        manager: &mut ScriptManager,
        cx: &mut ScriptCx<'_>,
    ) -> PlayedScenes {
        let mut played = self.start_scenes(room, inputs, manager, cx);
        if self.scene_flags[1] || self.scene_flags[0] {
            return played;
        }
        played.start_script = Self::find_start_script(inputs.mirror);
        if let Some((character, behavior)) = played.start_script {
            // `RoomControlRunStartScript`: the behaviour's sequence; the
            // host sends the server's selection (`GFObjSelect`).
            if let Some(id) = self.start_behavior_script(
                character,
                behavior.cast_unsigned(),
                inputs.mirror,
                None,
                manager,
                cx,
            ) {
                played.sequences.push((SceneSource::Behavior, id));
            }
            self.scene_flags[3] = true;
        }
        self.scene_flags[0] = true;
        played
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::room_data::RoomScene;
    use crate::base::room_runtime::{RuntimeInputs, create};
    use crate::base::script_sequence::{NoHost, NoRooms};
    use game_sim::ai::script::ScriptBehavior;
    use game_sim::data::DataSource;
    use game_sim::protocol::base_props::{AmbientScriptProperties, CharacterProperties};
    use neuron_client::scene_script::ScriptModule;

    struct Nothing;

    impl DataSource for Nothing {
        fn read(&self, _: &[u8]) -> Option<Vec<u8>> {
            None
        }
    }

    #[test]
    fn the_lists_take_the_room_records_then_the_servers() {
        let game = GameData::default();
        let mut room = RoomData::default();
        for (kind, path) in [(2, "t.thn"), (1, "a.thn"), (4, "x.thn"), (3, "o.thn")] {
            room.scenes.push(RoomScene {
                kind,
                path: path.as_bytes().to_vec(),
                priority: 0,
            });
        }
        let mut mirror = RoomMirror::default();
        mirror.ambient_scripts.upsert(
            5,
            AmbientScriptProperties {
                key: 5,
                room_id: 70,
                script_id: 1,
                flag: false,
                name: Some(b"s.thn".to_vec()),
            },
        );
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
            &room,
            &inputs,
            None,
            &mut reports,
            &mut neuron_core::rng::CrtRand::default(),
        );
        let scene_inputs = SceneInputs {
            game: &game,
            mirror: Some(&mirror),
            landing_pending: false,
            player_ship: false,
        };
        let source = Nothing;
        let mut module = ScriptModule::new();
        let mut host = NoHost;
        let mut cx = ScriptCx {
            source: &source,
            module: &mut module,
            reports: &mut reports,
            host: &mut host,
            game: None,
            rooms: &NoRooms,
            engine: None,
            rand: None,
            light_archs: None,
            lods: None,
        };
        let mut manager = ScriptManager::default();
        let played = r.play_scenes(&room, &scene_inputs, &mut manager, &mut cx);
        assert_eq!(
            played.lists.ambient,
            [(b"a.thn".to_vec(), 1), (b"s.thn".to_vec(), 0)]
        );
        assert_eq!(played.lists.traffic, [(b"t.thn".to_vec(), 1)]);
        assert_eq!(played.lists.once, [(b"o.thn".to_vec(), 1)]);
        let sources: Vec<_> = played.sequences.iter().map(|(s, _)| *s).collect();
        assert_eq!(
            sources,
            [
                SceneSource::Ambient,
                SceneSource::Ambient,
                SceneSource::Traffic,
                SceneSource::Once
            ]
        );
        let ambient = manager.sequence(played.sequences[0].1).expect("listed");
        assert!(ambient.findable && ambient.looping && !ambient.letterbox);
        let traffic = manager.sequence(played.sequences[2].1).expect("listed");
        assert_eq!(traffic.entries[0].kind, kind::TRAFFIC);
        assert_eq!(r.scene_flags, [true, false, false, false]);
    }

    #[test]
    fn the_last_character_with_a_start_behaviour_is_found() {
        let mut mirror = RoomMirror::default();
        for (key, behavior) in [(1, 10), (2, u32::MAX), (3, 11), (4, 12)] {
            mirror.characters.upsert(
                key,
                CharacterProperties {
                    key,
                    behavior_id: behavior,
                    ..CharacterProperties::default()
                },
            );
        }
        for (id, start) in [(10, true), (11, true), (12, false)] {
            mirror.script_behaviors.upsert(
                id,
                ScriptBehavior {
                    behavior_id: id as i32,
                    flag_09: start,
                    ..ScriptBehavior::default()
                },
            );
        }
        assert_eq!(RoomRuntime::find_start_script(Some(&mirror)), Some((3, 11)));
        assert_eq!(RoomRuntime::find_start_script(None), None);
    }

    #[test]
    fn a_behaviour_plays_its_scripts_with_its_fields() {
        let game = GameData::default();
        let mut room = RoomData::default();
        room.characters.push(crate::base::room_data::CharPlacement {
            name: Some(b"zs/npc/trader/1/stand".to_vec()),
            frame: Frame::IDENTITY,
            char_type: 0,
            posture: 0,
            zone_script: true,
            start_script: None,
        });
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
            &room,
            &inputs,
            None,
            &mut reports,
            &mut neuron_core::rng::CrtRand::default(),
        );
        r.characters[0] = Some(crate::base::room_runtime::RoomCharacter {
            key: 4,
            placement: Some(0),
        });
        let mut mirror = RoomMirror::default();
        mirror.script_behaviors.upsert(
            12,
            ScriptBehavior {
                behavior_id: 12,
                field_0c: 99,
                field_25c: 5,
                flag_14: false,
                words: vec![
                    (Some(b"a.thn".to_vec()), 0),
                    (None, 0),
                    (Some(b"b.thn".to_vec()), 1),
                ],
                ..ScriptBehavior::default()
            },
        );
        let source = Nothing;
        let mut module = ScriptModule::new();
        let mut host = NoHost;
        let mut cx = ScriptCx {
            source: &source,
            module: &mut module,
            reports: &mut reports,
            host: &mut host,
            game: None,
            rooms: &NoRooms,
            engine: None,
            rand: None,
            light_archs: None,
            lods: None,
        };
        let mut manager = ScriptManager::default();
        assert!(
            r.start_behavior_script(4, 13, Some(&mirror), None, &mut manager, &mut cx)
                .is_none()
        );
        let stopped = CameraDone::CharacterBehaviorStopped { role: 2 };
        let id = r
            .start_behavior_script(4, 12, Some(&mirror), Some(stopped), &mut manager, &mut cx)
            .expect("the behaviour plays");
        let s = manager.sequence(id).expect("listed");
        let kinds: Vec<i32> = s.entries.iter().map(|e| e.kind).collect();
        assert_eq!(kinds, [0, 1]);
        assert_eq!((s.bind_mode, s.location, s.rtc_id), (2, 99, 5));
        assert!(s.letterbox && s.duck_ambient && s.duck_music && s.field_16);
        assert_eq!(s.name.as_deref(), Some(&b"zs/npc/trader/1/stand"[..]));
        assert_eq!(s.callback, Some(stopped), "the click's stop callback");
    }
}
