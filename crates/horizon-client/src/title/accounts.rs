use super::{Action, Button, HudAtlas, HudBatch, Mode, Title, centered, lang};
use crate::{text::Text, ui, widgets};
use horizon_account_manager::{Change, Error, Manager};

pub(super) const OPEN: u8 = 90;
pub(super) const BACK: u8 = 91;
const ADD: u8 = 92;
const USE: u8 = 93;
const REMOVE: u8 = 94;
const PREVIOUS: u8 = 95;
const NEXT: u8 = 96;
const ROW: u8 = 100;
const ROWS: usize = 4;
pub(super) const USERNAME: crate::clipboard::FieldId = ("offline_accounts.username", 0);

#[derive(Clone, Debug)]
pub struct Screen {
    accounts: Vec<String>,
    active: String,
    default: String,
    selected: Option<String>,
    first: usize,
    pub(super) draft: String,
    pub(super) field_focused: bool,
    error: Option<Error>,
    read_only: bool,
}

impl Title {
    pub fn with_accounts(mut self, available: bool) -> Self {
        self.accounts_available = available;
        self
    }

    pub fn open_accounts(&mut self, manager: &Manager, active: String) {
        let selected = manager.accounts().iter().position(|name| *name == active);
        self.mode = Mode::Accounts(Screen {
            accounts: manager.accounts().to_vec(),
            default: manager.default_name().to_owned(),
            selected: selected.map(|_| active.clone()),
            first: selected.unwrap_or(0).saturating_sub(ROWS - 1),
            active,
            draft: String::new(),
            field_focused: false,
            error: manager.read_error().cloned(),
            read_only: manager.read_error().is_some(),
        });
        self.focused_button = None;
        *self.caret.get_mut() = Default::default();
    }

    pub fn accounts_changed(
        &mut self,
        manager: &Manager,
        active: String,
        change: &Change,
        result: Result<(), Error>,
    ) {
        let Mode::Accounts(screen) = &mut self.mode else {
            return;
        };
        screen.error = result.err();
        if screen.error.is_some() {
            return;
        }
        screen.accounts = manager.accounts().to_vec();
        screen.default = manager.default_name().to_owned();
        screen.active = active;
        match change {
            Change::Add(name) | Change::Use(name) => {
                screen.selected = Some(name.clone());
                if let Some(index) = screen.accounts.iter().position(|saved| saved == name) {
                    screen.first = screen.first.clamp(index.saturating_sub(ROWS - 1), index);
                }
            }
            Change::Remove(_) => screen.selected = None,
        }
        if matches!(change, Change::Add(_)) {
            screen.draft.clear();
        }
        screen.first = screen.first.min(screen.accounts.len().saturating_sub(ROWS));
        if matches!(change, Change::Use(_) | Change::Remove(_)) {
            self.focused_button = None;
        }
    }
}

impl Screen {
    fn layout(w: f32, h: f32) -> (f32, f32, f32) {
        let width = (w - 16.0).clamp(1.0, 312.0);
        let top = ((h - 235.0) / 2.0).floor().max(1.0);
        (((w - width) / 2.0).floor(), top, width)
    }

    pub(super) fn field(w: f32, h: f32) -> [f32; 4] {
        let (x, top, width) = Self::layout(w, h);
        [x, top + 169.0, (width - 99.0).max(1.0), 20.0]
    }

    pub(super) fn buttons(&self, w: f32, h: f32) -> Vec<Button> {
        let (x, top, width) = Self::layout(w, h);
        let button = |x, y, w, label, enabled, id| Button {
            x,
            y,
            w,
            label,
            enabled,
            id,
            icon: None,
            trailing: None,
            action: (id == BACK).then_some(widgets::Action::Back),
        };
        let mut buttons = Vec::new();
        for (row, name) in self.accounts.iter().skip(self.first).take(ROWS).enumerate() {
            let key = if name == &self.active {
                "horizon.accounts.active_row"
            } else if name == &self.default {
                "horizon.accounts.default_row"
            } else {
                "horizon.accounts.row"
            };
            let label = Text::tr(key, &[name]).plain();
            let label = if Some(name) == self.selected.as_ref() {
                Text::tr("horizon.accounts.selected_row", &[&label]).plain()
            } else {
                label
            };
            buttons.push(button(
                x,
                top + 42.0 + row as f32 * 22.0,
                width,
                label,
                true,
                ROW + row as u8,
            ));
        }
        let half = (width - 4.0) / 2.0;
        let third = (width - 8.0) / 3.0;
        let selected = self.selected.as_ref();
        buttons.extend([
            button(
                x,
                top + 132.0,
                half,
                lang::get("horizon.accounts.previous"),
                self.first > 0,
                PREVIOUS,
            ),
            button(
                x + half + 4.0,
                top + 132.0,
                half,
                lang::get("horizon.accounts.next"),
                self.first + ROWS < self.accounts.len(),
                NEXT,
            ),
            button(
                x + width - 95.0,
                top + 169.0,
                95.0,
                lang::get("horizon.accounts.add"),
                !self.read_only,
                ADD,
            ),
            button(
                x,
                top + 214.0,
                third,
                lang::get("horizon.accounts.use"),
                !self.read_only && selected.is_some(),
                USE,
            ),
            button(
                x + third + 4.0,
                top + 214.0,
                third,
                lang::get("horizon.accounts.remove"),
                !self.read_only
                    && selected.is_some_and(|name| name != &self.active && name != &self.default),
                REMOVE,
            ),
            button(
                x + 2.0 * (third + 4.0),
                top + 214.0,
                third,
                lang::get("gui.back"),
                true,
                BACK,
            ),
        ]);
        buttons
    }

    pub(super) fn draw(
        &self,
        batch: &mut HudBatch,
        atlas: &HudAtlas,
        caret: &mut ui::Caret,
        started: std::time::Instant,
    ) {
        let (w, h) = (batch.width.ceil(), batch.height.ceil());
        let (x, top, width) = Self::layout(w, h);
        ui::menu_background(batch, atlas, 0.0, 0.0, w, h, false);
        centered(
            atlas,
            batch,
            &lang::get("horizon.accounts.title"),
            top + 2.0,
            u32::MAX,
        );
        let active = Text::tr("horizon.accounts.active", &[&self.active]).plain();
        centered(atlas, batch, &active, top + 17.0, u32::MAX);
        centered(
            atlas,
            batch,
            &lang::get("horizon.accounts.shared_world"),
            top + 29.0,
            u32::MAX,
        );
        let label = lang::get("horizon.accounts.username");
        batch.text(atlas, &label, x, top + 157.0, u32::MAX, true);
        if !self.read_only {
            caret.draw(
                batch,
                atlas,
                (USERNAME, &self.draft, 16),
                Self::field(w, h),
                self.field_focused,
                started,
            );
            widgets::name_last_edit_box(|| label);
        }
        let hint = self
            .error
            .as_ref()
            .map_or("horizon.accounts.remove_hint", error_key);
        let text = Text::translate(hint, &[]);
        for (index, line) in atlas.font.split(&text, width).iter().take(2).enumerate() {
            batch.text_styled(
                atlas,
                line,
                x,
                top + 191.0 + index as f32 * 9.0,
                u32::MAX,
                true,
            );
        }
    }

    pub(super) fn narration(&self) -> String {
        let mut text = format!(
            "{}. {}",
            lang::get("horizon.accounts.title"),
            Text::tr("horizon.accounts.active", &[&self.active]).plain()
        );
        if let Some(error) = &self.error {
            text.push_str(". ");
            text.push_str(&lang::get(error_key(error)));
        }
        text
    }

    fn shift(&mut self, delta: isize) {
        self.first = self
            .first
            .saturating_add_signed(delta)
            .min(self.accounts.len().saturating_sub(ROWS));
    }

    pub(super) fn wheel(&mut self, delta: f32, cursor: (f32, f32), (w, h): (f32, f32)) -> bool {
        let (x, top, width) = Self::layout(w.ceil(), h.ceil());
        if delta == 0.0 || !ui::hovered(cursor, x, top + 42.0, width, 88.0) {
            return false;
        }
        let before = self.first;
        self.shift(if delta > 0.0 { -1 } else { 1 });
        before != self.first
    }

    pub(super) fn click(
        &mut self,
        cursor: (f32, f32),
        (w, h): (f32, f32),
        hit: Option<u8>,
    ) -> Action {
        let [x, y, width, height] = Self::field(w, h);
        self.field_focused =
            hit.is_none() && !self.read_only && ui::hovered(cursor, x, y, width, height);
        match hit {
            Some(ADD) => return Action::Account(Change::Add(self.draft.clone())),
            Some(USE | REMOVE) => {
                if let Some(name) = self.selected.clone() {
                    return Action::Account(if hit == Some(USE) {
                        Change::Use(name)
                    } else {
                        Change::Remove(name)
                    });
                }
            }
            Some(PREVIOUS) => self.shift(-(ROWS as isize)),
            Some(NEXT) => self.shift(ROWS as isize),
            Some(id) if id >= ROW => {
                self.selected = self
                    .accounts
                    .get(self.first + usize::from(id - ROW))
                    .cloned();
            }
            _ => {}
        }
        Action::None
    }

    pub(super) fn tab(&mut self, reverse: bool, enabled: &[u8], focus: &mut Option<u8>) {
        // Put the username field immediately before Add in the tab order.
        let mut targets: Vec<_> = enabled.iter().copied().map(Some).collect();
        if let Some(add) = targets.iter().position(|id| *id == Some(ADD)) {
            targets.insert(add, None);
        }
        let current = targets
            .iter()
            .position(|target| target.is_none() == self.field_focused && *target == *focus);
        let index = match (current, reverse) {
            (Some(index), false) => (index + 1) % targets.len(),
            (Some(index), true) => (index + targets.len() - 1) % targets.len(),
            (None, false) => 0,
            (None, true) => targets.len() - 1,
        };
        *focus = targets[index];
        self.field_focused = focus.is_none();
    }
}

fn error_key(error: &Error) -> &'static str {
    match error {
        Error::InvalidName => "horizon.accounts.invalid_name",
        Error::AlreadySaved => "horizon.accounts.duplicate",
        Error::MissingAccount => "horizon.accounts.missing",
        Error::ActiveAccount => "horizon.accounts.remove_active",
        Error::InvalidFile => "horizon.accounts.invalid_file",
        Error::Storage => "horizon.accounts.storage_error",
    }
}
