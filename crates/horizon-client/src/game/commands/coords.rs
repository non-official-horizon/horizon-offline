use super::{Dim, Game, R, Target, err};
use horizon_client::{
    command_extras::Coords,
    lan::data::component_nbt,
    lang,
    text::{ClickEvent, Style, Text},
};
use horizon_core::{geometry::Vec3, position::BlockPos};
use std::sync::OnceLock;

impl Game<'_> {
    pub(super) fn cmd_coords(&mut self, action: Coords<'_>) -> R<i32> {
        // Always use the caller's body, even if `execute` changes the source's
        // position or dimension. `execute as` cannot share another player's location.
        let Some(player) = self
            .player
            .as_ref()
            .filter(|_| self.source_entity() == Some(Target::Player))
        else {
            return Err(err("permissions.requires.player", &[]));
        };
        let location = location_text(
            player.position,
            self.target_level(Target::Player),
            action == Coords::Show,
        );
        match action {
            Coords::Show => {
                if !self.command_source.is_some_and(|source| source.silent) {
                    self.system_message(location);
                }
            }
            Coords::Broadcast => {
                let sender = self.target_name(Target::Player);
                if let Some(host) = &self.lan {
                    host.hub.broadcast_source_chat(
                        "say_command",
                        component_nbt(&sender.component()),
                        component_nbt(&location.component()),
                        None,
                    );
                }
                if self.lan_acting.is_none() {
                    self.player_message(Text::translate(
                        "chat.type.announcement",
                        &[sender, location],
                    ));
                }
            }
            Coords::Private(name) => {
                let not_found = || err("argument.entity.notfound.player", &[]);
                let recipient = self.player_named_exact(name).ok_or_else(not_found)?;
                let line = Text::translate(
                    "commands.message.display.incoming",
                    &[self.target_name(Target::Player), location],
                );
                match recipient {
                    Target::Player => self.system_message(line),
                    Target::Guest(conn) => {
                        let uuid = self.command_guest(conn).ok_or_else(not_found)?.uuid;
                        if !self.native_tell(uuid, line) {
                            return Err(not_found());
                        }
                    }
                    _ => return Err(not_found()),
                }
            }
        }
        Ok(1)
    }
}

fn location_text(position: Vec3, dimension: Dim, copy: bool) -> Text {
    let BlockPos { x, y, z } = BlockPos::containing(position);
    let mut axes = translated(
        "horizon.coords.axes",
        &[x, y, z].map(|axis| Text::literal(axis.to_string())),
    );
    if copy {
        axes = axes.with_style(&Style {
            click: Some(ClickEvent::CopyToClipboard(format!("{x} {y} {z}"))),
            hover: Some(Box::new(Text::translate("chat.copy.click", &[]))),
            ..Style::color(horizon_client::text::GREEN)
        });
    }
    let dimension = translated(
        match dimension {
            Dim::Overworld => "horizon.coords.overworld",
            Dim::Nether => "horizon.coords.nether",
            Dim::End => "horizon.coords.end",
        },
        &[],
    );
    translated("horizon.coords.location", &[axes, dimension])
}

fn translated(key: &str, args: &[Text]) -> Text {
    // Vanilla LAN clients do not have Horizon's translation keys.
    static ENGLISH: OnceLock<lang::Language> = OnceLock::new();
    let english = ENGLISH.get_or_init(|| lang::Language::load(&[], lang::DEFAULT));
    Text::translate_with_fallback(key, english.get(key).unwrap_or(key), args)
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_client::{component, scoreboard::tag_to_json};

    #[test]
    fn coordinates_round_down_and_only_the_private_axes_copy() {
        let english = lang::Language::load(&[], lang::DEFAULT);
        lang::scoped(english, || {
            let position = Vec3::new(120.75, 64.25, -349.25);
            for copy in [true, false] {
                let location = location_text(position, Dim::Nether, copy);
                let wire = component_nbt(&location.component());
                let received =
                    component::to_text(&tag_to_json(&wire), &mut |name| Text::literal(name));
                assert_eq!(received.plain(), "X: 120, Y: 64, Z: -350 · Nether");
                let linked: String = received
                    .spans
                    .iter()
                    .filter_map(|span| match &span.style.click {
                        Some(ClickEvent::CopyToClipboard(value)) => {
                            assert_eq!(value, "120 64 -350");
                            Some(span.text.as_str())
                        }
                        _ => None,
                    })
                    .collect();
                assert_eq!(linked, if copy { "X: 120, Y: 64, Z: -350" } else { "" });
            }
        });
    }
}
