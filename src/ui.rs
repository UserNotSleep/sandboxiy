//! Sleek dark translucent game HUD and UI interactions for SANDBOXIY (Bevy 0.15).

use bevy::diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use crate::player::Player;
use crate::sim::grid::WorldGrid;
use crate::sim::material::{Category, MaterialId, Phase};
use crate::state::{
    BlueprintKind, BrushMode, CameraMode, GameMode, HoveredPixelInfo, Inventory, SandboxState,
    StatusToast, UiPointerState, WeatherMode, WorldActionEvent, WorldPreset,
};

pub struct SandboxUiPlugin;

impl Plugin for SandboxUiPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<FrameTimeDiagnosticsPlugin>() {
            app.add_plugins(FrameTimeDiagnosticsPlugin);
        }

        app.add_systems(Startup, setup_hud).add_systems(
            Update,
            (
                update_ui_pointer_state,
                handle_ui_buttons,
                sync_ui_visuals,
                update_telemetry_and_inspector,
                update_status_toast,
            ),
        );
    }
}

// ---------------------------------------------------------------------------
// Theme Palette — Sleek Dark-Obsidian Glass & Luminous Cyan/Gold Accents
// ---------------------------------------------------------------------------

const PANEL_BG: Color = Color::srgba(0.035, 0.051, 0.082, 0.84);
const PANEL_BORDER: Color = Color::srgba(0.431, 0.588, 0.824, 0.22);
const DIVIDER_COLOR: Color = Color::srgba(0.431, 0.588, 0.824, 0.18);

const BTN_IDLE_BG: Color = Color::srgba(0.072, 0.096, 0.145, 0.80);
const BTN_HOVER_BG: Color = Color::srgba(0.132, 0.178, 0.262, 0.92);
const BTN_ACTIVE_BG: Color = Color::srgba(0.115, 0.305, 0.495, 0.94);
const BTN_ACTIVE_HOVER_BG: Color = Color::srgba(0.155, 0.385, 0.610, 0.98);

const BTN_MAT_ACTIVE_BG: Color = Color::srgba(0.145, 0.280, 0.420, 0.95);
const BTN_MAT_ACTIVE_HOVER_BG: Color = Color::srgba(0.190, 0.355, 0.525, 0.98);
const BTN_MAT_ACTIVE_BORDER: Color = Color::srgba(0.98, 0.82, 0.38, 0.95);

const BTN_IDLE_BORDER: Color = Color::srgba(0.431, 0.588, 0.824, 0.18);
const BTN_HOVER_BORDER: Color = Color::srgba(0.48, 0.72, 0.96, 0.52);
const BTN_ACTIVE_BORDER: Color = Color::srgba(0.42, 0.86, 1.0, 0.95);

const BTN_DANGER_IDLE_BG: Color = Color::srgba(0.22, 0.09, 0.12, 0.86);
const BTN_DANGER_HOVER_BG: Color = Color::srgba(0.36, 0.13, 0.17, 0.95);
const BTN_DANGER_BORDER: Color = Color::srgba(0.76, 0.28, 0.32, 0.58);

const BTN_THERMAL_ACTIVE_BG: Color = Color::srgba(0.76, 0.22, 0.08, 0.95);
const BTN_THERMAL_ACTIVE_HOVER_BG: Color = Color::srgba(0.90, 0.30, 0.12, 0.98);
const BTN_THERMAL_ACTIVE_BORDER: Color = Color::srgba(1.0, 0.58, 0.18, 0.98);

const BTN_BLUEPRINT_ACTIVE_BG: Color = Color::srgba(0.08, 0.44, 0.56, 0.95);
const BTN_BLUEPRINT_ACTIVE_HOVER_BG: Color = Color::srgba(0.12, 0.54, 0.68, 0.98);
const BTN_BLUEPRINT_ACTIVE_BORDER: Color = Color::srgba(0.32, 0.96, 1.0, 0.98);

const TEXT_PRIMARY: Color = Color::srgb(0.94, 0.96, 0.99);
const TEXT_MUTED: Color = Color::srgb(0.58, 0.66, 0.78);
const TEXT_ACCENT: Color = Color::srgb(0.99, 0.81, 0.34);
const TEXT_CYAN: Color = Color::srgb(0.46, 0.86, 1.0);

const BAR_TRACK_BG: Color = Color::srgba(0.05, 0.07, 0.11, 0.92);
const BAR_HP_COLOR: Color = Color::srgb(0.94, 0.28, 0.32);
const BAR_O2_COLOR: Color = Color::srgb(0.30, 0.85, 1.0);
const BAR_JET_COLOR: Color = Color::srgb(0.99, 0.75, 0.24);

// ---------------------------------------------------------------------------
// Marker Components
// ---------------------------------------------------------------------------

/// Attached to every visible interactive HUD panel so pointer hits over empty
/// space inside a panel still block world painting.
#[derive(Component)]
struct UiPanel;

/// Logical action performed when a HUD button is pressed.
#[derive(Component, Clone, Copy, Debug)]
enum UiAction {
    SelectPreset(WorldPreset),
    ToggleCameraMode,
    ToggleGameMode,
    CycleWeather,
    TogglePause,
    StepOnce,
    ToggleSpeed,
    ToggleLighting,
    ToggleThermal,
    CycleBlueprint,
    CycleDayMode,
    SaveWorld,
    LoadWorld,
    ClearWorld,
    ToggleHelp,
    SelectBrushMode(BrushMode),
    CycleBrushShape,
    BrushSizeDelta(i32),
    SelectCategory(Category),
    SelectMaterial(MaterialId),
    CloseHelp,
}

/// Identifies dynamic text labels synchronized with `SandboxState` / `Inventory`.
#[derive(Component, Clone, Copy, Debug)]
enum DynamicLabel {
    CameraMode,
    GameMode,
    Weather,
    Pause,
    Speed,
    Lighting,
    Thermal,
    Blueprint,
    Sky,
    BrushShape,
    BrushSize,
    SelectedMaterial,
}

/// Identifies dynamic text labels in the top-right telemetry & inspector card.
#[derive(Component, Clone, Copy, Debug)]
enum TelemetryLabel {
    BiomeDepth,
    Treasure,
    Stats,
    Inspector,
}

/// Identifies the Explorer vitals fill bars.
#[derive(Component, Clone, Copy, Debug)]
enum VitalBar {
    Hp,
    Oxygen,
    Jetpack,
}

#[derive(Component)]
struct VitalsContainer;

#[derive(Component)]
struct InspectorSwatch;

#[derive(Component)]
struct SelectedMaterialSwatch;

#[derive(Component)]
struct CategoryRow(Category);

#[derive(Component)]
struct ToastWrapper;

#[derive(Component)]
struct ToastCard;

#[derive(Component)]
struct ToastText;

#[derive(Component)]
struct HelpModal;

// ---------------------------------------------------------------------------
// HUD Construction
// ---------------------------------------------------------------------------

/// Loads a native system TrueType font with full Cyrillic glyph coverage at runtime
/// (adds 0 bytes to the binary), falling back to Bevy's default font if unavailable.
fn load_cyrillic_font(fonts: &mut Assets<Font>) -> Handle<Font> {
    const CANDIDATES: &[&str] = &[
        "C:\\Windows\\Fonts\\segoeui.ttf",
        "C:\\Windows\\Fonts\\arial.ttf",
        "C:\\Windows\\Fonts\\tahoma.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/liberation-sans/LiberationSans-Regular.ttf",
    ];
    for path in CANDIDATES {
        if let Ok(bytes) = std::fs::read(path) {
            if let Ok(font) = Font::try_from_bytes(bytes) {
                return fonts.add(font);
            }
        }
    }
    Handle::<Font>::default()
}

#[inline]
fn phase_label(phase: Phase) -> &'static str {
    match phase {
        Phase::Empty => "Пусто",
        Phase::Solid => "Твёрдое",
        Phase::Powder => "Сыпучее",
        Phase::Liquid => "Жидкость",
        Phase::Gas => "Газ",
    }
}

fn setup_hud(
    mut commands: Commands,
    state: Res<SandboxState>,
    mut fonts: ResMut<Assets<Font>>,
) {
    let ui_font = load_cyrillic_font(&mut fonts);
    spawn_top_bar(&mut commands, &state, &ui_font);
    spawn_telemetry_panel(&mut commands, &ui_font);
    spawn_left_tool_strip(&mut commands, &state, &ui_font);
    spawn_bottom_palette(&mut commands, &state, &ui_font);
    spawn_status_toast(&mut commands, &ui_font);
    spawn_help_modal(&mut commands, &ui_font);
}

fn spawn_top_bar(commands: &mut Commands, state: &SandboxState, font: &Handle<Font>) {
    commands
        .spawn((
            UiPanel,
            Interaction::None,
            GlobalZIndex(10),
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(6.0),
                left: Val::Px(6.0),
                right: Val::Px(6.0),
                padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                column_gap: Val::Px(6.0),
                row_gap: Val::Px(3.0),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(PANEL_BG),
            BorderColor(PANEL_BORDER),
            BorderRadius::all(Val::Px(7.0)),
        ))
        .with_children(|bar| {
            // Left cluster: Brand + Presets + Camera Mode + Game Mode + Weather
            bar.spawn(Node {
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                align_items: AlignItems::Center,
                column_gap: Val::Px(4.0),
                row_gap: Val::Px(3.0),
                ..default()
            })
            .with_children(|left| {
                // Brand badge
                left.spawn((
                    Node {
                        padding: UiRect::axes(Val::Px(7.0), Val::Px(2.5)),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.18, 0.14, 0.06, 0.88)),
                    BorderColor(Color::srgba(0.95, 0.74, 0.28, 0.72)),
                    BorderRadius::all(Val::Px(5.0)),
                ))
                .with_children(|badge| {
                    badge.spawn((
                        Text::new("SANDBOXIY"),
                        TextFont {
                            font: font.clone(),
                            font_size: 12.5,
                            ..default()
                        },
                        TextColor(TEXT_ACCENT),
                    ));
                });

                spawn_v_divider(left);

                // World presets
                for preset in [
                    WorldPreset::Overworld,
                    WorldPreset::Caverns,
                    WorldPreset::Flat,
                ] {
                    spawn_action_button(
                        left,
                        preset.label(),
                        UiAction::SelectPreset(preset),
                        12.0,
                        false,
                        font,
                    );
                }

                spawn_v_divider(left);

                // Camera mode toggle
                spawn_dynamic_button(
                    left,
                    state.camera_mode.label(),
                    UiAction::ToggleCameraMode,
                    DynamicLabel::CameraMode,
                    12.0,
                    font,
                );

                // Creative / Survival rules toggle
                spawn_dynamic_button(
                    left,
                    state.game_mode.label(),
                    UiAction::ToggleGameMode,
                    DynamicLabel::GameMode,
                    12.0,
                    font,
                );

                // Weather cycler
                let weather_label = format!("Погода: {}", state.weather.label());
                spawn_dynamic_button(
                    left,
                    &weather_label,
                    UiAction::CycleWeather,
                    DynamicLabel::Weather,
                    12.0,
                    font,
                );
            });

            // Right cluster: Sim controls + Visual toggles + World actions
            bar.spawn(Node {
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                align_items: AlignItems::Center,
                column_gap: Val::Px(5.0),
                row_gap: Val::Px(4.0),
                ..default()
            })
            .with_children(|right| {
                spawn_dynamic_button(
                    right,
                    "Пауза [P]",
                    UiAction::TogglePause,
                    DynamicLabel::Pause,
                    12.0,
                    font,
                );

                spawn_action_button(right, "Шаг", UiAction::StepOnce, 12.0, false, font);

                spawn_dynamic_button(
                    right,
                    "1x",
                    UiAction::ToggleSpeed,
                    DynamicLabel::Speed,
                    12.0,
                    font,
                );

                spawn_v_divider(right);

                spawn_dynamic_button(
                    right,
                    "Свет: Вкл",
                    UiAction::ToggleLighting,
                    DynamicLabel::Lighting,
                    12.0,
                    font,
                );

                spawn_dynamic_button(
                    right,
                    "Тепло [V]",
                    UiAction::ToggleThermal,
                    DynamicLabel::Thermal,
                    12.0,
                    font,
                );

                let bp_label = format!("Схема: {}", state.active_blueprint.label());
                spawn_dynamic_button(
                    right,
                    &bp_label,
                    UiAction::CycleBlueprint,
                    DynamicLabel::Blueprint,
                    12.0,
                    font,
                );

                let sky_label = format!("Небо: {}", state.day_cycle_mode.label());
                spawn_dynamic_button(
                    right,
                    &sky_label,
                    UiAction::CycleDayMode,
                    DynamicLabel::Sky,
                    12.0,
                    font,
                );

                spawn_v_divider(right);

                spawn_action_button(right, "Сохр.", UiAction::SaveWorld, 12.0, false, font);
                spawn_action_button(right, "Загр.", UiAction::LoadWorld, 12.0, false, font);
                spawn_action_button(right, "Очистить", UiAction::ClearWorld, 12.0, true, font);
                spawn_action_button(right, "Помощь (?)", UiAction::ToggleHelp, 12.0, false, font);
            });
        });
}

fn spawn_telemetry_panel(commands: &mut Commands, font: &Handle<Font>) {
    commands
        .spawn((
            UiPanel,
            Interaction::None,
            GlobalZIndex(10),
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(42.0),
                right: Val::Px(6.0),
                min_width: Val::Px(220.0),
                padding: UiRect::axes(Val::Px(9.0), Val::Px(6.0)),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Stretch,
                row_gap: Val::Px(3.5),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(PANEL_BG),
            BorderColor(PANEL_BORDER),
            BorderRadius::all(Val::Px(7.0)),
        ))
        .with_children(|panel| {
            // 1. Biome & Depth
            panel.spawn((
                TelemetryLabel::BiomeDepth,
                Text::new("Лес  |  Поверхность"),
                TextFont {
                    font: font.clone(),
                    font_size: 12.0,
                    ..default()
                },
                TextColor(TEXT_CYAN),
            ));

            // 2. Treasure Score + Loaded Chunks + FPS
            panel
                .spawn(Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::SpaceBetween,
                    column_gap: Val::Px(10.0),
                    ..default()
                })
                .with_children(|row| {
                    row.spawn((
                        TelemetryLabel::Treasure,
                        Text::new("Сокровища: 0"),
                        TextFont {
                            font: font.clone(),
                            font_size: 11.5,
                            ..default()
                        },
                        TextColor(TEXT_ACCENT),
                    ));

                    row.spawn((
                        TelemetryLabel::Stats,
                        Text::new("Чанки: 0  |  FPS: --"),
                        TextFont {
                            font: font.clone(),
                            font_size: 11.0,
                            ..default()
                        },
                        TextColor(TEXT_MUTED),
                    ));
                });

            // 3. Explorer Vitals (HP, O2, Jetpack) — visible in Explorer mode
            panel
                .spawn((
                    VitalsContainer,
                    Node {
                        display: Display::Flex,
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(3.0),
                        margin: UiRect::top(Val::Px(2.0)),
                        ..default()
                    },
                ))
                .with_children(|vitals| {
                    spawn_h_divider(vitals);
                    spawn_vital_bar_row(vitals, "ОЗ", BAR_HP_COLOR, VitalBar::Hp, font);
                    spawn_vital_bar_row(vitals, "O2", BAR_O2_COLOR, VitalBar::Oxygen, font);
                    spawn_vital_bar_row(vitals, "Джет", BAR_JET_COLOR, VitalBar::Jetpack, font);
                });

            spawn_h_divider(panel);

            // 4. Cursor Pixel Inspector
            panel
                .spawn(Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(6.0),
                    ..default()
                })
                .with_children(|row| {
                    row.spawn((
                        InspectorSwatch,
                        Node {
                            width: Val::Px(10.0),
                            height: Val::Px(10.0),
                            border: UiRect::all(Val::Px(1.0)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.2, 0.24, 0.3, 0.5)),
                        BorderColor(Color::srgba(1.0, 1.0, 1.0, 0.35)),
                        BorderRadius::all(Val::Px(2.0)),
                    ));

                    row.spawn((
                        TelemetryLabel::Inspector,
                        Text::new("Наведите на мир"),
                        TextFont {
                            font: font.clone(),
                            font_size: 11.5,
                            ..default()
                        },
                        TextColor(TEXT_PRIMARY),
                    ));
                });
        });
}

fn spawn_vital_bar_row(
    parent: &mut ChildBuilder,
    label: &str,
    fill_color: Color,
    bar: VitalBar,
    font: &Handle<Font>,
) {
    parent
        .spawn(Node {
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: Val::Px(6.0),
            ..default()
        })
        .with_children(|row| {
            row.spawn((
                Node {
                    width: Val::Px(30.0),
                    ..default()
                },
                Text::new(label),
                TextFont {
                    font: font.clone(),
                    font_size: 10.5,
                    ..default()
                },
                TextColor(TEXT_MUTED),
            ));

            row.spawn((
                Node {
                    flex_grow: 1.0,
                    height: Val::Px(6.0),
                    border: UiRect::all(Val::Px(1.0)),
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(BAR_TRACK_BG),
                BorderColor(Color::srgba(0.30, 0.36, 0.48, 0.55)),
                BorderRadius::all(Val::Px(3.0)),
            ))
            .with_children(|track| {
                track.spawn((
                    bar,
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Percent(100.0),
                        ..default()
                    },
                    BackgroundColor(fill_color),
                    BorderRadius::all(Val::Px(2.0)),
                ));
            });
        });
}

fn spawn_left_tool_strip(commands: &mut Commands, state: &SandboxState, font: &Handle<Font>) {
    commands
        .spawn((
            UiPanel,
            Interaction::None,
            GlobalZIndex(10),
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(42.0),
                left: Val::Px(6.0),
                width: Val::Px(98.0),
                padding: UiRect::all(Val::Px(5.0)),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Stretch,
                row_gap: Val::Px(3.0),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(PANEL_BG),
            BorderColor(PANEL_BORDER),
            BorderRadius::all(Val::Px(7.0)),
        ))
        .with_children(|strip| {
            spawn_section_label(strip, "ИНСТРУМЕНТЫ", font);

            for mode in [
                BrushMode::Paint,
                BrushMode::Overwrite,
                BrushMode::Erase,
                BrushMode::Heat,
                BrushMode::Freeze,
                BrushMode::Bomb,
                BrushMode::Vacuum,
                BrushMode::Vortex,
            ] {
                spawn_action_button(
                    strip,
                    mode.label(),
                    UiAction::SelectBrushMode(mode),
                    11.5,
                    matches!(mode, BrushMode::Bomb),
                    font,
                );
            }

            spawn_h_divider(strip);
            spawn_section_label(strip, "Форма", font);

            spawn_dynamic_button(
                strip,
                state.brush_shape.label(),
                UiAction::CycleBrushShape,
                DynamicLabel::BrushShape,
                11.5,
                font,
            );

            spawn_h_divider(strip);
            spawn_section_label(strip, "Размер", font);

            strip
                .spawn(Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::SpaceBetween,
                    column_gap: Val::Px(3.0),
                    ..default()
                })
                .with_children(|row| {
                    spawn_compact_button(row, "-", UiAction::BrushSizeDelta(-1), font);
                    row.spawn((
                        DynamicLabel::BrushSize,
                        Text::new("5"),
                        TextFont {
                            font: font.clone(),
                            font_size: 12.5,
                            ..default()
                        },
                        TextColor(TEXT_CYAN),
                    ));
                    spawn_compact_button(row, "+", UiAction::BrushSizeDelta(1), font);
                });
        });
}

fn spawn_bottom_palette(commands: &mut Commands, state: &SandboxState, font: &Handle<Font>) {
    commands
        .spawn((
            UiPanel,
            Interaction::None,
            GlobalZIndex(10),
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(6.0),
                left: Val::Px(6.0),
                right: Val::Px(6.0),
                padding: UiRect::axes(Val::Px(8.0), Val::Px(5.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(4.0),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(PANEL_BG),
            BorderColor(PANEL_BORDER),
            BorderRadius::all(Val::Px(7.0)),
        ))
        .with_children(|dock| {
            // Row 1: Category tabs + Active material readout
            dock.spawn(Node {
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                column_gap: Val::Px(6.0),
                row_gap: Val::Px(3.0),
                ..default()
            })
            .with_children(|header| {
                // Category tabs
                header
                    .spawn(Node {
                        flex_direction: FlexDirection::Row,
                        flex_wrap: FlexWrap::Wrap,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(4.0),
                        row_gap: Val::Px(3.0),
                        ..default()
                    })
                    .with_children(|tabs| {
                        for cat in Category::ALL {
                            spawn_action_button(
                                tabs,
                                cat.label(),
                                UiAction::SelectCategory(cat),
                                11.5,
                                false,
                                font,
                            );
                        }
                    });

                // Selected material info pill with luminous accent border
                let init_props = state.selected_material.props();
                let init_mat_text = format!(
                    "{} ({})",
                    init_props.name,
                    phase_label(init_props.phase)
                );
                header
                    .spawn((
                        Node {
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            column_gap: Val::Px(6.0),
                            padding: UiRect::axes(Val::Px(8.0), Val::Px(2.5)),
                            border: UiRect::all(Val::Px(1.0)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.065, 0.11, 0.175, 0.90)),
                        BorderColor(Color::srgba(0.45, 0.84, 1.0, 0.58)),
                        BorderRadius::all(Val::Px(5.0)),
                    ))
                    .with_children(|info| {
                        info.spawn((
                            SelectedMaterialSwatch,
                            Node {
                                width: Val::Px(11.0),
                                height: Val::Px(11.0),
                                border: UiRect::all(Val::Px(1.0)),
                                ..default()
                            },
                            BackgroundColor(Color::srgb_u8(228, 202, 134)),
                            BorderColor(Color::srgba(1.0, 0.92, 0.65, 0.72)),
                            BorderRadius::all(Val::Px(2.0)),
                        ));

                        info.spawn((
                            DynamicLabel::SelectedMaterial,
                            Text::new(init_mat_text),
                            TextFont {
                                font: font.clone(),
                                font_size: 11.5,
                                ..default()
                            },
                            TextColor(TEXT_PRIMARY),
                        ));
                    });
            });

            // Row 2: One pre-built wrappable row per category (all 72 materials across 6 tabs fit cleanly)
            for cat in Category::ALL {
                let mats = MaterialId::palette_for_category(cat);
                dock.spawn((
                    CategoryRow(cat),
                    Node {
                        display: if cat == Category::Powders {
                            Display::Flex
                        } else {
                            Display::None
                        },
                        flex_direction: FlexDirection::Row,
                        flex_wrap: FlexWrap::Wrap,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(3.5),
                        row_gap: Val::Px(3.0),
                        ..default()
                    },
                ))
                .with_children(|row| {
                    for mat in mats {
                        let props = mat.props();
                        let [r, g, b] = props.base_color;
                        row.spawn((
                            Button,
                            UiAction::SelectMaterial(mat),
                            Node {
                                padding: UiRect::axes(Val::Px(5.5), Val::Px(2.5)),
                                flex_direction: FlexDirection::Row,
                                align_items: AlignItems::Center,
                                column_gap: Val::Px(4.5),
                                border: UiRect::all(Val::Px(1.0)),
                                ..default()
                            },
                            BackgroundColor(BTN_IDLE_BG),
                            BorderColor(BTN_IDLE_BORDER),
                            BorderRadius::all(Val::Px(4.5)),
                        ))
                        .with_children(|btn| {
                            btn.spawn((
                                Node {
                                    width: Val::Px(10.0),
                                    height: Val::Px(10.0),
                                    border: UiRect::all(Val::Px(1.0)),
                                    ..default()
                                },
                                BackgroundColor(Color::srgb_u8(r, g, b)),
                                BorderColor(Color::srgba(1.0, 1.0, 1.0, 0.35)),
                                BorderRadius::all(Val::Px(2.0)),
                            ));

                            btn.spawn((
                                Text::new(props.name),
                                TextFont {
                                    font: font.clone(),
                                    font_size: 11.5,
                                    ..default()
                                },
                                TextColor(TEXT_PRIMARY),
                            ));
                        });
                    }
                });
            }
        });
}

fn spawn_status_toast(commands: &mut Commands, font: &Handle<Font>) {
    commands
        .spawn((
            ToastWrapper,
            GlobalZIndex(20),
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(52.0),
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                display: Display::None,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
        ))
        .with_children(|wrapper| {
            wrapper
                .spawn((
                    ToastCard,
                    Node {
                        padding: UiRect::axes(Val::Px(13.0), Val::Px(5.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.035, 0.055, 0.095, 0.90)),
                    BorderColor(Color::srgba(0.42, 0.86, 1.0, 0.72)),
                    BorderRadius::all(Val::Px(14.0)),
                ))
                .with_children(|card| {
                    card.spawn((
                        ToastText,
                        Text::new(""),
                        TextFont {
                            font: font.clone(),
                            font_size: 13.0,
                            ..default()
                        },
                        TextColor(TEXT_PRIMARY),
                    ));
                });
        });
}

fn spawn_help_modal(commands: &mut Commands, font: &Handle<Font>) {
    const CONTROLS: [(&str, &str); 12] = [
        ("ЛКМ / ПКМ", "Применить инструмент / рисовать  |  ПКМ — Быстро копать"),
        ("Shift / Alt / Q", "Shift + ЛКМ — Прямая линия  |  Alt + ЛКМ / Q — Пипетка"),
        ("Колесо / [ ] / B", "Размер кисти (Ctrl + Колесо — зум)  |  B — Форма кисти"),
        ("Tab / G", "Игрок / Свободная камера  |  G — Творчество / Выживание"),
        ("A / D / W / S", "A / D — Ходьба  |  W / Пробел — Прыжок и джетпак  |  S — Нырять"),
        ("E / F / T", "E — Крюк-кошка  |  F — Бросить бомбу  |  T — Поставить факел"),
        ("WASD / СКМ", "Перемещение камеры (в режиме свободной камеры)"),
        ("1–9 / P / . / L", "1–9 — Быстрые материалы  |  P — Пауза  |  . — 1 шаг  |  L — Освещение"),
        ("V", "Тепловизор (инфракрасная камера тепла)"),
        ("Схема", "Готовые рабочие механизмы (Паровая турбина, Печь, Электромотор, Биолаб)"),
        ("R / Backspace", "R — Новый мир  |  Backspace — Возродиться"),
        ("Ctrl+S / Ctrl+L", "Сохранить / Загрузить мир  |  H — Помощь"),
    ];

    commands
        .spawn((
            HelpModal,
            UiPanel,
            Interaction::None,
            GlobalZIndex(30),
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(0.0),
                bottom: Val::Px(0.0),
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                display: Display::None,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.02, 0.03, 0.05, 0.68)),
        ))
        .with_children(|backdrop| {
            backdrop
                .spawn((
                    Node {
                        width: Val::Px(680.0),
                        max_width: Val::Percent(94.0),
                        padding: UiRect::all(Val::Px(14.0)),
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(8.0),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.065, 0.08, 0.115, 0.97)),
                    BorderColor(Color::srgba(0.38, 0.62, 0.88, 0.75)),
                    BorderRadius::all(Val::Px(10.0)),
                ))
                .with_children(|card| {
                    // Header row
                    card.spawn(Node {
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        ..default()
                    })
                    .with_children(|hdr| {
                        hdr.spawn((
                            Text::new("УПРАВЛЕНИЕ SANDBOXIY"),
                            TextFont {
                                font: font.clone(),
                                font_size: 15.5,
                                ..default()
                            },
                            TextColor(TEXT_ACCENT),
                        ));

                        spawn_action_button(
                            hdr,
                            "Закрыть [H]",
                            UiAction::CloseHelp,
                            12.0,
                            false,
                            font,
                        );
                    });

                    spawn_h_divider(card);

                    // Keybind rows
                    card.spawn(Node {
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(4.5),
                        ..default()
                    })
                    .with_children(|list| {
                        for (key, desc) in CONTROLS {
                            list.spawn(Node {
                                flex_direction: FlexDirection::Row,
                                align_items: AlignItems::Center,
                                column_gap: Val::Px(10.0),
                                ..default()
                            })
                            .with_children(|row| {
                                row.spawn((
                                    Node {
                                        width: Val::Px(148.0),
                                        padding: UiRect::axes(Val::Px(6.0), Val::Px(2.0)),
                                        border: UiRect::all(Val::Px(1.0)),
                                        justify_content: JustifyContent::Center,
                                        ..default()
                                    },
                                    BackgroundColor(Color::srgba(0.12, 0.16, 0.24, 0.9)),
                                    BorderColor(BTN_IDLE_BORDER),
                                    BorderRadius::all(Val::Px(4.0)),
                                ))
                                .with_children(|pill| {
                                    pill.spawn((
                                        Text::new(key),
                                        TextFont {
                                            font: font.clone(),
                                            font_size: 11.0,
                                            ..default()
                                        },
                                        TextColor(TEXT_CYAN),
                                    ));
                                });

                                row.spawn((
                                    Text::new(desc),
                                    TextFont {
                                        font: font.clone(),
                                        font_size: 12.0,
                                        ..default()
                                    },
                                    TextColor(TEXT_PRIMARY),
                                ));
                            });
                        }
                    });
                });
        });
}

// ---------------------------------------------------------------------------
// Small UI Builder Helpers
// ---------------------------------------------------------------------------

fn spawn_action_button(
    parent: &mut ChildBuilder,
    label: &str,
    action: UiAction,
    font_size: f32,
    is_danger: bool,
    font: &Handle<Font>,
) {
    let bg = if is_danger {
        BTN_DANGER_IDLE_BG
    } else {
        BTN_IDLE_BG
    };
    let border = if is_danger {
        BTN_DANGER_BORDER
    } else {
        BTN_IDLE_BORDER
    };

    parent
        .spawn((
            Button,
            action,
            Node {
                padding: UiRect::axes(Val::Px(7.0), Val::Px(3.0)),
                border: UiRect::all(Val::Px(1.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(bg),
            BorderColor(border),
            BorderRadius::all(Val::Px(4.5)),
        ))
        .with_children(|btn| {
            btn.spawn((
                Text::new(label),
                TextFont {
                    font: font.clone(),
                    font_size,
                    ..default()
                },
                TextColor(TEXT_PRIMARY),
            ));
        });
}

fn spawn_dynamic_button(
    parent: &mut ChildBuilder,
    initial_label: &str,
    action: UiAction,
    marker: DynamicLabel,
    font_size: f32,
    font: &Handle<Font>,
) {
    parent
        .spawn((
            Button,
            action,
            Node {
                padding: UiRect::axes(Val::Px(7.0), Val::Px(3.0)),
                border: UiRect::all(Val::Px(1.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(BTN_IDLE_BG),
            BorderColor(BTN_IDLE_BORDER),
            BorderRadius::all(Val::Px(4.5)),
        ))
        .with_children(|btn| {
            btn.spawn((
                marker,
                Text::new(initial_label),
                TextFont {
                    font: font.clone(),
                    font_size,
                    ..default()
                },
                TextColor(TEXT_PRIMARY),
            ));
        });
}

fn spawn_compact_button(
    parent: &mut ChildBuilder,
    label: &str,
    action: UiAction,
    font: &Handle<Font>,
) {
    parent
        .spawn((
            Button,
            action,
            Node {
                width: Val::Px(22.0),
                height: Val::Px(22.0),
                border: UiRect::all(Val::Px(1.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(BTN_IDLE_BG),
            BorderColor(BTN_IDLE_BORDER),
            BorderRadius::all(Val::Px(4.0)),
        ))
        .with_children(|btn| {
            btn.spawn((
                Text::new(label),
                TextFont {
                    font: font.clone(),
                    font_size: 13.0,
                    ..default()
                },
                TextColor(TEXT_PRIMARY),
            ));
        });
}

fn spawn_v_divider(parent: &mut ChildBuilder) {
    parent.spawn((
        Node {
            width: Val::Px(1.0),
            height: Val::Px(18.0),
            margin: UiRect::horizontal(Val::Px(2.0)),
            ..default()
        },
        BackgroundColor(DIVIDER_COLOR),
    ));
}

fn spawn_h_divider(parent: &mut ChildBuilder) {
    parent.spawn((
        Node {
            width: Val::Percent(100.0),
            height: Val::Px(1.0),
            margin: UiRect::vertical(Val::Px(2.0)),
            ..default()
        },
        BackgroundColor(DIVIDER_COLOR),
    ));
}

fn spawn_section_label(parent: &mut ChildBuilder, title: &str, font: &Handle<Font>) {
    parent.spawn((
        Text::new(title),
        TextFont {
            font: font.clone(),
            font_size: 10.0,
            ..default()
        },
        TextColor(TEXT_MUTED),
    ));
}

// ---------------------------------------------------------------------------
// Systems
// ---------------------------------------------------------------------------

/// Detects whether the mouse pointer is over any interactive HUD element or panel
/// so world painting/digging does not leak through the UI.
fn update_ui_pointer_state(
    mut pointer_state: ResMut<UiPointerState>,
    state: Res<SandboxState>,
    windows: Query<&Window, With<PrimaryWindow>>,
    interactions: Query<(&Interaction, &ViewVisibility)>,
    panels: Query<(&ComputedNode, &GlobalTransform, &ViewVisibility), With<UiPanel>>,
) {
    if state.show_help {
        pointer_state.over_ui = true;
        return;
    }

    // 1. Check any hovered or pressed UI widget / panel Interaction.
    for (interaction, vis) in &interactions {
        if vis.get() && *interaction != Interaction::None {
            pointer_state.over_ui = true;
            return;
        }
    }

    // 2. Check cursor position in physical pixels against every visible UiPanel bounding box.
    // In Bevy 0.15, ComputedNode::size() and GlobalTransform::translation() are in physical pixels,
    // while window.cursor_position() is in logical pixels — so we use physical_cursor_position()
    // (falling back to cursor_position() * scale_factor()) for exact HiDPI accuracy (125%/150%/200%).
    if let Ok(window) = windows.get_single() {
        let physical_cursor = window
            .physical_cursor_position()
            .or_else(|| window.cursor_position().map(|pos| pos * window.scale_factor()));
        if let Some(cursor) = physical_cursor {
            for (computed, gt, vis) in &panels {
                if !vis.get() {
                    continue;
                }
                let size = computed.size();
                if size.x <= 0.0 || size.y <= 0.0 {
                    continue;
                }
                let center = gt.translation().truncate();
                let half = size * 0.5;
                if cursor.x >= center.x - half.x
                    && cursor.x <= center.x + half.x
                    && cursor.y >= center.y - half.y
                    && cursor.y <= center.y + half.y
                {
                    pointer_state.over_ui = true;
                    return;
                }
            }
        }
    }

    pointer_state.over_ui = false;
}

/// Handles clicks on all HUD buttons.
fn handle_ui_buttons(
    interactions: Query<(&Interaction, &UiAction), Changed<Interaction>>,
    mut state: ResMut<SandboxState>,
    mut toast: ResMut<StatusToast>,
    mut world_events: EventWriter<WorldActionEvent>,
) {
    for (interaction, action) in &interactions {
        if *interaction != Interaction::Pressed {
            continue;
        }

        match *action {
            UiAction::SelectPreset(preset) => {
                state.world_preset = preset;
                world_events.send(WorldActionEvent::Regenerate(preset));
                toast.show(format!("Мир создан: {}", preset.label()));
            }
            UiAction::ToggleCameraMode => {
                state.camera_mode = match state.camera_mode {
                    CameraMode::Explorer => CameraMode::FreeCam,
                    CameraMode::FreeCam => CameraMode::Explorer,
                };
                toast.show(format!("Режим: {}", state.camera_mode.label()));
            }
            UiAction::ToggleGameMode => {
                state.game_mode = state.game_mode.toggle();
                toast.show(format!("Правила: {}", state.game_mode.label()));
            }
            UiAction::CycleWeather => {
                state.weather = state.weather.next();
                toast.show(format!("Погода: {}", state.weather.label()));
            }
            UiAction::TogglePause => {
                state.paused = !state.paused;
                toast.show(if state.paused {
                    "Симуляция на паузе"
                } else {
                    "Симуляция запущена"
                });
            }
            UiAction::StepOnce => {
                state.paused = true;
                state.step_once = true;
            }
            UiAction::ToggleSpeed => {
                state.sim_speed = if state.sim_speed >= 2 { 1 } else { 2 };
                toast.show(format!("Скорость: {}x", state.sim_speed));
            }
            UiAction::ToggleLighting => {
                state.lighting_enabled = !state.lighting_enabled;
                toast.show(if state.lighting_enabled {
                    "Освещение: Вкл"
                } else {
                    "Освещение: Выкл"
                });
            }
            UiAction::ToggleThermal => {
                state.thermal_vision = !state.thermal_vision;
                toast.show(if state.thermal_vision {
                    "Тепловизор: ВКЛ"
                } else {
                    "Тепловизор: ВЫКЛ"
                });
            }
            UiAction::CycleBlueprint => {
                state.active_blueprint = state.active_blueprint.next();
                if state.active_blueprint == BlueprintKind::None {
                    toast.show("Схема: Нет");
                } else {
                    toast.show(format!(
                        "Схема: {} (ЛКМ — установить, ПКМ — отмена)",
                        state.active_blueprint.label()
                    ));
                }
            }
            UiAction::CycleDayMode => {
                state.day_cycle_mode = state.day_cycle_mode.next();
                toast.show(format!("Небо: {}", state.day_cycle_mode.label()));
            }
            UiAction::SaveWorld => {
                world_events.send(WorldActionEvent::Save);
            }
            UiAction::LoadWorld => {
                world_events.send(WorldActionEvent::Load);
            }
            UiAction::ClearWorld => {
                world_events.send(WorldActionEvent::Clear);
                toast.show("Мир очищен");
            }
            UiAction::ToggleHelp => {
                state.show_help = !state.show_help;
            }
            UiAction::CloseHelp => {
                state.show_help = false;
            }
            UiAction::SelectBrushMode(mode) => {
                state.brush_mode = mode;
            }
            UiAction::CycleBrushShape => {
                state.brush_shape = state.brush_shape.next();
            }
            UiAction::BrushSizeDelta(delta) => {
                state.brush_radius = (state.brush_radius + delta).clamp(1, 36);
            }
            UiAction::SelectCategory(cat) => {
                state.active_category = cat;
            }
            UiAction::SelectMaterial(mat) => {
                state.selected_material = mat;
                state.active_category = mat.props().category;
                if !matches!(state.brush_mode, BrushMode::Paint | BrushMode::Overwrite) {
                    state.brush_mode = BrushMode::Paint;
                }
            }
        }
    }
}

/// Keeps all button highlights, dynamic labels, category tabs, and help modal
/// synchronized with `SandboxState` and `Inventory` (including hotkey changes).
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn sync_ui_visuals(
    state: Res<SandboxState>,
    inventory: Res<Inventory>,
    mut buttons: Query<(
        &UiAction,
        &Interaction,
        &mut BackgroundColor,
        &mut BorderColor,
    )>,
    mut category_rows: Query<(&CategoryRow, &mut Node), Without<HelpModal>>,
    mut help_modal: Query<&mut Node, With<HelpModal>>,
    mut labels: Query<(&DynamicLabel, &mut Text)>,
    mut selected_mat_swatch: Query<
        &mut BackgroundColor,
        (With<SelectedMaterialSwatch>, Without<UiAction>),
    >,
) {
    // 1. Update button backgrounds & borders based on active state + hover.
    for (action, interaction, mut bg, mut border) in &mut buttons {
        let is_active = match *action {
            UiAction::SelectPreset(p) => state.world_preset == p,
            UiAction::ToggleCameraMode => state.camera_mode == CameraMode::Explorer,
            UiAction::ToggleGameMode => state.game_mode == GameMode::Survival,
            UiAction::CycleWeather => state.weather != WeatherMode::Clear,
            UiAction::TogglePause => state.paused,
            UiAction::ToggleSpeed => state.sim_speed >= 2,
            UiAction::ToggleLighting => state.lighting_enabled,
            UiAction::ToggleHelp => state.show_help,
            UiAction::SelectBrushMode(m) => state.brush_mode == m,
            UiAction::SelectCategory(c) => state.active_category == c,
            UiAction::SelectMaterial(m) => state.selected_material == m,
            _ => false,
        };

        let is_danger = matches!(
            *action,
            UiAction::ClearWorld | UiAction::SelectBrushMode(BrushMode::Bomb)
        );

        let is_selected_mat = matches!(*action, UiAction::SelectMaterial(m) if state.selected_material == m);
        let is_thermal_active = matches!(*action, UiAction::ToggleThermal) && state.thermal_vision;
        let is_blueprint_active = matches!(*action, UiAction::CycleBlueprint)
            && state.active_blueprint != BlueprintKind::None;
        let hovered = matches!(*interaction, Interaction::Hovered | Interaction::Pressed);

        if is_thermal_active {
            bg.0 = if hovered {
                BTN_THERMAL_ACTIVE_HOVER_BG
            } else {
                BTN_THERMAL_ACTIVE_BG
            };
            border.0 = BTN_THERMAL_ACTIVE_BORDER;
        } else if is_blueprint_active {
            bg.0 = if hovered {
                BTN_BLUEPRINT_ACTIVE_HOVER_BG
            } else {
                BTN_BLUEPRINT_ACTIVE_BG
            };
            border.0 = BTN_BLUEPRINT_ACTIVE_BORDER;
        } else if is_selected_mat {
            bg.0 = if hovered {
                BTN_MAT_ACTIVE_HOVER_BG
            } else {
                BTN_MAT_ACTIVE_BG
            };
            border.0 = BTN_MAT_ACTIVE_BORDER;
        } else if is_active {
            bg.0 = if hovered {
                BTN_ACTIVE_HOVER_BG
            } else {
                BTN_ACTIVE_BG
            };
            border.0 = BTN_ACTIVE_BORDER;
        } else if is_danger {
            bg.0 = if hovered {
                BTN_DANGER_HOVER_BG
            } else {
                BTN_DANGER_IDLE_BG
            };
            border.0 = BTN_DANGER_BORDER;
        } else {
            bg.0 = if hovered { BTN_HOVER_BG } else { BTN_IDLE_BG };
            border.0 = if hovered {
                BTN_HOVER_BORDER
            } else {
                BTN_IDLE_BORDER
            };
        }
    }

    // 2. Toggle category material rows.
    for (cat_row, mut node) in &mut category_rows {
        let target = if cat_row.0 == state.active_category {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != target {
            node.display = target;
        }
    }

    // 3. Toggle help modal visibility.
    if let Ok(mut modal_node) = help_modal.get_single_mut() {
        let target = if state.show_help {
            Display::Flex
        } else {
            Display::None
        };
        if modal_node.display != target {
            modal_node.display = target;
        }
    }

    // 4. Update all dynamic button & selected-material readout labels.
    let props = state.selected_material.props();
    for (kind, mut text) in &mut labels {
        let next = match kind {
            DynamicLabel::CameraMode => state.camera_mode.label().to_string(),
            DynamicLabel::GameMode => state.game_mode.label().to_string(),
            DynamicLabel::Weather => format!("Погода: {}", state.weather.label()),
            DynamicLabel::Pause => {
                if state.paused {
                    "Пуск [P]".to_string()
                } else {
                    "Пауза [P]".to_string()
                }
            }
            DynamicLabel::Speed => format!("{}x", state.sim_speed),
            DynamicLabel::Lighting => {
                if state.lighting_enabled {
                    "Свет: Вкл".to_string()
                } else {
                    "Свет: Выкл".to_string()
                }
            }
            DynamicLabel::Thermal => "Тепло [V]".to_string(),
            DynamicLabel::Blueprint => format!("Схема: {}", state.active_blueprint.label()),
            DynamicLabel::Sky => format!("Небо: {}", state.day_cycle_mode.label()),
            DynamicLabel::BrushShape => state.brush_shape.label().to_string(),
            DynamicLabel::BrushSize => state.brush_radius.to_string(),
            DynamicLabel::SelectedMaterial => {
                let phase_str = phase_label(props.phase);
                if state.game_mode == GameMode::Survival {
                    let count = inventory.get(state.selected_material);
                    format!("{} ({})  •  Шт: {}", props.name, phase_str, count)
                } else {
                    format!("{} ({})", props.name, phase_str)
                }
            }
        };

        if text.0 != next {
            text.0 = next;
        }
    }

    if let Ok(mut swatch) = selected_mat_swatch.get_single_mut() {
        let [r, g, b] = props.base_color;
        swatch.0 = Color::srgb_u8(r, g, b);
    }
}

/// Updates the top-right Biome/Depth, Treasure Score, Loaded Chunks/FPS,
/// Explorer Vitals (HP/O2/Jetpack), and cursor pixel inspector.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn update_telemetry_and_inspector(
    diagnostics: Res<DiagnosticsStore>,
    grid: Res<WorldGrid>,
    state: Res<SandboxState>,
    player: Res<Player>,
    inventory: Res<Inventory>,
    hovered: Res<HoveredPixelInfo>,
    mut labels: Query<(&TelemetryLabel, &mut Text)>,
    mut swatch_q: Query<&mut BackgroundColor, With<InspectorSwatch>>,
    mut vitals_container_q: Query<&mut Node, (With<VitalsContainer>, Without<VitalBar>)>,
    mut vital_bars_q: Query<(&VitalBar, &mut Node), Without<VitalsContainer>>,
) {
    let fps = diagnostics
        .get(&FrameTimeDiagnosticsPlugin::FPS)
        .and_then(|d| d.smoothed())
        .unwrap_or(0.0);
    let loaded_chunks = grid.chunks.len();

    for (kind, mut text) in &mut labels {
        let next = match kind {
            TelemetryLabel::BiomeDepth => {
                if state.current_depth < 0 {
                    format!(
                        "{}  |  Высота: {}м",
                        state.current_biome,
                        state.current_depth.unsigned_abs()
                    )
                } else if state.current_depth == 0 {
                    format!("{}  |  Поверхность", state.current_biome)
                } else {
                    format!("{}  |  Глубина: {}м", state.current_biome, state.current_depth)
                }
            }
            TelemetryLabel::Treasure => format!("Сокровища: {}", inventory.treasure_score),
            TelemetryLabel::Stats => format!("Чанки: {}  |  FPS: {:>3.0}", loaded_chunks, fps),
            TelemetryLabel::Inspector => {
                if let (Some(pos), Some(mat)) = (hovered.world_pos, hovered.material) {
                    let props = mat.props();
                    if let Ok(mut swatch) = swatch_q.get_single_mut() {
                        if mat.is_empty() {
                            swatch.0 = Color::srgba(0.18, 0.24, 0.34, 0.55);
                        } else {
                            let [r, g, b] = props.base_color;
                            swatch.0 = Color::srgb_u8(r, g, b);
                        }
                    }
                    format!("{}  {}°C  ({}, {})", props.name, hovered.temp, pos.x, pos.y)
                } else {
                    if let Ok(mut swatch) = swatch_q.get_single_mut() {
                        swatch.0 = Color::srgba(0.15, 0.18, 0.24, 0.4);
                    }
                    "Наведите на мир".to_string()
                }
            }
        };

        if text.0 != next {
            text.0 = next;
        }
    }

    // Show Explorer vitals only in Explorer mode
    if let Ok(mut vitals_node) = vitals_container_q.get_single_mut() {
        let target = if state.camera_mode == CameraMode::Explorer {
            Display::Flex
        } else {
            Display::None
        };
        if vitals_node.display != target {
            vitals_node.display = target;
        }
    }

    if state.camera_mode == CameraMode::Explorer {
        let hp_pct = (player.hp / player.max_hp.max(0.001)).clamp(0.0, 1.0) * 100.0;
        let o2_pct = (player.oxygen / player.max_oxygen.max(0.001)).clamp(0.0, 1.0) * 100.0;
        let jet_pct =
            (player.jetpack_fuel / player.max_jetpack_fuel.max(0.001)).clamp(0.0, 1.0) * 100.0;

        for (bar, mut node) in &mut vital_bars_q {
            let pct = match bar {
                VitalBar::Hp => hp_pct,
                VitalBar::Oxygen => o2_pct,
                VitalBar::Jetpack => jet_pct,
            };
            node.width = Val::Percent(pct);
        }
    }
}

/// Drives the transient centered status toast timer and smooth fade-out.
fn update_status_toast(
    time: Res<Time>,
    mut toast: ResMut<StatusToast>,
    mut wrapper_q: Query<&mut Node, With<ToastWrapper>>,
    mut card_q: Query<(&mut BackgroundColor, &mut BorderColor), With<ToastCard>>,
    mut text_q: Query<(&mut Text, &mut TextColor), With<ToastText>>,
) {
    if toast.timer > 0.0 {
        toast.timer = (toast.timer - time.delta_secs()).max(0.0);
    }

    let Ok(mut wrapper) = wrapper_q.get_single_mut() else {
        return;
    };

    if toast.timer <= 0.0 || toast.message.is_empty() {
        if wrapper.display != Display::None {
            wrapper.display = Display::None;
        }
        return;
    }

    if wrapper.display != Display::Flex {
        wrapper.display = Display::Flex;
    }

    // Smooth fade during the final 0.5 seconds.
    let alpha = (toast.timer / 0.5).clamp(0.0, 1.0);

    if let Ok((mut bg, mut border)) = card_q.get_single_mut() {
        bg.0 = Color::srgba(0.08, 0.12, 0.19, 0.92 * alpha);
        border.0 = Color::srgba(0.42, 0.76, 1.0, 0.78 * alpha);
    }

    if let Ok((mut text, mut color)) = text_q.get_single_mut() {
        if text.0 != toast.message {
            text.0 = toast.message.clone();
        }
        color.0 = Color::srgba(0.93, 0.95, 0.98, alpha);
    }
}
