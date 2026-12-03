/// Mob types loaded from a scratch root whose `entity-types.json` has a
/// zombie, a villager, and the rows a content root writes for a mod's types
/// (`mod_content`): `ruby:ghoul` (a zombie with 40 health), `ruby:settler` (a
/// villager as it is) and `ruby:bolt` (a thrown snowball, not a mob).
#[cfg(test)]
pub(super) fn living_mod_types()
-> std::collections::HashMap<String, std::sync::Arc<horizon_client::mobs::MobType>> {
    let zombie =
        r#""width":0.6,"height":1.95,"eye_height":1.74,"category":"monster","fire_immune":false"#;
    let villager =
        r#""width":0.6,"height":1.95,"eye_height":1.62,"category":"misc","fire_immune":false"#;
    let trader =
        r#""width":0.6,"height":1.95,"eye_height":1.62,"category":"creature","fire_immune":false"#;
    let table = format!(
        r#"{{"minecraft:zombie":{{{zombie},"attributes":{{"minecraft:max_health":20.0,"minecraft:movement_speed":0.23000000417232513}}}},
        "minecraft:villager":{{{villager},"attributes":{{"minecraft:max_health":20.0,"minecraft:movement_speed":0.5}}}},
        "minecraft:wandering_trader":{{{trader},"attributes":{{"minecraft:max_health":20.0,"minecraft:movement_speed":0.7}}}},
        "minecraft:snowball":{{"width":0.25,"height":0.25,"eye_height":0.0,"category":"misc","fire_immune":false}},
        "ruby:ghoul":{{{zombie},"attributes":{{"minecraft:max_health":40.0,"minecraft:movement_speed":0.23000000417232513}},"template":"minecraft:zombie"}},
        "ruby:settler":{{{villager},"attributes":{{"minecraft:max_health":20.0,"minecraft:movement_speed":0.5}},"template":"minecraft:villager"}},
        "ruby:merchant":{{{trader},"attributes":{{"minecraft:max_health":20.0,"minecraft:movement_speed":0.7}},"template":"minecraft:wandering_trader"}},
        "ruby:bolt":{{"width":0.25,"height":0.25,"eye_height":0.0,"category":"misc","fire_immune":false,"template":"minecraft:snowball"}}}}"#
    );
    // A folder per call: tests run in parallel in one process, and each removes its own.
    static CALLS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "horizon-living-mod-types-{}-{call}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("entity-types.json"), table).unwrap();
    let types = horizon_client::mobs::MobTypes::load_for_server(&root).unwrap();
    let _ = std::fs::remove_dir_all(&root);
    types
        .types
        .into_iter()
        .map(|(id, t)| (id, std::sync::Arc::new(t)))
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn sound_mod_dispatch_changes_real_channels_and_cancellation_short_circuits() {
        use crate::mod_api::{Flow, Hooks, SoundPlayEvent};
        use horizon_client::sound_engine::{
            Attenuation, PlayResult, SoundEngine, SoundInstance, test_backend,
        };
        use horizon_client::sound_events::SoundRegistry;
        use horizon_core::random::LegacyRandom;
        struct First;
        impl Hooks for First {
            fn sound_play(&self, event: &mut SoundPlayEvent<'_>) -> Flow {
                assert_eq!(event.sound.identifier, "test:beep");
                event.volume *= 0.5;
                Flow::Continue
            }
        }
        struct Second;
        impl Hooks for Second {
            fn sound_play(&self, event: &mut SoundPlayEvent<'_>) -> Flow {
                assert_eq!(event.volume, 0.4);
                event.pitch = 2.0;
                Flow::Continue
            }
        }
        struct Cancel;
        impl Hooks for Cancel {
            fn sound_play(&self, _: &mut SoundPlayEvent<'_>) -> Flow {
                Flow::Cancel
            }
        }
        struct Never;
        impl Hooks for Never {
            fn sound_play(&self, _: &mut SoundPlayEvent<'_>) -> Flow {
                panic!("dispatch after cancellation")
            }
        }
        static MODS: std::sync::LazyLock<Vec<Box<dyn Hooks>>> =
            std::sync::LazyLock::new(|| vec![Box::new(First), Box::new(Second)]);
        static CANCEL: std::sync::LazyLock<Vec<Box<dyn Hooks>>> =
            std::sync::LazyLock::new(|| vec![Box::new(Cancel), Box::new(Never)]);
        let mut registry = SoundRegistry::default();
        registry.add_file("test", br#"{"beep":{"sounds":["beep"]}}"#, &|_, _| true);
        let mut engine = SoundEngine::new(registry);
        engine.listening = true;
        let mut backend = test_backend::Null::default();
        let instance = || {
            SoundInstance::new(
                "test:beep",
                4,
                0.8,
                1.0,
                LegacyRandom::new(1),
                false,
                0,
                Attenuation::None,
                [0.0; 3],
                true,
            )
        };
        engine.set_test_playback_hook(|sound, volume, pitch, cancel| {
            crate::mod_api::dispatch_sound_play(&MODS, sound, volume, pitch, cancel)
        });
        let (id, result) = engine.play_new(instance(), false, &mut backend);
        assert_eq!(result, PlayResult::Started);
        let channel = engine.channel(id).unwrap();
        assert_eq!(backend.volume[&channel], 0.4);
        assert_eq!(backend.pitch[&channel], 2.0);
        let notifications = engine.notifications.len();
        engine.set_test_playback_hook(|sound, volume, pitch, cancel| {
            crate::mod_api::dispatch_sound_play(&CANCEL, sound, volume, pitch, cancel)
        });
        let (_, result) = engine.play_new(instance(), false, &mut backend);
        assert_eq!(result, PlayResult::NotStarted);
        assert_eq!(backend.volume.len(), 1);
        assert_eq!(engine.notifications.len(), notifications);
    }
    use super::*;

    /// A content mod's living type is a mob of its template's species under
    /// its own id, with its own attributes: it saves its id with every field
    /// its template's class saves, loads back as itself, and rolls its own
    /// loot table. A thrown type stays a projectile.
    #[test]
    fn a_mod_living_type_is_its_templates_mob_with_its_own_attributes() {
        use horizon_client::mobs::{Mob, Species, drops::death_loot_table};
        use horizon_core::geometry::Vec3;
        let types = living_mod_types();
        let (zombie, ghoul) = (&types["minecraft:zombie"], &types["ruby:ghoul"]);
        assert_eq!(ghoul.species, Species::Zombie);
        assert_eq!(ghoul.class_id(), "minecraft:zombie");
        assert_eq!(types["ruby:settler"].species, Species::Villager);
        assert!(!types.contains_key("ruby:bolt"), "a thrown type is no mob");
        assert_eq!((zombie.max_health, ghoul.max_health), (20.0, 40.0));
        assert_eq!(ghoul.speed.to_bits(), zombie.speed.to_bits());
        assert_eq!(
            (ghoul.sounds, ghoul.texture.as_str()),
            (zombie.sounds, zombie.texture.as_str())
        );

        let at = Vec3::new(0.5, 64.0, 0.5);
        let (zombie, ghoul) = (
            Mob::new(1, zombie.clone(), at, 0.0),
            Mob::new(2, ghoul.clone(), at, 0.0),
        );
        assert_eq!(ghoul.health, 40.0);
        let saved =
            |m: &Mob| horizon_client::entity_nbt::mob_to_nbt(m, [0, 0, 0, 2], None, None, |_| None);
        let keys = |tag: &horizon_world::nbt::Tag| -> Vec<String> {
            let horizon_world::nbt::Tag::Compound(map) = tag else {
                panic!("a mob saves a compound");
            };
            map.keys().map(|k| k.to_string_lossy()).collect()
        };
        let (zombie_tag, ghoul_tag) = (saved(&zombie), saved(&ghoul));
        let Some(horizon_world::nbt::Tag::String(id)) = ghoul_tag.get("id") else {
            panic!("a saved mob has its id");
        };
        assert_eq!(id.to_string_lossy(), "ruby:ghoul");
        assert_eq!(
            keys(&ghoul_tag),
            keys(&zombie_tag),
            "it saves what a zombie saves"
        );
        for key in ["IsBaby", "CanBreakDoors", "DrownedConversionTime"] {
            assert!(keys(&ghoul_tag).iter().any(|k| k == key), "{key}");
        }
        let loaded = horizon_client::entity_nbt::mob_from_nbt(&ghoul_tag, &types, 3, None)
            .expect("it loads back");
        assert_eq!(
            (loaded.kind.id.as_str(), loaded.health),
            ("ruby:ghoul", 40.0)
        );
        assert_eq!(
            death_loot_table(&ghoul, true).as_deref(),
            Some("ruby:entities/ghoul")
        );
        assert_eq!(
            death_loot_table(&zombie, true).as_deref(),
            Some("minecraft:entities/zombie")
        );
    }

    /// A content mod's type from the wandering trader, the neutral template
    /// whose behaviour is all goals: a trader under its own id, with a
    /// trader's goals, that saves what a trader saves and loads back.
    #[test]
    fn a_mod_trader_type_is_a_wandering_trader_under_its_own_id() {
        use horizon_client::mobs::{Mob, Species};
        use horizon_world::nbt::Tag;
        let types = living_mod_types();
        let merchant = &types["ruby:merchant"];
        assert_eq!(merchant.species, Species::WanderingTrader);
        assert_eq!(merchant.class_id(), "minecraft:wandering_trader");
        let at = horizon_core::geometry::Vec3::new(0.5, 64.0, 0.5);
        let trader = Mob::new(1, types["minecraft:wandering_trader"].clone(), at, 0.0);
        let merchant = Mob::new(2, merchant.clone(), at, 0.0);
        assert!(merchant.ai.goals.has("Float") && trader.ai.goals.has("Float"));
        let saved =
            |m: &Mob| horizon_client::entity_nbt::mob_to_nbt(m, [0, 0, 0, 2], None, None, |_| None);
        let keys = |tag: &Tag| -> Vec<String> {
            let Tag::Compound(map) = tag else {
                panic!("a mob saves a compound");
            };
            map.keys().map(|k| k.to_string_lossy()).collect()
        };
        let tag = saved(&merchant);
        assert_eq!(
            keys(&tag),
            keys(&saved(&trader)),
            "it saves what a trader saves"
        );
        let loaded =
            horizon_client::entity_nbt::mob_from_nbt(&tag, &types, 3, None).expect("it loads back");
        assert_eq!(
            (loaded.kind.id.as_str(), loaded.species()),
            ("ruby:merchant", Species::WanderingTrader)
        );
    }

    #[test]
    fn a_mods_register_goals_replaces_its_types_goals() {
        use horizon_client::mobs::{
            Mob,
            goals::{self, Cx, Goal},
        };
        use horizon_client::mod_api::{Hooks, RegisterGoalsEvent, dispatch_register_goals};
        use horizon_client::native_client_hooks::{NativeClientHooks, install};
        use horizon_core::geometry::Vec3;
        // docs/native-mods.md's example.
        #[derive(Clone, Debug)]
        struct ToPost {
            post: [f64; 3],
        }
        impl Goal for ToPost {
            fn flags(&self) -> u8 {
                goals::MOVE
            }
            fn can_use(&mut self, m: &mut Mob, _: &mut Cx) -> bool {
                let [x, y, z] = self.post;
                let (dx, dy, dz) = (m.position.x - x, m.position.y - y, m.position.z - z);
                dx * dx + dy * dy + dz * dz > 16.0
            }
            fn can_continue(&mut self, m: &mut Mob, _: &mut Cx) -> bool {
                !m.ai.nav.is_done()
            }
            fn start(&mut self, m: &mut Mob, cx: &mut Cx) {
                m.nav_move_to(cx.w, self.post, 1.0);
            }
            fn box_clone(&self) -> Box<dyn Goal> {
                Box::new(self.clone())
            }
        }
        struct Guards;
        impl Hooks for Guards {
            fn register_goals(&self, event: &mut RegisterGoalsEvent<'_>) {
                if event.mob.kind.id == "ruby:guard" {
                    let ai = &mut event.mob.ai;
                    ai.goals.clear();
                    ai.targets.clear();
                    ai.goals.add(0, goals::Float);
                    ai.goals.add(
                        1,
                        ToPost {
                            post: [0.5, 64.0, 0.5],
                        },
                    );
                }
            }
        }
        static MODS: std::sync::LazyLock<Vec<Box<dyn Hooks>>> =
            std::sync::LazyLock::new(|| vec![Box::new(Guards)]);
        let installed = install(NativeClientHooks {
            menu_slot_rules: |_, _, _, _, _| {},
            sound_play: |_, _, _, _| {},
            living_heal: |_, _, _| {},
            player_chat: |_, _, _, _, _| {},
            living_breathe: |_, _, _, _, _| {},
            living_drown: |_, _, _, _, _, _| {},
            living_fall: |_, _, _, _, _| {},
            living_jump: |_, _| {},
            register_goals: |mob| dispatch_register_goals(&MODS, mob),
            player_pre_login: |_, _, _, _| {},
            player_profile: |_, _, _| {},
            ingredient: |_, _, _| {},
            ingredient_test: |_, _, _, _| {},
            log_line: |_, _, _, _| {},
            handshake: |_, _, _, _, _| {},
        });
        assert!(installed.is_ok());

        let types = living_mod_types();
        let mut guard = (*types["ruby:ghoul"]).clone();
        guard.id = "ruby:guard".into();
        let at = Vec3::new(0.5, 64.0, 0.5);
        let guard = Mob::new(1, std::sync::Arc::new(guard), at, 0.0);
        let ghoul = Mob::new(2, types["ruby:ghoul"].clone(), at, 0.0);
        assert!(guard.ai.goals.has("Float") && guard.ai.goals.has("ToPost"));
        assert!(!guard.ai.goals.has("RandomLookAround"));
        assert!(!guard.ai.targets.has("NearestTarget"));
        assert!(guard.ai.nav.can_float);
        assert!(ghoul.ai.goals.has("RandomLookAround") && !ghoul.ai.goals.has("ToPost"));
        assert!(ghoul.ai.targets.has("NearestTarget"));
        assert!(!ghoul.ai.nav.can_float, "a zombie has no FloatGoal");
    }
}
