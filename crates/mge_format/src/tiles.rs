//! Tools that place many tiles at once: rectangles, filling and autotiling.
//! They work out the cells to change, the caller writes them.

use std::collections::{HashMap, HashSet};

use bevy_math::IVec2;
use serde::{Deserialize, Serialize};

use crate::{EMPTY_TILE, TilemapLayerDef};

/// Tiles that join up with their neighbours of the same set. The tile at a
/// cell is chosen by which of its four sides have a neighbour of the set:
/// up 1, right 2, down 4, left 8, so `tiles[0]` stands alone and `tiles[15]`
/// is surrounded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutotileDef {
    pub name: String,
    pub tiles: [u16; 16],
}

impl AutotileDef {
    /// A set whose tiles follow each other in the tileset from `first` on.
    pub fn from_first(name: impl Into<String>, first: u16) -> Self {
        Self {
            name: name.into(),
            tiles: std::array::from_fn(|index| first.saturating_add(index as u16)),
        }
    }

    pub fn contains(&self, tile: u16) -> bool {
        tile != EMPTY_TILE && self.tiles.contains(&tile)
    }
}

/// What a tool puts down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TileInk {
    /// A tile of the tileset, [`EMPTY_TILE`] erases.
    Tile(u16),
    /// The set of this index in [`TilemapLayerDef::autotiles`].
    Autotile(usize),
}

/// Most cells a fill changes, so a click into open space does not run away.
pub const FILL_LIMIT: usize = 16_384;

const SIDES: [(IVec2, u8); 4] = [
    (IVec2::new(0, 1), 1),
    (IVec2::new(1, 0), 2),
    (IVec2::new(0, -1), 4),
    (IVec2::new(-1, 0), 8),
];

/// Every cell of the rectangle between two corners, both included.
pub fn rectangle(a: IVec2, b: IVec2) -> Vec<IVec2> {
    let (low, high) = (a.min(b), a.max(b));
    (low.y..=high.y)
        .flat_map(|y| (low.x..=high.x).map(move |x| IVec2::new(x, y)))
        .collect()
}

/// The cells joined to `start` through sides that hold the same tile. Empty
/// space is only filled inside what bounds it: none when more than
/// [`FILL_LIMIT`] cells would change.
pub fn flood(layer: &TilemapLayerDef, start: IVec2) -> Vec<IVec2> {
    let target = layer.tile(start);
    let mut seen = HashSet::from([start]);
    let mut open = vec![start];
    let mut cells = Vec::new();
    while let Some(cell) = open.pop() {
        cells.push(cell);
        if cells.len() > FILL_LIMIT {
            return Vec::new();
        }
        for (side, _) in SIDES {
            let next = cell + side;
            if layer.tile(next) == target && seen.insert(next) {
                open.push(next);
            }
        }
    }
    cells
}

impl TilemapLayerDef {
    /// The changes, as cell, tile before and tile after, that put `ink` on
    /// `cells`. An autotile also turns the neighbours of its set that now
    /// touch it.
    pub fn ink(&self, cells: &[IVec2], ink: TileInk) -> Vec<(IVec2, u16, u16)> {
        let mut after: HashMap<IVec2, u16> = HashMap::new();
        match ink {
            TileInk::Tile(tile) => {
                for &cell in cells {
                    after.insert(cell, tile);
                }
            }
            TileInk::Autotile(set) => {
                let Some(set) = self.autotiles.get(set) else {
                    return Vec::new();
                };
                // first mark the cells as part of the set, then pick each tile
                for &cell in cells {
                    after.insert(cell, set.tiles[15]);
                }
                let tile_at = |cell: IVec2, after: &HashMap<IVec2, u16>| {
                    after.get(&cell).copied().unwrap_or_else(|| self.tile(cell))
                };
                let mut touched: Vec<IVec2> = cells.to_vec();
                for &cell in cells {
                    for (side, _) in SIDES {
                        let next = cell + side;
                        if !after.contains_key(&next) && set.contains(self.tile(next)) {
                            touched.push(next);
                        }
                    }
                }
                let picked: Vec<(IVec2, u16)> = touched
                    .iter()
                    .map(|&cell| {
                        let mask = SIDES
                            .iter()
                            .filter(|(side, _)| set.contains(tile_at(cell + *side, &after)))
                            .fold(0u8, |mask, (_, bit)| mask | bit);
                        (cell, set.tiles[usize::from(mask)])
                    })
                    .collect();
                after.extend(picked);
            }
        }
        let mut changes: Vec<(IVec2, u16, u16)> = after
            .into_iter()
            .map(|(cell, tile)| (cell, self.tile(cell), tile))
            .filter(|(_, before, after)| before != after)
            .collect();
        changes.sort_by_key(|(cell, ..)| (cell.y, cell.x));
        changes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_math::{UVec2, Vec2};

    fn layer() -> TilemapLayerDef {
        TilemapLayerDef {
            tileset: crate::AssetRef::new("tiles.png"),
            tile_size: UVec2::splat(16),
            world_tile_size: Vec2::ONE,
            chunk_size: 8,
            chunks: Vec::new(),
            autotiles: vec![AutotileDef::from_first("ground", 100)],
        }
    }

    fn apply(layer: &mut TilemapLayerDef, changes: &[(IVec2, u16, u16)]) {
        for (cell, _, tile) in changes {
            layer.set_tile(*cell, *tile);
        }
    }

    #[test]
    fn a_rectangle_takes_any_two_corners() {
        let cells = rectangle(IVec2::new(2, 1), IVec2::new(0, 0));
        assert_eq!(cells.len(), 6);
        assert_eq!(cells[0], IVec2::new(0, 0));
        assert_eq!(cells[5], IVec2::new(2, 1));
    }

    #[test]
    fn filling_stays_inside_walls() {
        let mut layer = layer();
        // a ring of 5 by 5 with 3 by 3 empty inside
        let ring: Vec<_> = rectangle(IVec2::ZERO, IVec2::splat(4))
            .into_iter()
            .filter(|cell| cell.x == 0 || cell.y == 0 || cell.x == 4 || cell.y == 4)
            .collect();
        let changes = layer.ink(&ring, TileInk::Tile(1));
        apply(&mut layer, &changes);
        assert_eq!(flood(&layer, IVec2::splat(2)).len(), 9);
        assert_eq!(flood(&layer, IVec2::ZERO).len(), 16, "the ring itself");
        assert!(
            flood(&layer, IVec2::splat(-3)).is_empty(),
            "open space is endless"
        );
    }

    #[test]
    fn autotiles_pick_their_tile_by_their_neighbours() {
        let mut layer = layer();
        let one = layer.ink(&[IVec2::ZERO], TileInk::Autotile(0));
        assert_eq!(one, vec![(IVec2::ZERO, EMPTY_TILE, 100)], "alone");
        apply(&mut layer, &one);

        // a neighbour to the right turns the first one too
        let two = layer.ink(&[IVec2::X], TileInk::Autotile(0));
        assert_eq!(
            two,
            vec![(IVec2::ZERO, 100, 100 + 2), (IVec2::X, EMPTY_TILE, 100 + 8)]
        );
        apply(&mut layer, &two);

        // a block of three by three has a surrounded middle
        let block = layer.ink(
            &rectangle(IVec2::ZERO, IVec2::splat(2)),
            TileInk::Autotile(0),
        );
        apply(&mut layer, &block);
        assert_eq!(layer.tile(IVec2::ONE), 115);
        assert_eq!(layer.tile(IVec2::ZERO), 100 + 1 + 2, "up and right");
        assert_eq!(layer.tile(IVec2::splat(2)), 100 + 4 + 8, "down and left");
    }

    #[test]
    fn erasing_with_plain_ink_changes_only_the_cells() {
        let mut layer = layer();
        let changes = layer.ink(&[IVec2::ZERO, IVec2::X], TileInk::Autotile(0));
        apply(&mut layer, &changes);
        let erase = layer.ink(&[IVec2::X], TileInk::Tile(EMPTY_TILE));
        assert_eq!(erase, vec![(IVec2::X, 108, EMPTY_TILE)]);
    }
}
