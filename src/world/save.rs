//! Versioned binary snapshot save & load for infinite chunked `WorldGrid`.

use std::fs;

use bevy::utils::HashMap;

use crate::sim::grid::{BgWall, Cell, Chunk, WorldGrid, CHUNK_AREA};
use crate::sim::material::MaterialId;

pub const DEFAULT_SAVE_PATH: &str = "sandboxiy_world.bin";

const MAGIC: &[u8; 4] = b"SBOX";
const FORMAT_VERSION: u32 = 2;
/// Header: magic(4) + version(4) + seed(8) + chunk_count(4) = 20 bytes.
const HEADER_SIZE: usize = 4 + 4 + 8 + 4;
/// Compact cell payload: mat(1) + color_var(1) + temp(2) + life(2) + flags(1) = 7 bytes.
const BYTES_PER_CELL: usize = 7;
/// Per-chunk payload: cx(4) + cy(4) + cells(CHUNK_AREA * 7) + bg_walls(CHUNK_AREA).
const BYTES_PER_CHUNK: usize = 8 + CHUNK_AREA * BYTES_PER_CELL + CHUNK_AREA;

/// Saves all loaded chunks of `WorldGrid` (seed, chunk coordinates, compact cells, background walls)
/// to a compact versioned binary file (format v2) at `path`.
pub fn save_world(grid: &WorldGrid, path: &str) -> Result<(), String> {
    let chunk_count = u32::try_from(grid.chunks.len())
        .map_err(|_| "Too many loaded chunks to serialize".to_string())?;

    let total_size = HEADER_SIZE
        .checked_add(grid.chunks.len().saturating_mul(BYTES_PER_CHUNK))
        .ok_or_else(|| "Save buffer size overflow".to_string())?;
    let mut buf = Vec::with_capacity(total_size);

    // Header
    buf.extend_from_slice(MAGIC);
    buf.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    buf.extend_from_slice(&grid.seed.to_le_bytes());
    buf.extend_from_slice(&chunk_count.to_le_bytes());

    // Deterministic chunk ordering by (cy, cx)
    let mut keys: Vec<(i32, i32)> = grid.chunks.keys().copied().collect();
    keys.sort_unstable_by_key(|&(cx, cy)| (cy, cx));

    for key in keys {
        let (cx, cy) = key;
        let chunk = &grid.chunks[&key];
        buf.extend_from_slice(&cx.to_le_bytes());
        buf.extend_from_slice(&cy.to_le_bytes());

        for cell in chunk.cells.iter() {
            buf.push(cell.mat as u8);
            buf.push(cell.color_var);
            buf.extend_from_slice(&cell.temp.to_le_bytes());
            buf.extend_from_slice(&cell.life.to_le_bytes());
            buf.push(cell.flags);
        }

        for &bg in chunk.bg_walls.iter() {
            buf.push(bg as u8);
        }
    }

    fs::write(path, &buf).map_err(|e| format!("Failed to write save file '{path}': {e}"))
}

/// Loads a version 2 infinite-chunk world snapshot from `path` into `grid`, validating the header,
/// version, and exact file length before modifying `grid`, then wakes all chunks.
pub fn load_world(grid: &mut WorldGrid, path: &str) -> Result<(), String> {
    let data = fs::read(path).map_err(|e| format!("Failed to read save file '{path}': {e}"))?;

    if data.len() < HEADER_SIZE {
        return Err(format!(
            "Save file '{path}' is too small ({} bytes, expected at least {HEADER_SIZE})",
            data.len()
        ));
    }

    if &data[0..4] != MAGIC {
        return Err(format!("Invalid save file magic header in '{path}'"));
    }

    let version = u32::from_le_bytes(data[4..8].try_into().unwrap());
    if version != FORMAT_VERSION {
        return Err(format!(
            "Unsupported save version {version} (expected {FORMAT_VERSION})"
        ));
    }

    let seed = u64::from_le_bytes(data[8..16].try_into().unwrap());
    let chunk_count = u32::from_le_bytes(data[16..20].try_into().unwrap()) as usize;

    let expected_len = chunk_count
        .checked_mul(BYTES_PER_CHUNK)
        .and_then(|n| n.checked_add(HEADER_SIZE))
        .ok_or_else(|| format!("Corrupt save file '{path}': chunk count overflow"))?;

    if data.len() != expected_len {
        return Err(format!(
            "Corrupt save file '{path}': expected {expected_len} bytes for {chunk_count} chunks, got {}",
            data.len()
        ));
    }

    let mut chunks = HashMap::with_capacity(chunk_count);
    let mut offset = HEADER_SIZE;

    for _ in 0..chunk_count {
        let cx = i32::from_le_bytes(data[offset..offset + 4].try_into().unwrap());
        let cy = i32::from_le_bytes(data[offset + 4..offset + 8].try_into().unwrap());
        offset += 8;

        let mut chunk = Chunk::new_empty();
        for i in 0..CHUNK_AREA {
            let mat = MaterialId::from_u8(data[offset]);
            let color_var = data[offset + 1];
            let temp = i16::from_le_bytes([data[offset + 2], data[offset + 3]]);
            let life = u16::from_le_bytes([data[offset + 4], data[offset + 5]]);
            let flags = data[offset + 6];
            offset += BYTES_PER_CELL;

            chunk.cells[i] = Cell {
                mat,
                color_var,
                temp,
                life,
                vx: 0,
                vy: 0,
                flags,
                updated_tick: 0,
            };
        }

        for i in 0..CHUNK_AREA {
            chunk.bg_walls[i] = BgWall::from_u8(data[offset + i]);
        }
        offset += CHUNK_AREA;

        chunks.insert((cx, cy), chunk);
    }

    grid.clear();
    grid.chunks = chunks;
    grid.seed = seed;
    grid.tick = 0;
    let rng_init = seed ^ 0x9E37_79B9_7F4A_7C15;
    grid.rng_state = if rng_init == 0 {
        0x9E37_79B9_7F4A_7C15
    } else {
        rng_init
    };
    grid.loaded_chunks_count = grid.chunks.len();
    grid.wake_all();

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::grid::{FLAG_BURNING, FLAG_WET};
    use crate::state::WorldPreset;
    use crate::world::generator::ensure_chunks_around;

    fn temp_save_path(name: &str) -> String {
        let mut p = std::env::temp_dir();
        p.push(format!("sandboxiy_test_{name}_{}.bin", std::process::id()));
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn round_trip_save_and_load_preserves_negative_and_positive_chunks() {
        let path = temp_save_path("roundtrip_v2");
        let mut original = WorldGrid::new(777_123);

        // Stream chunks across negative and positive coordinates
        ensure_chunks_around(&mut original, -256, -128, 1, 1, WorldPreset::Overworld);
        ensure_chunks_around(&mut original, 320, 512, 1, 1, WorldPreset::Overworld);

        // Set custom cell states at both negative and positive coordinates
        let custom_pos = (-250, -120);
        original.set(
            custom_pos.0,
            custom_pos.1,
            Cell {
                mat: MaterialId::Lava,
                color_var: 199,
                temp: 1234,
                life: 456,
                vx: 0,
                vy: 0,
                flags: FLAG_BURNING | FLAG_WET,
                updated_tick: 0,
            },
        );
        original.set_bg(custom_pos.0, custom_pos.1, BgWall::MagmaStone);

        let custom_pos_2 = (325, 515);
        original.set(
            custom_pos_2.0,
            custom_pos_2.1,
            Cell {
                mat: MaterialId::Diamond,
                color_var: 77,
                temp: -42,
                life: 999,
                vx: 0,
                vy: 0,
                flags: FLAG_WET,
                updated_tick: 0,
            },
        );
        original.set_bg(custom_pos_2.0, custom_pos_2.1, BgWall::AbyssStone);

        save_world(&original, &path).expect("save_world should succeed");

        let mut loaded = WorldGrid::new(0);
        load_world(&mut loaded, &path).expect("load_world should succeed");
        let _ = fs::remove_file(&path);

        assert_eq!(loaded.seed, original.seed);
        assert_eq!(loaded.chunks.len(), original.chunks.len());
        assert_eq!(loaded.loaded_chunks_count, original.chunks.len());

        let loaded_c1 = loaded.get(custom_pos.0, custom_pos.1).unwrap();
        assert_eq!(loaded_c1.mat, MaterialId::Lava);
        assert_eq!(loaded_c1.color_var, 199);
        assert_eq!(loaded_c1.temp, 1234);
        assert_eq!(loaded_c1.life, 456);
        assert_eq!(loaded_c1.flags, FLAG_BURNING | FLAG_WET);
        assert_eq!(loaded.get_bg(custom_pos.0, custom_pos.1), BgWall::MagmaStone);

        let loaded_c2 = loaded.get(custom_pos_2.0, custom_pos_2.1).unwrap();
        assert_eq!(loaded_c2.mat, MaterialId::Diamond);
        assert_eq!(loaded_c2.color_var, 77);
        assert_eq!(loaded_c2.temp, -42);
        assert_eq!(loaded_c2.life, 999);
        assert_eq!(loaded_c2.flags, FLAG_WET);
        assert_eq!(
            loaded.get_bg(custom_pos_2.0, custom_pos_2.1),
            BgWall::AbyssStone
        );

        for (&key, orig_chunk) in &original.chunks {
            let loaded_chunk = loaded
                .chunks
                .get(&key)
                .expect("every saved chunk must exist after load");
            assert!(loaded_chunk.active && loaded_chunk.active_next);
            for i in 0..CHUNK_AREA {
                assert_eq!(loaded_chunk.cells[i].mat, orig_chunk.cells[i].mat);
                assert_eq!(
                    loaded_chunk.cells[i].color_var,
                    orig_chunk.cells[i].color_var
                );
                assert_eq!(loaded_chunk.cells[i].temp, orig_chunk.cells[i].temp);
                assert_eq!(loaded_chunk.cells[i].life, orig_chunk.cells[i].life);
                assert_eq!(loaded_chunk.cells[i].flags, orig_chunk.cells[i].flags);
                assert_eq!(loaded_chunk.bg_walls[i], orig_chunk.bg_walls[i]);
            }
        }
    }

    #[test]
    fn load_rejects_invalid_magic_wrong_version_and_truncated_files() {
        let path = temp_save_path("invalid_v2");
        let mut grid = WorldGrid::new(1);

        // Wrong magic
        fs::write(&path, b"NOPE\x02\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00")
            .unwrap();
        assert!(load_world(&mut grid, &path).is_err());

        // Old version 1
        fs::write(&path, b"SBOX\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00")
            .unwrap();
        assert!(load_world(&mut grid, &path).is_err());

        // Truncated header
        fs::write(&path, b"SBOX").unwrap();
        assert!(load_world(&mut grid, &path).is_err());

        // Header claims 1 chunk but body is missing
        fs::write(&path, b"SBOX\x02\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x01\x00\x00\x00")
            .unwrap();
        assert!(load_world(&mut grid, &path).is_err());

        let _ = fs::remove_file(&path);
    }
}
