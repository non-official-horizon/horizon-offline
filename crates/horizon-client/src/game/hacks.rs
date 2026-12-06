//! The live, non-pausing module menu. The client owns all input and rendering.
use super::{Game, Screen};
use horizon_client::{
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

#[derive(Default)]
pub(super) struct Menu {
    panel: Transition,
    row: Transition,
    highlight: Transition,
    accent: Transition,
    targets: [Option<Rect>; 2],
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
            self.hacks_menu.highlight = Transition::default();
            self.hacks_menu.accent = Transition {
                on: self.settings.extras.auto_sprint,
                ..Transition::default()
            };
            self.hacks_menu.targets = [None; 2];
            self.hacks_menu.scroll = 0.0;
            self.hacks_menu.scroll_limit = 0.0;
            self.screen = Screen::Hacks;
            self.keys.clear();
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
            self.hacks_menu.targets = [None; 2];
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
            self.hacks_menu.targets = [None; 2];
            self.pad_clear_focus();
            self.screen = Screen::Playing;
            if available {
                self.capture(true);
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
            self.screen = Screen::Playing;
            self.hacks_menu.targets = [None; 2];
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
    pub(super) fn hacks_keyboard(&mut self, key: KeyCode, pressed: bool, repeat: bool) -> bool {
        let was_open = self.screen == Screen::Hacks;
        self.update_hacks_menu(Instant::now());
        if !pressed {
            return self.hacks_menu.consumed.remove(&key);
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
            self.hacks_menu.consumed.insert(key);
        }
        false
    }

    pub(super) fn hacks_pointer(&mut self, event: &WindowEvent) -> bool {
        match event {
            WindowEvent::MouseInput { state, button, .. } => {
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
                        self.hacks_menu.targets[1] = None;
                    } else {
                        self.settings.extras.auto_sprint = !self.settings.extras.auto_sprint;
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
                    self.hacks_menu.targets = [None; 2];
                }
                true
            }
            WindowEvent::Resized(_) => {
                self.hacks_menu.targets = [None; 2];
                false
            }
            WindowEvent::KeyboardInput { event, .. } => event.state == ElementState::Pressed,
            _ => false,
        }
    }

    pub(super) fn draw_hacks_menu(&mut self, batch: &mut HudBatch) {
        self.hacks_menu.targets = [None; 2];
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
        let module = lang::get("horizon.hacks.auto_sprint");
        let active = self.settings.extras.auto_sprint;
        let on = lang::get("options.on");
        let off = lang::get("options.off");
        let status = if active { &on } else { &off };
        let inline_width = HudBatch::text_width(atlas, &module)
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
        let module_lines = lines(atlas, &module, w - 16.0);
        let on_lines = lines(atlas, &on, w - 16.0);
        let off_lines = lines(atlas, &off, w - 16.0);
        let status_lines = if active { &on_lines } else { &off_lines };
        let row_h = if inline {
            24.0
        } else {
            8.0 + 9.0 * (module_lines.len() + on_lines.len().max(off_lines.len())) as f32
        };
        self.hacks_menu.scroll_limit =
            (panel_y + header_h + row_h * reveal - batch.height + margin).max(0.0);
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

        let row_y = y + header_h;
        let row = [x, row_y, w, row_h];
        let has_row_focus = focused(focus, row);
        let row_ready = interactive
            && self.hacks_menu.row.on
            && reveal >= 1.0
            && row_y >= 0.0
            && row_y + row_h <= batch.height;
        let hot = row_ready && (has_row_focus || ui::hovered(self.cursor, x, row_y, w, row_h));
        self.hacks_menu.highlight.set(hot, now, hover_duration);
        self.hacks_menu.accent.set(active, now, accent_duration);
        let hover = self.hacks_menu.highlight.value(now, hover_duration);
        let accent = self.hacks_menu.accent.value(now, accent_duration);
        if reveal > 0.0 {
            let start = batch.vertices.len();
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
                8.0 + 9.0 * module_lines.len() as f32
            };
            draw_lines(
                batch,
                atlas,
                &module_lines,
                [x + 8.0, row_y, w - 16.0, label_h],
                rtl,
                color(DARK.ink, opacity),
            );
            let (status_y, status_h) = if inline {
                (row_y, row_h)
            } else {
                (row_y + label_h - 4.0, row_h - label_h)
            };
            draw_lines(
                batch,
                atlas,
                status_lines,
                [x + 8.0, status_y, w - 16.0, status_h],
                if inline { !rtl } else { rtl },
                color(DARK.ink_soft, opacity),
            );
            if row_ready {
                self.hacks_menu.targets[1] = Some(row);
                register(
                    &module,
                    format!("{module}: {status}"),
                    row,
                    has_row_focus,
                    Some(lang::get("horizon.hacks.auto_sprint.tooltip")),
                );
                if has_row_focus {
                    outline(batch, atlas, row, color(DARK.accent, opacity));
                }
            }
            batch.clip_since(
                start,
                x,
                row_y,
                x + w,
                (row_y + row_h * reveal).min(batch.height),
            );
        }
        let help_y = row_y + row_h * reveal + 4.0;
        let next_y = details(batch, atlas, &help, [x, help_y, w], rtl, opacity);
        if row_ready && (has_row_focus || hover >= 0.95) {
            details(
                batch,
                atlas,
                &lang::get("horizon.hacks.auto_sprint.tooltip"),
                [x, next_y, w],
                rtl,
                opacity,
            );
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
