//! The live, non-pausing module menu. The client owns all input and rendering.
use super::{Game, Screen, Source};
use horizon_client::{
    extras::Extras,
    hud::{HudAtlas, HudBatch},
    keybinds::{self, HACKS_MENU},
    lang,
    text::Text,
    ui,
    widgets::{self, Narratable, ScreenInfo},
};
use horizon_theme::{DARK, ease_out_cubic};
use std::{collections::HashSet, time::Instant};
use winit::{
    event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent},
    keyboard::KeyCode,
};

type Rect = [f32; 4];

#[derive(Clone, Copy)]
enum Module {
    AutoSprint,
    InventoryWalk,
}

impl Module {
    const ALL: [Self; 2] = [Self::AutoSprint, Self::InventoryWalk];

    fn labels(self) -> (&'static str, &'static str) {
        match self {
            Self::AutoSprint => (
                "horizon.hacks.auto_sprint",
                "horizon.hacks.auto_sprint.tooltip",
            ),
            Self::InventoryWalk => (
                "horizon.hacks.inventory_walk",
                "horizon.hacks.inventory_walk.tooltip",
            ),
        }
    }

    fn enabled(self, extras: &Extras) -> bool {
        match self {
            Self::AutoSprint => extras.auto_sprint,
            Self::InventoryWalk => extras.inventory_walk,
        }
    }

    fn toggle(self, extras: &mut Extras) {
        let setting = match self {
            Self::AutoSprint => &mut extras.auto_sprint,
            Self::InventoryWalk => &mut extras.inventory_walk,
        };
        *setting = !*setting;
    }
}

const TARGET_COUNT: usize = 1 + Module::ALL.len();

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
            self.hacks_menu.targets = [None; TARGET_COUNT];
            self.pad_clear_focus();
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
            self.hacks_menu.targets = [None; TARGET_COUNT];
            self.pad_clear_focus();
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
        if self.screen == Screen::Hacks {
            self.keys.clear();
            self.screen = Screen::Playing;
            self.hacks_menu.targets = [None; TARGET_COUNT];
            self.pad_clear_focus();
        }
    }

    pub(super) fn release_hacks_keys(&mut self) {
        self.hacks_menu.consumed.clear();
    }

    pub(super) fn hacks_consumed_key(&self, key: KeyCode) -> bool {
        self.hacks_menu.consumed.contains(&key)
    }

    /// Resolve the menu's physical key before the shared vanilla mappings.
    pub(super) fn hacks_keyboard(
        &mut self,
        key: KeyCode,
        pressed: bool,
        repeat: bool,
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
        if repeat {
            return self.hacks_consumed_key(key) || was_open;
        }
        let binding = keybinds::key_name(key) == Some(self.settings.keys.get(HACKS_MENU));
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
            if self.map_hacks_movement(key, true, source) {
                return true;
            }
            self.hacks_menu.consumed.insert(key);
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
                if (*state, *button) == (ElementState::Pressed, MouseButton::Left)
                    && let Some(index) = self.hacks_menu.targets.iter().position(|target| {
                        target.is_some_and(|[x, y, w, h]| ui::hovered(self.cursor, x, y, w, h))
                    })
                {
                    self.audio.play_button_click();
                    if index == 0 {
                        let duration = self.hacks_duration(0.14);
                        let row = &mut self.hacks_menu.row;
                        row.set(!row.on, Instant::now(), duration);
                        self.hacks_menu.targets[1..].fill(None);
                    } else {
                        Module::ALL[index - 1].toggle(&mut self.settings.extras);
                        if let Some(dir) = Self::options_path().parent() {
                            self.settings.save_extras(dir);
                        }
                    }
                }
                true
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if self.hacks_menu.panel.on && self.hacks_menu.scroll_limit > 0.0 {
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
        let interactive = self.hacks_menu.panel.on && opacity >= 0.7;
        let focus = self.pad_focus_rect();
        let atlas = &self.gui.atlas;
        let category = lang::get("key.category.minecraft.movement");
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
        widgets::begin_screen(|| ScreenInfo::new("hacks", lang::get("horizon.hacks.key")));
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
        let panel_y = (margin - (1.0 - opacity) * 8.0).round();
        let wanted = inline_width
            .max(HudBatch::text_width(atlas, &category) + 32.0)
            .max(158.0);
        let (x, w) = (margin, wanted.min(batch.width - 2.0 * margin));
        if w <= 28.0 {
            return;
        }
        let category_lines = lines(atlas, &category, w - 26.0);
        let header_h = (4.0 + category_lines.len() as f32 * 9.0).max(22.0);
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
                [x, 0.0, w, batch.height],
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
    }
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
