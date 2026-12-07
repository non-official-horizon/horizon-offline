use super::{AccountAvatars, Action, Button, HudAtlas, HudBatch, Mode, Title, centered, lang};
use crate::{
    hud::{ACCOUNT_FACE_FALLBACK, ACCOUNT_FACE_SLOTS},
    hud_layout, screen_draw, tab_list,
    text::{GREEN, Text},
    ui, widgets,
};
use horizon_account_manager::{
    Change, Error, Key, Manager, microsoft::Verification, sign_in::Provider,
};
use horizon_protocol::crypto::{offline_uuid, uuid_string};
use std::cell::Cell;

pub(super) const OPEN: u8 = 90;
pub(super) const BACK: u8 = 91;
pub(super) const ADD: u8 = 92;
pub(super) const USE: u8 = 93;
const REMOVE: u8 = 94;
const SAVE: u8 = 95;
const CONFIRM: u8 = 96;
const ADD_ELY: u8 = 97;
const SIGN_IN: u8 = 98;
const ADD_MICROSOFT: u8 = 99;
const OPEN_BROWSER: u8 = 100;
const COPY_CODE: u8 = 101;
const ROW_HEIGHT: f32 = 36.0;
pub(super) const USERNAME: crate::clipboard::FieldId = ("offline_accounts.username", 0);

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(super) enum Page {
    List,
    Add,
    Confirm,
    Waiting,
    Saving,
}

#[derive(Clone, Debug)]
struct Account {
    key: Key,
    name: String,
    uuid: String,
    skin: &'static str,
    needs_sign_in: bool,
}

impl Account {
    fn provider(&self) -> &'static str {
        match self.key {
            Key::Local { .. } => "horizon.accounts.local",
            Key::Ely { .. } => "horizon.accounts.ely",
            Key::Microsoft { .. } => "horizon.accounts.microsoft",
        }
    }

    fn label(&self) -> String {
        Text::tr(
            "horizon.accounts.profile",
            &[&self.name, &lang::get(self.provider())],
        )
        .plain()
    }

    fn sign_in_label(&self) -> &'static str {
        match self.key {
            Key::Microsoft { .. } => "horizon.accounts.microsoft.reauthorize",
            _ => "horizon.accounts.ely.reauthorize",
        }
    }
}

fn entries(manager: &Manager) -> Vec<Account> {
    manager
        .accounts()
        .map(|profile| {
            let id = match profile.key {
                Key::Local { .. } => offline_uuid(&profile.name),
                Key::Ely { uuid } | Key::Microsoft { uuid } => uuid,
            };
            Account {
                key: profile.key,
                name: profile.name,
                uuid: uuid_string(id),
                skin: tab_list::default_skin(id),
                needs_sign_in: profile.needs_sign_in,
            }
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct Screen {
    accounts: Vec<Account>,
    active: Key,
    default: Key,
    selected: Option<usize>,
    avatars: Option<AccountAvatars>,
    scroll: Cell<ui::Scroll>,
    reveal_selection: Cell<bool>,
    pub(super) page: Page,
    pub(super) draft: String,
    pub(super) field_focused: bool,
    error: Option<Error>,
    message: Option<&'static str>,
    sign_in: Provider,
    verification: Option<Verification>,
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
        let buttons_y = h - 26.0;
        Self {
            left: ((w - width) / 2.0).floor(),
            width,
            top,
            bottom: (buttons_y - 72.0).max(top),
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
        active: Key,
        in_world: bool,
        world_exit: Option<&'static str>,
        avatars: Option<AccountAvatars>,
    ) {
        let accounts = entries(manager);
        self.mode = Mode::Accounts(Screen {
            selected: accounts.iter().position(|row| row.key == active),
            accounts,
            avatars,
            default: manager.default_key().clone(),
            active,
            scroll: Cell::default(),
            reveal_selection: Cell::new(true),
            page: Page::List,
            draft: String::new(),
            field_focused: false,
            error: manager.read_error().cloned(),
            message: None,
            sign_in: Provider::Ely,
            verification: None,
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
        active: Key,
        change: &Change,
        result: Result<(), Error>,
    ) {
        let Mode::Accounts(screen) = &mut self.mode else {
            return;
        };
        let selected = match change {
            Change::Use(key) => Some(key.clone()),
            Change::AddLocal(name) if result.is_ok() => Some(Key::local(name)),
            Change::Remove(_) if result.is_ok() => None,
            _ => screen.selected.map(|i| screen.accounts[i].key.clone()),
        };
        screen.reload(manager, selected);
        screen.active = active;
        if result.is_ok() {
            screen.close_page();
            self.focused_button = None;
        }
        screen.error = result.err();
    }

    pub fn accounts_waiting(&self) -> bool {
        matches!(&self.mode, Mode::Accounts(screen) if matches!(screen.page, Page::Waiting | Page::Saving))
    }

    pub fn accounts_in_world(&self) -> bool {
        matches!(&self.mode, Mode::Accounts(screen) if screen.in_world)
    }

    pub fn accounts_working(&mut self, provider: Provider, saving: bool) {
        if let Mode::Accounts(screen) = &mut self.mode {
            let page = if saving { Page::Saving } else { Page::Waiting };
            if screen.page == page {
                return;
            }
            screen.page = page;
            screen.sign_in = provider;
            screen.verification = None;
            screen.error = None;
            screen.message = None;
            self.focused_button = (!saving).then_some(BACK);
        }
    }

    pub fn accounts_verification(&mut self, verification: Verification) {
        if let Mode::Accounts(screen) = &mut self.mode
            && screen.page == Page::Waiting
            && screen.sign_in == Provider::Microsoft
        {
            screen.verification = Some(verification);
            self.focused_button = Some(OPEN_BROWSER);
        }
    }

    pub fn accounts_finished(&mut self, manager: &Manager, result: Result<Key, Error>) {
        if let Mode::Accounts(screen) = &mut self.mode {
            let previous = screen.selected.map(|i| screen.accounts[i].key.clone());
            screen.close_page();
            match result {
                Ok(key) => {
                    let message = match key {
                        Key::Microsoft { .. } => "horizon.accounts.microsoft.saved",
                        _ => "horizon.accounts.ely.saved",
                    };
                    screen.reload(manager, Some(key));
                    if screen.selected.is_some() {
                        screen.message = Some(message);
                    } else {
                        screen.error = Some(Error::MissingAccount);
                    }
                }
                Err(error) => {
                    screen.reload(manager, previous);
                    screen.error = Some(error);
                }
            }
            self.focused_button = None;
        }
    }
}

impl Screen {
    fn reload(&mut self, manager: &Manager, selected: Option<Key>) {
        self.accounts = entries(manager);
        self.default = manager.default_key().clone();
        self.read_only = manager.read_error().is_some();
        self.selected =
            selected.and_then(|key| self.accounts.iter().position(|row| row.key == key));
        self.reveal_selection.set(true);
    }

    fn title_key(&self) -> &'static str {
        match self.page {
            Page::List => "horizon.accounts.title",
            Page::Add => "horizon.accounts.add",
            Page::Confirm => "horizon.accounts.confirm",
            Page::Waiting if self.sign_in == Provider::Microsoft => {
                if self.verification.is_some() {
                    "horizon.accounts.microsoft.sign_in"
                } else {
                    "horizon.accounts.microsoft.waiting"
                }
            }
            Page::Saving if self.sign_in == Provider::Microsoft => {
                "horizon.accounts.microsoft.saving"
            }
            Page::Waiting => "horizon.accounts.ely.waiting",
            Page::Saving => "horizon.accounts.ely.saving",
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
        let can_use = !self.read_only
            && selected.is_some_and(|account| {
                (account.key != self.active || account.key != self.default)
                    && !account.needs_sign_in
            });
        let can_delete = !self.read_only
            && selected
                .is_some_and(|account| account.key != self.active && account.key != self.default);
        let needs_sign_in = selected.is_some_and(|account| account.needs_sign_in);
        let footer: &[(u8, &str, bool, f32)] = match self.page {
            Page::List => &[
                if needs_sign_in {
                    (
                        SIGN_IN,
                        selected.map_or("horizon.accounts.ely.reauthorize", Account::sign_in_label),
                        !self.read_only,
                        124.0,
                    )
                } else {
                    (USE, "horizon.accounts.use", can_use, 104.0)
                },
                (REMOVE, "horizon.accounts.remove", can_delete, 72.0),
                (BACK, "gui.cancel", true, 80.0),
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
            Page::Waiting => &[(BACK, "gui.cancel", true, 120.0)],
            Page::Saving => return Vec::new(),
        };
        let mut buttons = Vec::new();
        match self.page {
            Page::List => {
                self.button_row(
                    w,
                    layout.width,
                    layout.buttons_y - 48.0,
                    &[(
                        ADD_MICROSOFT,
                        "horizon.accounts.add_microsoft",
                        !self.read_only,
                        300.0,
                    )],
                    &mut buttons,
                );
                self.button_row(
                    w,
                    layout.width,
                    layout.buttons_y - 24.0,
                    &[
                        (ADD, "horizon.accounts.add_local", !self.read_only, 148.0),
                        (ADD_ELY, "horizon.accounts.add_ely", !self.read_only, 148.0),
                    ],
                    &mut buttons,
                );
            }
            Page::Waiting if self.verification.is_some() => self.button_row(
                w,
                layout.width,
                layout.buttons_y - 24.0,
                &[
                    (
                        OPEN_BROWSER,
                        "horizon.accounts.microsoft.open_browser",
                        true,
                        148.0,
                    ),
                    (
                        COPY_CODE,
                        "horizon.accounts.microsoft.copy_code",
                        true,
                        148.0,
                    ),
                ],
                &mut buttons,
            ),
            _ => {}
        }
        self.button_row(w, layout.width, layout.buttons_y, footer, &mut buttons);
        buttons
    }

    fn button_row(
        &self,
        w: f32,
        width: f32,
        y: f32,
        footer: &[(u8, &str, bool, f32)],
        buttons: &mut Vec<Button>,
    ) {
        let gap = 4.0;
        let gaps = (footer.len() - 1) as f32 * gap;
        let preferred: f32 = footer.iter().map(|button| button.3).sum();
        let scale = ((width - gaps) / preferred).clamp(0.0, 1.0);
        let button_width = |width: f32| (width * scale).floor().max(1.0);
        let total: f32 = footer.iter().map(|button| button_width(button.3)).sum();
        let mut x = ((w - total - gaps) / 2.0).floor();
        buttons.extend(footer.iter().map(|&(id, label, enabled, preferred_width)| {
            let width = button_width(preferred_width);
            let button = Button {
                x,
                y,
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
        }));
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
                        &account.label(),
                        (h / 2.0).floor() - 8.0,
                        u32::MAX,
                    );
                }
            }
            Page::Waiting => {
                if let Some(verification) = &self.verification {
                    let text = Text::tr(
                        "horizon.accounts.microsoft.instructions",
                        &[&verification.uri, &verification.code],
                    );
                    for (i, line) in atlas.font.split(&text, layout.width).iter().enumerate() {
                        centered(
                            atlas,
                            batch,
                            &line.plain(),
                            (h / 2.0).floor() - 22.0 + i as f32 * 9.0,
                            u32::MAX,
                        );
                    }
                }
            }
            Page::Saving => {}
        }
        if let Some(key) = self.error.as_ref().map(error_key).or(self.message) {
            let text = Text::translate(key, &[]);
            let top = match self.page {
                Page::List => layout.bottom,
                Page::Add => Self::field(w, h)[1] + 26.0,
                _ => layout.bottom + 2.0,
            };
            let limit = if self.page == Page::List {
                layout.buttons_y - 48.0
            } else {
                layout.buttons_y
            };
            let line_height = 9.0;
            let mut lines = atlas.font.split(&text, layout.width);
            lines.truncate(((limit - top) / line_height).clamp(0.0, 2.0) as usize);
            let y = if self.page == Page::List {
                (top + (limit - top - lines.len() as f32 * line_height) / 2.0).floor()
            } else {
                top
            };
            for (i, line) in lines.iter().enumerate() {
                centered(
                    atlas,
                    batch,
                    &line.plain(),
                    y + i as f32 * line_height,
                    u32::MAX,
                );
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
                let state = self.row_state(account).plain();
                widgets::Row::new(i, format!("{}. {}. {state}", account.label(), account.uuid))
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
        let mut slots = 0..ACCOUNT_FACE_SLOTS;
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
            widgets::record_as(&account.label(), rect, true, widgets::Kind::Row);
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
            let face_xy = [x as i32 + 3, y as i32 + 2];
            let drawn = account.key.online_profile().is_some_and(|profile| {
                self.avatars
                    .as_ref()
                    .and_then(|avatars| avatars.face(profile))
                    .is_some_and(|face| {
                        slots.next().is_some_and(|slot| {
                            draw_account_face(batch, atlas, slot, face_xy, &face)
                        })
                    })
            });
            match (drawn, &account.key) {
                (true, _) => {}
                (false, Key::Ely { .. }) => batch.sprite_scaled(
                    atlas,
                    ACCOUNT_FACE_FALLBACK,
                    face_xy[0] as f32,
                    face_xy[1] as f32,
                    32.0,
                    32.0,
                    u32::MAX,
                ),
                (false, _) => {
                    tab_list::face(
                        &mut faces,
                        account.skin,
                        face_xy[0],
                        face_xy[1],
                        32,
                        true,
                        false,
                        u32::MAX,
                    );
                    hud_layout::paint(batch, atlas, &faces);
                    faces.clear();
                }
            }
            let name = Text::literal(account.label());
            let name = if account.key == self.active {
                name.with_color(GREEN)
            } else {
                name
            };
            for (text, dy, color) in [
                (name, 3.0, u32::MAX),
                (Text::literal(account.uuid.as_str()), 13.0, 0xFFB0B0B0),
                (self.row_state(account), 23.0, u32::MAX),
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

    fn row_state(&self, account: &Account) -> Text {
        let state = match (account.key == self.active, account.key == self.default) {
            (true, true) => "horizon.accounts.active_default",
            (true, false) => "horizon.accounts.active_status",
            (false, true) => "horizon.accounts.default_status",
            _ => "",
        };
        let mut label = if state.is_empty() {
            String::new()
        } else {
            lang::get(state)
        };
        if account.needs_sign_in {
            if !label.is_empty() {
                label.push_str(" · ");
            }
            label.push_str(&lang::get(account.sign_in_label()));
        }
        Text::literal(label)
    }

    pub(super) fn narration(&self) -> String {
        let mut text = lang::get(self.title_key());
        if self.page == Page::List
            && let Some(active) = self.accounts.iter().find(|row| row.key == self.active)
        {
            text.push_str(". ");
            text.push_str(&Text::tr("horizon.accounts.active", &[&active.label()]).plain());
        }
        if let Some(error) = &self.error {
            text.push_str(". ");
            text.push_str(&lang::get(error_key(error)));
        }
        if let Some(message) = self.message {
            text.push_str(". ");
            text.push_str(&lang::get(message));
        }
        if let Some(verification) = &self.verification {
            text.push_str(". ");
            text.push_str(
                &Text::tr(
                    "horizon.accounts.microsoft.instructions",
                    &[&verification.uri, &verification.code],
                )
                .plain(),
            );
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
                return Action::Account(Change::AddLocal(self.draft.clone()));
            }
            Some(ADD_ELY) => return Action::AccountSignIn(Provider::Ely, None),
            Some(ADD_MICROSOFT) => return Action::AccountSignIn(Provider::Microsoft, None),
            Some(OPEN_BROWSER | COPY_CODE) => {
                if let Some(verification) = &self.verification {
                    return if hit == Some(OPEN_BROWSER) {
                        Action::OpenUri(verification.uri.clone())
                    } else {
                        Action::CopyText(verification.code.clone())
                    };
                }
            }
            Some(SIGN_IN) => {
                if let Some(account) = self.selected.and_then(|i| self.accounts.get(i)) {
                    return match account.key {
                        Key::Ely { uuid } => Action::AccountSignIn(Provider::Ely, Some(uuid)),
                        Key::Microsoft { uuid } => {
                            Action::AccountSignIn(Provider::Microsoft, Some(uuid))
                        }
                        Key::Local { .. } => Action::None,
                    };
                }
            }
            Some(USE) if self.world_exit.is_some() => {
                self.page = Page::Confirm;
                self.error = None;
                *focus = Some(BACK);
            }
            Some(USE | CONFIRM | REMOVE) => {
                if let Some(account) = self.selected.and_then(|i| self.accounts.get(i)) {
                    let key = account.key.clone();
                    self.close_page();
                    return Action::Account(if hit == Some(REMOVE) {
                        Change::Remove(key)
                    } else {
                        Change::Use(key)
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
        self.message = None;
        self.verification = None;
    }

    pub(super) fn tab(&mut self, reverse: bool, enabled: &[u8], focus: &mut Option<u8>) {
        // None is the list or the username box, before the footer buttons.
        let targets: Vec<_> = std::iter::once(None)
            .filter(|_| matches!(self.page, Page::List | Page::Add))
            .chain(enabled.iter().copied().map(Some))
            .collect();
        if targets.is_empty() {
            return;
        }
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

fn draw_account_face(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    slot: usize,
    [x, y]: [i32; 2],
    face: &[u8],
) -> bool {
    let Some(rect) = atlas
        .sprites
        .get(&format!("horizon/account-face{slot}"))
        .copied()
    else {
        return false;
    };
    batch.patches.push(crate::font::Patch {
        x: (rect.u0 * atlas.width as f32).round() as u32,
        y: (rect.v0 * atlas.height as f32).round() as u32,
        width: 16,
        height: 8,
        rgba: face.to_vec(),
    });
    let mid = (rect.u0 + rect.u1) * 0.5;
    for layer in [
        crate::hud::Rect { u1: mid, ..rect },
        crate::hud::Rect { u0: mid, ..rect },
    ] {
        batch.rect_uv(x as f32, y as f32, 32.0, 32.0, layer, u32::MAX);
    }
    true
}

fn error_key(error: &Error) -> &'static str {
    match error {
        Error::InvalidName => "horizon.accounts.invalid_name",
        Error::AlreadySaved => "horizon.accounts.duplicate",
        Error::MissingAccount => "horizon.accounts.missing",
        Error::ActiveAccount => "horizon.accounts.remove_active",
        Error::InvalidFile => "horizon.accounts.invalid_file",
        Error::Storage => "horizon.accounts.storage_error",
        Error::Busy => "horizon.accounts.busy",
        Error::Ely(error) => error.key(),
        Error::Microsoft(error) => error.key(),
    }
}
