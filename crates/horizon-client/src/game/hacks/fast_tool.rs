use crate::game::Game;
use horizon_client::items::ItemStack;

impl Game<'_> {
    pub(in crate::game) fn select_fast_tool(&mut self, attack_click: bool) {
        if !self.settings.extras.fast_tool
            || self.serving.is_some()
            || self.player.is_none()
            || self.spectator()
            || self.using.is_some()
            || self.hands_busy()
        {
            return;
        }
        let entity = self.entity_targeted()
            || (self.remote.is_some()
                && self
                    .remote_object_hit(true)
                    .is_some_and(|hit| self.before_block(hit.distance)));
        let slot = if entity {
            // Keep a spear's longer reach if a normal weapon could not make this hit.
            if !attack_click
                || self
                    .mob_hit()
                    .is_some_and(|(_, distance, _)| distance > self.entity_reach)
            {
                return;
            }
            self.fast_tool_slot(|stack| {
                let stack = stack?;
                let items = self.items();
                let name = &*stack.item;
                if !name.ends_with("_sword")
                    && !name.ends_with("_axe")
                    && !items.item_in_tag("minecraft:swords", name)
                    && !items.item_in_tag("minecraft:axes", name)
                {
                    return None;
                }
                let weapon = items.get(name)?;
                Some((weapon.attack_damage, weapon.attack_speed))
            })
        } else {
            let Some(hit) = self.pick() else { return };
            let [x, y, z] = hit.pos;
            let state = self.world.block(x, y, z);
            let facts = self.res.facts().get(state);
            // In Adventure, keep the item the player chose for its CanBreak predicate.
            if !self.may_build()
                || self.res.facts().is_air(state)
                || facts.hardness < 0.0
                || self
                    .held()
                    .is_some_and(|s| &*s.item == "minecraft:debug_stick")
            {
                return;
            }
            let items = self.items();
            self.fast_tool_slot(|stack| {
                if !items.can_destroy_block(stack, self.creative) {
                    return None;
                }
                let drops = !facts.requires_tool || items.correct_for_drops(stack, &facts.name);
                let mut speed = f64::from(items.mining_speed(stack, &facts.name));
                if speed > 1.0 {
                    speed += self
                        .enchantments()
                        .attribute_add(stack, "minecraft:mining_efficiency");
                }
                // Prefer a tool that can harvest the block over a faster tool that loses its drops.
                Some((drops, speed))
            })
        };
        if slot != self.selected {
            self.selected = slot;
            if self.remote.is_none() {
                self.attack_item = self.held().map(|s| s.item.clone());
                self.apply_equipment();
            }
        }
    }

    fn fast_tool_slot<Score: PartialOrd>(
        &self,
        score: impl Fn(Option<&ItemStack>) -> Option<Score>,
    ) -> usize {
        let mut slot = self.selected;
        let mut best = score(self.held()).or_else(|| score(None));
        for (index, stack) in self.inventory.iter().take(9).enumerate() {
            let Some(stack) = stack.as_ref().filter(|stack| stack.count > 0) else {
                continue;
            };
            let candidate = score(Some(stack));
            if candidate > best {
                slot = index;
                best = candidate;
            }
        }
        slot
    }
}
