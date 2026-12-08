//! The live, non-pausing module menu. The client owns all input and rendering.
mod fast_tool;
mod xray;

use super::{Game, Screen, Source};
use horizon_client::{
    clipboard::AppendSelection,
    extras::HackModule as Module,
    hud::{HudAtlas, HudBatch},
    keybinds::{self, HACKS_MENU},
    lang,
    text::Text,
    ui,
    widgets::{self, Narratable, ScreenInfo},
    world_primitives::WorldPrimitives,
};
use horizon_theme::{DARK, ease_out_cubic};
use std::{collections::HashSet, time::Instant};
use winit::{
    event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent},
    keyboard::{KeyCode, PhysicalKey},
};

type Rect = [f32; 4];

const TARGET_COUNT: usize = 1 + Module::ALL.len();
/// Cursor travel (GUI pixels) that turns a header press into a drag.
const DRAG_THRESHOLD: f32 = 3.0;
/// X-Ray's height field: one signed 32-bit integer at most.
const HEIGHT_FIELD: (&str, usize) = ("hacks.xray.height", 0);
const HEIGHT_MAX_CHARS: usize = 11;

fn movement_key(key: KeyCode) -> bool {
    matches!(
        key,
        KeyCode::KeyW | KeyCode::KeyA | KeyCode::KeyS | KeyCode::KeyD | KeyCode::Space
    )
}

#[derive(Default)]
pub(super) struct Menu {
    panel: Transition,
    row: Transition,
    highlight: [Transition; Module::ALL.len()],
    accent: [Transition; Module::ALL.len()],
    targets: [Option<Rect>; TARGET_COUNT],
    consumed: HashSet<KeyCode>,
    scroll: f32,
    scroll_limit: f32,
    /// The confirmed position as fractions of the panel's travel.
    pos: [Option<f32>; 2],
    /// The panel's travel in the last frame (window minus panel and margin).
    travel: (f32, f32),
    drag: Option<MenuDrag>,
    xray: xray::Xray,
    keybind_editor: Option<KeybindEditor>,
}

/// A header press on its way to a click or a drag: where the cursor took the
/// header, where the press was, and the travel the panel had last frame.
struct MenuDrag {
    /// Cursor offset from the header's origin.
    grab: (f32, f32),
    start: (f32, f32),
    /// The fractions of the travel the drag is at now.
    live: [Option<f32>; 2],
    moved: bool,
}

struct KeybindEditor {
    module: Module,
    capture: KeyCapture,
    targets: EditorTargets,
    /// X-Ray's height limit field.
    height: Option<HeightField>,
}

#[derive(Default)]
struct EditorTargets {
    toggle: Option<Rect>,
    key: Option<Rect>,
    height: Option<Rect>,
    clear: Option<Rect>,
    done: Option<Rect>,
}

struct HeightField {
    draft: String,
    selection: AppendSelection,
    focused: bool,
    invalid: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum KeyCapture {
    Idle,
    Waiting,
    ReservedKey,
}

#[derive(Default)]
struct Transition {
    from: f32,
    on: bool,
    started: Option<Instant>,
}

impl Transition {
    fn value(&self, now: Instant, duration: f32) -> f32 {
        let end = if self.on { 1.0 } else { 0.0 };
        let distance = (end - self.from).abs();
        match self.started {
            Some(started) if duration > 0.0 && distance > 0.0 => {
                let fraction =
                    now.saturating_duration_since(started).as_secs_f32() / (duration * distance);
                self.from + (end - self.from) * ease_out_cubic(fraction)
            }
            _ => end,
        }
    }

    fn set(&mut self, on: bool, now: Instant, old_duration: f32) {
        if on != self.on {
            self.from = self.value(now, old_duration);
            self.on = on;
            self.started = Some(now);
        }
    }
}

impl Game<'_> {
    pub(super) fn xray_primitives(
        &mut self,
        camera: glam::DVec3,
        primitives: &mut WorldPrimitives,
    ) {
        if self.settings.extras.xray && self.player.is_some() && self.hacks_remote_ready() {
            let height_limit = self.settings.extras.xray_height;
            self.hacks_menu.xray.draw(
                &self.world,
                self.pack.assets.registry,
                camera,
                height_limit,
                primitives,
            );
        } else {
            self.hacks_menu.xray.clear();
        }
    }

    pub(super) fn hacks_player_available(&self) -> bool {
        self.keyboard_mouse
            && !self.options.split_guest
            && self.focused
            && self.window.is_some()
            && self.player.is_some()
            && self.title.is_none()
            && self.sleeping.is_none()
            && self.studio_replay.is_none()
            && self.integrated_starting.is_none()
            && self.pending_entry.is_none()
            && self.pack_reload.is_none()
            && self.hacks_remote_ready()
            && !self.in_portal_transition()
            && !self.screen_over_playing()
    }

    pub(super) fn inventory_walk_active(&mut self) -> bool {
        self.settings.extras.inventory_walk
            && matches!(self.screen, Screen::Inventory | Screen::Creative)
            && self.hacks_player_available()
            && !self.text_field_focused()
    }

    fn hacks_duration(&self, seconds: f32) -> f32 {
        if self.settings.extras.hacks_menu_animations {
            seconds
        } else {
            0.0
        }
    }

    fn hacks_panel_duration(&self) -> f32 {
        self.hacks_duration(if self.hacks_menu.panel.on { 0.18 } else { 0.12 })
    }

    fn toggle_hacks_menu(&mut self) {
        let now = Instant::now();
        let duration = self.hacks_panel_duration();
        if self.screen == Screen::Playing {
            self.hacks_menu.panel = Transition::default();
            self.hacks_menu.row = Transition {
                on: true,
                ..Transition::default()
            };
            self.hacks_menu.highlight = Default::default();
            self.hacks_menu.accent = Module::ALL.map(|module| Transition {
                on: module.enabled(&self.settings.extras),
                ..Transition::default()
            });
            self.hacks_menu.targets = [None; TARGET_COUNT];
            self.hacks_menu.scroll = 0.0;
            self.hacks_menu.scroll_limit = 0.0;
            self.hacks_menu.pos = self.settings.extras.hacks_menu_pos;
            self.hacks_menu.drag = None;
            self.screen = Screen::Hacks;
            self.keys.retain(movement_key);
            self.left = false;
            self.right = false;
            self.drag_button = None;
            self.capture(false);
            self.release_use_for_keybind_screen();
            self.track_toggle_screens();
        }
        let panel = &mut self.hacks_menu.panel;
        panel.set(!panel.on, now, duration);
        if !panel.on {
            self.hacks_menu.drag = None;
            self.edit_module_keybind(None);
            self.update_hacks_menu(now);
        }
    }

    pub(super) fn update_hacks_menu(&mut self, now: Instant) {
        if self.screen != Screen::Hacks {
            return;
        }
        let available = self.hacks_player_available();
        if !available
            || (!self.hacks_menu.panel.on
                && self
                    .hacks_menu
                    .panel
                    .value(now, self.hacks_panel_duration())
                    <= 0.0)
        {
            self.hacks_menu.drag = None;
            self.edit_module_keybind(None);
            self.screen = Screen::Playing;
            if available {
                self.capture(true);
            } else {
                self.keys.clear();
            }
        }
    }

    pub(super) fn close_hacks_menu(&mut self) {
        if self.hacks_menu.panel.on {
            self.toggle_hacks_menu();
        }
    }

    pub(super) fn hacks_lost_focus(&mut self) {
        self.release_hacks_keys();
        self.hacks_menu.drag = None;
        if self.screen == Screen::Hacks {
            self.keys.clear();
            self.screen = Screen::Playing;
            self.edit_module_keybind(None);
        }
    }

    pub(super) fn release_hacks_keys(&mut self) {
        self.hacks_menu.consumed.clear();
    }

    pub(super) fn hacks_consumed_key(&self, key: KeyCode) -> bool {
        self.hacks_menu.consumed.contains(&key)
    }

    fn edit_module_keybind(&mut self, module: Option<Module>) {
        let height = self
            .settings
            .extras
            .xray_height
            .map(|height| height.to_string())
            .unwrap_or_default();
        self.hacks_menu.keybind_editor = module.map(|module| KeybindEditor {
            module,
            capture: KeyCapture::Idle,
            targets: EditorTargets::default(),
            height: (module == Module::Xray).then(|| HeightField {
                draft: height,
                selection: AppendSelection::default(),
                focused: false,
                invalid: false,
            }),
        });
        self.hacks_menu.targets = [None; TARGET_COUNT];
        self.hacks_menu.drag = None;
        self.pad_clear_focus();
    }

    /// Applies X-Ray's height draft: false, keeping the last valid limit,
    /// when it is not a whole number.
    fn apply_height(&mut self) -> bool {
        let Some(height) = self
            .hacks_menu
            .keybind_editor
            .as_ref()
            .and_then(|editor| editor.height.as_ref())
        else {
            return true;
        };
        let draft = height.draft.trim();
        // An empty field is no limit, as the default is.
        let parsed = if draft.is_empty() {
            Ok(None)
        } else {
            draft.parse::<i32>().map(Some)
        };
        match parsed {
            Ok(value) => {
                if let Some(height) = self
                    .hacks_menu
                    .keybind_editor
                    .as_mut()
                    .and_then(|editor| editor.height.as_mut())
                {
                    height.invalid = false;
                }
                self.settings.extras.xray_height = value;
                self.save_module_options();
                true
            }
            Err(_) => {
                if let Some(height) = self
                    .hacks_menu
                    .keybind_editor
                    .as_mut()
                    .and_then(|editor| editor.height.as_mut())
                {
                    height.invalid = true;
                }
                false
            }
        }
    }

    /// Keys in X-Ray's height field while it has the focus: text, paste and
    /// editing. Every one is consumed so no shortcut fires and no key is
    /// reassigned.
    fn height_field_key(
        &mut self,
        key: KeyCode,
        text: Option<&str>,
        shortcut: Option<horizon_client::clipboard::EditShortcut>,
    ) -> bool {
        {
            let Some(height) = self
                .hacks_menu
                .keybind_editor
                .as_mut()
                .and_then(|editor| editor.height.as_mut())
            else {
                return false;
            };
            height.invalid = false;
            match key {
                KeyCode::Escape => height.focused = false,
                KeyCode::Backspace => {
                    if !height.selection.take(HEIGHT_FIELD, &mut height.draft) {
                        let _ = height.draft.pop();
                    }
                }
                KeyCode::Delete => height.draft.clear(),
                _ => {
                    if let Some(shortcut) = shortcut {
                        height.selection.apply(
                            HEIGHT_FIELD,
                            &mut height.draft,
                            shortcut,
                            &mut self.clipboard,
                            append_height,
                        );
                    } else if let Some(text) = text {
                        let text: String = text.chars().filter(|c| !c.is_control()).collect();
                        append_height(&mut height.draft, &text);
                    }
                }
            }
        }
        self.hacks_menu.consumed.insert(key);
        true
    }

    fn save_module_options(&self) {
        if let Some(dir) = Self::options_path().parent() {
            self.settings.save_extras(dir);
        }
    }

    /// Resolve the menu's physical key before the shared vanilla mappings.
    pub(super) fn hacks_keyboard(&mut self, event: &KeyEvent, source: Source) -> bool {
        let PhysicalKey::Code(key) = event.physical_key else {
            return false;
        };
        let shortcut = self.edit_shortcut(event);
        let text = event.text.clone();
        self.hacks_key(
            key,
            event.state == ElementState::Pressed,
            event.repeat,
            text.as_deref(),
            shortcut,
            source,
        )
    }

    /// The control socket's key: no text or edit shortcut comes with it.
    pub(super) fn hacks_agent_key(
        &mut self,
        key: KeyCode,
        pressed: bool,
        repeat: bool,
        source: Source,
    ) -> bool {
        self.hacks_key(key, pressed, repeat, None, None, source)
    }

    fn hacks_key(
        &mut self,
        key: KeyCode,
        pressed: bool,
        repeat: bool,
        text: Option<&str>,
        shortcut: Option<horizon_client::clipboard::EditShortcut>,
        source: Source,
    ) -> bool {
        let was_open = self.screen == Screen::Hacks;
        self.update_hacks_menu(Instant::now());
        if !pressed {
            if self.hacks_menu.consumed.remove(&key) {
                return true;
            }
            // The control socket normally releases only the first mapping. A
            // key pressed in the overlay may have held several movement mappings.
            if was_open || source == Source::Agent {
                let movement = self.map_hacks_movement(key, false, source);
                return self.screen == Screen::Hacks && movement;
            }
            return false;
        }
        // The height field takes its keys, repeats too, before any shortcut.
        if self.screen == Screen::Hacks
            && self
                .hacks_menu
                .keybind_editor
                .as_ref()
                .and_then(|editor| editor.height.as_ref())
                .is_some_and(|height| height.focused)
            && self.height_field_key(key, text, shortcut)
        {
            return true;
        }
        if repeat {
            return self.hacks_consumed_key(key) || was_open;
        }
        let name = keybinds::key_name(key);
        let binding = name == Some(self.settings.keys.get(HACKS_MENU));
        if self.screen == Screen::Hacks
            && let Some(editor) = self.hacks_menu.keybind_editor.as_mut()
        {
            if editor.capture != KeyCapture::Idle {
                self.hacks_menu.consumed.insert(key);
                if key == KeyCode::Escape {
                    editor.capture = KeyCapture::Idle;
                } else if binding {
                    editor.capture = KeyCapture::ReservedKey;
                } else if let Some(name) = name {
                    self.settings.extras.hack_keybind_mut(editor.module).key =
                        Some(name.to_owned());
                    editor.capture = KeyCapture::Idle;
                    self.save_module_options();
                }
                return true;
            }
            if key == KeyCode::Escape || binding {
                self.hacks_menu.consumed.insert(key);
                self.edit_module_keybind(None);
                return true;
            }
            return false;
        }
        if self.screen == Screen::Hacks && key == KeyCode::Escape {
            self.hacks_menu.consumed.insert(key);
            self.close_hacks_menu();
            return true;
        }
        if binding
            && (self.screen == Screen::Hacks
                || (self.screen == Screen::Playing && self.hacks_player_available()))
        {
            self.hacks_menu.consumed.insert(key);
            self.toggle_hacks_menu();
            return true;
        }
        if self.screen == Screen::Hacks {
            if (key == KeyCode::ContextMenu || key == KeyCode::F10 && self.has_shift_down())
                && let Some(module) = self.pad_focus_rect().and_then(|focus| {
                    self.hacks_menu.targets[1..]
                        .iter()
                        .position(|row| row.is_some_and(|row| focused(Some(focus), row)))
                        .map(|index| Module::ALL[index])
                })
            {
                self.hacks_menu.consumed.insert(key);
                self.edit_module_keybind(Some(module));
                return true;
            }
            if self.map_hacks_movement(key, true, source) {
                return true;
            }
            self.hacks_menu.consumed.insert(key);
        } else if self.screen == Screen::Playing
            && let Some(name) = name
            && self.hacks_player_available()
        {
            let mut changed = false;
            for module in Module::ALL {
                let bind = self.settings.extras.hack_keybind(module);
                if bind.enabled && bind.key.as_deref() == Some(name) {
                    module.toggle(&mut self.settings.extras);
                    changed = true;
                }
            }
            if changed {
                self.save_module_options();
            }
        }
        false
    }

    fn map_hacks_movement(&mut self, key: KeyCode, pressed: bool, source: Source) -> bool {
        let mut mapped = false;
        for movement in self.settings.keys.translate_all(key).into_iter().flatten() {
            if movement_key(movement) {
                mapped = true;
                if pressed {
                    self.keys.press(movement, source);
                } else {
                    self.keys.release(&movement, source);
                }
            }
        }
        mapped
    }

    pub(super) fn hacks_pointer(&mut self, event: &WindowEvent) -> bool {
        match event {
            WindowEvent::MouseInput { state, button, .. } => {
                if *state == ElementState::Released && !self.pad_synthetic_input() {
                    // A mouse-bound movement key may have been held when the menu opened.
                    for key in self
                        .settings
                        .keys
                        .translate_mouse_all(*button)
                        .into_iter()
                        .flatten()
                        .filter(|key| movement_key(*key))
                    {
                        self.keys.release(&key, Source::Keyboard);
                    }
                }
                // A header press ends on release: a click toggles the list, a
                // drag keeps where it was dropped.
                if *state == ElementState::Released
                    && *button == MouseButton::Left
                    && let Some(drag) = self.hacks_menu.drag.take()
                {
                    let (mx, my) = self.cursor;
                    let moved = drag.moved
                        || (mx - drag.start.0).abs() > DRAG_THRESHOLD
                        || (my - drag.start.1).abs() > DRAG_THRESHOLD;
                    if moved {
                        let live = drag.live_at(self.cursor, self.hacks_menu.travel);
                        self.hacks_menu.pos = live;
                        self.settings.extras.hacks_menu_pos = live;
                        self.save_module_options();
                    } else {
                        self.audio.play_button_click();
                        let duration = self.hacks_duration(0.14);
                        let row = &mut self.hacks_menu.row;
                        row.set(!row.on, Instant::now(), duration);
                        self.hacks_menu.targets[1..].fill(None);
                    }
                    return true;
                }
                if *state == ElementState::Pressed {
                    let at = |target: &Option<Rect>| {
                        target.is_some_and(|[x, y, w, h]| ui::hovered(self.cursor, x, y, w, h))
                    };
                    if let Some(editor) = &mut self.hacks_menu.keybind_editor {
                        if *button == MouseButton::Left {
                            let targets = &editor.targets;
                            let hit = if at(&targets.toggle) {
                                Some(0)
                            } else if at(&targets.key) {
                                Some(1)
                            } else if at(&targets.height) {
                                Some(2)
                            } else if at(&targets.clear) {
                                Some(3)
                            } else if at(&targets.done) {
                                Some(4)
                            } else {
                                None
                            };
                            match hit {
                                Some(0) => {
                                    let bind =
                                        self.settings.extras.hack_keybind_mut(editor.module);
                                    bind.enabled = !bind.enabled;
                                    editor.capture = KeyCapture::Idle;
                                    if let Some(height) = &mut editor.height {
                                        height.focused = false;
                                    }
                                    self.audio.play_button_click();
                                    self.save_module_options();
                                }
                                Some(1) => {
                                    editor.capture = KeyCapture::Waiting;
                                    if let Some(height) = &mut editor.height {
                                        height.focused = false;
                                    }
                                    self.audio.play_button_click();
                                }
                                Some(2) => {
                                    if let Some(height) = &mut editor.height {
                                        height.focused = true;
                                        height.invalid = false;
                                        editor.capture = KeyCapture::Idle;
                                    }
                                    self.audio.play_button_click();
                                }
                                Some(3) => {
                                    if let Some(height) = &mut editor.height {
                                        height.draft.clear();
                                        height.selection = AppendSelection::default();
                                        height.invalid = false;
                                    }
                                    self.settings.extras.xray_height = None;
                                    self.audio.play_button_click();
                                    self.save_module_options();
                                }
                                Some(4) => {
                                    self.audio.play_button_click();
                                    if self.apply_height() {
                                        self.edit_module_keybind(None);
                                    }
                                }
                                _ => {}
                            }
                        }
                    } else if let Some(index) = self.hacks_menu.targets.iter().position(at) {
                        match (*button, index) {
                            (MouseButton::Left, 0) => {
                                // The press may become a drag: the release decides.
                                // The grab is from the panel's origin, not the
                                // (possibly scrolled) header.
                                let header = self.hacks_menu.targets[0].unwrap_or_default();
                                let (mx, my) = self.cursor;
                                let origin_y = header[1] + self.hacks_menu.scroll;
                                self.hacks_menu.drag = Some(MenuDrag {
                                    grab: (mx - header[0], my - origin_y),
                                    start: (mx, my),
                                    live: self.hacks_menu.pos,
                                    moved: false,
                                });
                            }
                            (MouseButton::Left, index) => {
                                self.audio.play_button_click();
                                Module::ALL[index - 1].toggle(&mut self.settings.extras);
                                self.save_module_options();
                            }
                            (MouseButton::Right, index) if index > 0 => {
                                self.audio.play_button_click();
                                self.edit_module_keybind(Some(Module::ALL[index - 1]));
                            }
                            _ => {}
                        }
                    }
                }
                true
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if self.hacks_menu.keybind_editor.is_none()
                    && self.hacks_menu.panel.on
                    && self.hacks_menu.scroll_limit > 0.0
                {
                    let units = match delta {
                        MouseScrollDelta::LineDelta(_, y) => *y * 16.0,
                        MouseScrollDelta::PixelDelta(position) => position.y as f32,
                    };
                    self.hacks_menu.scroll =
                        (self.hacks_menu.scroll - units).clamp(0.0, self.hacks_menu.scroll_limit);
                    self.hacks_menu.targets = [None; TARGET_COUNT];
                }
                true
            }
            WindowEvent::Resized(_) => {
                self.hacks_menu.targets = [None; TARGET_COUNT];
                if let Some(editor) = &mut self.hacks_menu.keybind_editor {
                    editor.targets = EditorTargets::default();
                }
                false
            }
            WindowEvent::KeyboardInput { event, .. } => event.state == ElementState::Pressed,
            _ => false,
        }
    }

    pub(super) fn draw_hacks_menu(&mut self, batch: &mut HudBatch) {
        self.hacks_menu.targets = [None; TARGET_COUNT];
        if !self.hacks_player_available() {
            return;
        }
        let now = Instant::now();
        let opacity = self
            .hacks_menu
            .panel
            .value(now, self.hacks_panel_duration());
        let reveal = self.hacks_menu.row.value(now, self.hacks_duration(0.14));
        let hover_duration = self.hacks_duration(0.10);
        let accent_duration = self.hacks_duration(0.12);
        let interactive =
            self.hacks_menu.keybind_editor.is_none() && self.hacks_menu.panel.on && opacity >= 0.7;
        let focus = self.pad_focus_rect();
        let atlas = &self.gui.atlas;
        let category = lang::get("horizon.hacks.key");
        let labels = Module::ALL.map(|module| lang::get(module.labels().0));
        let on = lang::get("options.on");
        let off = lang::get("options.off");
        let inline_width = labels
            .iter()
            .map(|label| HudBatch::text_width(atlas, label))
            .fold(0.0, f32::max)
            + HudBatch::text_width(atlas, &on).max(HudBatch::text_width(atlas, &off))
            + 28.0;
        let key = keybinds::display_name(self.settings.keys.get(HACKS_MENU));
        let escape = keybinds::display_name("key.keyboard.escape");
        let keys = if self.settings.keys.get(HACKS_MENU) == "key.keyboard.unknown" {
            escape
        } else {
            Text::literal(format!("{} / {}", key.plain(), escape.plain()))
        };
        let help = Text::translate("horizon.hacks.close", &[keys]).plain();
        widgets::cover_frame();
        widgets::begin_screen(|| ScreenInfo::new("hacks", category.clone()));
        batch.fill(
            atlas,
            0.0,
            0.0,
            batch.width,
            batch.height,
            color(DARK.page, opacity * 0.12),
        );
        let margin = if batch.width < 174.0 || batch.height < 76.0 {
            2.0
        } else {
            8.0
        };
        let wanted = inline_width
            .max(HudBatch::text_width(atlas, &category) + 32.0)
            .max(158.0);
        let w = wanted.min(batch.width - 2.0 * margin);
        if w <= 28.0 {
            return;
        }
        let category_lines = lines(atlas, &category, w - 26.0);
        let header_h = (4.0 + category_lines.len() as f32 * 9.0).max(22.0);
        // The menu keeps its header on screen; the position is remembered as
        // fractions of the travel the current window and scale leave.
        let travel = (
            (batch.width - w - 2.0 * margin).max(0.0),
            (batch.height - header_h - margin).max(0.0),
        );
        self.hacks_menu.travel = travel;
        if let Some(drag) = self.hacks_menu.drag.as_mut() {
            let (mx, my) = self.cursor;
            drag.moved |= (mx - drag.start.0).abs() > DRAG_THRESHOLD
                || (my - drag.start.1).abs() > DRAG_THRESHOLD;
            let live = drag.live_at(self.cursor, travel);
            drag.live = live;
        }
        let [fx, fy] = self
            .hacks_menu
            .drag
            .as_ref()
            .map(|drag| drag.live)
            .unwrap_or(self.hacks_menu.pos);
        let x = (margin + fx.unwrap_or(0.0) * travel.0).round();
        let panel_y = (margin + fy.unwrap_or(0.0) * travel.1 - (1.0 - opacity) * 8.0).round();
        let inline = inline_width <= w;
        let module_lines = labels.each_ref().map(|label| lines(atlas, label, w - 16.0));
        let on_lines = lines(atlas, &on, w - 16.0);
        let off_lines = lines(atlas, &off, w - 16.0);
        let row_heights = module_lines.each_ref().map(|label| {
            if inline {
                24.0
            } else {
                8.0 + 9.0 * (label.len() + on_lines.len().max(off_lines.len())) as f32
            }
        });
        let revealed_height = row_heights.iter().sum::<f32>() * reveal;
        self.hacks_menu.scroll_limit =
            (panel_y + header_h + revealed_height - batch.height + margin).max(0.0);
        self.hacks_menu.scroll = self.hacks_menu.scroll.min(self.hacks_menu.scroll_limit);
        let y = panel_y - self.hacks_menu.scroll.round();
        if interactive && self.hacks_menu.scroll_limit > 0.0 {
            widgets::scroll_area(
                [x, panel_y, w, (batch.height - panel_y).max(0.0)],
                self.hacks_menu.scroll,
                self.hacks_menu.scroll_limit,
            );
        }
        let start_panel = batch.vertices.len();
        let header = [x, y, w, header_h];
        let rtl = lang::bidirectional();
        let has_header_focus = focused(focus, header);
        let header_hot =
            interactive && (has_header_focus || ui::hovered(self.cursor, x, y, w, header_h));
        plate(
            batch,
            atlas,
            header,
            color(DARK.accent, opacity * if header_hot { 1.0 } else { 0.94 }),
        );
        let category_bounds = if rtl {
            [x + 18.0, y, w - 26.0, header_h]
        } else {
            [x + 8.0, y, w - 26.0, header_h]
        };
        draw_lines(
            batch,
            atlas,
            &category_lines,
            category_bounds,
            rtl,
            color(DARK.on_accent, opacity),
        );
        let cx = if rtl { x + 9.0 } else { x + w - 9.0 };
        let cy = y + header_h / 2.0;
        let dy = if self.hacks_menu.row.on { 1.0 } else { -1.0 };
        batch.fill_quad(
            atlas,
            [
                [cx - 3.0, cy - dy],
                [cx + 3.0, cy - dy],
                [cx, cy + 2.0 * dy],
                [cx, cy + 2.0 * dy],
            ],
            color(DARK.on_accent, opacity),
        );
        if interactive && y >= 0.0 && y + header_h <= batch.height {
            self.hacks_menu.targets[0] = Some(header);
            let state = lang::get(if self.hacks_menu.row.on {
                "horizon.hacks.expanded"
            } else {
                "horizon.hacks.collapsed"
            });
            register(
                &category,
                format!("{category}: {state}"),
                header,
                has_header_focus,
                None,
            );
            if has_header_focus {
                outline(batch, atlas, header, color(DARK.on_accent, opacity));
            }
        }

        let rows_top = y + header_h;
        let mut row_y = rows_top;
        let mut tooltip = None;
        let start_rows = batch.vertices.len();
        for (i, module) in Module::ALL.into_iter().enumerate() {
            let row_h = row_heights[i];
            let row = [x, row_y, w, row_h];
            let has_row_focus = focused(focus, row);
            let row_ready = interactive
                && self.hacks_menu.row.on
                && reveal >= 1.0
                && row_y >= 0.0
                && row_y + row_h <= batch.height;
            let hot = row_ready && (has_row_focus || ui::hovered(self.cursor, x, row_y, w, row_h));
            let active = module.enabled(&self.settings.extras);
            let highlight = &mut self.hacks_menu.highlight[i];
            highlight.set(hot, now, hover_duration);
            let hover = highlight.value(now, hover_duration);
            let accent = &mut self.hacks_menu.accent[i];
            accent.set(active, now, accent_duration);
            let accent = accent.value(now, accent_duration);
            if row_y >= rows_top + revealed_height {
                break;
            }
            plate(batch, atlas, row, color(DARK.surface, 0.88 * opacity));
            plate(batch, atlas, row, color(DARK.ink, 0.09 * opacity * hover));
            if accent > 0.0 {
                let edge = if rtl { x + w - 2.0 } else { x };
                batch.fill(
                    atlas,
                    edge,
                    row_y,
                    2.0,
                    row_h,
                    color(DARK.accent, opacity * accent),
                );
            }
            let label_h = if inline {
                row_h
            } else {
                8.0 + 9.0 * module_lines[i].len() as f32
            };
            draw_lines(
                batch,
                atlas,
                &module_lines[i],
                [x + 8.0, row_y, w - 16.0, label_h],
                rtl,
                color(DARK.ink, opacity),
            );
            let (status_y, status_h) = if inline {
                (row_y, row_h)
            } else {
                (row_y + label_h - 4.0, row_h - label_h)
            };
            let status_lines = if active { &on_lines } else { &off_lines };
            draw_lines(
                batch,
                atlas,
                status_lines,
                [x + 8.0, status_y, w - 16.0, status_h],
                if inline { !rtl } else { rtl },
                color(DARK.ink_soft, opacity),
            );
            if row_ready {
                self.hacks_menu.targets[i + 1] = Some(row);
                let label = &labels[i];
                let status = if active { &on } else { &off };
                let description = lang::get(module.labels().1);
                register(
                    label,
                    format!("{label}: {status}"),
                    row,
                    has_row_focus,
                    Some(description.clone()),
                );
                if hot && (has_row_focus || hover >= 0.95) {
                    tooltip = Some(description);
                }
                if has_row_focus {
                    outline(batch, atlas, row, color(DARK.accent, opacity));
                }
            }
            row_y += row_h;
        }
        batch.clip_since(start_rows, x, rows_top, x + w, rows_top + revealed_height);
        let help_y = rows_top + revealed_height + 4.0;
        let next_y = details(batch, atlas, &help, [x, help_y, w], rtl, opacity);
        if let Some(tooltip) = tooltip {
            details(batch, atlas, &tooltip, [x, next_y, w], rtl, opacity);
        }
        batch.clip_since(start_panel, x, 0.0, x + w, batch.height);
        self.draw_module_keybind(batch, focus);
    }

    fn draw_module_keybind(&mut self, batch: &mut HudBatch, focus: Option<Rect>) {
        let Some(editor) = self.hacks_menu.keybind_editor.as_mut() else {
            return;
        };
        let atlas = &self.gui.atlas;
        let bind = self.settings.extras.hack_keybind(editor.module);
        let title = lang::get(editor.module.labels().0);
        let status = lang::get(if bind.enabled {
            "options.on"
        } else {
            "options.off"
        });
        let toggle = Text::tr("horizon.hacks.keybind.enable", &[&status]);
        let key = match editor.capture {
            KeyCapture::Idle => Text::translate(
                "horizon.hacks.keybind.assign",
                &[keybinds::display_name(
                    bind.key.as_deref().unwrap_or("key.keyboard.unknown"),
                )],
            ),
            KeyCapture::Waiting => Text::tr("horizon.hacks.keybind.capture", &[]),
            KeyCapture::ReservedKey => Text::tr("horizon.hacks.keybind.reserved", &[]),
        };
        // X-Ray's height limit: a field and an explicit way back to no limit.
        let height = editor.height.as_ref().map(|height| {
            let shown = if height.draft.is_empty() {
                lang::get("horizon.hacks.xray.height.none")
            } else {
                height.draft.clone()
            };
            (
                Text::tr(
                    "horizon.hacks.xray.height",
                    &[Text::literal(shown.as_str())],
                ),
                height.draft.clone(),
                height.invalid,
                height.focused,
            )
        });
        let mut rows = vec![(toggle, true), (key, bind.enabled)];
        if let Some((label, ..)) = &height {
            rows.push((label.clone(), true));
            rows.push((Text::tr("horizon.hacks.xray.height.none", &[]), true));
        }
        rows.push((Text::tr("gui.done", &[]), true));
        let done_row = rows.len() - 1;
        let error_row = height.as_ref().is_some_and(|height| height.2);
        let (screen_width, screen_height) = (batch.width, batch.height);
        let width = (screen_width - 8.0).min(250.0);
        editor.targets = EditorTargets::default();
        if width <= 16.0 || screen_height < 56.0 {
            return;
        }
        let title_lines = lines(atlas, &title, width - 12.0);
        let title_height = (title_lines.len().max(1) as f32 * 9.0 + 8.0).min(screen_height - 46.0);
        let count = rows.len() + usize::from(error_row);
        let row_height = ((screen_height - title_height - 16.0) / count as f32 - 2.0).min(20.0);
        if row_height < 4.0 {
            return;
        }
        let step = row_height + 2.0;
        let panel_height = title_height + count as f32 * step + 8.0;
        let x = ((screen_width - width) * 0.5).round();
        let y = ((screen_height - panel_height) * 0.5).round();
        plate(
            batch,
            atlas,
            [0.0, 0.0, screen_width, screen_height],
            color(DARK.page, 0.55),
        );
        plate(
            batch,
            atlas,
            [x, y, width, panel_height],
            color(DARK.surface, 1.0),
        );
        outline(
            batch,
            atlas,
            [x, y, width, panel_height],
            color(DARK.accent, 0.8),
        );
        draw_lines(
            batch,
            atlas,
            &title_lines,
            [x + 6.0, y, width - 12.0, title_height],
            lang::bidirectional(),
            color(DARK.ink, 1.0),
        );
        let mut row_y = y + title_height;
        for (i, (label, active)) in rows.iter().enumerate() {
            let rect = [x + 6.0, row_y, width - 12.0, row_height];
            let [rx, ry, rw, rh] = rect;
            let has_focus = focused(focus, rect);
            let hover = ui::hovered(self.cursor, rx, ry, rw, rh) || has_focus;
            let field = height.as_ref().filter(|_| i == 2);
            if i == 0 {
                editor.targets.toggle = active.then_some(rect);
            } else if i == 1 {
                editor.targets.key = active.then_some(rect);
            } else if i == done_row {
                editor.targets.done = Some(rect);
            } else if let Some((_, value, ..)) = field {
                editor.targets.height = Some(rect);
                let message = lang::get("horizon.hacks.xray.height");
                ui::button_as(
                    batch, atlas, rx, ry, rw, rh, label, *active, hover,
                    |rect| {
                        Narratable::edit_box(message.clone(), value.clone(), rect)
                            .focused(has_focus)
                    },
                );
                if error_row {
                    let error = Text::tr("horizon.hacks.xray.height.error", &[]);
                    let error_rect = [x + 6.0, row_y + step, width - 12.0, row_height];
                    batch.text_styled(
                        atlas,
                        &error,
                        error_rect[0] + 2.0,
                        error_rect[1] + (error_rect[3] - 9.0) / 2.0,
                        color(0xFFFF5555, 1.0),
                        false,
                    );
                    row_y += step;
                }
            } else {
                editor.targets.clear = Some(rect);
            }
            if field.is_none() {
                ui::button_as(
                    batch, atlas, rx, ry, rw, rh, label, *active, hover,
                    |rect| Narratable::button(label.plain(), rect, *active).focused(has_focus),
                );
            }
            row_y += step;
        }
    }
}

impl MenuDrag {
    /// The position fractions a cursor gives this drag, within `travel`.
    fn live_at(&self, cursor: (f32, f32), travel: (f32, f32)) -> [Option<f32>; 2] {
        let fraction = |value: f32, travel: f32| {
            (travel > 0.0).then(|| (value.clamp(0.0, travel) / travel).clamp(0.0, 1.0))
        };
        [
            fraction(cursor.0 - self.grab.0, travel.0),
            fraction(cursor.1 - self.grab.1, travel.1),
        ]
    }
}

/// Appends what of `text` belongs to a signed integer (digits, a leading
/// minus) up to a 32-bit integer's length. True when the draft changed.
fn append_height(value: &mut String, text: &str) -> bool {
    let before = value.clone();
    for c in text.chars() {
        let allowed = c.is_ascii_digit() || (c == '-' && value.is_empty());
        if allowed && value.chars().count() < HEIGHT_MAX_CHARS {
            value.push(c);
        }
    }
    *value != before
}

fn lines(atlas: &HudAtlas, label: &str, width: f32) -> Vec<Text> {
    atlas
        .font
        .wrap_components(&Text::literal(label), width as i32)
}

/// Draw supporting text only if it fits below the controls.
fn details(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    label: &str,
    [x, y, w]: [f32; 3],
    rtl: bool,
    opacity: f32,
) -> f32 {
    let wrapped = lines(atlas, label, w - 12.0);
    let h = 8.0 + 9.0 * wrapped.len() as f32;
    if y + h <= batch.height {
        plate(
            batch,
            atlas,
            [x, y, w, h],
            color(DARK.surface, 0.88 * opacity),
        );
        draw_lines(
            batch,
            atlas,
            &wrapped,
            [x + 6.0, y, w - 12.0, h],
            rtl,
            color(DARK.ink_soft, opacity),
        );
    }
    y + h + 2.0
}

fn draw_lines(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    lines: &[Text],
    [x, y, w, h]: Rect,
    right: bool,
    color: u32,
) {
    let start = batch.vertices.len();
    let mut line_y = (y + (h - 9.0 * lines.len() as f32) / 2.0).round();
    for line in lines {
        let line_x = if right {
            x + w - HudBatch::text_width(atlas, &line.plain())
        } else {
            x
        };
        batch.text_styled(atlas, line, line_x, line_y, color, false);
        line_y += 9.0;
    }
    batch.clip_since(start, x, y, x + w, y + h);
}

fn color(rgb: u32, opacity: f32) -> u32 {
    rgb | ((opacity.clamp(0.0, 1.0) * 255.0).round() as u32) << 24
}

fn plate(batch: &mut HudBatch, atlas: &HudAtlas, [x, y, w, h]: Rect, color: u32) {
    batch.fill(atlas, x, y, w, h, color);
}

fn outline(batch: &mut HudBatch, atlas: &HudAtlas, [x, y, w, h]: Rect, color: u32) {
    for edge in [
        [x, y, w, 1.0],
        [x, y + h - 1.0, w, 1.0],
        [x, y, 1.0, h],
        [x + w - 1.0, y, 1.0, h],
    ] {
        plate(batch, atlas, edge, color);
    }
}

fn focused(focus: Option<Rect>, rect: Rect) -> bool {
    focus.is_some_and(|[x, y, w, h]| {
        ui::hovered(
            (x + w / 2.0, y + h / 2.0),
            rect[0],
            rect[1],
            rect[2],
            rect[3],
        )
    })
}

fn register(label: &str, title: String, rect: Rect, focused: bool, hint: Option<String>) {
    widgets::target(rect);
    widgets::record(label, rect, true);
    widgets::narratable(|| {
        let mut entry = Narratable::button(title, rect, true).focused(focused);
        entry.hint = hint;
        entry
    });
}

#[cfg(test)]
mod tests {
    use super::{HEIGHT_MAX_CHARS, MenuDrag, append_height};

    fn drag() -> MenuDrag {
        MenuDrag {
            grab: (10.0, 5.0),
            start: (0.0, 0.0),
            live: [None, None],
            moved: false,
        }
    }

    /// A dragged header remembers a fraction of the travel it has, so another
    /// window size puts it in the same relative place.
    #[test]
    fn a_drag_position_is_a_fraction_of_the_travel() {
        assert_eq!(
            drag().live_at((60.0, 55.0), (100.0, 50.0)),
            [Some(0.5), Some(1.0)]
        );
        // Past the travel it stays at its ends.
        assert_eq!(
            drag().live_at((200.0, -20.0), (100.0, 50.0)),
            [Some(1.0), Some(0.0)]
        );
        // No travel on a tiny window: no choice to remember.
        assert_eq!(drag().live_at((60.0, 55.0), (0.0, 0.0)), [None, None]);
    }

    /// The height field takes a signed integer as it is typed: a lone minus,
    /// digits after it, and no more than a 32-bit integer's length.
    #[test]
    fn the_height_field_takes_a_signed_integer() {
        let mut value = String::new();
        append_height(&mut value, "-");
        assert_eq!(value, "-");
        append_height(&mut value, "7");
        assert_eq!(value, "-7");
        // A minus inside the number, letters and spaces do not go in.
        append_height(&mut value, "1-2 x");
        assert_eq!(value, "-712");
        let mut value = String::new();
        append_height(&mut value, "123456789012");
        assert_eq!(value.chars().count(), HEIGHT_MAX_CHARS);
    }
}
