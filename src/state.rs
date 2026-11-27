//! Shared application state resources used across simulation, input, rendering, and UI.

use bevy::prelude::*;

use crate::sim::material::{Category, MaterialId, MATERIAL_COUNT};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrushShape {
    Circle,
    Square,
    Spray,
}

impl BrushShape {
    pub fn label(self) -> &'static str {
        match self {
            BrushShape::Circle => "Круг",
            BrushShape::Square => "Квадрат",
            BrushShape::Spray => "Спрей",
        }
    }

    pub fn next(self) -> Self {
        match self {
            BrushShape::Circle => BrushShape::Square,
            BrushShape::Square => BrushShape::Spray,
            BrushShape::Spray => BrushShape::Circle,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrushMode {
    Paint,
    Overwrite,
    Erase,
    Heat,
    Freeze,
    Bomb,
    /// Sucks loose powders, liquids & gases toward the cursor!
    Vacuum,
    /// Swirling gravity-well mini-tornado that flings nearby matter!
    Vortex,
}

impl BrushMode {
    pub fn label(self) -> &'static str {
        match self {
            BrushMode::Paint => "Кисть",
            BrushMode::Overwrite => "Замена",
            BrushMode::Erase => "Копать",
            BrushMode::Heat => "Нагрев",
            BrushMode::Freeze => "Холод",
            BrushMode::Bomb => "Бомба",
            BrushMode::Vacuum => "Пылесос",
            BrushMode::Vortex => "Вихрь",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CameraMode {
    Explorer,
    FreeCam,
}

impl CameraMode {
    pub fn label(self) -> &'static str {
        match self {
            CameraMode::Explorer => "Игрок",
            CameraMode::FreeCam => "Камера",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameMode {
    /// Infinite materials, invincible, pure sandbox freedom.
    Creative,
    /// Digging collects pixels into backpack, placing spends them, HP/O2/hazards active!
    Survival,
}

impl GameMode {
    pub fn label(self) -> &'static str {
        match self {
            GameMode::Creative => "Творчество",
            GameMode::Survival => "Выживание",
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            GameMode::Creative => GameMode::Survival,
            GameMode::Survival => GameMode::Creative,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeatherMode {
    Clear,
    Rain,
    Snow,
    Meteors,
}

impl WeatherMode {
    pub fn label(self) -> &'static str {
        match self {
            WeatherMode::Clear => "Ясно",
            WeatherMode::Rain => "Дождь",
            WeatherMode::Snow => "Снег",
            WeatherMode::Meteors => "Метеориты",
        }
    }

    pub fn next(self) -> Self {
        match self {
            WeatherMode::Clear => WeatherMode::Rain,
            WeatherMode::Rain => WeatherMode::Snow,
            WeatherMode::Snow => WeatherMode::Meteors,
            WeatherMode::Meteors => WeatherMode::Clear,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorldPreset {
    Overworld,
    Caverns,
    Flat,
}

impl WorldPreset {
    pub fn label(self) -> &'static str {
        match self {
            WorldPreset::Overworld => "Мир",
            WorldPreset::Caverns => "Пещеры",
            WorldPreset::Flat => "Плоский",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DayCycleMode {
    Auto,
    Day,
    Night,
}

impl DayCycleMode {
    pub fn label(self) -> &'static str {
        match self {
            DayCycleMode::Auto => "Цикл",
            DayCycleMode::Day => "День",
            DayCycleMode::Night => "Ночь",
        }
    }

    pub fn next(self) -> Self {
        match self {
            DayCycleMode::Auto => DayCycleMode::Day,
            DayCycleMode::Day => DayCycleMode::Night,
            DayCycleMode::Night => DayCycleMode::Auto,
        }
    }
}

/// Player backpack inventory & treasure score for Survival mode.
#[derive(Resource)]
pub struct Inventory {
    pub counts: [u32; MATERIAL_COUNT],
    pub treasure_score: u32,
    pub total_mined: u64,
}

impl Default for Inventory {
    fn default() -> Self {
        let mut counts = [0u32; MATERIAL_COUNT];
        // Starter kit for Survival mode!
        counts[MaterialId::Torch as usize] = 40;
        counts[MaterialId::Wood as usize] = 250;
        counts[MaterialId::Sand as usize] = 150;
        counts[MaterialId::Water as usize] = 150;
        counts[MaterialId::Bouncy as usize] = 60;
        counts[MaterialId::Tnt as usize] = 40;
        Self {
            counts,
            treasure_score: 0,
            total_mined: 0,
        }
    }
}

impl Inventory {
    #[inline]
    pub fn add(&mut self, mat: MaterialId, amount: u32) {
        if mat.is_empty() {
            return;
        }
        let idx = mat as usize;
        self.counts[idx] = self.counts[idx].saturating_add(amount);
        self.total_mined = self.total_mined.saturating_add(amount as u64);
        let val = mat.props().value;
        if val > 0 {
            self.treasure_score = self.treasure_score.saturating_add(val * amount);
        }
    }

    #[inline]
    pub fn consume(&mut self, mat: MaterialId) -> bool {
        let idx = mat as usize;
        if self.counts[idx] > 0 {
            self.counts[idx] -= 1;
            true
        } else {
            false
        }
    }

    #[inline]
    pub fn get(&self, mat: MaterialId) -> u32 {
        self.counts[mat as usize]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlueprintKind {
    None,
    SteamTurbine,
    BlastFurnace,
    ElectricMotor,
    BioLab,
}

impl BlueprintKind {
    pub fn label(self) -> &'static str {
        match self {
            BlueprintKind::None => "Нет",
            BlueprintKind::SteamTurbine => "Турбина",
            BlueprintKind::BlastFurnace => "Печь",
            BlueprintKind::ElectricMotor => "Мотор",
            BlueprintKind::BioLab => "Биолаб",
        }
    }

    pub fn next(self) -> Self {
        match self {
            BlueprintKind::None => BlueprintKind::SteamTurbine,
            BlueprintKind::SteamTurbine => BlueprintKind::BlastFurnace,
            BlueprintKind::BlastFurnace => BlueprintKind::ElectricMotor,
            BlueprintKind::ElectricMotor => BlueprintKind::BioLab,
            BlueprintKind::BioLab => BlueprintKind::None,
        }
    }
}

#[derive(Resource)]
pub struct SandboxState {
    pub selected_material: MaterialId,
    pub active_category: Category,
    pub brush_radius: i32,
    pub brush_shape: BrushShape,
    pub brush_mode: BrushMode,
    pub camera_mode: CameraMode,
    pub game_mode: GameMode,
    pub weather: WeatherMode,
    pub world_preset: WorldPreset,
    pub paused: bool,
    pub step_once: bool,
    pub sim_speed: u8,
    pub lighting_enabled: bool,
    /// Infrared thermal camera overlay (`V` key or HUD toggle).
    pub thermal_vision: bool,
    /// Ready-to-stamp working contraption blueprint.
    pub active_blueprint: BlueprintKind,
    pub day_cycle_mode: DayCycleMode,
    pub time_of_day: f32,
    pub show_help: bool,
    pub last_paint_pos: Option<IVec2>,
    pub line_anchor: Option<IVec2>,
    pub hotbar: [MaterialId; 9],
    /// Current biome name at camera/player position.
    pub current_biome: &'static str,
    /// Current depth in meters relative to sea level (`y = 40`).
    pub current_depth: i32,
}

impl Default for SandboxState {
    fn default() -> Self {
        Self {
            selected_material: MaterialId::Sand,
            active_category: Category::Powders,
            brush_radius: 5,
            brush_shape: BrushShape::Circle,
            brush_mode: BrushMode::Paint,
            camera_mode: CameraMode::Explorer,
            game_mode: GameMode::Creative,
            weather: WeatherMode::Clear,
            world_preset: WorldPreset::Overworld,
            paused: false,
            step_once: false,
            sim_speed: 1,
            lighting_enabled: true,
            thermal_vision: false,
            active_blueprint: BlueprintKind::None,
            day_cycle_mode: DayCycleMode::Auto,
            time_of_day: 0.24,
            show_help: false,
            last_paint_pos: None,
            line_anchor: None,
            hotbar: [
                MaterialId::Sand,
                MaterialId::Water,
                MaterialId::Stone,
                MaterialId::Firework,
                MaterialId::Thermite,
                MaterialId::Lava,
                MaterialId::Bouncy,
                MaterialId::Tnt,
                MaterialId::Cloner,
            ],
            current_biome: "Пышный лес",
            current_depth: 0,
        }
    }
}

#[derive(Resource, Default)]
pub struct UiPointerState {
    pub over_ui: bool,
}

#[derive(Resource, Default)]
pub struct HoveredPixelInfo {
    pub world_pos: Option<IVec2>,
    pub material: Option<MaterialId>,
    pub temp: i16,
}

#[derive(Resource, Default)]
pub struct StatusToast {
    pub message: String,
    pub timer: f32,
}

impl StatusToast {
    pub fn show(&mut self, msg: impl Into<String>) {
        self.message = msg.into();
        self.timer = 2.8;
    }
}

#[derive(Event, Debug, Clone, Copy)]
pub enum WorldActionEvent {
    Regenerate(WorldPreset),
    Clear,
    Save,
    Load,
    RespawnPlayer,
}
