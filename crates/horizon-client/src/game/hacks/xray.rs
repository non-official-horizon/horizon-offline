use glam::DVec3;
use horizon_client::{
    chunk::Section, fast_hash::FxHashMap, world::World, world_primitives::WorldPrimitives,
};
use horizon_world::registry::{BlockRegistry, BlockStateId};
use std::sync::{Arc, Weak};

const RADIUS: f64 = 24.0;
const MAX_OUTLINES: usize = 256;

#[derive(Default)]
pub(super) struct Xray {
    sections: FxHashMap<(i32, i32, i32), OreSection>,
}

struct OreSection {
    // Chunk edits use copy-on-write. A Weak detects changed sections without
    // keeping unloaded section data alive or forcing a copy of its blocks.
    source: Weak<Section>,
    ores: Vec<(usize, u32)>,
}

impl OreSection {
    fn scan(section: &Arc<Section>, registry: &BlockRegistry) -> Self {
        let color = |id| ore_color(&registry.state(BlockStateId(id))?.name);
        let mut ores = Vec::new();
        if section.blocks.maybe_has(|id| color(id).is_some()) {
            let mut states = [0; 4096];
            section.unpack(&mut states);
            ores.extend(
                states
                    .into_iter()
                    .enumerate()
                    .filter_map(|(index, id)| Some((index, color(id)?))),
            );
        }
        Self {
            source: Arc::downgrade(section),
            ores,
        }
    }
}

impl Xray {
    pub(super) fn clear(&mut self) {
        self.sections.clear();
    }

    pub(super) fn draw(
        &mut self,
        world: &World,
        registry: &BlockRegistry,
        camera: DVec3,
        height_limit: Option<i32>,
        primitives: &mut WorldPrimitives,
    ) {
        let section_at = |p: DVec3| p.to_array().map(|axis| (axis.floor() as i32) >> 4);
        let [min_x, min_y, min_z] = section_at(camera - DVec3::splat(RADIUS));
        let [max_x, max_y, max_z] = section_at(camera + DVec3::splat(RADIUS));
        let xs = min_x..=max_x;
        let ys = min_y..=max_y;
        let zs = min_z..=max_z;
        self.sections.retain(|&(x, y, z), _| {
            xs.contains(&x)
                && ys.contains(&y)
                && zs.contains(&z)
                && world.chunks.contains_key(&(x, z))
        });

        let mut nearby = Vec::new();
        for x in xs {
            for z in zs.clone() {
                let Some(chunk) = world.chunks.get(&(x, z)) else {
                    continue;
                };
                let base_y = chunk.min_y() >> 4;
                for y in ys.clone() {
                    let origin_y = f64::from(y) * 16.0;
                    // Every block of a section above the limit is out of it:
                    // don't even scan the section (its cache stays).
                    if !within_height(origin_y, height_limit) {
                        continue;
                    }
                    let Some(section) = chunk.sections.get((y - base_y) as usize) else {
                        continue;
                    };
                    let cached = self
                        .sections
                        .entry((x, y, z))
                        .or_insert_with(|| OreSection::scan(section, registry));
                    if cached.source.as_ptr() != Arc::as_ptr(section) {
                        *cached = OreSection::scan(section, registry);
                    }
                    let origin = DVec3::new(f64::from(x), f64::from(y), f64::from(z)) * 16.0;
                    for &(index, color) in &cached.ores {
                        // The block's world Y, before the nearest ones are picked.
                        let local_y = (index >> 8) as f64;
                        if !within_height(origin_y + local_y, height_limit) {
                            continue;
                        }
                        let min = origin
                            + DVec3::new(
                                (index & 15) as f64,
                                local_y,
                                ((index >> 4) & 15) as f64,
                            );
                        let distance = camera.distance_squared(min + DVec3::splat(0.5));
                        if distance <= RADIUS * RADIUS {
                            nearby.push((distance, min, color));
                        }
                    }
                }
            }
        }
        if nearby.len() > MAX_OUTLINES {
            nearby.select_nth_unstable_by(MAX_OUTLINES, |a, b| a.0.total_cmp(&b.0));
            nearby.truncate(MAX_OUTLINES);
        }
        for (_, min, color) in nearby {
            primitives
                .box_outline(min.to_array(), (min + DVec3::ONE).to_array(), color, 1.5)
                .through_walls();
        }
    }
}

/// Whether a block at world Y `y` is within X-Ray's height limit (inclusive).
fn within_height(y: f64, limit: Option<i32>) -> bool {
    limit.is_none_or(|limit| y <= f64::from(limit))
}

fn ore_color(name: &str) -> Option<u32> {
    let name = name.strip_prefix("minecraft:")?;
    let ore = name.strip_prefix("deepslate_").unwrap_or(name);
    Some(match ore {
        "coal_ore" => 0xff8c8c8c,
        "iron_ore" => 0xffe6b599,
        "copper_ore" => 0xffef8c54,
        "gold_ore" | "nether_gold_ore" => 0xffffd34c,
        "redstone_ore" => 0xffff5151,
        "lapis_ore" => 0xff648aff,
        "diamond_ore" => 0xff54f1ee,
        "emerald_ore" => 0xff65ef6b,
        "nether_quartz_ore" => 0xfff2e7df,
        "ancient_debris" => 0xffcf78aa,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::within_height;

    /// The limit is inclusive, in world Y: a section spanning it keeps only
    /// the blocks at or below it, and a negative limit works the same.
    #[test]
    fn the_height_limit_is_inclusive_across_section_origins() {
        assert!(within_height(11.0, Some(11)));
        assert!(!within_height(12.0, Some(11)));
        // Section origin -16 holds Y=-1 and Y=0: a limit of -1 keeps one.
        assert!(within_height(-16.0, Some(-1)));
        assert!(within_height(-1.0, Some(-1)));
        assert!(!within_height(0.0, Some(-1)));
        // Section origin 0 is above a limit of -1: skipped whole.
        assert!(!within_height(0.0, Some(-1)));
        assert!(within_height(1e9, None));
    }
}
