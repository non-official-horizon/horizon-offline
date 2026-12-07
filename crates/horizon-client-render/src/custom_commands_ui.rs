use crate::{
    clipboard::{Clipboard, EditShortcut},
    hud::{HudAtlas, HudBatch},
    options_ui::Event,
    settings::Settings,
    settings_shell::{Hosted, Output},
    text::Text,
    ui::{self, EditBox},
    widgets,
};
use horizon_command::Dispatcher;
use horizon_command::custom::{
    self, AddedArgument, AddedCommand, Endpoint, LoadedProfile, Mode, Profile, Rule, Store,
};
use horizon_protocol::servers;
use std::{collections::BTreeMap, path::PathBuf};
use winit::keyboard::KeyCode as K;

pub(crate) const TITLE: &str = "horizon.commands.title";

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Servers,
    Profile,
    Added,
    Hidden,
    Rules,
    Aliases,
    Command(usize),
    Argument(usize, usize),
    Rule(usize),
}

#[derive(Clone, Copy)]
enum Item {
    Alias,
    Hidden,
    Command,
    Argument(usize),
    Rule,
    ArgumentValue(usize, usize),
    RuleValue(usize),
}

#[derive(Clone, Copy)]
enum Action {
    Back,
    Server(usize),
    Address,
    Show(View),
    Edit(Item, Option<usize>),
    Remove(Item, usize),
    Mode(usize),
    ArgumentPlayers(usize, usize),
    RulePlayers(usize),
    Submit,
    Save,
    Delete,
    ConfirmDelete,
    ConfirmDiscard,
    SaveAndLeave,
}

type Button = (Text, Action);
type Row = (Button, Option<Button>);

struct Field {
    action: Action,
    input: EditBox,
    attempted: bool,
}

#[derive(Clone, Copy)]
enum Prompt {
    LeaveProfile,
    Delete,
}

pub(crate) struct Editor {
    store: Store,
    servers_file: PathBuf,
    current: Option<Endpoint>,
    server_tree: Option<Dispatcher>,
    missing_paths: Vec<String>,
    servers: Vec<(Endpoint, String)>,
    requested: Option<Endpoint>,
    original: Option<LoadedProfile>,
    profile: Profile,
    read_only: bool,
    view: View,
    filter: EditBox,
    field: Option<Field>,
    prompt: Option<Prompt>,
    status: Option<Text>,
    first: usize,
    focus: Option<(usize, bool)>,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            store: Store::new(std::path::Path::new(".")),
            servers_file: PathBuf::from("servers.dat"),
            current: None,
            server_tree: None,
            missing_paths: Vec::new(),
            servers: Vec::new(),
            requested: None,
            original: None,
            profile: Profile::default(),
            read_only: false,
            view: View::Servers,
            filter: EditBox::new(0.0, 0.0, 0.0, 20.0),
            field: None,
            prompt: None,
            status: None,
            first: 0,
            focus: None,
        }
    }
}

fn tr(key: &str) -> Text {
    Text::tr(key, &[])
}

fn single(label: &str, action: Action) -> Row {
    ((tr(label), action), None)
}

fn players_toggle(enabled: bool, action: Action) -> Row {
    (
        (
            Text::option_name_value(
                tr("horizon.commands.online_players"),
                tr(if enabled { "options.on" } else { "options.off" }),
            ),
            action,
        ),
        None,
    )
}

fn command_name(input: &str) -> &str {
    let input = input.trim();
    input.strip_prefix('/').unwrap_or(input)
}

fn editable(label: String, action: Action, item: Item, index: usize) -> Row {
    (
        (Text::literal(label), action),
        Some((tr("horizon.commands.remove"), Action::Remove(item, index))),
    )
}

fn item_label(item: Item) -> &'static str {
    match item {
        Item::Alias => "horizon.commands.alias",
        Item::Hidden | Item::Command => "horizon.commands.command",
        Item::Argument(_) => "horizon.commands.argument",
        Item::Rule => "horizon.commands.path",
        Item::ArgumentValue(..) | Item::RuleValue(_) => "horizon.commands.value",
    }
}

impl Editor {
    pub(crate) fn configure(
        &mut self,
        game_dir: PathBuf,
        servers_file: PathBuf,
        current: Option<Endpoint>,
        server_tree: Option<Dispatcher>,
    ) {
        self.store = Store::new(&game_dir);
        self.servers_file = servers_file;
        self.current = current;
        self.server_tree = server_tree;
    }

    fn list_servers(&mut self) {
        let mut entries: BTreeMap<_, _> =
            self.store.endpoints().map(|e| (e, String::new())).collect();
        for entry in servers::load(&self.servers_file) {
            if let Some(address) = Endpoint::parse(&entry.ip) {
                entries.insert(address, entry.name);
            }
        }
        if let Some(current) = &self.current {
            entries.entry(current.clone()).or_default();
        }
        self.servers = entries.into_iter().collect();
    }

    fn jump(&mut self, view: View) {
        self.view = view;
        self.field = None;
        self.first = 0;
        self.focus = None;
        self.filter.focused = false;
    }

    fn select(&mut self, address: Endpoint) {
        self.profile = Profile::default();
        self.status = None;
        self.read_only = false;
        self.requested = Some(address.clone());
        self.original = match self.store.resolve(&address, |_, _| {}) {
            Ok(original) => original,
            Err(error) => {
                self.status = Some(Text::tr("horizon.commands.load_error", &[&error]));
                self.read_only = true;
                None
            }
        };
        if let Some(original) = &self.original {
            self.profile.clone_from(&original.profile);
        }
        self.check_missing_paths();
        self.jump(View::Profile);
    }

    fn check_missing_paths(&mut self) {
        self.missing_paths = if self.requested == self.current {
            self.server_tree
                .as_ref()
                .map_or_else(Vec::new, |tree| self.profile.missing_paths(tree))
        } else {
            Vec::new()
        };
    }

    fn endpoint(&self) -> Option<&Endpoint> {
        self.original
            .as_ref()
            .map(|p| &p.endpoint)
            .or(self.requested.as_ref())
    }

    fn dirty(&self) -> bool {
        self.original.as_ref().map_or_else(
            || self.profile != Profile::default(),
            |original| self.profile != original.profile,
        )
    }

    fn save(&mut self) -> bool {
        let Some(endpoint) = self.endpoint() else {
            return false;
        };
        match self
            .store
            .save(endpoint, &self.profile, self.original.as_ref())
        {
            Ok(saved) => {
                self.original = Some(saved);
                self.status = Some(tr("horizon.commands.saved"));
                true
            }
            Err(error) => {
                self.status = Some(Text::tr("horizon.commands.save_error", &[&error]));
                false
            }
        }
    }

    fn values(&self, item: Item) -> &[String] {
        match item {
            Item::Hidden => &self.profile.hide,
            Item::Alias => &self.profile.alias,
            Item::ArgumentValue(c, a) => &self.profile.add[c].arguments[a].suggestions,
            Item::RuleValue(r) => &self.profile.suggestions[r].values,
            _ => unreachable!(),
        }
    }

    fn values_mut(&mut self, item: Item) -> &mut Vec<String> {
        match item {
            Item::Hidden => &mut self.profile.hide,
            Item::Alias => &mut self.profile.alias,
            Item::ArgumentValue(c, a) => &mut self.profile.add[c].arguments[a].suggestions,
            Item::RuleValue(r) => &mut self.profile.suggestions[r].values,
            _ => unreachable!(),
        }
    }

    fn list_rows(&self, item: Item) -> impl Iterator<Item = Row> + '_ {
        std::iter::once(single("horizon.commands.add", Action::Edit(item, None))).chain(
            self.values(item).iter().enumerate().map(move |(i, value)| {
                editable(value.clone(), Action::Edit(item, Some(i)), item, i)
            }),
        )
    }

    fn rows(&self) -> Vec<Row> {
        if let Some(prompt) = self.prompt {
            return match prompt {
                Prompt::Delete => vec![single("horizon.commands.delete", Action::ConfirmDelete)],
                Prompt::LeaveProfile => vec![
                    single("horizon.commands.save", Action::SaveAndLeave),
                    single("horizon.commands.discard", Action::ConfirmDiscard),
                ],
            };
        }
        if self.field.is_some() {
            return vec![single("gui.done", Action::Submit)];
        }
        match self.view {
            View::Servers => {
                let filter = self.filter.value.to_lowercase();
                std::iter::once(single("horizon.commands.address", Action::Address))
                    .chain(
                        self.servers
                            .iter()
                            .enumerate()
                            .filter_map(|(i, (endpoint, name))| {
                                let address = endpoint.to_string();
                                let label = if name.is_empty() {
                                    address
                                } else {
                                    format!("{name} — {address}")
                                };
                                label
                                    .to_lowercase()
                                    .contains(&filter)
                                    .then(|| ((Text::literal(label), Action::Server(i)), None))
                            }),
                    )
                    .collect()
            }
            View::Profile if self.read_only => Vec::new(),
            View::Profile => {
                let mut rows = vec![
                    single("horizon.commands.added", Action::Show(View::Added)),
                    single("horizon.commands.hidden", Action::Show(View::Hidden)),
                    single("horizon.commands.rules", Action::Show(View::Rules)),
                    single("horizon.commands.aliases", Action::Show(View::Aliases)),
                    single("horizon.commands.save", Action::Save),
                ];
                if self.original.is_some() {
                    rows.push(single("horizon.commands.delete", Action::Delete));
                }
                rows
            }
            View::Hidden => self.list_rows(Item::Hidden).collect(),
            View::Aliases => self.list_rows(Item::Alias).collect(),
            View::Added => std::iter::once(single(
                "horizon.commands.add",
                Action::Edit(Item::Command, None),
            ))
            .chain(self.profile.add.iter().enumerate().map(|(i, command)| {
                editable(
                    format!("/{}", command.command),
                    Action::Show(View::Command(i)),
                    Item::Command,
                    i,
                )
            }))
            .collect(),
            View::Command(c) => {
                let command = &self.profile.add[c];
                std::iter::once((
                    (
                        Text::literal(format!("/{}", command.command)),
                        Action::Edit(Item::Command, Some(c)),
                    ),
                    None,
                ))
                .chain(std::iter::once(single(
                    "horizon.commands.add_argument",
                    Action::Edit(Item::Argument(c), None),
                )))
                .chain(command.arguments.iter().enumerate().map(|(i, argument)| {
                    editable(
                        format!("<{}>", argument.name),
                        Action::Show(View::Argument(c, i)),
                        Item::Argument(c),
                        i,
                    )
                }))
                .collect()
            }
            View::Argument(c, a) => {
                let argument = &self.profile.add[c].arguments[a];
                [
                    (
                        (
                            Text::literal(format!("<{}>", argument.name)),
                            Action::Edit(Item::Argument(c), Some(a)),
                        ),
                        None,
                    ),
                    players_toggle(argument.online_players, Action::ArgumentPlayers(c, a)),
                ]
                .into_iter()
                .chain(self.list_rows(Item::ArgumentValue(c, a)))
                .collect()
            }
            View::Rules => std::iter::once(single(
                "horizon.commands.add",
                Action::Edit(Item::Rule, None),
            ))
            .chain(
                self.profile
                    .suggestions
                    .iter()
                    .enumerate()
                    .map(|(i, rule)| {
                        editable(
                            rule.path.clone(),
                            Action::Show(View::Rule(i)),
                            Item::Rule,
                            i,
                        )
                    }),
            )
            .collect(),
            View::Rule(r) => {
                let rule = &self.profile.suggestions[r];
                std::iter::once((
                    (
                        Text::literal(rule.path.clone()),
                        Action::Edit(Item::Rule, Some(r)),
                    ),
                    None,
                ))
                .chain(std::iter::once(single(
                    match rule.mode {
                        Mode::Append => "horizon.commands.append",
                        Mode::Replace => "horizon.commands.replace",
                    },
                    Action::Mode(r),
                )))
                .chain(std::iter::once(players_toggle(
                    rule.online_players,
                    Action::RulePlayers(r),
                )))
                .chain(self.list_rows(Item::RuleValue(r)))
                .collect()
            }
        }
    }

    fn start_field(&mut self, action: Action) {
        let (label, value) = match action {
            Action::Address => ("horizon.commands.address", ""),
            Action::Edit(item, index) => {
                let value = index.map(|i| match item {
                    Item::Command => self.profile.add[i].command.as_str(),
                    Item::Argument(c) => self.profile.add[c].arguments[i].name.as_str(),
                    Item::Rule => self.profile.suggestions[i].path.as_str(),
                    _ => self.values(item)[i].as_str(),
                });
                (item_label(item), value.unwrap_or_default())
            }
            _ => return,
        };
        let mut input = EditBox::new(0.0, 0.0, 0.0, 20.0);
        input.max_length = 256 * 1024;
        input.message = tr(label).plain();
        input.set_value(value);
        self.field = Some(Field {
            action,
            input,
            attempted: false,
        });
        self.first = 0;
        self.focus = None;
    }

    fn field_error(&self, field: &Field) -> Option<&'static str> {
        let value = field.input.value.as_str();
        let valid = match field.action {
            Action::Address => {
                return Endpoint::parse(value)
                    .is_none()
                    .then_some("horizon.commands.invalid_address");
            }
            Action::Edit(Item::Alias, _) => {
                return self
                    .endpoint()
                    .and_then(|endpoint| Profile::alias_endpoint(endpoint, value))
                    .is_none()
                    .then_some("horizon.commands.invalid_address");
            }
            Action::Edit(Item::Command, index) => {
                let value = command_name(value);
                if self
                    .profile
                    .add
                    .iter()
                    .enumerate()
                    .any(|(i, c)| Some(i) != index && c.command == value)
                {
                    return Some("horizon.commands.duplicate");
                }
                custom::valid_literal(value)
            }
            Action::Edit(Item::Argument(_), _) => custom::valid_literal(value),
            Action::Edit(Item::Hidden, _) => custom::valid_literal(command_name(value)),
            Action::Edit(Item::Rule, index) => {
                if self
                    .profile
                    .suggestions
                    .iter()
                    .enumerate()
                    .any(|(i, r)| Some(i) != index && r.path == value)
                {
                    return Some("horizon.commands.duplicate");
                }
                return (!custom::valid_rule_path(value))
                    .then_some("horizon.commands.invalid_path");
            }
            Action::Edit(Item::ArgumentValue(..), _) => custom::valid_word(value),
            Action::Edit(Item::RuleValue(_), _) => custom::valid_value(value),
            _ => false,
        };
        (!valid).then_some("horizon.commands.invalid_value")
    }

    fn submit(&mut self) {
        let Some(mut field) = self.field.take() else {
            return;
        };
        if self.field_error(&field).is_some() {
            field.attempted = true;
            field.input.focused = true;
            self.field = Some(field);
            return;
        }
        let value = match field.action {
            Action::Edit(Item::Command, _) => command_name(&field.input.value).to_owned(),
            Action::Edit(Item::Hidden, _) => format!("/{}", command_name(&field.input.value)),
            _ => field.input.value,
        };
        match field.action {
            Action::Address => {
                if let Some(endpoint) = Endpoint::parse(&value) {
                    self.select(endpoint);
                }
            }
            Action::Edit(Item::Command, Some(i)) => self.profile.add[i].command = value,
            Action::Edit(Item::Command, None) => {
                let index = self.profile.add.len();
                self.profile.add.push(AddedCommand {
                    command: value,
                    ..Default::default()
                });
                self.jump(View::Command(index));
            }
            Action::Edit(Item::Argument(c), Some(i)) => {
                self.profile.add[c].arguments[i].name = value
            }
            Action::Edit(Item::Argument(c), None) => {
                let index = self.profile.add[c].arguments.len();
                self.profile.add[c].arguments.push(AddedArgument {
                    name: value,
                    ..Default::default()
                });
                self.jump(View::Argument(c, index));
            }
            Action::Edit(Item::Rule, Some(i)) => self.profile.suggestions[i].path = value,
            Action::Edit(Item::Rule, None) => {
                let index = self.profile.suggestions.len();
                self.profile.suggestions.push(Rule {
                    path: value,
                    ..Default::default()
                });
                self.jump(View::Rule(index));
            }
            Action::Edit(item, Some(i)) => self.values_mut(item)[i] = value,
            Action::Edit(item, None) => self.values_mut(item).push(value),
            _ => {}
        }
        self.check_missing_paths();
        self.focus = None;
    }

    fn leave_profile(&mut self) {
        self.prompt = None;
        self.status = None;
        self.list_servers();
        self.jump(View::Servers);
    }

    /// Returns true when the settings host should close the page.
    fn activate(&mut self, action: Action) -> bool {
        match action {
            Action::Back if self.prompt.take().is_some() || self.field.take().is_some() => {
                self.focus = None;
            }
            Action::Back => match self.view {
                View::Servers => {
                    if self.filter.focused {
                        self.filter.focused = false;
                    } else {
                        return true;
                    }
                }
                View::Profile if !self.read_only && self.dirty() => {
                    self.prompt = Some(Prompt::LeaveProfile);
                    self.first = 0;
                    self.focus = None;
                }
                View::Profile => self.leave_profile(),
                View::Command(_) => self.jump(View::Added),
                View::Argument(c, _) => self.jump(View::Command(c)),
                View::Rule(_) => self.jump(View::Rules),
                _ => self.jump(View::Profile),
            },
            Action::Server(i) => self.select(self.servers[i].0.clone()),
            Action::Show(view) => {
                self.status = None;
                self.jump(view);
            }
            Action::Address | Action::Edit(..) => self.start_field(action),
            Action::Remove(item, index) => {
                match item {
                    Item::Command => {
                        self.profile.add.remove(index);
                    }
                    Item::Argument(c) => {
                        self.profile.add[c].arguments.remove(index);
                    }
                    Item::Rule => {
                        self.profile.suggestions.remove(index);
                    }
                    _ => {
                        self.values_mut(item).remove(index);
                    }
                }
                self.check_missing_paths();
                self.focus = None;
            }
            Action::Mode(r) => {
                let rule = &mut self.profile.suggestions[r];
                rule.mode = if rule.mode == Mode::Append {
                    Mode::Replace
                } else {
                    Mode::Append
                };
            }
            Action::ArgumentPlayers(c, a) => {
                let enabled = &mut self.profile.add[c].arguments[a].online_players;
                *enabled = !*enabled;
            }
            Action::RulePlayers(r) => {
                let enabled = &mut self.profile.suggestions[r].online_players;
                *enabled = !*enabled;
            }
            Action::Submit => self.submit(),
            Action::Save => {
                self.save();
            }
            Action::Delete => {
                self.status = None;
                self.prompt = Some(Prompt::Delete);
                self.first = 0;
                self.focus = None;
            }
            Action::ConfirmDelete => {
                if let Some(original) = &self.original {
                    match self.store.delete(original) {
                        Ok(()) => self.leave_profile(),
                        Err(error) => {
                            self.prompt = None;
                            self.status = Some(Text::tr("horizon.commands.save_error", &[&error]));
                        }
                    }
                }
            }
            Action::ConfirmDiscard => self.leave_profile(),
            Action::SaveAndLeave => {
                if self.save() {
                    self.leave_profile();
                    self.status = Some(tr("horizon.commands.saved"));
                }
            }
        }
        false
    }

    fn edit_box(&mut self) -> Option<&mut EditBox> {
        if let Some(field) = &mut self.field {
            Some(&mut field.input)
        } else if self.view == View::Servers {
            Some(&mut self.filter)
        } else {
            None
        }
    }

    pub(crate) fn point_field(
        &mut self,
        atlas: &HudAtlas,
        at: (f32, f32),
        width: f32,
        drag: bool,
        shift: bool,
    ) -> bool {
        let field_width = Self::width(width);
        let left = (width - field_width) / 2.0;
        let Some(input) = self.edit_box() else {
            return false;
        };
        if !ui::hovered(at, left, 50.0, field_width, 20.0) || drag && !input.focused {
            return false;
        }
        input.x = left;
        input.width = field_width;
        if drag {
            input.drag_to(atlas, at.0);
        } else {
            input.focused = true;
            input.reset_blink();
            input.click(atlas, at.0, shift, false);
        }
        self.focus = None;
        true
    }

    fn heading(&self) -> Text {
        if let Some(prompt) = self.prompt {
            return tr(match prompt {
                Prompt::Delete => "horizon.commands.delete_prompt",
                Prompt::LeaveProfile => "horizon.commands.unsaved",
            });
        }
        tr(match self.view {
            View::Servers | View::Profile => TITLE,
            View::Added | View::Command(_) => "horizon.commands.added",
            View::Hidden => "horizon.commands.hidden",
            View::Rules | View::Rule(_) => "horizon.commands.rules",
            View::Argument(..) => "horizon.commands.argument_values",
            View::Aliases => "horizon.commands.aliases",
        })
    }

    fn has_input(&self) -> bool {
        self.field.is_some() || self.view == View::Servers
    }

    fn top(&self) -> f32 {
        if self.has_input() { 82.0 } else { 64.0 }
    }

    fn visible(&self, h: f32) -> usize {
        (((h - 42.0 - self.top()) / 24.0) as usize).max(1)
    }

    fn width(w: f32) -> f32 {
        (w - 20.0).clamp(60.0, 360.0)
    }

    fn label(&self) -> Option<Text> {
        let endpoint = self.endpoint()?;
        if self.view == View::Servers {
            return None;
        }
        let effective = endpoint.to_string();
        if let Some(requested) = &self.requested
            && requested != endpoint
        {
            return Some(Text::tr(
                "horizon.commands.via_alias",
                &[requested, &effective],
            ));
        }
        Some(Text::literal(effective))
    }
}

impl Hosted for Editor {
    fn open(&mut self) {
        self.list_servers();
        self.requested = None;
        self.original = None;
        self.prompt = None;
        self.status = None;
        self.filter.set_value("");
        if let Some(current) = self.current.clone() {
            self.select(current);
        } else {
            self.jump(View::Servers);
        }
    }

    fn draw(
        &mut self,
        _: &Settings,
        batch: &mut HudBatch,
        atlas: &HudAtlas,
        cursor: (f32, f32),
        in_world: bool,
        _: Option<&'static str>,
    ) {
        let (w, h) = (batch.width, batch.height);
        let width = Self::width(w);
        let left = (w - width) / 2.0;
        ui::menu_background(batch, atlas, 0.0, 0.0, w, h, in_world);
        let title = self.heading();
        widgets::begin_screen(|| {
            widgets::ScreenInfo::new("options/custom_commands", title.plain())
        });
        let label = self.label();
        for (line, y) in [(Some(title), 12.0), (label, 26.0)] {
            if let Some(line) = line {
                ui::scrolling_text_at(
                    batch,
                    atlas,
                    &line,
                    left,
                    left + width,
                    y,
                    y + 10.0,
                    y,
                    crate::hud_overlays::now_ms(),
                    u32::MAX,
                );
            }
        }
        let field_error = self.field.as_ref().and_then(|field| {
            (field.attempted || !field.input.value.is_empty())
                .then(|| self.field_error(field))
                .flatten()
        });
        if let Some(input) = self.edit_box() {
            if input.message.is_empty() {
                input.message = tr("horizon.commands.search").plain();
            }
            batch.text_styled(
                atlas,
                &Text::literal(&input.message),
                left,
                39.0,
                u32::MAX,
                true,
            );
            input.x = left;
            input.y = 50.0;
            input.width = width;
            input.draw(batch, atlas, None);
        }
        if let Some(key) = field_error {
            ui::scrolling_text_at(
                batch,
                atlas,
                &tr(key),
                left,
                left + width,
                71.0,
                81.0,
                71.0,
                crate::hud_overlays::now_ms(),
                0xFFFF5555,
            );
        }
        let rows = self.rows();
        let visible = self.visible(h);
        let max = rows.len().saturating_sub(visible);
        self.first = self.first.min(max);
        let top = self.top();
        for (index, (main, secondary)) in rows.iter().enumerate().skip(self.first).take(visible) {
            let y = top + (index - self.first) as f32 * 24.0;
            let side = if secondary.is_some() {
                width.min(240.0) / 4.0
            } else {
                0.0
            };
            let main_width = if side == 0.0 {
                width
            } else {
                width - side - 4.0
            };
            ui::button(
                batch,
                atlas,
                left,
                y,
                main_width,
                20.0,
                &main.0,
                true,
                self.focus == Some((index, false))
                    || ui::hovered(cursor, left, y, main_width, 20.0),
            );
            if let Some((label, _)) = secondary {
                let x = left + main_width + 4.0;
                ui::button(
                    batch,
                    atlas,
                    x,
                    y,
                    side,
                    20.0,
                    label,
                    true,
                    self.focus == Some((index, true)) || ui::hovered(cursor, x, y, side, 20.0),
                );
            }
        }
        if max != 0 {
            ui::scrollbar_sprites(
                batch,
                atlas,
                left + width + 2.0,
                top,
                top + visible as f32 * 24.0,
                rows.len() as f32 * 24.0,
                self.first as f32 * 24.0,
            );
            widgets::scroll_area(
                [left, top, width, visible as f32 * 24.0],
                self.first as f32 * 24.0,
                max as f32 * 24.0,
            );
        }
        let footer = self.status.clone().or_else(|| {
            if let View::Rule(index) = self.view {
                let rule = &self.profile.suggestions[index];
                if self.missing_paths.contains(&rule.path) {
                    return Some(tr("horizon.commands.path_unavailable"));
                }
                if rule.mode == Mode::Replace && rule.values.is_empty() && !rule.online_players {
                    return Some(tr("horizon.commands.replace_empty"));
                }
            }
            (self.view == View::Profile).then(|| match self.prompt {
                Some(Prompt::Delete) => {
                    let affected = self
                        .endpoint()
                        .into_iter()
                        .flat_map(|endpoint| {
                            self.original
                                .iter()
                                .flat_map(move |p| p.profile.aliases(endpoint))
                        })
                        .collect::<std::collections::BTreeSet<_>>()
                        .into_iter()
                        .map(|endpoint| endpoint.to_string())
                        .collect::<Vec<_>>()
                        .join(", ");
                    if affected.is_empty() {
                        tr("horizon.commands.reconnect")
                    } else {
                        Text::tr("horizon.commands.affected", &[&affected])
                    }
                }
                _ => tr("horizon.commands.reconnect"),
            })
        });
        if let Some(line) = footer {
            let y = h - 39.0;
            ui::scrolling_text_at(
                batch,
                atlas,
                &line,
                left,
                left + width,
                y,
                y + 10.0,
                y,
                crate::hud_overlays::now_ms(),
                u32::MAX,
            );
        }
        let text = if self.prompt.is_some() || self.field.is_some() {
            "gui.cancel"
        } else if self.view == View::Profile {
            "horizon.commands.servers"
        } else {
            "gui.back"
        };
        ui::action_button(
            batch,
            atlas,
            widgets::Action::Back,
            left,
            h - 28.0,
            width,
            20.0,
            &tr(text),
            true,
            self.focus == Some((rows.len(), false))
                || ui::hovered(cursor, left, h - 28.0, width, 20.0),
        );
    }

    fn click(
        &mut self,
        _: &mut Settings,
        at: (f32, f32),
        (w, h): (f32, f32),
        drag: bool,
        right: bool,
        _: bool,
    ) -> Vec<Output> {
        if drag || right {
            return Vec::new();
        }
        let width = Self::width(w);
        let left = (w - width) / 2.0;
        if let Some(input) = self.edit_box() {
            let focused = ui::hovered(at, left, 50.0, width, 20.0);
            input.focused = focused;
            if focused {
                self.focus = None;
                return Vec::new();
            }
        }
        let action = if ui::hovered(at, left, h - 28.0, width, 20.0) {
            Some(Action::Back)
        } else {
            let top = self.top();
            let rows = self.rows();
            rows.into_iter()
                .skip(self.first)
                .take(self.visible(h))
                .enumerate()
                .find_map(|(i, (main, secondary))| {
                    let y = top + i as f32 * 24.0;
                    let side = if secondary.is_some() {
                        width.min(240.0) / 4.0
                    } else {
                        0.0
                    };
                    if ui::hovered(
                        at,
                        left,
                        y,
                        width - if side == 0.0 { 0.0 } else { side + 4.0 },
                        20.0,
                    ) {
                        Some(main.1)
                    } else if ui::hovered(at, left + width - side, y, side, 20.0) {
                        secondary.map(|button| button.1)
                    } else {
                        None
                    }
                })
        };
        if let Some(action) = action {
            let mut events = vec![Output::Event(Event::ButtonClick)];
            if self.activate(action) {
                events.push(Output::Done);
            }
            events
        } else {
            Vec::new()
        }
    }

    fn release(&mut self) -> bool {
        false
    }

    fn wheel(
        &mut self,
        s: &mut Settings,
        size: (f32, f32),
        _: (f32, f32),
        amount: f32,
    ) -> Vec<Output> {
        self.scroll(s, size, amount);
        Vec::new()
    }

    fn scroll(&mut self, _: &Settings, size: (f32, f32), amount: f32) {
        let max = self.rows().len().saturating_sub(self.visible(size.1));
        self.first = self
            .first
            .saturating_add_signed(-amount.signum() as isize)
            .min(max);
    }

    fn key(
        &mut self,
        _: &mut Settings,
        key: K,
        text: Option<&str>,
        shift: bool,
        size: (f32, f32),
    ) -> Vec<Output> {
        if key == K::Escape {
            return self
                .activate(Action::Back)
                .then_some(Output::Done)
                .into_iter()
                .collect();
        }
        let typing = self.typing();
        if typing && matches!(key, K::Enter | K::NumpadEnter) && self.field.is_some() {
            self.submit();
            return Vec::new();
        }
        if matches!(key, K::Tab | K::ArrowUp | K::ArrowDown) {
            let rows = self.rows();
            let mut targets = Vec::new();
            if self.has_input() {
                targets.push(None);
            }
            for (i, (_, side)) in rows.iter().enumerate() {
                targets.push(Some((i, false)));
                if side.is_some() {
                    targets.push(Some((i, true)));
                }
            }
            targets.push(Some((rows.len(), false)));
            let back = key == K::ArrowUp || key == K::Tab && shift;
            let index = if typing || self.focus.is_some() {
                let current = targets
                    .iter()
                    .position(|&focus| focus == self.focus)
                    .unwrap_or(0);
                (current + if back { targets.len() - 1 } else { 1 }) % targets.len()
            } else if back {
                targets.len() - 1
            } else {
                0
            };
            self.focus = targets[index];
            let edit = self.focus.is_none();
            if let Some(input) = self.edit_box() {
                input.focused = edit;
            }
            if let Some((row, _)) = self.focus
                && row < rows.len()
            {
                self.first = self.first.clamp(
                    row.saturating_add(1).saturating_sub(self.visible(size.1)),
                    row,
                );
            }
            return Vec::new();
        }
        if typing {
            let searching = self.field.is_none();
            if let Some(input) = self.edit_box()
                && !input.key(key, false, shift)
                && let Some(text) = text
            {
                input.insert_text(text);
            }
            if searching {
                self.first = 0;
            }
        } else if matches!(key, K::Enter | K::NumpadEnter | K::Space)
            && let Some((index, side)) = self.focus
        {
            let rows = self.rows();
            let action = rows.get(index).map_or(Action::Back, |row| {
                if side {
                    row.1.as_ref().map_or(row.0.1, |button| button.1)
                } else {
                    row.0.1
                }
            });
            let mut events = vec![Output::Event(Event::ButtonClick)];
            if self.activate(action) {
                events.push(Output::Done);
            }
            return events;
        }
        Vec::new()
    }

    fn typing(&self) -> bool {
        self.field
            .as_ref()
            .map_or(self.view == View::Servers && self.filter.focused, |f| {
                f.input.focused
            })
    }

    fn blur_search(&mut self) {
        if let Some(input) = self.edit_box() {
            input.focused = false;
        }
    }

    fn type_text(&mut self, text: &str) {
        if self.typing()
            && let Some(input) = self.edit_box()
        {
            input.insert_text(text);
            self.first = 0;
        }
    }

    fn shortcut(&mut self, shortcut: EditShortcut, clipboard: &mut dyn Clipboard) -> bool {
        if self.typing()
            && let Some(input) = self.edit_box()
        {
            input.shortcut(shortcut, clipboard);
            self.first = 0;
            return true;
        }
        false
    }
}
