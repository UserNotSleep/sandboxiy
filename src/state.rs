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
    Vacuum,
    Vortex,
    /// Fires a focused beam of fast Neutrons for interactive nuclear & mutation experiments!
    NeutronBeam,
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
            BrushMode::NeutronBeam => "Нейтроны",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InventoryTab {
    Materials,
    Crafting,
    World,
}

impl InventoryTab {
    pub const ALL: [InventoryTab; 3] = [
        InventoryTab::Materials,
        InventoryTab::Crafting,
        InventoryTab::World,
    ];

    pub fn label(self) -> &'static str {
        match self {
            InventoryTab::Materials => "Материалы",
            InventoryTab::Crafting => "Крафт",
            InventoryTab::World => "Мир и Схемы",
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
    Creative,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlueprintKind {
    None,
    SteamTurbine,
    BlastFurnace,
    ElectricMotor,
    BioLab,
    NuclearReactor,
}

impl BlueprintKind {
    pub fn label(self) -> &'static str {
        match self {
            BlueprintKind::None => "Нет",
            BlueprintKind::SteamTurbine => "Турбина",
            BlueprintKind::BlastFurnace => "Печь",
            BlueprintKind::ElectricMotor => "Мотор",
            BlueprintKind::BioLab => "Биолаб",
            BlueprintKind::NuclearReactor => "Реактор",
        }
    }

    pub fn next(self) -> Self {
        match self {
            BlueprintKind::None => BlueprintKind::SteamTurbine,
            BlueprintKind::SteamTurbine => BlueprintKind::BlastFurnace,
            BlueprintKind::BlastFurnace => BlueprintKind::ElectricMotor,
            BlueprintKind::ElectricMotor => BlueprintKind::BioLab,
            BlueprintKind::BioLab => BlueprintKind::NuclearReactor,
            BlueprintKind::NuclearReactor => BlueprintKind::None,
        }
    }
}

/// Terraria-style crafting recipe for Survival mode.
#[derive(Debug, Clone, Copy)]
pub struct CraftRecipe {
    pub output: MaterialId,
    pub output_qty: u32,
    pub input_a: (MaterialId, u32),
    pub input_b: Option<(MaterialId, u32)>,
}

pub const CRAFT_RECIPES: &[CraftRecipe] = &[
    CraftRecipe {
        output: MaterialId::Torch,
        output_qty: 16,
        input_a: (MaterialId::Wood, 8),
        input_b: Some((MaterialId::Coal, 4)),
    },
    CraftRecipe {
        output: MaterialId::Glass,
        output_qty: 20,
        input_a: (MaterialId::Sand, 20),
        input_b: Some((MaterialId::Coal, 4)),
    },
    CraftRecipe {
        output: MaterialId::Steel,
        output_qty: 16,
        input_a: (MaterialId::Metal, 16),
        input_b: Some((MaterialId::Coal, 8)),
    },
    CraftRecipe {
        output: MaterialId::Concrete,
        output_qty: 24,
        input_a: (MaterialId::Stone, 16),
        input_b: Some((MaterialId::Sand, 12)),
    },
    CraftRecipe {
        output: MaterialId::Ceramic,
        output_qty: 20,
        input_a: (MaterialId::Stone, 16),
        input_b: Some((MaterialId::Dirt, 12)),
    },
    CraftRecipe {
        output: MaterialId::Coil,
        output_qty: 12,
        input_a: (MaterialId::Copper, 12),
        input_b: Some((MaterialId::Metal, 6)),
    },
    CraftRecipe {
        output: MaterialId::Bearing,
        output_qty: 8,
        input_a: (MaterialId::Steel, 10),
        input_b: Some((MaterialId::Metal, 8)),
    },
    CraftRecipe {
        output: MaterialId::Battery,
        output_qty: 8,
        input_a: (MaterialId::Copper, 12),
        input_b: Some((MaterialId::Acid, 8)),
    },
    CraftRecipe {
        output: MaterialId::Heater,
        output_qty: 8,
        input_a: (MaterialId::Copper, 12),
        input_b: Some((MaterialId::Ceramic, 8)),
    },
    CraftRecipe {
        output: MaterialId::Tnt,
        output_qty: 10,
        input_a: (MaterialId::Gunpowder, 12),
        input_b: Some((MaterialId::Wood, 8)),
    },
    CraftRecipe {
        output: MaterialId::ControlRod,
        output_qty: 12,
        input_a: (MaterialId::Lead, 12),
        input_b: Some((MaterialId::Graphite, 8)),
    },
    CraftRecipe {
        output: MaterialId::Graphite,
        output_qty: 16,
        input_a: (MaterialId::Coal, 16),
        input_b: None,
    },
];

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
        counts[MaterialId::Torch as usize] = 48;
        counts[MaterialId::Wood as usize] = 250;
        counts[MaterialId::Stone as usize] = 200;
        counts[MaterialId::Sand as usize] = 150;
        counts[MaterialId::Water as usize] = 150;
        counts[MaterialId::Copper as usize] = 80;
        counts[MaterialId::Lead as usize] = 60;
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
    pub fn can_craft(&self, recipe: &CraftRecipe) -> bool {
        if self.get(recipe.input_a.0) < recipe.input_a.1 {
            return false;
        }
        if let Some((mat_b, qty_b)) = recipe.input_b {
            if self.get(mat_b) < qty_b {
                return false;
            }
        }
        true
    }

    pub fn craft(&mut self, recipe: &CraftRecipe) -> bool {
        if !self.can_craft(recipe) {
            return false;
        }
        self.counts[recipe.input_a.0 as usize] -= recipe.input_a.1;
        if let Some((mat_b, qty_b)) = recipe.input_b {
            self.counts[mat_b as usize] -= qty_b;
        }
        self.counts[recipe.output as usize] =
            self.counts[recipe.output as usize].saturating_add(recipe.output_qty);
        true
    }

    #[inline]
    pub fn get(&self, mat: MaterialId) -> u32 {
        self.counts[mat as usize]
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
    pub thermal_vision: bool,
    pub radiation_vision: bool,
    pub inventory_open: bool,
    pub inventory_tab: InventoryTab,
    pub active_hotbar_slot: usize,
    pub active_blueprint: BlueprintKind,
    pub day_cycle_mode: DayCycleMode,
    pub time_of_day: f32,
    pub show_help: bool,
    pub last_paint_pos: Option<IVec2>,
    pub line_anchor: Option<IVec2>,
    pub hotbar: [MaterialId; 10],
    pub current_biome: &'static str,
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
            radiation_vision: false,
            inventory_open: false,
            inventory_tab: InventoryTab::Materials,
            active_hotbar_slot: 0,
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
                MaterialId::Copper,
                MaterialId::Torch,
                MaterialId::Uranium,
                MaterialId::Lead,
                MaterialId::Bearing,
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
    pub radiation: f32,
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
