//! Local command completion profiles, shared by the client and its settings editor.

use crate::{ArgType, Dispatcher, NodeKind, Reader};
use horizon_protocol::servers::parse_address;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    net::{Ipv4Addr, Ipv6Addr},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const MAX_BYTES: u64 = 256 * 1024;
const MAX_ENTRIES: usize = 4096;
const MAX_PATH: usize = 64;
static TEMP_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Endpoint {
    host: String,
    port: u16,
}

impl Endpoint {
    pub fn parse(address: &str) -> Option<Self> {
        Self::parse_with_default(address, 25565)
    }

    fn parse_with_default(address: &str, default: u16) -> Option<Self> {
        let address = address.trim();
        let (host, mut port) = parse_address(address)?;
        let has_port = if address.starts_with('[') {
            address.rsplit_once(']')?.1.starts_with(':')
        } else {
            address.bytes().filter(|&b| b == b':').count() == 1
        };
        if has_port && address.ends_with(':') && !host.contains(':') {
            return None;
        }
        if !has_port {
            port = default;
        }
        if port == 0
            || host
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || "/\\%".contains(c))
        {
            return None;
        }
        let host = if let Ok(ip) = host.parse::<Ipv6Addr>() {
            ip.to_string()
        } else if let Ok(ip) = host.parse::<Ipv4Addr>() {
            ip.to_string()
        } else {
            let ascii = idna::domain_to_ascii_strict(&host).ok()?;
            let ascii = ascii.strip_suffix('.').unwrap_or(&ascii);
            if ascii.is_empty() || ascii.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
                return None;
            }
            // Windows treats these basenames as device names even with an extension.
            let first = ascii.split('.').next()?.to_ascii_lowercase();
            if matches!(first.as_str(), "con" | "prn" | "aux" | "nul")
                || ["com", "lpt"].iter().any(|prefix| {
                    first
                        .strip_prefix(prefix)
                        .is_some_and(|n| n.len() == 1 && matches!(n.as_bytes()[0], b'1'..=b'9'))
                })
            {
                return None;
            }
            ascii.to_ascii_lowercase()
        };
        Some(Self { host, port })
    }

    pub fn filename(&self) -> String {
        let stem = self.host.parse::<Ipv6Addr>().map_or_else(
            |_| self.host.clone(),
            |ip| format!("~ipv6-{:032x}", u128::from(ip)),
        );
        format!("{stem}.{}.json", self.port)
    }

    fn from_filename(name: &str) -> Option<Self> {
        let (stem, port) = name.strip_suffix(".json")?.rsplit_once('.')?;
        let address = if let Some(hex) = stem.strip_prefix("~ipv6-") {
            format!(
                "[{}]:{port}",
                Ipv6Addr::from(u128::from_str_radix(hex, 16).ok()?)
            )
        } else {
            format!("{stem}:{port}")
        };
        let endpoint = Self::parse(&address)?;
        (endpoint.filename() == name).then_some(endpoint)
    }
}

impl fmt::Display for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.host.contains(':') {
            write!(f, "[{}]:{}", self.host, self.port)
        } else {
            write!(f, "{}:{}", self.host, self.port)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alias: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub add: Vec<AddedCommand>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hide: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suggestions: Vec<Rule>,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            version: 1,
            alias: Vec::new(),
            add: Vec::new(),
            hide: Vec::new(),
            suggestions: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddedCommand {
    pub command: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arguments: Vec<AddedArgument>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArgumentType {
    #[default]
    Word,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddedArgument {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: ArgumentType,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suggestions: Vec<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub online_players: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Append,
    Replace,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub path: String,
    pub mode: Mode,
    pub values: Vec<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub online_players: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Clone, Debug)]
pub(crate) struct SuggestionPolicy {
    pub mode: Mode,
    pub values: Vec<String>,
    pub online_players: bool,
}

pub fn valid_literal(value: &str) -> bool {
    !value.is_empty() && value.chars().all(|c| word_character(c) || c == ':')
}

pub fn valid_word(value: &str) -> bool {
    !value.is_empty() && value.chars().all(word_character)
}

pub(crate) fn word_character(c: char) -> bool {
    Reader::is_allowed_in_unquoted(c)
        || (!c.is_ascii() && !c.is_whitespace() && !c.is_control() && c != '§')
}

pub fn valid_value(value: &str) -> bool {
    !value.trim().is_empty() && !value.chars().any(|c| c.is_control() || c == '§')
}

fn path_parts(path: &str) -> Option<Vec<(&str, bool)>> {
    let mut parts = Vec::new();
    for part in path.strip_prefix('/')?.split(' ') {
        let arg = part.strip_prefix('<').and_then(|p| p.strip_suffix('>'));
        let name = arg.unwrap_or(part);
        if !valid_literal(name) || parts.len() >= MAX_PATH {
            return None;
        }
        parts.push((name, arg.is_some()));
    }
    (!parts.first()?.1 && parts.last()?.1).then_some(parts)
}

pub fn valid_rule_path(path: &str) -> bool {
    path_parts(path).is_some()
}

fn invalid(cause: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, cause.into())
}

impl Profile {
    pub fn alias_endpoint(endpoint: &Endpoint, alias: &str) -> Option<Endpoint> {
        Endpoint::parse_with_default(alias, endpoint.port)
    }

    pub fn aliases(&self, endpoint: &Endpoint) -> impl Iterator<Item = Endpoint> + '_ {
        let port = endpoint.port;
        self.alias
            .iter()
            .filter_map(move |a| Endpoint::parse_with_default(a, port))
    }

    pub fn validate(&self, endpoint: &Endpoint) -> io::Result<()> {
        if self.version != 1 {
            return Err(invalid(format!("unsupported version {}", self.version)));
        }
        let entries = self.alias.len()
            + self.add.len()
            + self.hide.len()
            + self.suggestions.len()
            + self
                .add
                .iter()
                .flat_map(|c| &c.arguments)
                .map(|a| 1 + a.suggestions.len())
                .sum::<usize>()
            + self
                .suggestions
                .iter()
                .map(|r| r.values.len())
                .sum::<usize>();
        if entries > MAX_ENTRIES {
            return Err(invalid("too many entries"));
        }
        if self.aliases(endpoint).count() != self.alias.len() {
            return Err(invalid("invalid alias address"));
        }
        for command in &self.add {
            if !valid_literal(&command.command) || command.arguments.len() >= MAX_PATH {
                return Err(invalid(format!(
                    "invalid added command: {}",
                    command.command
                )));
            }
            for arg in &command.arguments {
                if !valid_literal(&arg.name) || !arg.suggestions.iter().all(|v| valid_word(v)) {
                    return Err(invalid(format!(
                        "invalid word argument: {} <{}>",
                        command.command, arg.name
                    )));
                }
            }
        }
        if self
            .hide
            .iter()
            .any(|h| !h.strip_prefix('/').is_some_and(valid_literal))
        {
            return Err(invalid("invalid hidden command"));
        }
        let mut paths = HashSet::new();
        for rule in &self.suggestions {
            if !valid_rule_path(&rule.path) || !rule.values.iter().all(|v| valid_value(v)) {
                return Err(invalid(format!("invalid suggestion rule: {}", rule.path)));
            }
            if !paths.insert(&rule.path) {
                return Err(invalid(format!("duplicate suggestion rule: {}", rule.path)));
            }
        }
        Ok(())
    }

    /// Build a presentation-only tree. The original tree still governs signing and execution.
    pub fn compile(&self, mut tree: Dispatcher) -> Dispatcher {
        tree.custom.enabled = true;
        tree.custom.hidden = self
            .hide
            .iter()
            .filter_map(|h| h.strip_prefix('/').map(str::to_owned))
            .collect();
        for command in &self.add {
            if let Some(existing) = tree.find(&command.command) {
                if tree.custom.local_roots.contains(&existing) {
                    continue;
                }
                if command.arguments.is_empty()
                    && matches!(tree.nodes[existing].kind, NodeKind::Literal(_))
                {
                    tree.custom.local_roots.insert(existing);
                    continue;
                }
                // The profile supplies its own argument grammar. Leave the original
                // node intact for other server branches that may redirect to it.
                tree.nodes[0].children.retain(|&child| child != existing);
            }
            let mut parent = tree.literal(0, &command.command);
            tree.custom.local_roots.insert(parent);
            for arg in &command.arguments {
                let child = tree.argument(parent, &arg.name, ArgType::ProfileWord);
                tree.custom.rules.insert(
                    (parent, child),
                    SuggestionPolicy {
                        mode: Mode::Replace,
                        values: arg.suggestions.clone(),
                        online_players: arg.online_players,
                    },
                );
                parent = child;
            }
        }
        for rule in &self.suggestions {
            let Some(edge) = rule_edge(&tree, &rule.path) else {
                continue;
            };
            if let Some(policy) = tree.custom.rules.get_mut(&edge) {
                if rule.mode == Mode::Append {
                    policy.values.extend(rule.values.iter().cloned());
                    policy.online_players |= rule.online_players;
                } else {
                    policy.values.clone_from(&rule.values);
                    policy.online_players = rule.online_players;
                }
            } else {
                tree.custom.rules.insert(
                    edge,
                    SuggestionPolicy {
                        mode: rule.mode,
                        values: rule.values.clone(),
                        online_players: rule.online_players,
                    },
                );
            }
        }
        tree
    }

    /// Check the edited rules against the same tree the chat will use.
    pub fn missing_paths(&self, server: &Dispatcher) -> Vec<String> {
        let effective = self.compile(server.clone());
        self.suggestions
            .iter()
            .filter(|rule| rule_edge(&effective, &rule.path).is_none())
            .map(|rule| rule.path.clone())
            .collect()
    }
}

fn rule_edge(tree: &Dispatcher, path: &str) -> Option<(usize, usize)> {
    let mut edge = (0, 0);
    for (name, argument) in path_parts(path)? {
        let parent = edge.1;
        if tree.nodes[parent].redirect.is_some() {
            return None;
        }
        let child =
            tree.nodes[parent]
                .children
                .iter()
                .copied()
                .find(|&c| match &tree.nodes[c].kind {
                    NodeKind::Literal(literal) => !argument && literal == name,
                    NodeKind::Argument { name: actual, .. } => argument && actual == name,
                    NodeKind::Root => false,
                })?;
        edge = (parent, child);
    }
    Some(edge)
}

#[derive(Debug)]
pub struct LoadedProfile {
    pub endpoint: Endpoint,
    pub profile: Profile,
    bytes: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Store(PathBuf);

impl Store {
    pub fn new(game_dir: &Path) -> Self {
        Self(game_dir.join("custom-commands"))
    }

    pub fn endpoints(&self) -> impl Iterator<Item = Endpoint> {
        self.directory(false)
            .ok()
            .filter(|&exists| exists)
            .and_then(|_| fs::read_dir(&self.0).ok())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                if !entry.file_type().ok()?.is_file() {
                    return None;
                }
                Endpoint::from_filename(entry.file_name().to_str()?)
            })
    }

    fn directory(&self, create: bool) -> io::Result<bool> {
        match self.0.symlink_metadata() {
            Ok(meta) if meta.is_dir() => Ok(true),
            Ok(_) => Err(invalid("custom-commands is not a regular directory")),
            Err(error) if error.kind() == io::ErrorKind::NotFound && create => {
                match fs::create_dir(&self.0) {
                    Ok(()) => Ok(true),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                        self.directory(false)
                    }
                    Err(error) => Err(error),
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn lock(&self) -> io::Result<File> {
        self.directory(true)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.0.join(".profiles.lock"))?;
        file.lock()?;
        Ok(file)
    }

    fn read(&self, endpoint: &Endpoint) -> io::Result<Option<LoadedProfile>> {
        let path = self.0.join(endpoint.filename());
        let meta = match path.symlink_metadata() {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        if !meta.is_file() || meta.len() > MAX_BYTES {
            return Err(invalid(
                "not a regular profile file or it exceeds the size limit",
            ));
        }
        let mut bytes = Vec::new();
        File::open(path)?
            .take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(invalid("profile exceeds the size limit"));
        }
        let profile: Profile =
            serde_json::from_slice(&bytes).map_err(|e| invalid(e.to_string()))?;
        profile.validate(endpoint)?;
        Ok(Some(LoadedProfile {
            endpoint: endpoint.clone(),
            profile,
            bytes,
        }))
    }

    /// Exact files take precedence, including unreadable exact files.
    pub fn resolve(
        &self,
        endpoint: &Endpoint,
        mut report: impl FnMut(&Endpoint, &io::Error),
    ) -> io::Result<Option<LoadedProfile>> {
        if !self.directory(false)? {
            return Ok(None);
        }
        if let Some(exact) = self
            .read(endpoint)
            .map_err(|e| invalid(format!("{}: {e}", endpoint.filename())))?
        {
            return Ok(Some(exact));
        }
        let mut result: Option<LoadedProfile> = None;
        for candidate in self.endpoints().filter(|c| c != endpoint) {
            match self.read(&candidate) {
                Ok(Some(found)) if found.profile.aliases(&candidate).any(|a| &a == endpoint) => {
                    if let Some(previous) = &result {
                        return Err(invalid(format!(
                            "conflicting aliases for {endpoint}: {} and {}",
                            previous.endpoint.filename(),
                            candidate.filename()
                        )));
                    }
                    result = Some(found);
                }
                Ok(_) => {}
                Err(error) => report(&candidate, &error),
            }
        }
        Ok(result)
    }

    fn verify_snapshot(
        &self,
        endpoint: &Endpoint,
        original: Option<&LoadedProfile>,
    ) -> io::Result<()> {
        let current = self.read(endpoint)?;
        if original.is_some_and(|original| &original.endpoint != endpoint)
            || current.as_ref().map(|p| &p.bytes) != original.map(|p| &p.bytes)
        {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "profile changed on disk",
            ));
        }
        Ok(())
    }

    fn verify_aliases(&self, endpoint: &Endpoint, profile: &Profile) -> io::Result<()> {
        let mut claims: HashSet<_> = profile.aliases(endpoint).collect();
        claims.remove(endpoint);
        if claims.is_empty() {
            return Ok(());
        }
        let others: Vec<_> = self.endpoints().filter(|other| other != endpoint).collect();
        for other in &others {
            // An exact file always wins, even when it is invalid.
            claims.remove(other);
        }
        for other in others {
            if let Ok(Some(found)) = self.read(&other)
                && let Some(conflict) = found
                    .profile
                    .aliases(&other)
                    .find(|alias| claims.contains(alias))
            {
                return Err(invalid(format!(
                    "alias {conflict} is already claimed by {other}"
                )));
            }
        }
        Ok(())
    }

    pub fn save(
        &self,
        endpoint: &Endpoint,
        profile: &Profile,
        original: Option<&LoadedProfile>,
    ) -> io::Result<LoadedProfile> {
        profile.validate(endpoint)?;
        let mut bytes = serde_json::to_vec_pretty(profile).map_err(|e| invalid(e.to_string()))?;
        bytes.push(b'\n');
        if bytes.len() as u64 > MAX_BYTES {
            return Err(invalid("profile exceeds the size limit"));
        }
        let _guard = self.lock()?;
        self.verify_aliases(endpoint, profile)?;
        let target = self.0.join(endpoint.filename());
        let (temp, mut file) = loop {
            let id = TEMP_ID.fetch_add(1, Ordering::Relaxed);
            let temp = self
                .0
                .join(format!(".profile-{}-{id}.tmp", std::process::id()));
            match OpenOptions::new().write(true).create_new(true).open(&temp) {
                Ok(file) => break (temp, file),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        };
        let written = file.write_all(&bytes).and_then(|()| file.sync_all());
        drop(file);
        let result = written
            .and_then(|()| self.verify_snapshot(endpoint, original))
            .and_then(|()| {
                if original.is_some() {
                    fs::rename(&temp, &target)
                } else {
                    fs::hard_link(&temp, &target)
                }
            });
        let _ = fs::remove_file(&temp);
        result?;
        Ok(LoadedProfile {
            endpoint: endpoint.clone(),
            profile: profile.clone(),
            bytes,
        })
    }

    pub fn delete(&self, original: &LoadedProfile) -> io::Result<()> {
        let _guard = self.lock()?;
        self.verify_snapshot(&original.endpoint, Some(original))?;
        fs::remove_file(self.0.join(original.endpoint.filename()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Registries, Suggests};

    #[test]
    fn profile_selection_uses_exact_files_before_inherited_port_aliases() {
        let root = std::env::temp_dir().join(format!(
            "horizon-command-profile-{}-{}",
            std::process::id(),
            TEMP_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let store = Store::new(&root);
        let primary = Endpoint::parse("PLAY.example.net.:25566").unwrap();
        assert_eq!(primary.filename(), "play.example.net.25566.json");
        assert_eq!(
            Endpoint::parse("[2001:0db8::1]").unwrap().filename(),
            "~ipv6-20010db8000000000000000000000001.25565.json"
        );
        assert!(Endpoint::parse("../play.example.net:25566").is_none());
        assert!(Endpoint::parse("play.example.net:0").is_none());

        let profile = Profile {
            alias: vec!["mc.example.net".into(), "MC.EXAMPLE.NET:25566".into()],
            ..Profile::default()
        };
        let loaded = store.save(&primary, &profile, None).unwrap();
        let alias = Endpoint::parse("mc.example.net:25566").unwrap();
        let find = |endpoint| store.resolve(endpoint, |_, _| {});
        assert_eq!(find(&alias).unwrap().unwrap().endpoint, primary);
        assert!(
            find(&Endpoint::parse("mc.example.net").unwrap())
                .unwrap()
                .is_none()
        );

        let rival = Endpoint::parse("other.example.net:25566").unwrap();
        let rival_file = root.join("custom-commands").join(rival.filename());
        fs::write(&rival_file, serde_json::to_vec(&profile).unwrap()).unwrap();
        assert!(find(&alias).is_err());
        fs::remove_file(rival_file).unwrap();

        let exact = store.save(&alias, &Profile::default(), None).unwrap();
        assert_eq!(find(&alias).unwrap().unwrap().endpoint, alias);
        fs::write(root.join("custom-commands").join(alias.filename()), b"{").unwrap();
        assert!(find(&alias).is_err());
        assert!(store.delete(&exact).is_err());
        assert!(
            store
                .save(&alias, &Profile::default(), Some(&exact))
                .is_err()
        );
        store.delete(&loaded).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn profile_words_complete_unicode_commands_and_consecutive_arguments() {
        let profile: Profile = serde_json::from_str(
            r#"{
                "version": 1,
                "add": [{
                    "command": "señor",
                    "arguments": [
                        {"name": "campaña", "type": "word", "suggestions": ["peña"]},
                        {"name": "destino", "type": "word"}
                    ]
                }],
                "suggestions": [{
                    "path": "/señor <campaña> <destino>",
                    "mode": "append",
                    "values": ["México"]
                }]
            }"#,
        )
        .unwrap();
        profile
            .validate(&Endpoint::parse("play.example.net").unwrap())
            .unwrap();
        let tree = profile.compile(Dispatcher::new());
        let registries = Registries::default();
        for (input, cursor, expected) in [
            ("/SEÑ", "/SEÑ", "/señor"),
            ("/señor pe", "/señor pe", "/señor peña"),
            (
                "/señor peña mé después",
                "/señor peña mé",
                "/señor peña México después",
            ),
        ] {
            let parsed = tree.parse_at(input, 1, &registries);
            let (_, suggestions) = tree.client_suggestions(&parsed, cursor.len(), &registries);
            assert_eq!(suggestions.len(), 1, "{input}");
            assert_eq!(suggestions[0].apply(input), expected);
        }
    }

    #[test]
    fn profile_arguments_and_rules_suggest_the_current_players() {
        let profile: Profile = serde_json::from_str(
            r#"{
                "version": 1,
                "add": [{"command": "invite", "arguments": [
                    {"name": "player", "type": "word", "online_players": true,
                     "suggestions": ["Guest"]},
                    {"name": "role", "type": "word", "suggestions": ["member"]}
                ]}],
                "suggestions": [{
                    "path": "/msg <target>", "mode": "replace", "values": [],
                    "online_players": true
                }]
            }"#,
        )
        .unwrap();
        let mut server = Dispatcher::new();
        let msg = server.literal(0, "msg");
        let target = server.argument(msg, "target", ArgType::Str);
        server.suggests(target, Suggests::AskServer);
        let tree = profile.compile(server);
        let suggestions = |input: &str, players: &[&str]| {
            let registries = Registries {
                players: players.iter().map(|name| (*name).to_owned()).collect(),
                ..Registries::default()
            };
            let parse = tree.parse_at(input, 1, &registries);
            let (_, items, ask) = tree.client_suggestions_asking(&parse, input.len(), &registries);
            assert!(!ask);
            items.into_iter().map(|item| item.text).collect::<Vec<_>>()
        };

        assert_eq!(
            suggestions("/invite ", &["Alex", "Guest"]),
            ["Alex", "Guest"]
        );
        assert_eq!(suggestions("/msg A", &["Alex", "Sam"]), ["Alex"]);
        assert!(suggestions("/msg A", &["Sam"]).is_empty());
        assert_eq!(suggestions("/invite B", &["Bob Jr"]), ["\"Bob Jr\""]);
        assert_eq!(suggestions("/invite \"Bob Jr\" m", &["Bob Jr"]), ["member"]);
    }

    #[test]
    fn rules_change_suggestions_without_removing_parse_nodes_or_rewriting_commands() {
        let profile: Profile = serde_json::from_str(
            r#"{
            "version": 1,
            "add": [{"command": "warp", "arguments": [
              {"name": "destination", "type": "word", "suggestions": ["shop"]}
            ]}],
            "hide": ["/plugins"],
            "suggestions": [
              {"path": "/server <name>", "mode": "append", "values": ["survival"]},
              {"path": "/kit <name>", "mode": "replace", "values": []}
            ]
        }"#,
        )
        .unwrap();
        let mut server = Dispatcher::new();
        let plugins = server.literal(0, "plugins");
        server.executes(plugins, "plugins");
        for name in ["server", "kit"] {
            let command = server.literal(0, name);
            let arg = server.argument(command, "name", ArgType::Word);
            server.suggests(arg, Suggests::AskServer);
        }
        let registries = Registries::default();
        let plain = profile.compile(Dispatcher::new());
        let with_server = profile.compile(server);
        let suggest = |tree: &Dispatcher, input: &str, cursor| {
            let parsed = tree.parse_at(input, 1, &registries);
            tree.client_suggestions_asking(&parsed, cursor, &registries)
        };
        let input = "/warp sh tail";
        let (_, items, ask) = suggest(&plain, input, "/warp sh".len());
        assert!(!ask);
        assert_eq!(items[0].apply(input), "/warp shop tail");
        assert!(suggest(&with_server, "/plug", 5).1.is_empty());
        assert_eq!(
            with_server.parse("plugins", &registries).context.command,
            Some("plugins")
        );
        let (_, items, ask) = suggest(&with_server, "/server s", 9);
        assert!(ask);
        assert_eq!(items[0].text, "survival");
        let (_, items, ask) = suggest(&with_server, "/kit ", 5);
        assert!(!ask && items.is_empty());
    }
}
