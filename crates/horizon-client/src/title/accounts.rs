use super::{Action, Button, HudAtlas, HudBatch, Mode, Title, centered, lang};
use crate::{
    hud_layout, screen_draw, tab_list,
    text::{GREEN, Text, WHITE},
    ui, widgets,
};
use horizon_account_manager::{Change, Error, Manager};
use horizon_protocol::crypto::{offline_uuid, uuid_string};
use std::cell::Cell;

pub(super) const OPEN: u8 = 90;
pub(super) const BACK: u8 = 91;
pub(super) const ADD: u8 = 92;
pub(super) const USE: u8 = 93;
const REMOVE: u8 = 94;
const SAVE: u8 = 95;
const CONFIRM: u8 = 96;
const ROW_HEIGHT: f32 = 36.0;
pub(super) const USERNAME: crate::clipboard::FieldId = ("offline_accounts.username", 0);

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(super) enum Page {
    List,
    Add,
    Confirm,
}

#[derive(Clone, Debug)]
struct Account {
    name: String,
    uuid: String,
    skin: &'static str,
}

fn entries(manager: &Manager) -> Vec<Account> {
    manager
        .accounts()
        .iter()
        .map(|name| {
            let id = offline_uuid(name);
            Account {
                name: name.clone(),
                uuid: uuid_string(id),
                skin: tab_list::default_skin(id),
            }
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct Screen {
    accounts: Vec<Account>,
    active: String,
    default: String,
    selected: Option<usize>,
    scroll: Cell<ui::Scroll>,
    reveal_selection: Cell<bool>,
    pub(super) page: Page,
    pub(super) draft: String,
    pub(super) field_focused: bool,
    error: Option<Error>,
    read_only: bool,
    in_world: bool,
    world_exit: Option<&'static str>,
}

struct Layout {
    left: f32,
    width: f32,
    top: f32,
    bottom: f32,
    buttons_y: f32,
}

impl Layout {
    fn new(w: f32, h: f32) -> Self {
        let width = (w - 20.0).clamp(4.0, 308.0);
        let top = 25.0;
        let buttons_y = h - 36.0;
        Self {
            left: ((w - width) / 2.0).floor(),
            width,
            top,
            bottom: (h - 58.0).max(top + 40.0).min((buttons_y - 2.0).max(top)),
            buttons_y,
        }
    }

    fn row_y(&self, index: usize) -> f32 {
        self.top + 2.0 + index as f32 * ROW_HEIGHT
    }

    fn scrollbar_x(&self) -> f32 {
        self.left + self.width + 3.0
    }
}

impl Title {
    pub fn with_accounts(mut self, available: bool) -> Self {
        self.accounts_available = available;
        self
    }

    pub fn open_accounts(
        &mut self,
        manager: &Manager,
        active: String,
        in_world: bool,
        world_exit: Option<&'static str>,
    ) {
        self.mode = Mode::Accounts(Screen {
            selected: manager.accounts().iter().position(|name| *name == active),
            accounts: entries(manager),
            default: manager.default_name().to_owned(),
            active,
            scroll: Cell::default(),
            reveal_selection: Cell::new(true),
            page: Page::List,
            draft: String::new(),
            field_focused: false,
            error: manager.read_error().cloned(),
            read_only: manager.read_error().is_some(),
            in_world,
            world_exit,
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
        screen.accounts = entries(manager);
        screen.default = manager.default_name().to_owned();
        screen.active = active;
        screen.selected = match change {
            Change::Add(name) | Change::Use(name) => screen
                .accounts
                .iter()
                .position(|account| account.name == *name),
            Change::Remove(_) => None,
        };
        screen.reveal_selection.set(true);
        screen.close_page();
        self.focused_button = None;
    }
}

impl Screen {
    fn title_key(&self) -> &'static str {
        match self.page {
            Page::List => "horizon.accounts.title",
            Page::Add => "horizon.accounts.add",
            Page::Confirm => "horizon.accounts.confirm",
        }
    }

    fn content_height(&self) -> f32 {
        4.0 + self.accounts.len() as f32 * ROW_HEIGHT
    }

    fn scroll(&self, layout: &Layout) -> ui::Scroll {
        let mut scroll = self.scroll.get();
        if self.reveal_selection.replace(false)
            && let Some(index) = self.selected
        {
            let y = layout.row_y(index);
            let last = y - layout.top;
            let first = (y + ROW_HEIGHT - layout.bottom).clamp(0.0, last);
            scroll.amount = scroll.amount.clamp(first, last);
        }
        scroll.clamp(layout.top, layout.bottom, self.content_height());
        self.scroll.set(scroll);
        scroll
    }

    pub(super) fn field(w: f32, h: f32) -> [f32; 4] {
        let width = (w - 20.0).clamp(1.0, 200.0);
        [
            ((w - width) / 2.0).floor(),
            (h / 2.0).floor() - 16.0,
            width,
            20.0,
        ]
    }

    pub(super) fn buttons(&self, w: f32, h: f32) -> Vec<Button> {
        let layout = Layout::new(w, h);
        let selected = self.selected.and_then(|i| self.accounts.get(i));
        let can_use =
            !self.read_only && selected.is_some_and(|account| account.name != self.active);
        let can_delete = !self.read_only
            && selected
                .is_some_and(|account| account.name != self.active && account.name != self.default);
        let footer: &[(u8, &str, bool, f32)] = match self.page {
            Page::List => &[
                (USE, "horizon.accounts.use", can_use, 74.0),
                (ADD, "horizon.accounts.add_local", !self.read_only, 118.0),
                (REMOVE, "horizon.accounts.remove", can_delete, 52.0),
                (BACK, "gui.cancel", true, 52.0),
            ],
            Page::Add => &[
                (SAVE, "horizon.accounts.add_local", true, 118.0),
                (BACK, "gui.cancel", true, 100.0),
            ],
            Page::Confirm => &[
                (
                    CONFIRM,
                    self.world_exit.unwrap_or("horizon.accounts.use"),
                    can_use,
                    100.0,
                ),
                (BACK, "gui.cancel", true, 100.0),
            ],
        };
        let gap = 4.0;
        let gaps = (footer.len() - 1) as f32 * gap;
        let preferred: f32 = footer.iter().map(|button| button.3).sum();
        let scale = ((layout.width - gaps) / preferred).clamp(0.0, 1.0);
        let button_width = |width: f32| (width * scale).floor().max(1.0);
        let total: f32 = footer.iter().map(|button| button_width(button.3)).sum();
        let mut x = ((w - total - gaps) / 2.0).floor();
        footer
            .iter()
            .map(|&(id, label, enabled, preferred_width)| {
                let width = button_width(preferred_width);
                let button = Button {
                    x,
                    y: layout.buttons_y,
                    w: width,
                    label: lang::get(label),
                    enabled,
                    id,
                    icon: None,
                    trailing: None,
                    action: (id == BACK).then_some(widgets::Action::Cancel),
                };
                x += width + gap;
                button
            })
            .collect()
    }

    pub(super) fn draw(
        &self,
        batch: &mut HudBatch,
        atlas: &HudAtlas,
        caret: &mut ui::Caret,
        started: std::time::Instant,
        cursor: (f32, f32),
    ) {
        let (w, h) = (batch.width.ceil(), batch.height.ceil());
        let layout = Layout::new(w, h);
        // A filtered-out texture leaves the renderer's blurred backdrop visible.
        ui::tiled(
            batch,
            atlas,
            ui::menu_background_sprite(self.in_world),
            0.0,
            0.0,
            w,
            h,
            32.0,
            u32::MAX,
        );
        centered(atlas, batch, &lang::get(self.title_key()), 12.0, u32::MAX);
        match self.page {
            Page::List => self.draw_list(batch, atlas, &layout, cursor),
            Page::Add => {
                let rect = Self::field(w, h);
                let label = lang::get("horizon.accounts.username");
                batch.text(atlas, &label, rect[0], rect[1] - 12.0, u32::MAX, true);
                caret.draw(
                    batch,
                    atlas,
                    (USERNAME, &self.draft, 16),
                    rect,
                    self.field_focused,
                    started,
                );
                widgets::name_last_edit_box(|| label);
            }
            Page::Confirm => {
                if let Some(account) = self.selected.and_then(|i| self.accounts.get(i)) {
                    centered(
                        atlas,
                        batch,
                        &account.name,
                        (h / 2.0).floor() - 8.0,
                        u32::MAX,
                    );
                }
            }
        }
        if let Some(error) = &self.error {
            let text = Text::translate(error_key(error), &[]);
            let y = if self.page == Page::Add {
                Self::field(w, h)[1] + 26.0
            } else {
                layout.bottom + 2.0
            };
            let lines = ((layout.buttons_y - y) / 9.0).clamp(0.0, 2.0) as usize;
            for (i, line) in atlas
                .font
                .split(&text, layout.width)
                .iter()
                .take(lines)
                .enumerate()
            {
                centered(atlas, batch, &line.plain(), y + i as f32 * 9.0, u32::MAX);
            }
        }
    }

    fn draw_list(
        &self,
        batch: &mut HudBatch,
        atlas: &HudAtlas,
        layout: &Layout,
        cursor: (f32, f32),
    ) {
        ui::list_background(batch, atlas, layout.top, layout.bottom, self.in_world);
        let start = batch.vertices.len();
        let offset = self.scroll(layout).amount.trunc();
        let width = layout.width - 2.0;
        let x = layout.left + 1.0;
        let measure = screen_draw::Measure(&atlas.font);
        let available = (width - 40.0) as i32;
        let hovered = self.row_at(layout, cursor);
        widgets::narratable(|| {
            let row = |i: usize| {
                let account = &self.accounts[i];
                let label = if account.name == self.active {
                    Text::tr("horizon.accounts.active_row", &[&account.name]).plain()
                } else if account.name == self.default {
                    Text::tr("horizon.accounts.default_row", &[&account.name]).plain()
                } else {
                    account.name.clone()
                };
                widgets::Row::new(i, format!("{label}. {}", account.uuid))
            };
            widgets::Narratable::list(
                widgets::ListKind::Object,
                self.accounts.len(),
                hovered.map(row),
                self.selected.map(row),
                [x, layout.top, width, layout.bottom - layout.top],
            )
            .key(widgets::key_of(&"offline_accounts/list"))
        });
        let first = ((offset - 2.0).max(0.0) / ROW_HEIGHT) as usize;
        let mut faces = Vec::with_capacity(2);
        for (i, account) in self.accounts.iter().enumerate().skip(first) {
            let y = layout.row_y(i) - offset;
            if y >= layout.bottom {
                break;
            }
            let rect = [
                x,
                y.max(layout.top),
                width,
                (y + ROW_HEIGHT).min(layout.bottom) - y.max(layout.top),
            ];
            if rect[3] <= 0.0 {
                continue;
            }
            widgets::record_as(&account.name, rect, true, widgets::Kind::Row);
            widgets::target_as(rect, widgets::Kind::Row);
            widgets::widget_cursor(hovered == Some(i), true);
            if self.selected == Some(i) {
                batch.fill(atlas, x, y, width, ROW_HEIGHT, u32::MAX);
                batch.fill(
                    atlas,
                    x + 1.0,
                    y + 1.0,
                    width - 2.0,
                    ROW_HEIGHT - 2.0,
                    0xFF000000,
                );
            }
            tab_list::face(
                &mut faces,
                account.skin,
                x as i32 + 3,
                y as i32 + 2,
                32,
                true,
                false,
                u32::MAX,
            );
            hud_layout::paint(batch, atlas, &faces);
            faces.clear();
            let name = Text::literal(account.name.as_str());
            let name = if account.name == self.active {
                Text::translate("horizon.accounts.active_row", &[name.with_color(WHITE)])
                    .with_color(GREEN)
            } else {
                name
            };
            for (text, dy, color) in [
                (name, 3.0, u32::MAX),
                (Text::literal(account.uuid.as_str()), 14.0, 0xFF808080),
            ] {
                let text = if measure.width(&text) > available {
                    screen_draw::clip(&measure, &text, available)
                } else {
                    text
                };
                batch.text_styled(atlas, &text, x + 37.0, y + dy, color, true);
            }
        }
        batch.clip_since(start, x, layout.top, x + width, layout.bottom);
        ui::separators(batch, atlas, layout.top, layout.bottom, self.in_world);
        if layout.bottom - layout.top >= 40.0 {
            ui::scrollbar(
                batch,
                atlas,
                layout.scrollbar_x(),
                layout.top,
                layout.bottom,
                self.content_height(),
                offset,
            );
        }
    }

    pub(super) fn narration(&self) -> String {
        let mut text = lang::get(self.title_key());
        if self.page == Page::List {
            text.push_str(". ");
            text.push_str(&Text::tr("horizon.accounts.active", &[&self.active]).plain());
        }
        if let Some(error) = &self.error {
            text.push_str(". ");
            text.push_str(&lang::get(error_key(error)));
        }
        text
    }

    pub(super) fn wheel(&mut self, delta: f32, cursor: (f32, f32), (w, h): (f32, f32)) {
        let layout = Layout::new(w.ceil(), h.ceil());
        if self.page == Page::List && (layout.top..layout.bottom).contains(&cursor.1) {
            let mut scroll = self.scroll(&layout);
            scroll.wheel(
                delta,
                ROW_HEIGHT / 2.0,
                layout.top,
                layout.bottom,
                self.content_height(),
            );
            self.scroll.set(scroll);
        }
    }

    pub(super) fn drag(&mut self, y: f32, (w, h): (f32, f32)) {
        let layout = Layout::new(w.ceil(), h.ceil());
        let mut scroll = self.scroll(&layout);
        if layout.bottom - layout.top >= 40.0 {
            scroll.drag(y, layout.top, layout.bottom, self.content_height());
        } else {
            scroll.release();
        }
        self.scroll.set(scroll);
    }

    pub(super) fn release(&mut self) {
        self.scroll.get_mut().release();
    }

    fn row_at(&self, layout: &Layout, cursor: (f32, f32)) -> Option<usize> {
        if self.page != Page::List
            || !ui::hovered(
                cursor,
                layout.left + 1.0,
                layout.top,
                layout.width - 2.0,
                layout.bottom - layout.top,
            )
        {
            return None;
        }
        let y = cursor.1 + self.scroll(layout).amount.trunc() - layout.row_y(0);
        let index = (y / ROW_HEIGHT) as usize;
        (y >= 0.0 && index < self.accounts.len()).then_some(index)
    }

    pub(super) fn select_at(&mut self, cursor: (f32, f32), (w, h): (f32, f32)) -> bool {
        if let Some(index) = self.row_at(&Layout::new(w.ceil(), h.ceil()), cursor) {
            self.selected = Some(index);
            true
        } else {
            false
        }
    }

    pub(super) fn move_selection(&mut self, up: bool, (w, h): (f32, f32)) -> bool {
        if self.page != Page::List || self.accounts.is_empty() {
            return false;
        }
        let index = self.selected.map_or(0, |i| {
            if up {
                i.saturating_sub(1)
            } else {
                (i + 1).min(self.accounts.len() - 1)
            }
        });
        self.selected = Some(index);
        self.reveal_selection.set(true);
        self.scroll(&Layout::new(w.ceil(), h.ceil()));
        true
    }

    pub(super) fn click(
        &mut self,
        cursor: (f32, f32),
        (w, h): (f32, f32),
        hit: Option<u8>,
        focus: &mut Option<u8>,
    ) -> Action {
        let [x, y, width, height] = Self::field(w, h);
        self.field_focused =
            self.page == Page::Add && hit.is_none() && ui::hovered(cursor, x, y, width, height);
        match hit {
            Some(ADD) => {
                self.page = Page::Add;
                self.draft.clear();
                self.error = None;
                self.field_focused = true;
                *focus = None;
            }
            Some(SAVE) => {
                self.field_focused = true;
                *focus = None;
                return Action::Account(Change::Add(self.draft.clone()));
            }
            Some(USE) if self.world_exit.is_some() => {
                self.page = Page::Confirm;
                self.error = None;
                *focus = Some(BACK);
            }
            Some(USE | CONFIRM | REMOVE) => {
                if let Some(account) = self.selected.and_then(|i| self.accounts.get(i)) {
                    let name = account.name.clone();
                    self.close_page();
                    return Action::Account(if hit == Some(REMOVE) {
                        Change::Remove(name)
                    } else {
                        Change::Use(name)
                    });
                }
            }
            None if self.page == Page::List => {
                let layout = Layout::new(w, h);
                let mut scroll = self.scroll(&layout);
                if layout.bottom - layout.top >= 40.0
                    && scroll.press(
                        cursor,
                        layout.scrollbar_x(),
                        layout.top,
                        layout.bottom,
                        self.content_height(),
                    )
                {
                    self.scroll.set(scroll);
                } else if self.select_at(cursor, (w, h)) {
                    *focus = None;
                }
            }
            _ => {}
        }
        Action::None
    }

    pub(super) fn close_page(&mut self) {
        self.page = Page::List;
        self.field_focused = false;
        self.draft.clear();
        self.error = None;
    }

    pub(super) fn tab(&mut self, reverse: bool, enabled: &[u8], focus: &mut Option<u8>) {
        // None is the list or the username box, before the footer buttons.
        let targets: Vec<_> = std::iter::once(None)
            .filter(|_| self.page != Page::Confirm)
            .chain(enabled.iter().copied().map(Some))
            .collect();
        let current = targets.iter().position(|target| *target == *focus);
        let index = match (current, reverse) {
            (Some(index), false) => (index + 1) % targets.len(),
            (Some(index), true) => (index + targets.len() - 1) % targets.len(),
            (None, false) => 0,
            (None, true) => targets.len() - 1,
        };
        *focus = targets[index];
        self.field_focused = self.page == Page::Add && focus.is_none();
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
