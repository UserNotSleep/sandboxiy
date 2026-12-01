//! Terraria-style dark translucent Russian HUD, 10-slot hotbar, Heart Crystals,
//! Geiger radiation telemetry, and collapsible Inventory + Crafting drawer for SANDBOXIY (Bevy 0.15).

use bevy::diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use crate::player::Player;
use crate::sim::grid::WorldGrid;
use crate::sim::material::{Category, MaterialId, Phase};
use crate::state::{
    BlueprintKind, BrushMode, CameraMode, GameMode, HoveredPixelInfo, Inventory, InventoryTab,
    SandboxState, StatusToast, UiPointerState, WeatherMode, WorldActionEvent, WorldPreset,
    CRAFT_RECIPES,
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
// Theme Palette — Dark-Obsidian Terraria Glass & Luminous Accents
// ---------------------------------------------------------------------------

const PANEL_BG: Color = Color::srgba(0.035, 0.051, 0.082, 0.86);
const PANEL_BORDER: Color = Color::srgba(0.431, 0.588, 0.824, 0.26);
const DIVIDER_COLOR: Color = Color::srgba(0.431, 0.588, 0.824, 0.18);

const BTN_IDLE_BG: Color = Color::srgba(0.072, 0.096, 0.145, 0.84);
const BTN_HOVER_BG: Color = Color::srgba(0.132, 0.178, 0.262, 0.94);
const BTN_ACTIVE_BG: Color = Color::srgba(0.115, 0.305, 0.495, 0.94);
const BTN_ACTIVE_HOVER_BG: Color = Color::srgba(0.155, 0.385, 0.610, 0.98);

const BTN_MAT_ACTIVE_BG: Color = Color::srgba(0.145, 0.280, 0.420, 0.95);
const BTN_MAT_ACTIVE_HOVER_BG: Color = Color::srgba(0.190, 0.355, 0.525, 0.98);
const BTN_MAT_ACTIVE_BORDER: Color = Color::srgba(0.98, 0.82, 0.38, 0.98);

const BTN_IDLE_BORDER: Color = Color::srgba(0.431, 0.588, 0.824, 0.22);
const BTN_HOVER_BORDER: Color = Color::srgba(0.48, 0.72, 0.96, 0.56);
const BTN_ACTIVE_BORDER: Color = Color::srgba(0.42, 0.86, 1.0, 0.95);

const BTN_DANGER_IDLE_BG: Color = Color::srgba(0.22, 0.09, 0.12, 0.86);
const BTN_DANGER_HOVER_BG: Color = Color::srgba(0.36, 0.13, 0.17, 0.95);
const BTN_DANGER_BORDER: Color = Color::srgba(0.76, 0.28, 0.32, 0.58);

const BTN_THERMAL_ACTIVE_BG: Color = Color::srgba(0.76, 0.22, 0.08, 0.95);
const BTN_THERMAL_ACTIVE_HOVER_BG: Color = Color::srgba(0.90, 0.30, 0.12, 0.98);
const BTN_THERMAL_ACTIVE_BORDER: Color = Color::srgba(1.0, 0.58, 0.18, 0.98);

const BTN_RAD_ACTIVE_BG: Color = Color::srgba(0.09, 0.48, 0.22, 0.95);
const BTN_RAD_ACTIVE_HOVER_BG: Color = Color::srgba(0.14, 0.60, 0.28, 0.98);
const BTN_RAD_ACTIVE_BORDER: Color = Color::srgba(0.58, 1.0, 0.32, 0.98);

const BTN_CRAFT_READY_BG: Color = Color::srgba(0.08, 0.30, 0.18, 0.90);
const BTN_CRAFT_READY_HOVER_BG: Color = Color::srgba(0.13, 0.42, 0.24, 0.96);
const BTN_CRAFT_READY_BORDER: Color = Color::srgba(0.36, 0.92, 0.52, 0.88);

const BTN_BLUEPRINT_ACTIVE_BG: Color = Color::srgba(0.08, 0.44, 0.56, 0.95);
const BTN_BLUEPRINT_ACTIVE_HOVER_BG: Color = Color::srgba(0.12, 0.54, 0.68, 0.98);
const BTN_BLUEPRINT_ACTIVE_BORDER: Color = Color::srgba(0.32, 0.96, 1.0, 0.98);

const BTN_NEUTRON_ACTIVE_BG: Color = Color::srgba(0.06, 0.48, 0.44, 0.96);
const BTN_NEUTRON_ACTIVE_HOVER_BG: Color = Color::srgba(0.10, 0.62, 0.56, 0.99);
const BTN_NEUTRON_ACTIVE_BORDER: Color = Color::srgba(0.32, 1.0, 0.84, 0.98);

const GEIGER_NORM_COLOR: Color = Color::srgb(0.38, 0.90, 0.52);
const GEIGER_BG_COLOR: Color = Color::srgb(0.76, 0.95, 0.30);
const GEIGER_DANGER_COLOR: Color = Color::srgb(1.0, 0.66, 0.20);
const GEIGER_CRIT_COLOR: Color = Color::srgb(1.0, 0.24, 0.68);

const TEXT_PRIMARY: Color = Color::srgb(0.94, 0.96, 0.99);
const TEXT_MUTED: Color = Color::srgb(0.58, 0.66, 0.78);
const TEXT_ACCENT: Color = Color::srgb(0.99, 0.81, 0.34);
const TEXT_CYAN: Color = Color::srgb(0.46, 0.86, 1.0);

const BAR_TRACK_BG: Color = Color::srgba(0.05, 0.07, 0.11, 0.92);
const BAR_O2_COLOR: Color = Color::srgb(0.30, 0.85, 1.0);
const BAR_JET_COLOR: Color = Color::srgb(0.99, 0.75, 0.24);
const BAR_RAD_SAFE_COLOR: Color = Color::srgb(0.28, 0.88, 0.42);
const BAR_RAD_WARN_COLOR: Color = Color::srgb(0.96, 0.92, 0.22);
const BAR_RAD_DANGER_COLOR: Color = Color::srgb(1.0, 0.32, 0.78);

const HEART_FULL_BG: Color = Color::srgb(0.92, 0.18, 0.26);
const HEART_FULL_BORDER: Color = Color::srgb(1.0, 0.56, 0.62);
const HEART_HALF_BG: Color = Color::srgb(0.56, 0.14, 0.20);
const HEART_HALF_BORDER: Color = Color::srgb(0.84, 0.36, 0.42);
const HEART_EMPTY_BG: Color = Color::srgba(0.14, 0.09, 0.12, 0.75);
const HEART_EMPTY_BORDER: Color = Color::srgba(0.36, 0.24, 0.28, 0.55);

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
    SelectHotbarSlot(usize),
    ToggleInventory,
    SelectInventoryTab(InventoryTab),
    SelectBlueprint(BlueprintKind),
    SelectPreset(WorldPreset),
    ToggleCameraMode,
    ToggleGameMode,
    CycleWeather,
    TogglePause,
    StepOnce,
    ToggleSpeed,
    ToggleLighting,
    ToggleThermal,
    ToggleRadiation,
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
    CraftRecipe(usize),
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
    Radiation,
    Blueprint,
    Sky,
    BrushShape,
    BrushSize,
    SelectedMaterial,
    InventoryToggle,
}

/// Identifies dynamic text labels in the top-right telemetry & inspector card.
#[derive(Component, Clone, Copy, Debug)]
enum TelemetryLabel {
    HpNumeric,
    BiomeDepth,
    Treasure,
    Stats,
    Inspector,
}

/// Identifies the Explorer vitals fill bars.
#[derive(Component, Clone, Copy, Debug)]
enum VitalBar {
    Oxygen,
    Jetpack,
    Radiation,
}

/// Terraria Heart Crystal pip (0..10).
#[derive(Component, Clone, Copy, Debug)]
struct HeartPip(usize);

#[derive(Component)]
struct VitalsContainer;

#[derive(Component)]
struct InspectorSwatch;

#[derive(Component)]
struct SelectedMaterialSwatch;

#[derive(Component, Clone, Copy)]
struct HotbarSwatch(usize);

#[derive(Component, Clone, Copy)]
struct HotbarQtyLabel(usize);

#[derive(Component)]
struct CategoryRow(Category);

#[derive(Component)]
struct InventoryTabContent(InventoryTab);

#[derive(Component)]
struct InventoryDrawer;

#[derive(Component)]
struct GeigerStatusLabel;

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
    spawn_top_left_hotbar(&mut commands, &state, &ui_font);
    spawn_top_center_strip(&mut commands, &state, &ui_font);
    spawn_telemetry_panel(&mut commands, &ui_font);
    spawn_left_tool_strip(&mut commands, &state, &ui_font);
    spawn_inventory_drawer(&mut commands, &state, &ui_font);
    spawn_status_toast(&mut commands, &ui_font);
    spawn_help_modal(&mut commands, &ui_font);
}

/// 1. Top-Left Terraria 10-Slot Hotbar (`1..=9, 0`) + Selected Material Readout + `Инвентарь [I]`
fn spawn_top_left_hotbar(commands: &mut Commands, state: &SandboxState, font: &Handle<Font>) {
    let init_props = state.selected_material.props();
    let init_mat_text = format!("{} ({})", init_props.name, phase_label(init_props.phase));
    let [sr, sg, sb] = init_props.base_color;

    commands
        .spawn((
            UiPanel,
            Interaction::None,
            GlobalZIndex(12),
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(6.0),
                left: Val::Px(6.0),
                padding: UiRect::axes(Val::Px(7.0), Val::Px(5.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(4.0),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(PANEL_BG),
            BorderColor(PANEL_BORDER),
            BorderRadius::all(Val::Px(7.0)),
        ))
        .with_children(|panel| {
            // Row 1: Brand + Selected Material Readout
            panel
                .spawn(Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::SpaceBetween,
                    column_gap: Val::Px(8.0),
                    ..default()
                })
                .with_children(|hdr| {
                    hdr.spawn(Node {
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(6.0),
                        ..default()
                    })
                    .with_children(|left| {
                        left.spawn((
                            Text::new("SANDBOXIY"),
                            TextFont {
                                font: font.clone(),
                                font_size: 11.5,
                                ..default()
                            },
                            TextColor(TEXT_ACCENT),
                        ));

                        left.spawn((
                            SelectedMaterialSwatch,
                            Node {
                                width: Val::Px(10.0),
                                height: Val::Px(10.0),
                                border: UiRect::all(Val::Px(1.0)),
                                ..default()
                            },
                            BackgroundColor(Color::srgb_u8(sr, sg, sb)),
                            BorderColor(Color::srgba(1.0, 0.92, 0.65, 0.72)),
                            BorderRadius::all(Val::Px(2.0)),
                        ));

                        left.spawn((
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

            // Row 2: 10 crisp 40x40px Terraria hotbar slots + `Инвентарь [I]` toggle button
            panel
                .spawn(Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(3.5),
                    ..default()
                })
                .with_children(|row| {
                    for idx in 0..10 {
                        let mat = state.hotbar[idx];
                        let [r, g, b] = mat.props().base_color;
                        let key_label = if idx == 9 {
                            "0".to_string()
                        } else {
                            (idx + 1).to_string()
                        };

                        row.spawn((
                            Button,
                            UiAction::SelectHotbarSlot(idx),
                            Node {
                                width: Val::Px(40.0),
                                height: Val::Px(40.0),
                                border: UiRect::all(Val::Px(1.5)),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                ..default()
                            },
                            BackgroundColor(BTN_IDLE_BG),
                            BorderColor(BTN_IDLE_BORDER),
                            BorderRadius::all(Val::Px(5.0)),
                        ))
                        .with_children(|slot| {
                            // Top-left slot number (1..=9, 0)
                            slot.spawn((
                                Node {
                                    position_type: PositionType::Absolute,
                                    top: Val::Px(1.5),
                                    left: Val::Px(3.5),
                                    ..default()
                                },
                                Text::new(key_label),
                                TextFont {
                                    font: font.clone(),
                                    font_size: 9.5,
                                    ..default()
                                },
                                TextColor(TEXT_MUTED),
                            ));

                            // Center material color swatch
                            slot.spawn((
                                HotbarSwatch(idx),
                                Node {
                                    width: Val::Px(18.0),
                                    height: Val::Px(18.0),
                                    border: UiRect::all(Val::Px(1.0)),
                                    ..default()
                                },
                                BackgroundColor(Color::srgb_u8(r, g, b)),
                                BorderColor(Color::srgba(1.0, 1.0, 1.0, 0.42)),
                                BorderRadius::all(Val::Px(3.0)),
                            ));

                            // Bottom-right Survival quantity badge
                            slot.spawn((
                                HotbarQtyLabel(idx),
                                Node {
                                    position_type: PositionType::Absolute,
                                    bottom: Val::Px(1.0),
                                    right: Val::Px(3.0),
                                    ..default()
                                },
                                Text::new(""),
                                TextFont {
                                    font: font.clone(),
                                    font_size: 9.0,
                                    ..default()
                                },
                                TextColor(TEXT_ACCENT),
                            ));
                        });
                    }

                    // Inventory / Crafting drawer toggle button beside hotbar
                    row.spawn((
                        Button,
                        UiAction::ToggleInventory,
                        Node {
                            height: Val::Px(40.0),
                            padding: UiRect::axes(Val::Px(9.0), Val::Px(4.0)),
                            margin: UiRect::left(Val::Px(3.0)),
                            border: UiRect::all(Val::Px(1.5)),
                            align_items: AlignItems::Center,
                            justify_content: JustifyContent::Center,
                            ..default()
                        },
                        BackgroundColor(BTN_IDLE_BG),
                        BorderColor(BTN_IDLE_BORDER),
                        BorderRadius::all(Val::Px(5.0)),
                    ))
                    .with_children(|btn| {
                        btn.spawn((
                            DynamicLabel::InventoryToggle,
                            Text::new("Инвентарь [I]"),
                            TextFont {
                                font: font.clone(),
                                font_size: 11.5,
                                ..default()
                            },
                            TextColor(TEXT_PRIMARY),
                        ));
                    });
                });
        });
}

/// 2. Top-Center Compact Action Strip
fn spawn_top_center_strip(commands: &mut Commands, state: &SandboxState, font: &Handle<Font>) {
    commands
        .spawn((
            GlobalZIndex(11),
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(6.0),
                left: Val::Px(555.0),
                right: Val::Px(278.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::FlexStart,
                ..default()
            },
        ))
        .with_children(|wrapper| {
            wrapper
                .spawn((
                    UiPanel,
                    Interaction::None,
                    Node {
                        padding: UiRect::axes(Val::Px(7.0), Val::Px(4.5)),
                        flex_direction: FlexDirection::Row,
                        flex_wrap: FlexWrap::Wrap,
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        column_gap: Val::Px(4.5),
                        row_gap: Val::Px(3.5),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(PANEL_BG),
                    BorderColor(PANEL_BORDER),
                    BorderRadius::all(Val::Px(7.0)),
                ))
                .with_children(|bar| {
                    spawn_dynamic_button(
                        bar,
                        "Тепло [V]",
                        UiAction::ToggleThermal,
                        DynamicLabel::Thermal,
                        11.5,
                        font,
                    );

                    spawn_dynamic_button(
                        bar,
                        "Радиация [X]",
                        UiAction::ToggleRadiation,
                        DynamicLabel::Radiation,
                        11.5,
                        font,
                    );

                    spawn_v_divider(bar);

                    let bp_label = format!("Схема: {}", state.active_blueprint.label());
                    spawn_dynamic_button(
                        bar,
                        &bp_label,
                        UiAction::CycleBlueprint,
                        DynamicLabel::Blueprint,
                        11.5,
                        font,
                    );

                    spawn_dynamic_button(
                        bar,
                        state.game_mode.label(),
                        UiAction::ToggleGameMode,
                        DynamicLabel::GameMode,
                        11.5,
                        font,
                    );

                    spawn_v_divider(bar);

                    spawn_dynamic_button(
                        bar,
                        "Пауза [P]",
                        UiAction::TogglePause,
                        DynamicLabel::Pause,
                        11.5,
                        font,
                    );

                    spawn_action_button(bar, "Помощь [H]", UiAction::ToggleHelp, 11.5, false, font);
                });
        });
}

/// 3. Top-Right Terraria Hearts & Telemetry + Cursor Inspector
fn spawn_telemetry_panel(commands: &mut Commands, font: &Handle<Font>) {
    commands
        .spawn((
            UiPanel,
            Interaction::None,
            GlobalZIndex(12),
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(6.0),
                right: Val::Px(6.0),
                width: Val::Px(264.0),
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
            // Explorer Vitals: 10 Terraria Heart Crystals + numeric ОЗ + O2 + Джет + Рад
            panel
                .spawn((
                    VitalsContainer,
                    Node {
                        display: Display::Flex,
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(3.0),
                        ..default()
                    },
                ))
                .with_children(|vitals| {
                    // Heart Crystals header + numeric HP
                    vitals
                        .spawn(Node {
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            justify_content: JustifyContent::SpaceBetween,
                            ..default()
                        })
                        .with_children(|hdr| {
                            // 10 Heart Crystal pips
                            hdr.spawn(Node {
                                flex_direction: FlexDirection::Row,
                                align_items: AlignItems::Center,
                                column_gap: Val::Px(2.5),
                                ..default()
                            })
                            .with_children(|hearts| {
                                for i in 0..10 {
                                    hearts.spawn((
                                        HeartPip(i),
                                        Node {
                                            width: Val::Px(12.0),
                                            height: Val::Px(12.0),
                                            border: UiRect::all(Val::Px(1.0)),
                                            ..default()
                                        },
                                        BackgroundColor(HEART_FULL_BG),
                                        BorderColor(HEART_FULL_BORDER),
                                        BorderRadius::all(Val::Px(3.5)),
                                    ));
                                }
                            });

                            hdr.spawn((
                                TelemetryLabel::HpNumeric,
                                Text::new("ОЗ 100/100"),
                                TextFont {
                                    font: font.clone(),
                                    font_size: 10.5,
                                    ..default()
                                },
                                TextColor(Color::srgb(1.0, 0.54, 0.58)),
                            ));
                        });

                    spawn_vital_bar_row(vitals, "O2", BAR_O2_COLOR, VitalBar::Oxygen, font);
                    spawn_vital_bar_row(vitals, "Джет", BAR_JET_COLOR, VitalBar::Jetpack, font);
                    spawn_radiation_vital_row(vitals, font);
                    spawn_h_divider(vitals);
                });

            // Biome & Depth
            panel.spawn((
                TelemetryLabel::BiomeDepth,
                Text::new("Пышный лес  |  Поверхность"),
                TextFont {
                    font: font.clone(),
                    font_size: 11.5,
                    ..default()
                },
                TextColor(TEXT_CYAN),
            ));

            // Treasure Score + Loaded Chunks + FPS
            panel
                .spawn(Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::SpaceBetween,
                    column_gap: Val::Px(8.0),
                    ..default()
                })
                .with_children(|row| {
                    row.spawn((
                        TelemetryLabel::Treasure,
                        Text::new("Сокровища: 0"),
                        TextFont {
                            font: font.clone(),
                            font_size: 11.0,
                            ..default()
                        },
                        TextColor(TEXT_ACCENT),
                    ));

                    row.spawn((
                        TelemetryLabel::Stats,
                        Text::new("Чанки: 0 | FPS: --"),
                        TextFont {
                            font: font.clone(),
                            font_size: 10.5,
                            ..default()
                        },
                        TextColor(TEXT_MUTED),
                    ));
                });

            spawn_h_divider(panel);

            // Cursor Pixel Inspector (`Материал  °C  мЗв/ч  (x, y)`)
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
                            font_size: 11.0,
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
                    height: Val::Px(6.5),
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

fn spawn_radiation_vital_row(parent: &mut ChildBuilder, font: &Handle<Font>) {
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
                Text::new("Рад"),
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
                    height: Val::Px(6.5),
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
                    VitalBar::Radiation,
                    Node {
                        width: Val::Percent(0.0),
                        height: Val::Percent(100.0),
                        ..default()
                    },
                    BackgroundColor(BAR_RAD_SAFE_COLOR),
                    BorderRadius::all(Val::Px(2.0)),
                ));
            });

            row.spawn((
                GeigerStatusLabel,
                Node {
                    min_width: Val::Px(62.0),
                    justify_content: JustifyContent::FlexEnd,
                    ..default()
                },
                Text::new("НОРМА"),
                TextFont {
                    font: font.clone(),
                    font_size: 9.5,
                    ..default()
                },
                TextColor(GEIGER_NORM_COLOR),
            ));
        });
}

/// 4. Left Compact Tool Strip (all 9 brush modes including Нейтроны, Форма, Размер -/+)
fn spawn_left_tool_strip(commands: &mut Commands, state: &SandboxState, font: &Handle<Font>) {
    commands
        .spawn((
            UiPanel,
            Interaction::None,
            GlobalZIndex(10),
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(82.0),
                left: Val::Px(6.0),
                width: Val::Px(96.0),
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
                BrushMode::NeutronBeam,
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

/// 5. Collapsible Terraria Inventory & Crafting Drawer (`state.inventory_open`)
///    Uses 3 mutually-exclusive top-level tabs (`state.inventory_tab`) with `height: Val::Auto`
///    so sections NEVER stack or overlap:
///    - Tab 1 (`Материалы`): 8 categories (`Category::ALL`) + spacious material grid
///    - Tab 2 (`Крафт`): spacious 2-column grid of all 12 `CRAFT_RECIPES`
///    - Tab 3 (`Мир и Схемы`): World presets, direct 1-click blueprints, and sim/env controls
fn spawn_inventory_drawer(commands: &mut Commands, state: &SandboxState, font: &Handle<Font>) {
    commands
        .spawn((
            InventoryDrawer,
            UiPanel,
            Interaction::None,
            GlobalZIndex(18),
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(82.0),
                left: Val::Px(110.0),
                width: Val::Px(690.0),
                max_width: Val::Percent(82.0),
                height: Val::Auto,
                padding: UiRect::all(Val::Px(10.0)),
                display: if state.inventory_open {
                    Display::Flex
                } else {
                    Display::None
                },
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Stretch,
                row_gap: Val::Px(8.0),
                border: UiRect::all(Val::Px(1.5)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.032, 0.048, 0.080, 0.95)),
            BorderColor(Color::srgba(0.45, 0.72, 0.98, 0.56)),
            BorderRadius::all(Val::Px(8.0)),
        ))
        .with_children(|drawer| {
            // === Top-Level Tab Bar (`Материалы` | `Крафт` | `Мир и Схемы`) + Close button ===
            drawer
                .spawn(Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::SpaceBetween,
                    column_gap: Val::Px(6.0),
                    ..default()
                })
                .with_children(|bar| {
                    bar.spawn(Node {
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(6.0),
                        ..default()
                    })
                    .with_children(|tabs| {
                        for tab in InventoryTab::ALL {
                            tabs.spawn((
                                Button,
                                UiAction::SelectInventoryTab(tab),
                                Node {
                                    padding: UiRect::axes(Val::Px(13.0), Val::Px(5.0)),
                                    border: UiRect::all(Val::Px(1.5)),
                                    align_items: AlignItems::Center,
                                    justify_content: JustifyContent::Center,
                                    ..default()
                                },
                                BackgroundColor(BTN_IDLE_BG),
                                BorderColor(BTN_IDLE_BORDER),
                                BorderRadius::all(Val::Px(5.5)),
                            ))
                            .with_children(|btn| {
                                btn.spawn((
                                    Text::new(tab.label()),
                                    TextFont {
                                        font: font.clone(),
                                        font_size: 12.5,
                                        ..default()
                                    },
                                    TextColor(TEXT_PRIMARY),
                                ));
                            });
                        }
                    });

                    spawn_action_button(bar, "Закрыть [I]", UiAction::ToggleInventory, 11.0, false, font);
                });

            spawn_h_divider(drawer);

            // =================================================================
            // Tab 1: МАТЕРИАЛЫ (8 Categories + Spacious Material Grid)
            // =================================================================
            drawer
                .spawn((
                    InventoryTabContent(InventoryTab::Materials),
                    Node {
                        display: if state.inventory_tab == InventoryTab::Materials {
                            Display::Flex
                        } else {
                            Display::None
                        },
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Stretch,
                        row_gap: Val::Px(7.0),
                        ..default()
                    },
                ))
                .with_children(|mat_tab| {
                    spawn_section_label(
                        mat_tab,
                        "КАТЕГОРИИ МАТЕРИАЛОВ (клик — назначить в активный слот панели 1–9, 0)",
                        font,
                    );

                    // Row of all 8 crisp categories
                    mat_tab
                        .spawn(Node {
                            flex_direction: FlexDirection::Row,
                            flex_wrap: FlexWrap::Wrap,
                            align_items: AlignItems::Center,
                            column_gap: Val::Px(5.0),
                            row_gap: Val::Px(5.0),
                            ..default()
                        })
                        .with_children(|cats| {
                            for cat in Category::ALL {
                                cats.spawn((
                                    Button,
                                    UiAction::SelectCategory(cat),
                                    Node {
                                        padding: UiRect::axes(Val::Px(9.0), Val::Px(4.0)),
                                        border: UiRect::all(Val::Px(1.0)),
                                        align_items: AlignItems::Center,
                                        justify_content: JustifyContent::Center,
                                        ..default()
                                    },
                                    BackgroundColor(BTN_IDLE_BG),
                                    BorderColor(BTN_IDLE_BORDER),
                                    BorderRadius::all(Val::Px(5.0)),
                                ))
                                .with_children(|btn| {
                                    btn.spawn((
                                        Text::new(cat.label()),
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

                    spawn_h_divider(mat_tab);

                    // Spacious wrapped grid of materials for the active category
                    for cat in Category::ALL {
                        let mats = MaterialId::palette_for_category(cat);
                        mat_tab
                            .spawn((
                                CategoryRow(cat),
                                Node {
                                    display: if cat == state.active_category {
                                        Display::Flex
                                    } else {
                                        Display::None
                                    },
                                    flex_direction: FlexDirection::Row,
                                    flex_wrap: FlexWrap::Wrap,
                                    align_items: AlignItems::Center,
                                    column_gap: Val::Px(5.0),
                                    row_gap: Val::Px(5.0),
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
                                            padding: UiRect::axes(Val::Px(7.5), Val::Px(4.0)),
                                            flex_direction: FlexDirection::Row,
                                            align_items: AlignItems::Center,
                                            column_gap: Val::Px(5.5),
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
                                                width: Val::Px(11.0),
                                                height: Val::Px(11.0),
                                                border: UiRect::all(Val::Px(1.0)),
                                                ..default()
                                            },
                                            BackgroundColor(Color::srgb_u8(r, g, b)),
                                            BorderColor(Color::srgba(1.0, 1.0, 1.0, 0.38)),
                                            BorderRadius::all(Val::Px(2.5)),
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

            // =================================================================
            // Tab 2: КРАФТ (Spacious 2-Column Grid of all 12 CRAFT_RECIPES)
            // =================================================================
            drawer
                .spawn((
                    InventoryTabContent(InventoryTab::Crafting),
                    Node {
                        display: if state.inventory_tab == InventoryTab::Crafting {
                            Display::Flex
                        } else {
                            Display::None
                        },
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Stretch,
                        row_gap: Val::Px(7.0),
                        ..default()
                    },
                ))
                .with_children(|craft_tab| {
                    spawn_section_label(
                        craft_tab,
                        "ВЕРСТАК ВЫЖИВАНИЯ (зелёные рецепты готовы к созданию)",
                        font,
                    );

                    craft_tab
                        .spawn(Node {
                            display: Display::Grid,
                            width: Val::Percent(100.0),
                            grid_template_columns: RepeatedGridTrack::flex(2, 1.0),
                            row_gap: Val::Px(6.0),
                            column_gap: Val::Px(8.0),
                            ..default()
                        })
                        .with_children(|craft_grid| {
                            for (idx, recipe) in CRAFT_RECIPES.iter().enumerate() {
                                let out_props = recipe.output.props();
                                let [r, g, b] = out_props.base_color;
                                let req_text = match recipe.input_b {
                                    Some((mb, qb)) => format!(
                                        "{} ×{}  ({} {} + {} {})",
                                        out_props.name,
                                        recipe.output_qty,
                                        recipe.input_a.0.props().name,
                                        recipe.input_a.1,
                                        mb.props().name,
                                        qb
                                    ),
                                    None => format!(
                                        "{} ×{}  ({} {})",
                                        out_props.name,
                                        recipe.output_qty,
                                        recipe.input_a.0.props().name,
                                        recipe.input_a.1,
                                    ),
                                };

                                craft_grid
                                    .spawn((
                                        Button,
                                        UiAction::CraftRecipe(idx),
                                        Node {
                                            width: Val::Percent(100.0),
                                            min_height: Val::Px(28.0),
                                            padding: UiRect::axes(Val::Px(8.0), Val::Px(5.0)),
                                            flex_direction: FlexDirection::Row,
                                            align_items: AlignItems::Center,
                                            justify_content: JustifyContent::FlexStart,
                                            column_gap: Val::Px(6.0),
                                            border: UiRect::all(Val::Px(1.0)),
                                            ..default()
                                        },
                                        BackgroundColor(BTN_IDLE_BG),
                                        BorderColor(BTN_IDLE_BORDER),
                                        BorderRadius::all(Val::Px(5.0)),
                                    ))
                                    .with_children(|btn| {
                                        btn.spawn((
                                            Node {
                                                width: Val::Px(11.0),
                                                height: Val::Px(11.0),
                                                flex_shrink: 0.0,
                                                border: UiRect::all(Val::Px(1.0)),
                                                ..default()
                                            },
                                            BackgroundColor(Color::srgb_u8(r, g, b)),
                                            BorderColor(Color::srgba(1.0, 1.0, 1.0, 0.38)),
                                            BorderRadius::all(Val::Px(2.5)),
                                        ));

                                        btn.spawn((
                                            Text::new(req_text),
                                            TextFont {
                                                font: font.clone(),
                                                font_size: 11.0,
                                                ..default()
                                            },
                                            TextColor(TEXT_PRIMARY),
                                        ));
                                    });
                            }
                        });
                });

            // =================================================================
            // Tab 3: МИР И СХЕМЫ (Presets, Direct 1-Click Blueprints, Sim/Env)
            // =================================================================
            drawer
                .spawn((
                    InventoryTabContent(InventoryTab::World),
                    Node {
                        display: if state.inventory_tab == InventoryTab::World {
                            Display::Flex
                        } else {
                            Display::None
                        },
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Stretch,
                        row_gap: Val::Px(8.0),
                        ..default()
                    },
                ))
                .with_children(|world_tab| {
                    // Row 1: World Presets
                    spawn_section_label(world_tab, "ПРЕСЕТ МИРА", font);
                    world_tab
                        .spawn(Node {
                            flex_direction: FlexDirection::Row,
                            flex_wrap: FlexWrap::Wrap,
                            align_items: AlignItems::Center,
                            column_gap: Val::Px(6.0),
                            row_gap: Val::Px(5.0),
                            ..default()
                        })
                        .with_children(|row| {
                            for preset in [
                                WorldPreset::Overworld,
                                WorldPreset::Caverns,
                                WorldPreset::Flat,
                            ] {
                                spawn_action_button(
                                    row,
                                    preset.label(),
                                    UiAction::SelectPreset(preset),
                                    12.0,
                                    false,
                                    font,
                                );
                            }
                        });

                    spawn_h_divider(world_tab);

                    // Row 2: Direct 1-Click Blueprints
                    spawn_section_label(
                        world_tab,
                        "ГОТОВЫЕ СХЕМЫ (клик — выбрать схему и сразу закрыть окно)",
                        font,
                    );
                    world_tab
                        .spawn(Node {
                            flex_direction: FlexDirection::Row,
                            flex_wrap: FlexWrap::Wrap,
                            align_items: AlignItems::Center,
                            column_gap: Val::Px(6.0),
                            row_gap: Val::Px(5.0),
                            ..default()
                        })
                        .with_children(|row| {
                            for bp in [
                                BlueprintKind::SteamTurbine,
                                BlueprintKind::BlastFurnace,
                                BlueprintKind::ElectricMotor,
                                BlueprintKind::BioLab,
                                BlueprintKind::NuclearReactor,
                            ] {
                                spawn_action_button(
                                    row,
                                    bp.label(),
                                    UiAction::SelectBlueprint(bp),
                                    12.0,
                                    false,
                                    font,
                                );
                            }
                        });

                    spawn_h_divider(world_tab);

                    // Row 3: Environment & Simulation Controls
                    spawn_section_label(world_tab, "ОКРУЖЕНИЕ И СИМУЛЯЦИЯ", font);
                    world_tab
                        .spawn(Node {
                            flex_direction: FlexDirection::Row,
                            flex_wrap: FlexWrap::Wrap,
                            align_items: AlignItems::Center,
                            column_gap: Val::Px(6.0),
                            row_gap: Val::Px(6.0),
                            ..default()
                        })
                        .with_children(|ctrl| {
                            spawn_dynamic_button(
                                ctrl,
                                state.camera_mode.label(),
                                UiAction::ToggleCameraMode,
                                DynamicLabel::CameraMode,
                                11.5,
                                font,
                            );

                            let weather_label = format!("Погода: {}", state.weather.label());
                            spawn_dynamic_button(
                                ctrl,
                                &weather_label,
                                UiAction::CycleWeather,
                                DynamicLabel::Weather,
                                11.5,
                                font,
                            );

                            spawn_dynamic_button(
                                ctrl,
                                "Свет: Вкл",
                                UiAction::ToggleLighting,
                                DynamicLabel::Lighting,
                                11.5,
                                font,
                            );

                            let sky_label = format!("Небо: {}", state.day_cycle_mode.label());
                            spawn_dynamic_button(
                                ctrl,
                                &sky_label,
                                UiAction::CycleDayMode,
                                DynamicLabel::Sky,
                                11.5,
                                font,
                            );

                            spawn_v_divider(ctrl);

                            spawn_action_button(ctrl, "Шаг", UiAction::StepOnce, 11.5, false, font);

                            spawn_dynamic_button(
                                ctrl,
                                "1x",
                                UiAction::ToggleSpeed,
                                DynamicLabel::Speed,
                                11.5,
                                font,
                            );

                            spawn_v_divider(ctrl);

                            spawn_action_button(
                                ctrl,
                                "Сохр.",
                                UiAction::SaveWorld,
                                11.5,
                                false,
                                font,
                            );
                            spawn_action_button(
                                ctrl,
                                "Загр.",
                                UiAction::LoadWorld,
                                11.5,
                                false,
                                font,
                            );
                            spawn_action_button(
                                ctrl,
                                "Очистить",
                                UiAction::ClearWorld,
                                11.5,
                                true,
                                font,
                            );
                        });
                });
        });
}

fn spawn_status_toast(commands: &mut Commands, font: &Handle<Font>) {
    commands
        .spawn((
            ToastWrapper,
            GlobalZIndex(22),
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(54.0),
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

/// 6. Help Modal (`H`) updated with `1–9, 0`, `I`, `V`, `X`, and `Ядерный Реактор`
fn spawn_help_modal(commands: &mut Commands, font: &Handle<Font>) {
    const CONTROLS: [(&str, &str); 13] = [
        ("ЛКМ / ПКМ", "Применить инструмент / рисовать  |  ПКМ — Быстро копать"),
        ("Shift / Alt / Q", "Shift + ЛКМ — Прямая линия  |  Alt + ЛКМ / Q — Пипетка"),
        ("Колесо / [ ] / B", "Размер кисти (Ctrl + Колесо — зум)  |  B — Форма кисти"),
        ("1–9, 0 / I", "1–9, 0 — Быстрая панель (10 слотов)  |  I — Инвентарь и Крафт"),
        ("Tab / G", "Игрок / Свободная камера  |  G — Творчество / Выживание"),
        ("A / D / W / S", "A / D — Ходьба  |  W / Пробел — Прыжок и джетпак  |  S — Нырять"),
        ("E / F / T", "E — Крюк-кошка  |  F — Бросить бомбу  |  T — Поставить факел"),
        ("WASD / СКМ", "Перемещение камеры (в режиме свободной камеры)"),
        ("P / . / L", "P — Пауза  |  . — 1 шаг симуляции  |  L — Освещение"),
        ("V / X", "V — Тепловизор (ИК)  |  X — Радиационное зрение (Гейгер и тени свинца)"),
        ("Схема", "Турбина, Печь, Электромотор, Биолаб, Ядерный Реактор"),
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
                        width: Val::Px(700.0),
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

/// Handles clicks on all HUD buttons, hotbar slots, inventory materials, and crafting recipes.
fn handle_ui_buttons(
    interactions: Query<(&Interaction, &UiAction), Changed<Interaction>>,
    mut state: ResMut<SandboxState>,
    mut inventory: ResMut<Inventory>,
    mut toast: ResMut<StatusToast>,
    mut world_events: EventWriter<WorldActionEvent>,
) {
    for (interaction, action) in &interactions {
        if *interaction != Interaction::Pressed {
            continue;
        }

        match *action {
            UiAction::SelectHotbarSlot(idx) => {
                if idx < state.hotbar.len() {
                    state.active_hotbar_slot = idx;
                    let mat = state.hotbar[idx];
                    state.selected_material = mat;
                    state.active_category = mat.props().category;
                    if !matches!(state.brush_mode, BrushMode::Paint | BrushMode::Overwrite) {
                        state.brush_mode = BrushMode::Paint;
                    }
                }
            }
            UiAction::ToggleInventory => {
                state.inventory_open = !state.inventory_open;
            }
            UiAction::SelectInventoryTab(tab) => {
                state.inventory_tab = tab;
            }
            UiAction::SelectBlueprint(bp) => {
                state.active_blueprint = bp;
                state.inventory_open = false;
                if bp == BlueprintKind::None {
                    toast.show("Схема: Нет");
                } else {
                    toast.show(format!(
                        "Схема: {} (ЛКМ — установить, ПКМ — отмена)",
                        bp.label()
                    ));
                }
            }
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
                if state.thermal_vision {
                    state.radiation_vision = false;
                }
                toast.show(if state.thermal_vision {
                    "Тепловизор: ВКЛ"
                } else {
                    "Тепловизор: ВЫКЛ"
                });
            }
            UiAction::ToggleRadiation => {
                state.radiation_vision = !state.radiation_vision;
                if state.radiation_vision {
                    state.thermal_vision = false;
                }
                toast.show(if state.radiation_vision {
                    "Радиационное зрение: ВКЛ"
                } else {
                    "Радиационное зрение: ВЫКЛ"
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
                let slot = state.active_hotbar_slot.min(state.hotbar.len() - 1);
                state.hotbar[slot] = mat;
                state.selected_material = mat;
                state.active_category = mat.props().category;
                if !matches!(state.brush_mode, BrushMode::Paint | BrushMode::Overwrite) {
                    state.brush_mode = BrushMode::Paint;
                }
            }
            UiAction::CraftRecipe(idx) => {
                if let Some(recipe) = CRAFT_RECIPES.get(idx) {
                    if inventory.craft(recipe) {
                        let out = recipe.output;
                        let slot = state.active_hotbar_slot.min(state.hotbar.len() - 1);
                        state.hotbar[slot] = out;
                        state.selected_material = out;
                        state.active_category = out.props().category;
                        toast.show(format!(
                            "Скрафчено: {} ×{}",
                            out.props().name,
                            recipe.output_qty
                        ));
                    } else {
                        toast.show(format!(
                            "Недостаточно ресурсов для: {}",
                            recipe.output.props().name
                        ));
                    }
                }
            }
        }
    }
}

/// Keeps all button highlights, hotbar slots, crafting states, dynamic labels,
/// category tabs, inventory drawer, and help modal synchronized with `SandboxState` and `Inventory`.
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
    mut category_rows: Query<
        (&CategoryRow, &mut Node),
        (
            Without<HelpModal>,
            Without<InventoryDrawer>,
            Without<InventoryTabContent>,
        ),
    >,
    mut tab_contents: Query<
        (&InventoryTabContent, &mut Node),
        (
            Without<HelpModal>,
            Without<InventoryDrawer>,
            Without<CategoryRow>,
        ),
    >,
    mut inventory_drawer: Query<
        &mut Node,
        (
            With<InventoryDrawer>,
            Without<HelpModal>,
            Without<CategoryRow>,
            Without<InventoryTabContent>,
        ),
    >,
    mut help_modal: Query<
        &mut Node,
        (
            With<HelpModal>,
            Without<InventoryDrawer>,
            Without<CategoryRow>,
            Without<InventoryTabContent>,
        ),
    >,
    mut labels: Query<(&DynamicLabel, &mut Text), Without<HotbarQtyLabel>>,
    mut hotbar_qty_labels: Query<(&HotbarQtyLabel, &mut Text), Without<DynamicLabel>>,
    mut selected_mat_swatch: Query<
        &mut BackgroundColor,
        (
            With<SelectedMaterialSwatch>,
            Without<UiAction>,
            Without<HotbarSwatch>,
        ),
    >,
    mut hotbar_swatches: Query<
        (&HotbarSwatch, &mut BackgroundColor),
        (Without<UiAction>, Without<SelectedMaterialSwatch>),
    >,
) {
    // 1. Update button backgrounds & borders based on active state + hover.
    for (action, interaction, mut bg, mut border) in &mut buttons {
        let is_active = match *action {
            UiAction::ToggleInventory => state.inventory_open,
            UiAction::SelectInventoryTab(t) => state.inventory_tab == t,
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
            _ => false,
        };

        let is_danger = matches!(
            *action,
            UiAction::ClearWorld | UiAction::SelectBrushMode(BrushMode::Bomb)
        );

        let is_selected_mat = match *action {
            UiAction::SelectMaterial(m) => state.selected_material == m,
            UiAction::SelectHotbarSlot(idx) => state.active_hotbar_slot == idx,
            _ => false,
        };
        let is_thermal_active = matches!(*action, UiAction::ToggleThermal) && state.thermal_vision;
        let is_rad_active = matches!(*action, UiAction::ToggleRadiation) && state.radiation_vision;
        let is_neutron_active = matches!(*action, UiAction::SelectBrushMode(BrushMode::NeutronBeam))
            && state.brush_mode == BrushMode::NeutronBeam;
        let is_blueprint_active = match *action {
            UiAction::CycleBlueprint => state.active_blueprint != BlueprintKind::None,
            UiAction::SelectBlueprint(bp) => state.active_blueprint == bp,
            _ => false,
        };
        let is_craft_ready = match *action {
            UiAction::CraftRecipe(idx) => CRAFT_RECIPES
                .get(idx)
                .map(|r| inventory.can_craft(r))
                .unwrap_or(false),
            _ => false,
        };
        let hovered = matches!(*interaction, Interaction::Hovered | Interaction::Pressed);

        if is_thermal_active {
            bg.0 = if hovered {
                BTN_THERMAL_ACTIVE_HOVER_BG
            } else {
                BTN_THERMAL_ACTIVE_BG
            };
            border.0 = BTN_THERMAL_ACTIVE_BORDER;
        } else if is_rad_active {
            bg.0 = if hovered {
                BTN_RAD_ACTIVE_HOVER_BG
            } else {
                BTN_RAD_ACTIVE_BG
            };
            border.0 = BTN_RAD_ACTIVE_BORDER;
        } else if is_neutron_active {
            bg.0 = if hovered {
                BTN_NEUTRON_ACTIVE_HOVER_BG
            } else {
                BTN_NEUTRON_ACTIVE_BG
            };
            border.0 = BTN_NEUTRON_ACTIVE_BORDER;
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
        } else if is_craft_ready {
            bg.0 = if hovered {
                BTN_CRAFT_READY_HOVER_BG
            } else {
                BTN_CRAFT_READY_BG
            };
            border.0 = BTN_CRAFT_READY_BORDER;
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

    // 2. Toggle top-level inventory drawer tabs (only ONE is Display::Flex at a time!).
    for (tab_content, mut node) in &mut tab_contents {
        let target = if tab_content.0 == state.inventory_tab {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != target {
            node.display = target;
        }
    }

    // 2b. Toggle category material rows inside the Materials tab.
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

    // 3. Toggle collapsible Terraria Inventory & Crafting Drawer.
    if let Ok(mut drawer_node) = inventory_drawer.get_single_mut() {
        let target = if state.inventory_open {
            Display::Flex
        } else {
            Display::None
        };
        if drawer_node.display != target {
            drawer_node.display = target;
        }
    }

    // 4. Toggle help modal visibility.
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

    // 5. Sync hotbar color swatches & Survival quantity badges.
    for (slot, mut swatch_bg) in &mut hotbar_swatches {
        if let Some(&mat) = state.hotbar.get(slot.0) {
            let [r, g, b] = mat.props().base_color;
            swatch_bg.0 = Color::srgb_u8(r, g, b);
        }
    }

    let is_survival = state.game_mode == GameMode::Survival;
    for (slot, mut text) in &mut hotbar_qty_labels {
        let next = if is_survival {
            if let Some(&mat) = state.hotbar.get(slot.0) {
                let qty = inventory.get(mat);
                if qty > 999 {
                    "999+".to_string()
                } else {
                    qty.to_string()
                }
            } else {
                String::new()
            }
        } else {
            String::new()
        };
        if text.0 != next {
            text.0 = next;
        }
    }

    // 6. Update all dynamic button & selected-material readout labels.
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
            DynamicLabel::Radiation => "Радиация [X]".to_string(),
            DynamicLabel::Blueprint => format!("Схема: {}", state.active_blueprint.label()),
            DynamicLabel::Sky => format!("Небо: {}", state.day_cycle_mode.label()),
            DynamicLabel::BrushShape => state.brush_shape.label().to_string(),
            DynamicLabel::BrushSize => state.brush_radius.to_string(),
            DynamicLabel::InventoryToggle => {
                if state.inventory_open {
                    "Закрыть [I]".to_string()
                } else {
                    "Инвентарь [I]".to_string()
                }
            }
            DynamicLabel::SelectedMaterial => {
                let phase_str = phase_label(props.phase);
                if is_survival {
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

/// Updates the top-right Terraria Hearts, O2/Jetpack/Geiger Rad bars, Biome/Depth,
/// Treasure Score, Loaded Chunks/FPS, and cursor pixel inspector (`Материал °C мЗв/ч (x, y)`).
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn update_telemetry_and_inspector(
    time: Res<Time>,
    diagnostics: Res<DiagnosticsStore>,
    grid: Res<WorldGrid>,
    state: Res<SandboxState>,
    player: Res<Player>,
    inventory: Res<Inventory>,
    hovered: Res<HoveredPixelInfo>,
    mut labels: Query<(&TelemetryLabel, &mut Text), Without<GeigerStatusLabel>>,
    mut geiger_status_q: Query<
        (&mut Text, &mut TextColor),
        (With<GeigerStatusLabel>, Without<TelemetryLabel>),
    >,
    mut swatch_q: Query<
        &mut BackgroundColor,
        (
            With<InspectorSwatch>,
            Without<HeartPip>,
            Without<VitalBar>,
        ),
    >,
    mut hearts_q: Query<
        (&HeartPip, &mut BackgroundColor, &mut BorderColor),
        (Without<InspectorSwatch>, Without<VitalBar>),
    >,
    mut vitals_container_q: Query<&mut Node, (With<VitalsContainer>, Without<VitalBar>)>,
    mut vital_bars_q: Query<
        (&VitalBar, &mut Node, &mut BackgroundColor),
        (
            Without<VitalsContainer>,
            Without<InspectorSwatch>,
            Without<HeartPip>,
        ),
    >,
) {
    let fps = diagnostics
        .get(&FrameTimeDiagnosticsPlugin::FPS)
        .and_then(|d| d.smoothed())
        .unwrap_or(0.0);
    let loaded_chunks = grid.chunks.len();

    for (kind, mut text) in &mut labels {
        let next = match kind {
            TelemetryLabel::HpNumeric => {
                format!("ОЗ {:.0}/{:.0}", player.hp.max(0.0), player.max_hp)
            }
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
            TelemetryLabel::Stats => format!("Чанки: {} | FPS: {:>3.0}", loaded_chunks, fps),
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
                    format!(
                        "{}  {}°C  {:.1} мЗв/ч  ({}, {})",
                        props.name, hovered.temp, hovered.radiation, pos.x, pos.y
                    )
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
        let hp_frac = (player.hp / player.max_hp.max(0.001)).clamp(0.0, 1.0);
        let filled_hearts = hp_frac * 10.0;

        for (pip, mut bg, mut border) in &mut hearts_q {
            let threshold = pip.0 as f32;
            if filled_hearts >= threshold + 0.75 {
                bg.0 = HEART_FULL_BG;
                border.0 = HEART_FULL_BORDER;
            } else if filled_hearts > threshold + 0.15 {
                bg.0 = HEART_HALF_BG;
                border.0 = HEART_HALF_BORDER;
            } else {
                bg.0 = HEART_EMPTY_BG;
                border.0 = HEART_EMPTY_BORDER;
            }
        }

        let o2_pct = (player.oxygen / player.max_oxygen.max(0.001)).clamp(0.0, 1.0) * 100.0;
        let jet_pct =
            (player.jetpack_fuel / player.max_jetpack_fuel.max(0.001)).clamp(0.0, 1.0) * 100.0;

        // Pulsing Geiger radiation bar reflects both accumulated dose & live ambient rate
        let rad_level = (player.radiation_dose / 100.0)
            .max(player.current_rad_rate / 40.0)
            .clamp(0.0, 1.0);
        let rad_pct = rad_level * 100.0;
        let pulse = 0.78 + 0.22 * (time.elapsed_secs() * (6.0 + rad_level * 16.0)).sin();

        let rad_color = if rad_level > 0.65 {
            Color::srgb(
                (1.0 * pulse).min(1.0),
                (0.32 * pulse).min(1.0),
                (0.78 * pulse).min(1.0),
            )
        } else if rad_level > 0.25 {
            Color::srgb(
                (0.96 * pulse).min(1.0),
                (0.92 * pulse).min(1.0),
                0.22,
            )
        } else if player.current_rad_rate > 0.1 {
            Color::srgb(0.28, (0.94 * pulse).min(1.0), 0.44)
        } else {
            BAR_RAD_SAFE_COLOR
        };
        let _ = (BAR_RAD_WARN_COLOR, BAR_RAD_DANGER_COLOR);

        for (bar, mut node, mut bg) in &mut vital_bars_q {
            match bar {
                VitalBar::Oxygen => {
                    node.width = Val::Percent(o2_pct);
                }
                VitalBar::Jetpack => {
                    node.width = Val::Percent(jet_pct);
                }
                VitalBar::Radiation => {
                    node.width = Val::Percent(rad_pct);
                    bg.0 = rad_color;
                }
            }
        }

        // Update color-coded Russian Geiger status badge next to the Рад bar
        if let Ok((mut status_text, mut status_color)) = geiger_status_q.get_single_mut() {
            let rate = player.current_rad_rate;
            let (label, color) = if rate < 5.0 {
                ("НОРМА", GEIGER_NORM_COLOR)
            } else if rate < 25.0 {
                ("ФОН", GEIGER_BG_COLOR)
            } else if rate < 60.0 {
                ("ОПАСНО!", GEIGER_DANGER_COLOR)
            } else {
                ("КРИТИЧНО!", GEIGER_CRIT_COLOR)
            };
            if status_text.0 != label {
                status_text.0 = label.to_string();
            }
            status_color.0 = color;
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
