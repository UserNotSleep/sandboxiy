//! SANDBOXIY — An Infinite 2D Falling-Sand Pixel Physics Sandbox Game built with Rust & Bevy.
//! Inspired by Noita & Minecraft: infinite streaming biomes & depths, 56+ physical materials,
//! grappling hook, bombs, survival/creative modes, weather, and real-time 2D dynamic lighting.

mod player;
mod render;
mod sim;
mod state;
mod tools;
mod ui;
mod world;

use bevy::diagnostic::FrameTimeDiagnosticsPlugin;
use bevy::prelude::*;

fn random_seed() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
    let mut z = nanos.wrapping_add(COUNTER.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

use player::{
    update_player, update_thrown_bombs, update_visual_particles, Player, ThrownBombs,
    VisualParticles,
};
use render::{render_world_texture, setup_renderer};
use sim::grid::WorldGrid;
use sim::machines::{step_rotors, sync_rotors_from_grid, RotorSystem};
use sim::step::step_simulation;
use state::{
    CameraMode, HoveredPixelInfo, Inventory, SandboxState, StatusToast, UiPointerState,
    WorldActionEvent, WorldPreset,
};
use tools::{
    grid_to_bevy, update_camera_and_shortcuts, update_cursor_and_brush, update_weather, CameraRig,
    MainCamera,
};
use ui::SandboxUiPlugin;
use world::generator::{biome_at, ensure_chunks_around, init_world};
use world::save::{load_world, save_world, DEFAULT_SAVE_PATH};

fn main() {
    App::new()
        .insert_resource(ClearColor(Color::srgb(0.05, 0.06, 0.09)))
        .add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: Some(Window {
                        title: "SANDBOXIY — Бесконечная 2D-песочница".into(),
                        resolution: (1440.0_f32, 860.0_f32).into(),
                        present_mode: bevy::window::PresentMode::AutoNoVsync,
                        ..default()
                    }),
                    ..default()
                })
                .set(ImagePlugin::default_nearest()),
        )
        .add_plugins(FrameTimeDiagnosticsPlugin)
        .add_plugins(SandboxUiPlugin)
        .insert_resource(Time::<Fixed>::from_hz(60.0))
        .insert_resource(WorldGrid::new(0x5A4D_B0C1))
        .init_resource::<RotorSystem>()
        .init_resource::<SandboxState>()
        .init_resource::<Player>()
        .init_resource::<ThrownBombs>()
        .init_resource::<VisualParticles>()
        .init_resource::<Inventory>()
        .init_resource::<CameraRig>()
        .init_resource::<UiPointerState>()
        .init_resource::<HoveredPixelInfo>()
        .init_resource::<StatusToast>()
        .add_event::<WorldActionEvent>()
        .add_systems(Startup, (setup_camera_and_world, setup_renderer))
        .add_systems(FixedUpdate, run_simulation_step)
        .add_systems(
            Update,
            (
                handle_world_actions,
                stream_world_chunks,
                update_camera_and_shortcuts,
                update_player,
                update_thrown_bombs,
                update_cursor_and_brush,
                update_weather,
                update_visual_particles,
                render_world_texture,
            )
                .chain(),
        )
        .run();
}

fn setup_camera_and_world(
    mut commands: Commands,
    mut grid: ResMut<WorldGrid>,
    mut player: ResMut<Player>,
    mut rig: ResMut<CameraRig>,
    mut toast: ResMut<StatusToast>,
) {
    let seed: u64 = random_seed();
    let spawn = init_world(&mut grid, WorldPreset::Overworld, seed);
    player.respawn_at(spawn);

    let start_pos = grid_to_bevy(player.center().x, player.center().y);
    rig.pos = start_pos;
    rig.zoom = 0.42;
    rig.target_zoom = 0.42;

    commands.spawn((
        Camera2d,
        MainCamera,
        Transform::from_xyz(start_pos.x, start_pos.y, 999.0),
        OrthographicProjection {
            scale: rig.zoom,
            ..OrthographicProjection::default_2d()
        },
    ));

    toast.show("Добро пожаловать в SANDBOXIY! [E] Крюк, [F] Бомба, [T] Факел, [G] Выживание, [H] Помощь");
}

fn stream_world_chunks(
    mut grid: ResMut<WorldGrid>,
    mut state: ResMut<SandboxState>,
    player: Res<Player>,
    rig: Res<CameraRig>,
) {
    let (fx, fy) = if state.camera_mode == CameraMode::Explorer {
        (player.center().x.round() as i32, player.center().y.round() as i32)
    } else {
        (rig.pos.x.round() as i32, (-rig.pos.y).round() as i32)
    };

    ensure_chunks_around(&mut grid, fx, fy, 8, 6, state.world_preset);
    state.current_biome = biome_at(fx, fy, state.world_preset, grid.seed);
    state.current_depth = (fy - 40) / 3;
}

fn run_simulation_step(
    mut grid: ResMut<WorldGrid>,
    mut rotors: ResMut<RotorSystem>,
    mut state: ResMut<SandboxState>,
    rig: Res<CameraRig>,
) {
    let cx = rig.pos.x.round() as i32;
    let cy = (-rig.pos.y).round() as i32;

    if (grid.tick % 8) == 0 {
        sync_rotors_from_grid(&grid, &mut rotors, cx, cy);
    }

    if state.paused {
        if state.step_once {
            step_simulation(&mut grid, cx, cy);
            sync_rotors_from_grid(&grid, &mut rotors, cx, cy);
            step_rotors(&mut grid, &mut rotors);
            state.step_once = false;
        }
        return;
    }

    let steps = state.sim_speed.clamp(1, 2);
    for _ in 0..steps {
        step_simulation(&mut grid, cx, cy);
        step_rotors(&mut grid, &mut rotors);
    }
}

fn handle_world_actions(
    mut events: EventReader<WorldActionEvent>,
    mut grid: ResMut<WorldGrid>,
    mut rotors: ResMut<RotorSystem>,
    mut state: ResMut<SandboxState>,
    mut player: ResMut<Player>,
    mut bombs: ResMut<ThrownBombs>,
    mut particles: ResMut<VisualParticles>,
    mut rig: ResMut<CameraRig>,
    mut toast: ResMut<StatusToast>,
) {
    for ev in events.read().copied() {
        match ev {
            WorldActionEvent::Regenerate(preset) => {
                let seed: u64 = random_seed();
                state.world_preset = preset;
                bombs.list.clear();
                particles.list.clear();
                rotors.rotors.clear();
                let spawn = init_world(&mut grid, preset, seed);
                player.respawn_at(spawn);
                rig.pos = grid_to_bevy(player.center().x, player.center().y);
                toast.show(format!(
                    "Создан мир «{}» (сид {:08X})",
                    preset.label(),
                    seed as u32
                ));
            }
            WorldActionEvent::Clear => {
                bombs.list.clear();
                particles.list.clear();
                rotors.rotors.clear();
                grid.clear();
                let seed: u64 = random_seed();
                state.world_preset = WorldPreset::Flat;
                let spawn = init_world(&mut grid, WorldPreset::Flat, seed);
                player.respawn_at(spawn);
                rig.pos = grid_to_bevy(player.center().x, player.center().y);
                toast.show("Мир очищен до плоской площадки");
            }
            WorldActionEvent::Save => match save_world(&grid, DEFAULT_SAVE_PATH) {
                Ok(()) => toast.show(format!(
                    "Сохранено {} чанков в {}",
                    grid.chunks.len(),
                    DEFAULT_SAVE_PATH
                )),
                Err(e) => toast.show(format!("Ошибка сохранения: {}", e)),
            },
            WorldActionEvent::Load => match load_world(&mut grid, DEFAULT_SAVE_PATH) {
                Ok(()) => toast.show(format!(
                    "Загружено {} чанков из {}",
                    grid.chunks.len(),
                    DEFAULT_SAVE_PATH
                )),
                Err(e) => toast.show(format!("Ошибка загрузки: {}", e)),
            },
            WorldActionEvent::RespawnPlayer => {
                let sp = player.spawn_pos;
                player.respawn_at(sp);
                rig.pos = grid_to_bevy(player.center().x, player.center().y);
                toast.show("Игрок возрождён");
            }
        }
    }
}
