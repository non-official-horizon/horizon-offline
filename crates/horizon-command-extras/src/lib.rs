//! The fork's commands, added to the runtime tree and advertised to clients.
use horizon_command::{
    Arg, ArgType, Context, Dispatcher, Suggests,
    args::GameMode,
    vanilla::{self, GAMEMASTERS, PLAYERS},
};
use serde_json::{Map, Value, json};
use std::sync::{Mutex, OnceLock};

pub const GM: &str = "gm";
pub const COORDS: &str = "coords";
pub const PLAYER: &str = "player";
const SHARE: &str = "share";
const MODE: &str = "mode";
const NUMERIC_MODES: [(&str, GameMode); 4] = [
    ("0", GameMode::Survival),
    ("1", GameMode::Creative),
    ("2", GameMode::Adventure),
    ("3", GameMode::Spectator),
];

pub fn game_dispatcher() -> &'static Dispatcher {
    game_dispatcher_with_features(&[])
}

pub fn game_dispatcher_with_features(features: &[String]) -> &'static Dispatcher {
    // Vanilla already caches the combinations of server kind, options and
    // world features. Extend each distinct tree only once.
    type TreePair = (&'static Dispatcher, &'static Dispatcher);
    static TREES: Mutex<Vec<TreePair>> = Mutex::new(Vec::new());
    let base = vanilla::game_dispatcher_with_features(features);
    let mut trees = TREES.lock().unwrap();
    if let Some((_, tree)) = trees
        .iter()
        .copied()
        .find(|(key, _)| std::ptr::eq(*key, base))
    {
        return tree;
    }
    let mut tree = base.clone();
    register(&mut tree);
    let tree: &'static Dispatcher = Box::leak(Box::new(tree));
    trees.push((base, tree));
    tree
}

fn register(tree: &mut Dispatcher) {
    let gm = tree.literal(0, GM);
    tree.requires(gm, GAMEMASTERS);
    let named = tree.argument(gm, MODE, ArgType::GameMode);
    let numeric = NUMERIC_MODES.map(|(number, _)| tree.literal(gm, number));
    for mode in std::iter::once(named).chain(numeric) {
        tree.executes(mode, GM);
        let player = tree.argument(mode, PLAYER, PLAYERS);
        tree.executes(player, GM);
    }

    let coords = tree.literal(0, COORDS);
    tree.executes(coords, COORDS);
    let share = tree.literal(coords, SHARE);
    tree.executes(share, COORDS);
    let player = tree.argument(share, PLAYER, ArgType::Str);
    tree.suggests(player, Suggests::OnlinePlayers);
    tree.executes(player, COORDS);
}

#[derive(Debug, PartialEq, Eq)]
pub enum Coords<'a> {
    Show,
    Broadcast,
    Private(&'a str),
}

pub fn coords(context: &Context) -> Coords<'_> {
    match context.get(PLAYER) {
        Some(Arg::Str(name)) => Coords::Private(name),
        _ if context.has(SHARE) => Coords::Broadcast,
        _ => Coords::Show,
    }
}

pub fn game_mode(context: &Context) -> Option<GameMode> {
    if let Some(Arg::GameMode(mode)) = context.get(MODE) {
        return Some(*mode);
    }
    NUMERIC_MODES
        .iter()
        .find_map(|(number, mode)| context.has(number).then_some(*mode))
}

/// The extras in the command report format used by the server's packet builder.
pub fn command_tree() -> &'static Value {
    static TREE: OnceLock<Value> = OnceLock::new();
    TREE.get_or_init(|| {
        let player = json!({
            "type": "argument",
            "parser": "minecraft:entity",
            "properties": {"amount": "multiple", "type": "players"},
            "executable": true,
        });
        let numeric = json!({
            "type": "literal", "executable": true, "children": { (PLAYER): player }
        });
        let mut modes: Map<String, Value> = NUMERIC_MODES
            .iter()
            .map(|(number, _)| ((*number).to_owned(), numeric.clone()))
            .collect();
        modes.insert(
            MODE.into(),
            json!({
                "type": "argument", "parser": "minecraft:gamemode",
                "executable": true, "children": { (PLAYER): player }
            }),
        );
        json!({"type": "root", "children": {
            (GM): {
                "type": "literal",
                "permissions": {"type": "require", "permission": {"level": "gamemasters"}},
                "children": modes,
            },
            (COORDS): {
                "type": "literal", "executable": true, "children": {
                    (SHARE): {
                        "type": "literal", "executable": true, "children": {
                            (PLAYER): {
                                "type": "argument", "parser": "brigadier:string",
                                "properties": {"type": "phrase"},
                                "suggestions": "minecraft:ask_server", "executable": true,
                            }
                        }
                    }
                }
            }
        }})
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_command::Registries;

    #[test]
    fn coords_modes_and_recipient_suggestions_need_no_permissions() {
        let tree = game_dispatcher();
        let registries = Registries {
            players: vec!["Alex".into(), "Steve".into(), "Sam!".into()],
            ..Default::default()
        };
        for (input, expected) in [
            ("coords", Coords::Show),
            ("coords share", Coords::Broadcast),
            ("coords share Alex", Coords::Private("Alex")),
            (r#"coords share "Sam!""#, Coords::Private("Sam!")),
        ] {
            let parsed = tree.parse(input, &registries);
            let (context, command) = parsed.executable().unwrap();
            assert_eq!(command, COORDS);
            assert_eq!(coords(context), expected);
        }
        for input in ["coords Alex", "coords share @a", "coords share Alex Steve"] {
            assert!(tree.parse(input, &registries).executable().is_err());
        }
        for (input, expected) in [
            ("coords share Al", "Alex"),
            ("coords share Sa", r#""Sam!""#),
        ] {
            let parse = tree.parse(input, &registries);
            let (_, suggestions) = tree.suggestions(&parse, input.len(), &registries);
            assert_eq!(suggestions.len(), 1);
            assert_eq!(suggestions[0].text, expected);
        }
    }

    #[test]
    fn gm_resolves_names_and_numbers_with_vanilla_permissions() {
        let tree = game_dispatcher();
        let mut registries = Registries {
            permission: GAMEMASTERS,
            ..Default::default()
        };
        for (number, name, expected) in [
            ("0", "survival", GameMode::Survival),
            ("1", "creative", GameMode::Creative),
            ("2", "adventure", GameMode::Adventure),
            ("3", "spectator", GameMode::Spectator),
        ] {
            for token in [number, name] {
                let input = format!("execute run gm {token} Alex");
                let parsed = tree.parse(&input, &registries);
                let (context, command) = parsed.executable().unwrap();
                assert_eq!(command, GM);
                assert_eq!(game_mode(context), Some(expected));
                assert!(context.get(PLAYER).is_some());
            }
        }
        for invalid in ["gm", "gm 4", "gm -1", "gamemode 1"] {
            assert!(tree.parse(invalid, &registries).executable().is_err());
        }
        let parsed = tree.parse("gm 1", &registries);
        let (context, _) = parsed.executable().unwrap();
        assert!(context.get(PLAYER).is_none());

        registries.permission = GAMEMASTERS - 1;
        assert!(tree.parse("gm 1", &registries).executable().is_err());
    }
}
