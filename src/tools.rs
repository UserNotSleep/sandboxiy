//! Infinite camera control with screen shake, cursor-to-grid projection,
//! brush painting/digging/thermal/bomb/vacuum/vortex tools, Survival inventory integration,
//! keyboard shortcuts, brush gizmo preview, and dynamic weather.

use bevy::input::mouse::{MouseMotion, MouseWheel};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use crate::player::{Player, VisualParticle, VisualParticles};
use crate::sim::grid::{WorldGrid, FLAG_BURNING, FLAG_FREE_FALL};
use crate::sim::machines::stamp_blueprint;
use crate::sim::material::MaterialId;
use crate::state::{
    BlueprintKind, BrushMode, BrushShape, CameraMode, DayCycleMode, GameMode, HoveredPixelInfo,
    Inventory, SandboxState, StatusToast, UiPointerState, WeatherMode, WorldActionEvent,
};

#[derive(Component)]
pub struct MainCamera;

#[derive(Resource)]
pub struct CameraRig {
    pub zoom: f32,
    pub target_zoom: f32,
    pub pos: Vec2,
    pub shake: f32,
}

impl Default for CameraRig {
    fn default() -> Self {
        Self {
            zoom: 0.45,
            target_zoom: 0.45,
            pos: Vec2::ZERO,
            shake: 0.0,
        }
    }
}

/// Converts infinite world grid pixel `(gx, gy)` (where `gy` increases DOWNWARD)
/// to Bevy 2D world coordinates.
#[inline]
pub fn grid_to_bevy(gx: f32, gy: f32) -> Vec2 {
    Vec2::new(gx + 0.5, -(gy + 0.5))
}

/// Converts Bevy 2D world coordinates to integer infinite grid coordinates `(gx, gy)`.
#[inline]
pub fn bevy_to_grid(world: Vec2) -> IVec2 {
    IVec2::new(world.x.floor() as i32, (-world.y).floor() as i32)
}

#[allow(clippy::too_many_arguments)]
pub fn update_camera_and_shortcuts(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    mut wheel_events: EventReader<MouseWheel>,
    mut motion_events: EventReader<MouseMotion>,
    mut state: ResMut<SandboxState>,
    mut inventory: ResMut<Inventory>,
    mut toast: ResMut<StatusToast>,
    mut actions: EventWriter<WorldActionEvent>,
    ui_ptr: Res<UiPointerState>,
    hovered: Res<HoveredPixelInfo>,
    player: Res<Player>,
    mut grid: ResMut<WorldGrid>,
    mut rig: ResMut<CameraRig>,
    mut cam_q: Query<(&mut Transform, &mut OrthographicProjection), With<MainCamera>>,
) {
    let dt = time.delta_secs().min(0.05);
    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);

    // --- Keyboard shortcuts ---
    if keys.just_pressed(KeyCode::Tab) {
        state.camera_mode = match state.camera_mode {
            CameraMode::Explorer => {
                toast.show("Свободная камера (WASD / перетаскивание СКМ)");
                CameraMode::FreeCam
            }
            CameraMode::FreeCam => {
                toast.show("Режим игрока (A/D движение, W/Пробел прыжок и ранец, E крюк)");
                CameraMode::Explorer
            }
        };
    }

    if keys.just_pressed(KeyCode::KeyG) {
        state.game_mode = state.game_mode.toggle();
        toast.show(match state.game_mode {
            GameMode::Creative => "Творчество — бесконечные материалы и бессмертие",
            GameMode::Survival => "Выживание — добывайте ресурсы, следите за ОЗ и кислородом!",
        });
    }

    // Quick-place glowing 2x2 Torch (`T` key)
    if keys.just_pressed(KeyCode::KeyT) {
        let target = if !ui_ptr.over_ui {
            hovered.world_pos
        } else {
            None
        }
        .unwrap_or_else(|| {
            IVec2::new(
                player.pos.x.floor() as i32,
                player.pos.y.floor() as i32 - 2,
            )
        });

        if state.game_mode == GameMode::Survival && inventory.get(MaterialId::Torch) == 0 {
            toast.show("Нет факелов! Соберите ещё или включите Творчество [G]");
        } else {
            let mut placed = 0;
            for dy in 0..=1 {
                for dx in 0..=1 {
                    let px = target.x + dx;
                    let py = target.y + dy;
                    let Some(existing) = grid.get(px, py) else {
                        continue;
                    };
                    if existing.mat == MaterialId::Bedrock {
                        continue;
                    }
                    if existing.is_empty() || existing.mat.is_gas() || existing.mat.is_liquid() {
                        if state.game_mode == GameMode::Survival && !inventory.consume(MaterialId::Torch) {
                            break;
                        }
                        grid.set_mat(px, py, MaterialId::Torch);
                        placed += 1;
                    }
                }
            }
            if placed > 0 {
                toast.show("Факел установлен");
            }
        }
    }

    if keys.just_pressed(KeyCode::KeyP) {
        state.paused = !state.paused;
        toast.show(if state.paused {
            "Симуляция на паузе"
        } else {
            "Симуляция продолжена"
        });
    }

    if keys.just_pressed(KeyCode::Period) {
        state.paused = true;
        state.step_once = true;
    }

    if keys.just_pressed(KeyCode::KeyL) && !ctrl {
        state.lighting_enabled = !state.lighting_enabled;
        toast.show(if state.lighting_enabled {
            "Динамический свет: ВКЛ"
        } else {
            "Динамический свет: ВЫКЛ (полная яркость)"
        });
    }

    if keys.just_pressed(KeyCode::KeyV) {
        state.thermal_vision = !state.thermal_vision;
        if state.thermal_vision {
            state.radiation_vision = false;
        }
        toast.show(if state.thermal_vision {
            "Тепловизор: ВКЛ"
        } else {
            "Тепловизор: ВЫКЛ"
        });
    }

    if keys.just_pressed(KeyCode::KeyX) {
        state.radiation_vision = !state.radiation_vision;
        if state.radiation_vision {
            state.thermal_vision = false;
        }
        toast.show(if state.radiation_vision {
            "Радиационное видение: ВКЛ"
        } else {
            "Радиационное видение: ВЫКЛ"
        });
    }

    if keys.just_pressed(KeyCode::KeyI) {
        state.inventory_open = !state.inventory_open;
    }

    if state.inventory_open && keys.just_pressed(KeyCode::Escape) {
        state.inventory_open = false;
    }

    if keys.just_pressed(KeyCode::KeyH) {
        state.show_help = !state.show_help;
    }

    if keys.just_pressed(KeyCode::KeyR) && !ctrl {
        actions.send(WorldActionEvent::Regenerate(state.world_preset));
    }

    if keys.just_pressed(KeyCode::Backspace) || keys.just_pressed(KeyCode::Home) {
        actions.send(WorldActionEvent::RespawnPlayer);
    }

    if ctrl && keys.just_pressed(KeyCode::KeyS) {
        actions.send(WorldActionEvent::Save);
    }
    if ctrl && keys.just_pressed(KeyCode::KeyL) {
        actions.send(WorldActionEvent::Load);
    }

    if keys.just_pressed(KeyCode::BracketLeft) {
        state.brush_radius = (state.brush_radius - 1).max(1);
    }
    if keys.just_pressed(KeyCode::BracketRight) {
        state.brush_radius = (state.brush_radius + 1).min(36);
    }
    if keys.just_pressed(KeyCode::KeyB) {
        state.brush_shape = state.brush_shape.next();
        toast.show(format!("Форма кисти: {}", state.brush_shape.label()));
    }

    // Hotbar keys 1..=9, 0 (10 slots)
    let digit_keys = [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
        KeyCode::Digit0,
    ];
    for (i, &kc) in digit_keys.iter().enumerate() {
        if keys.just_pressed(kc) {
            let mat = state.hotbar[i];
            state.active_hotbar_slot = i;
            state.selected_material = mat;
            state.active_category = mat.props().category;
            if matches!(state.brush_mode, BrushMode::Erase) {
                state.brush_mode = BrushMode::Paint;
            }
            toast.show(format!("Выбрано: {}", mat.props().name));
        }
    }

    // --- Scroll wheel: Ctrl+Scroll (or FreeCam) zooms; otherwise adjusts brush size ---
    let mut scroll_y = 0.0f32;
    for ev in wheel_events.read() {
        scroll_y += ev.y;
    }
    if !ui_ptr.over_ui && scroll_y.abs() > 0.01 {
        if ctrl || state.camera_mode == CameraMode::FreeCam {
            let factor = if scroll_y > 0.0 { 0.88 } else { 1.14 };
            rig.target_zoom = (rig.target_zoom * factor).clamp(0.14, 0.56);
        } else {
            let delta = if scroll_y > 0.0 { 1 } else { -1 };
            state.brush_radius = (state.brush_radius + delta).clamp(1, 36);
        }
    }

    // --- Infinite Camera Movement (NO world clamping!) ---
    let mut mouse_delta = Vec2::ZERO;
    for ev in motion_events.read() {
        mouse_delta += ev.delta;
    }

    if state.camera_mode == CameraMode::Explorer {
        let target = grid_to_bevy(player.center().x, player.center().y);
        let smooth = 1.0 - (-8.5 * dt).exp();
        rig.pos = rig.pos.lerp(target, smooth);
    } else {
        let pan_speed = 320.0 * rig.zoom;
        let mut dir = Vec2::ZERO;
        if keys.pressed(KeyCode::KeyW) || keys.pressed(KeyCode::ArrowUp) {
            dir.y += 1.0;
        }
        if keys.pressed(KeyCode::KeyS) || keys.pressed(KeyCode::ArrowDown) {
            dir.y -= 1.0;
        }
        if keys.pressed(KeyCode::KeyA) || keys.pressed(KeyCode::ArrowLeft) {
            dir.x -= 1.0;
        }
        if keys.pressed(KeyCode::KeyD) || keys.pressed(KeyCode::ArrowRight) {
            dir.x += 1.0;
        }
        if dir != Vec2::ZERO {
            rig.pos += dir.normalize() * pan_speed * dt;
        }
        if mouse_buttons.pressed(MouseButton::Middle) && !ui_ptr.over_ui {
            rig.pos.x -= mouse_delta.x * rig.zoom;
            rig.pos.y += mouse_delta.y * rig.zoom;
        }
    }

    // --- Consume Explosion Screen Shake & Smooth Decay ---
    if grid.explosion_shake > 0.0 {
        rig.shake = (rig.shake + grid.explosion_shake).min(12.0);
        grid.explosion_shake = 0.0;
    }
    rig.shake *= (-9.0 * dt).exp();
    if rig.shake < 0.05 {
        rig.shake = 0.0;
    }

    let zoom_smooth = 1.0 - (-12.0 * dt).exp();
    rig.zoom += (rig.target_zoom - rig.zoom) * zoom_smooth;

    if let Ok((mut transform, mut proj)) = cam_q.get_single_mut() {
        let t = time.elapsed_secs();
        let shake_x = if rig.shake > 0.0 {
            (t * 71.0).sin() * rig.shake * 0.85
        } else {
            0.0
        };
        let shake_y = if rig.shake > 0.0 {
            (t * 89.0).cos() * rig.shake * 0.85
        } else {
            0.0
        };
        transform.translation.x = rig.pos.x + shake_x;
        transform.translation.y = rig.pos.y + shake_y;
        proj.scale = rig.zoom;
    }

    // Advance day/night cycle if in Auto mode
    match state.day_cycle_mode {
        DayCycleMode::Auto => {
            state.time_of_day = (state.time_of_day + dt * 0.012) % 1.0;
        }
        DayCycleMode::Day => {
            state.time_of_day = 0.28;
        }
        DayCycleMode::Night => {
            state.time_of_day = 0.78;
        }
    }

    if toast.timer > 0.0 {
        toast.timer = (toast.timer - dt).max(0.0);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn update_cursor_and_brush(
    windows: Query<&Window, With<PrimaryWindow>>,
    cam_q: Query<(&Camera, &GlobalTransform), With<MainCamera>>,
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    ui_ptr: Res<UiPointerState>,
    mut state: ResMut<SandboxState>,
    mut inventory: ResMut<Inventory>,
    mut hovered: ResMut<HoveredPixelInfo>,
    mut toast: ResMut<StatusToast>,
    mut grid: ResMut<WorldGrid>,
    mut particles: ResMut<VisualParticles>,
    mut gizmos: Gizmos,
) {
    let Ok(window) = windows.get_single() else {
        return;
    };
    let Ok((camera, cam_tf)) = cam_q.get_single() else {
        return;
    };

    let Some(cursor_screen) = window.cursor_position() else {
        hovered.world_pos = None;
        hovered.material = None;
        hovered.radiation = 0.0;
        state.last_paint_pos = None;
        return;
    };

    let Ok(world_pos) = camera.viewport_to_world_2d(cam_tf, cursor_screen) else {
        return;
    };
    let gp = bevy_to_grid(world_pos);

    hovered.world_pos = Some(gp);
    if let Some(cell) = grid.get(gp.x, gp.y) {
        hovered.material = Some(cell.mat);
        hovered.temp = cell.temp;
        hovered.radiation = crate::player::sample_radiation_at(&grid, gp.x, gp.y);
    } else {
        hovered.material = None;
        hovered.temp = 20;
        hovered.radiation = 0.0;
    }

    if ui_ptr.over_ui {
        state.last_paint_pos = None;
        if !mouse.pressed(MouseButton::Left) {
            state.line_anchor = None;
        }
        return;
    }

    let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);

    // Blueprint stamping mode: show 36x36 cyan-gold preview gizmo, LMB stamps, RMB cancels.
    if state.active_blueprint != BlueprintKind::None {
        let center = grid_to_bevy(gp.x as f32, gp.y as f32);
        let cyan = Color::srgba(0.28, 0.94, 1.0, 0.94);
        let gold = Color::srgba(1.0, 0.82, 0.30, 0.88);

        // Outer solid cyan 36x36 box
        gizmos.rect_2d(center, Vec2::splat(36.0), cyan);

        // Inner dashed gold 34x34 frame (3 dashed segments per edge)
        let half = 17.0;
        let segs = [(-17.0f32, -9.0f32), (-4.0, 4.0), (9.0, 17.0)];
        for (a, b) in segs {
            gizmos.line_2d(
                center + Vec2::new(a, half),
                center + Vec2::new(b, half),
                gold,
            );
            gizmos.line_2d(
                center + Vec2::new(a, -half),
                center + Vec2::new(b, -half),
                gold,
            );
            gizmos.line_2d(
                center + Vec2::new(-half, a),
                center + Vec2::new(-half, b),
                gold,
            );
            gizmos.line_2d(
                center + Vec2::new(half, a),
                center + Vec2::new(half, b),
                gold,
            );
        }
        // Subtle center alignment crosshair
        gizmos.line_2d(center - Vec2::new(3.0, 0.0), center + Vec2::new(3.0, 0.0), gold);
        gizmos.line_2d(center - Vec2::new(0.0, 3.0), center + Vec2::new(0.0, 3.0), gold);

        if mouse.just_pressed(MouseButton::Left) {
            let bp = state.active_blueprint;
            stamp_blueprint(&mut grid, gp.x, gp.y, bp);
            toast.show(format!("Установлена схема: {}", bp.label()));
            if !shift {
                state.active_blueprint = BlueprintKind::None;
            }
            state.last_paint_pos = None;
            state.line_anchor = None;
        } else if mouse.just_pressed(MouseButton::Right) {
            state.active_blueprint = BlueprintKind::None;
            toast.show("Выбор схемы отменён");
        }
        return;
    }

    // Eyedropper: Alt + LMB or Q key
    if (alt && mouse.just_pressed(MouseButton::Left)) || keys.just_pressed(KeyCode::KeyQ) {
        if let Some(mat) = hovered.material {
            if !mat.is_empty() {
                state.selected_material = mat;
                state.active_category = mat.props().category;
                state.brush_mode = BrushMode::Paint;
                toast.show(format!("Пипетка: {}", mat.props().name));
            }
        }
        return;
    }

    // Cancel Shift straight-line preview if user right-clicks mid-drag.
    if mouse.just_pressed(MouseButton::Right) && state.line_anchor.is_some() {
        state.line_anchor = None;
    }

    let supports_line = !matches!(
        state.brush_mode,
        BrushMode::Bomb | BrushMode::Vacuum | BrushMode::Vortex | BrushMode::NeutronBeam
    );

    // Start Shift straight-line anchor on LMB press.
    if shift && mouse.just_pressed(MouseButton::Left) && supports_line {
        state.line_anchor = Some(gp);
        state.last_paint_pos = None;
    }

    // Draw brush preview gizmo (and crisp straight-line preview while Shift-dragging).
    {
        let center = grid_to_bevy(gp.x as f32, gp.y as f32);
        let r = state.brush_radius as f32;
        let preview_color = match state.brush_mode {
            BrushMode::Erase => Color::srgba(1.0, 0.35, 0.35, 0.85),
            BrushMode::Heat => Color::srgba(1.0, 0.6, 0.15, 0.9),
            BrushMode::Freeze => Color::srgba(0.45, 0.88, 1.0, 0.9),
            BrushMode::Bomb => Color::srgba(1.0, 0.25, 0.15, 0.95),
            BrushMode::Vacuum => Color::srgba(0.32, 0.95, 0.85, 0.92),
            BrushMode::Vortex => Color::srgba(0.76, 0.44, 1.0, 0.95),
            BrushMode::NeutronBeam => Color::srgba(0.35, 1.0, 0.85, 0.92),
            _ => {
                let c = state.selected_material.props().base_color;
                Color::srgba(c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0, 0.9)
            }
        };

        if matches!(state.brush_mode, BrushMode::Vacuum | BrushMode::Vortex) {
            let field_r = (state.brush_radius * 3).clamp(8, 72) as f32;
            gizmos.circle_2d(center, 3.0, preview_color);
            gizmos.circle_2d(
                center,
                field_r,
                preview_color.with_alpha(0.38),
            );
        } else {
            match state.brush_shape {
                BrushShape::Circle | BrushShape::Spray => {
                    gizmos.circle_2d(center, r.max(0.75), preview_color);
                }
                BrushShape::Square => {
                    let side = (r * 2.0 + 1.0).max(1.0);
                    gizmos.rect_2d(center, Vec2::splat(side), preview_color);
                }
            }
        }

        if let Some(anchor) = state.line_anchor {
            let a = grid_to_bevy(anchor.x as f32, anchor.y as f32);
            let rail_color = Color::srgba(1.0, 1.0, 1.0, 0.45);
            match state.brush_shape {
                BrushShape::Circle | BrushShape::Spray => {
                    gizmos.circle_2d(a, r.max(0.75), rail_color);
                }
                BrushShape::Square => {
                    let side = (r * 2.0 + 1.0).max(1.0);
                    gizmos.rect_2d(a, Vec2::splat(side), rail_color);
                }
            }
            gizmos.line_2d(a, center, Color::srgba(1.0, 1.0, 1.0, 0.9));
            let delta = center - a;
            let len = delta.length();
            if len > 0.5 && r >= 1.5 {
                let perp = Vec2::new(-delta.y, delta.x) / len * r;
                gizmos.line_2d(a + perp, center + perp, rail_color);
                gizmos.line_2d(a - perp, center - perp, rail_color);
            }
        }
    }

    let is_survival = state.game_mode == GameMode::Survival;
    let mut out_of_mat = false;

    // Commit Shift straight-line stroke ONCE on LMB release.
    if mouse.just_released(MouseButton::Left) {
        if let Some(anchor) = state.line_anchor.take() {
            apply_stroke(
                &mut grid,
                &mut inventory,
                &mut particles,
                is_survival,
                &mut out_of_mat,
                anchor,
                gp,
                state.brush_radius,
                state.brush_shape,
                state.brush_mode,
                state.selected_material,
                shift,
            );
            if out_of_mat && toast.timer <= 0.1 {
                toast.show(format!(
                    "Нет материала: {}! Копайте (ПКМ), чтобы добыть",
                    state.selected_material.props().name
                ));
            }
            state.last_paint_pos = None;
            return;
        }
    }

    // While Shift-line anchor is active and LMB is held, ONLY show preview gizmo.
    if state.line_anchor.is_some() && mouse.pressed(MouseButton::Left) {
        return;
    }

    // Determine active stroke
    let left_down = mouse.pressed(MouseButton::Left);
    let right_down = mouse.pressed(MouseButton::Right);

    if !left_down && !right_down {
        state.last_paint_pos = None;
        state.line_anchor = None;
        return;
    }

    let effective_mode = if right_down {
        BrushMode::Erase
    } else {
        state.brush_mode
    };

    // Bomb mode triggers once per click
    if effective_mode == BrushMode::Bomb {
        if mouse.just_pressed(MouseButton::Left) && grid.is_loaded(gp.x, gp.y) {
            let radius = (state.brush_radius * 2).clamp(8, 36);
            grid.pending_explosions.push((gp.x, gp.y, radius, 145));
            grid.wake_pixel(gp.x, gp.y);
        }
        return;
    }

    // Continuous field tools: Vacuum, Vortex & NeutronBeam
    if effective_mode == BrushMode::Vacuum {
        apply_vacuum(&mut grid, &mut inventory, gp.x, gp.y, state.brush_radius);
        return;
    }
    if effective_mode == BrushMode::Vortex {
        apply_vortex(&mut grid, gp.x, gp.y, state.brush_radius);
        return;
    }
    if effective_mode == BrushMode::NeutronBeam {
        let drag_dir = state.last_paint_pos.map_or(IVec2::ZERO, |prev| gp - prev);
        apply_neutron_beam(
            &mut grid,
            gp.x,
            gp.y,
            state.brush_radius,
            state.brush_shape,
            drag_dir,
        );
        state.last_paint_pos = Some(gp);
        return;
    }

    let from = state.last_paint_pos.unwrap_or(gp);

    apply_stroke(
        &mut grid,
        &mut inventory,
        &mut particles,
        is_survival,
        &mut out_of_mat,
        from,
        gp,
        state.brush_radius,
        state.brush_shape,
        effective_mode,
        state.selected_material,
        shift,
    );

    if out_of_mat && toast.timer <= 0.1 {
        toast.show(format!(
            "Нет материала: {}! Копайте (ПКМ), чтобы добыть",
            state.selected_material.props().name
        ));
    }

    state.last_paint_pos = Some(gp);
}

#[allow(clippy::too_many_arguments)]
fn apply_stroke(
    grid: &mut WorldGrid,
    inventory: &mut Inventory,
    particles: &mut VisualParticles,
    is_survival: bool,
    out_of_mat: &mut bool,
    from: IVec2,
    to: IVec2,
    radius: i32,
    shape: BrushShape,
    mode: BrushMode,
    mat: MaterialId,
    break_bedrock: bool,
) {
    let dx = (to.x - from.x).abs();
    let dy = (to.y - from.y).abs();
    let steps = dx.max(dy).max(1);

    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let cx = (from.x as f32 + (to.x - from.x) as f32 * t).round() as i32;
        let cy = (from.y as f32 + (to.y - from.y) as f32 * t).round() as i32;
        apply_brush_stamp(
            grid,
            inventory,
            particles,
            is_survival,
            out_of_mat,
            cx,
            cy,
            radius,
            shape,
            mode,
            mat,
            break_bedrock,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_brush_stamp(
    grid: &mut WorldGrid,
    inventory: &mut Inventory,
    particles: &mut VisualParticles,
    is_survival: bool,
    out_of_mat: &mut bool,
    cx: i32,
    cy: i32,
    radius: i32,
    shape: BrushShape,
    mode: BrushMode,
    mat: MaterialId,
    break_bedrock: bool,
) {
    let r = radius.max(0);
    let r_sq = r * r;

    for dy in -r..=r {
        for dx in -r..=r {
            let in_shape = match shape {
                BrushShape::Circle => dx * dx + dy * dy <= r_sq,
                BrushShape::Square => true,
                BrushShape::Spray => dx * dx + dy * dy <= r_sq && grid.rand_chance(1, 5),
            };
            if !in_shape {
                continue;
            }

            let px = cx + dx;
            let py = cy + dy;
            let Some(existing) = grid.get(px, py) else {
                continue;
            };

            match mode {
                BrushMode::Paint => {
                    if existing.mat == MaterialId::Bedrock {
                        continue;
                    }
                    let can_replace = existing.is_empty()
                        || existing.mat.is_gas()
                        || (mat.is_solid() && existing.mat.is_liquid());
                    if can_replace {
                        if is_survival && !inventory.consume(mat) {
                            *out_of_mat = true;
                            continue;
                        }
                        grid.set_mat(px, py, mat);
                    }
                }
                BrushMode::Overwrite => {
                    if existing.mat == MaterialId::Bedrock && !break_bedrock {
                        continue;
                    }
                    if existing.mat == mat {
                        continue;
                    }
                    if is_survival && !inventory.consume(mat) {
                        *out_of_mat = true;
                        continue;
                    }
                    grid.set_mat(px, py, mat);
                }
                BrushMode::Erase => {
                    if existing.mat == MaterialId::Bedrock && !break_bedrock {
                        continue;
                    }
                    if !existing.is_empty() {
                        let dug_mat = existing.mat;
                        if dug_mat != MaterialId::Bedrock {
                            inventory.add(dug_mat, 1);
                        }
                        grid.set_mat(px, py, MaterialId::Air);

                        if dug_mat.is_solid() || dug_mat.is_powder() {
                            let is_precious =
                                matches!(dug_mat, MaterialId::Gold | MaterialId::Diamond);
                            let denom = if is_precious {
                                (r.max(1) + 2) as u32
                            } else {
                                (r.max(1) * 3 + 6) as u32
                            };
                            if grid.rand_chance(1, denom) {
                                let vx = ((grid.rand_u8() as f32 / 255.0) - 0.5) * 76.0;
                                let vy = -12.0 - (grid.rand_u8() as f32 / 255.0) * 48.0;
                                let (color, end_color, gravity, life, size, emissive) = match dug_mat {
                                    MaterialId::Gold => (
                                        [255, 240, 120],
                                        [255, 165, 30],
                                        65.0,
                                        0.26 + (grid.rand_u8() as f32 / 255.0) * 0.24,
                                        if grid.rand_chance(1, 3) { 2 } else { 1 },
                                        true,
                                    ),
                                    MaterialId::Diamond => (
                                        [220, 255, 255],
                                        [70, 215, 255],
                                        55.0,
                                        0.28 + (grid.rand_u8() as f32 / 255.0) * 0.26,
                                        if grid.rand_chance(1, 3) { 2 } else { 1 },
                                        true,
                                    ),
                                    _ => {
                                        let base = dug_mat.props().base_color;
                                        let em = dug_mat.props().emission;
                                        (
                                            base,
                                            [
                                                (base[0] as f32 * 0.45) as u8,
                                                (base[1] as f32 * 0.45) as u8,
                                                (base[2] as f32 * 0.45) as u8,
                                            ],
                                            165.0,
                                            0.18 + (grid.rand_u8() as f32 / 255.0) * 0.20,
                                            1,
                                            (em[0] | em[1] | em[2]) > 0,
                                        )
                                    }
                                };
                                particles.spawn(VisualParticle {
                                    pos: Vec2::new(px as f32 + 0.5, py as f32 + 0.5),
                                    vel: Vec2::new(vx, vy),
                                    color,
                                    end_color,
                                    life,
                                    max_life: life,
                                    gravity,
                                    size,
                                    emissive,
                                });
                            }
                        }
                    }
                }
                BrushMode::Heat => {
                    if let Some(cell) = grid.get_mut(px, py) {
                        cell.temp = (cell.temp + 120).min(1400);
                        if cell.mat.props().flammability > 0 {
                            cell.flags |= FLAG_BURNING;
                        }
                    }
                    if existing.is_empty() && grid.rand_chance(1, 6) {
                        grid.set_mat(px, py, MaterialId::Fire);
                    } else {
                        grid.wake_pixel(px, py);
                    }
                }
                BrushMode::Freeze => {
                    if existing.mat == MaterialId::Water {
                        grid.set_mat(px, py, MaterialId::Ice);
                    } else if existing.mat == MaterialId::Lava {
                        grid.set_mat(px, py, MaterialId::Obsidian);
                    } else if matches!(existing.mat, MaterialId::Fire | MaterialId::Ember) {
                        grid.set_mat(px, py, MaterialId::Smoke);
                    } else if let Some(cell) = grid.get_mut(px, py) {
                        cell.temp = (cell.temp - 80).max(-180);
                        cell.flags &= !FLAG_BURNING;
                        grid.wake_pixel(px, py);
                    }
                }
                BrushMode::Bomb
                | BrushMode::Vacuum
                | BrushMode::Vortex
                | BrushMode::NeutronBeam => {}
            }
        }
    }
}

/// Emits 2–4 fast `MaterialId::Neutron` particles per tick inside the brush area
/// (only into `Air`, `Water`, `HeavyWater`, `Glass`, or `Steam`) with lively non-zero
/// velocities in `-2..=2` and `life` in `55..=85`.
fn apply_neutron_beam(
    grid: &mut WorldGrid,
    cx: i32,
    cy: i32,
    brush_radius: i32,
    shape: BrushShape,
    drag_dir: IVec2,
) {
    let r = brush_radius.max(0);
    let r_sq = r * r;
    let span = r * 2 + 1;
    let count = 2 + (grid.rand_u8() % 3) as usize; // 2..=4 particles per tick

    for _ in 0..count {
        for _attempt in 0..6 {
            let (dx, dy) = if r == 0 {
                (0, 0)
            } else {
                let dx = (grid.next_rand() as i32).rem_euclid(span) - r;
                let dy = (grid.next_rand() as i32).rem_euclid(span) - r;
                let in_shape = match shape {
                    BrushShape::Square => true,
                    BrushShape::Circle | BrushShape::Spray => dx * dx + dy * dy <= r_sq,
                };
                if !in_shape {
                    continue;
                }
                (dx, dy)
            };

            let px = cx + dx;
            let py = cy + dy;
            let Some(existing) = grid.get(px, py) else {
                continue;
            };
            if !matches!(
                existing.mat,
                MaterialId::Air
                    | MaterialId::Water
                    | MaterialId::HeavyWater
                    | MaterialId::Glass
                    | MaterialId::Steam
            ) {
                continue;
            }

            let (mut vx, mut vy) = if drag_dir != IVec2::ZERO && grid.rand_chance(2, 3) {
                let jx = (grid.rand_u8() % 3) as i32 - 1;
                let jy = (grid.rand_u8() % 3) as i32 - 1;
                (
                    (drag_dir.x.signum() * 2 + jx).clamp(-2, 2) as i8,
                    (drag_dir.y.signum() * 2 + jy).clamp(-2, 2) as i8,
                )
            } else {
                (
                    (grid.rand_u8() % 5) as i8 - 2,
                    (grid.rand_u8() % 5) as i8 - 2,
                )
            };
            if vx == 0 && vy == 0 {
                vx = if grid.rand_bool() { 2 } else { -2 };
                vy = if grid.rand_bool() { 1 } else { -1 };
            }
            let life = 55 + (grid.rand_u8() as u16 % 31); // 55..=85

            grid.set_mat(px, py, MaterialId::Neutron);
            if let Some(n) = grid.get_mut(px, py) {
                n.vx = vx;
                n.vy = vy;
                n.life = life;
            }
            break;
        }
    }
}

/// Pulls nearby powders, liquids, and gases within `radius * 3` toward `(cx, cy)`.
/// Pixels reaching within 3px of the cursor are sucked up and added to `inventory`!
fn apply_vacuum(
    grid: &mut WorldGrid,
    inventory: &mut Inventory,
    cx: i32,
    cy: i32,
    brush_radius: i32,
) {
    let pull_r = (brush_radius * 3).clamp(8, 72);
    let pull_r_sq = pull_r * pull_r;

    // First, suck up any loose matter within 3px of cursor center
    for dy in -3..=3 {
        for dx in -3..=3 {
            if dx * dx + dy * dy > 9 {
                continue;
            }
            let px = cx + dx;
            let py = cy + dy;
            if let Some(cell) = grid.get(px, py) {
                if cell.mat.is_powder() || cell.mat.is_liquid() || cell.mat.is_gas() {
                    inventory.add(cell.mat, 1);
                    grid.set_mat(px, py, MaterialId::Air);
                }
            }
        }
    }

    // Pull loose matter radially inward in expanding rings so pixels stream smoothly
    for ring in 4..=pull_r {
        for dy in -ring..=ring {
            for dx in -ring..=ring {
                let d2 = dx * dx + dy * dy;
                if d2 > ring * ring || d2 <= (ring - 1) * (ring - 1) || d2 > pull_r_sq {
                    continue;
                }
                let px = cx + dx;
                let py = cy + dy;
                let Some(cell) = grid.get(px, py) else {
                    continue;
                };
                if !(cell.mat.is_powder() || cell.mat.is_liquid() || cell.mat.is_gas()) {
                    continue;
                }

                let step_x = (-dx).signum();
                let step_y = (-dy).signum();
                let candidates = [
                    (px + step_x * 2, py + step_y * 2),
                    (px + step_x, py + step_y),
                    (px + step_x, py),
                    (px, py + step_y),
                ];

                for (nx, ny) in candidates {
                    if let Some(target) = grid.get(nx, ny) {
                        if target.is_empty() || (target.mat.is_gas() && !cell.mat.is_gas()) {
                            grid.swap(px, py, nx, ny);
                            if let Some(moved) = grid.get_mut(nx, ny) {
                                moved.flags |= FLAG_FREE_FALL;
                                moved.vx = (step_x * 2) as i8;
                                moved.vy = (step_y * 2) as i8;
                            }
                            break;
                        }
                    }
                }
            }
        }
    }
}

/// Swirling gravity-well tornado: tangentially + radially accelerates nearby powders,
/// liquids, and gases within `radius * 3` around `(cx, cy)`.
fn apply_vortex(grid: &mut WorldGrid, cx: i32, cy: i32, brush_radius: i32) {
    let vortex_r = (brush_radius * 3).clamp(10, 72);
    let vortex_r_sq = vortex_r * vortex_r;

    for dy in -vortex_r..=vortex_r {
        for dx in -vortex_r..=vortex_r {
            let d2 = dx * dx + dy * dy;
            if d2 < 4 || d2 > vortex_r_sq {
                continue;
            }
            if !grid.rand_chance(2, 3) {
                continue;
            }
            let px = cx + dx;
            let py = cy + dy;
            let Some(cell) = grid.get(px, py) else {
                continue;
            };
            if !(cell.mat.is_powder() || cell.mat.is_liquid() || cell.mat.is_gas()) {
                continue;
            }

            let dist = (d2 as f32).sqrt();
            let rx = dx as f32 / dist;
            let ry = dy as f32 / dist;
            // Counter-clockwise tangent + gentle swirl-in (or fling outward near eye)
            let tx = -ry;
            let ty = rx;
            let radial = if dist < 6.0 { 0.45 } else { -0.35 };
            let speed = (2.6 - (dist / vortex_r as f32) * 1.1).clamp(1.2, 2.8);

            let vx = (tx * speed + rx * radial).round() as i32;
            let vy = (ty * speed + ry * radial).round() as i32;
            if vx == 0 && vy == 0 {
                continue;
            }

            let nx = px + vx;
            let ny = py + vy;
            if let Some(target) = grid.get(nx, ny) {
                if target.is_empty()
                    || target.mat.is_gas()
                    || target.mat.is_liquid()
                    || target.mat.is_powder()
                {
                    grid.swap(px, py, nx, ny);
                    if let Some(moved) = grid.get_mut(nx, ny) {
                        moved.flags |= FLAG_FREE_FALL;
                        moved.vx = vx.clamp(-6, 6) as i8;
                        moved.vy = vy.clamp(-6, 6) as i8;
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
pub struct FallingMeteor {
    pos: Vec2,
    vel: Vec2,
    life: f32,
}

/// Dynamic weather system: Rain, Snow, and dramatic crater-blasting Meteors!
pub fn update_weather(
    time: Res<Time>,
    state: Res<SandboxState>,
    rig: Res<CameraRig>,
    mut grid: ResMut<WorldGrid>,
    mut meteors: Local<Vec<FallingMeteor>>,
    mut meteor_cooldown: Local<f32>,
) {
    if state.paused {
        return;
    }

    let dt = time.delta_secs().min(0.05);
    let cam_g = bevy_to_grid(rig.pos);
    let half_w = (700.0 * rig.zoom).clamp(90.0, 380.0) as i32;
    let top_y = cam_g.y - (400.0 * rig.zoom).clamp(65.0, 240.0) as i32;

    match state.weather {
        WeatherMode::Clear => {}
        WeatherMode::Rain => {
            let count = 10;
            for _ in 0..count {
                let rx = cam_g.x - half_w + (grid.next_rand() as i32).rem_euclid(half_w * 2 + 1);
                let ry = top_y + (grid.rand_u8() as i32 % 8);
                if let Some(c) = grid.get(rx, ry) {
                    if c.is_empty() {
                        grid.set_mat(rx, ry, MaterialId::Water);
                        if let Some(drop) = grid.get_mut(rx, ry) {
                            drop.flags |= FLAG_FREE_FALL;
                            drop.vy = 3;
                        }
                    }
                }
            }
        }
        WeatherMode::Snow => {
            let count = 6;
            for _ in 0..count {
                let rx = cam_g.x - half_w + (grid.next_rand() as i32).rem_euclid(half_w * 2 + 1);
                let ry = top_y + (grid.rand_u8() as i32 % 8);
                if let Some(c) = grid.get(rx, ry) {
                    if c.is_empty() {
                        grid.set_mat(rx, ry, MaterialId::Snow);
                        let vx = (grid.rand_u8() % 3) as i8 - 1;
                        if let Some(flake) = grid.get_mut(rx, ry) {
                            flake.flags |= FLAG_FREE_FALL;
                            flake.vx = vx;
                        }
                    }
                }
            }
        }
        WeatherMode::Meteors => {
            *meteor_cooldown -= dt;
            if *meteor_cooldown <= 0.0 {
                *meteor_cooldown = 0.65 + (grid.rand_u8() as f32 / 255.0) * 1.1;
                let rx = cam_g.x - half_w + (grid.next_rand() as i32).rem_euclid(half_w * 2 + 1);
                let vx = 55.0 + (grid.rand_u8() as f32 / 255.0) * 75.0;
                let dir = if grid.rand_bool() { 1.0 } else { -1.0 };
                meteors.push(FallingMeteor {
                    pos: Vec2::new(rx as f32, top_y as f32),
                    vel: Vec2::new(vx * dir, 175.0 + (grid.rand_u8() as f32 / 255.0) * 65.0),
                    life: 4.5,
                });
            }
        }
    }

    // Update active flaming meteors (even if weather just switched, let in-flight meteors land)
    if !meteors.is_empty() {
        let mut active = Vec::with_capacity(meteors.len());
        for mut m in meteors.drain(..) {
            m.life -= dt;
            if m.life <= 0.0 {
                continue;
            }

            let delta = m.vel * dt;
            let steps = (delta.length().ceil() as i32).clamp(1, 20);
            let step = delta / steps as f32;
            let mut impacted = false;

            for _ in 0..steps {
                m.pos += step;
                let mx = m.pos.x.floor() as i32;
                let my = m.pos.y.floor() as i32;
                if grid.is_solid_at(mx, my) {
                    // Stamp a 3x3 cluster of Stone + Lava + Fire and blast a crater!
                    for dy in -1..=1 {
                        for dx in -1..=1 {
                            let px = mx + dx;
                            let py = my + dy;
                            if let Some(c) = grid.get(px, py) {
                                if c.mat != MaterialId::Bedrock {
                                    let mat = if dx == 0 && dy == 0 {
                                        MaterialId::Stone
                                    } else if (dx + dy).abs() == 1 {
                                        MaterialId::Lava
                                    } else {
                                        MaterialId::Fire
                                    };
                                    grid.set_mat(px, py, mat);
                                }
                            }
                        }
                    }
                    grid.pending_explosions.push((mx, my, 14, 150));
                    grid.wake_pixel(mx, my);
                    impacted = true;
                    break;
                }
            }

            if !impacted {
                // Paint fiery meteor trail (Lava core + Fire/Smoke halo)
                let mx = m.pos.x.floor() as i32;
                let my = m.pos.y.floor() as i32;
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let px = mx + dx;
                        let py = my + dy;
                        if let Some(c) = grid.get(px, py) {
                            if c.is_empty() || c.mat.is_gas() {
                                let mat = if dx == 0 && dy == 0 {
                                    MaterialId::Lava
                                } else if grid.rand_chance(2, 3) {
                                    MaterialId::Fire
                                } else {
                                    MaterialId::Smoke
                                };
                                grid.set_mat(px, py, mat);
                            }
                        }
                    }
                }
                active.push(m);
            }
        }
        *meteors = active;
    }
}
