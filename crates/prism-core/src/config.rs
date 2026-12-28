use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;
use uuid::Uuid;

use crate::paths::PrismPaths;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Logical ordering of modules in the DSP signal chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StageKind {
    ParametricEq,
    Convolver,
    Surround,
    PluginRack,
    Dynamics,
}

impl StageKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::ParametricEq => "Parametric EQ",
            Self::Convolver => "FFT Convolver (IR / Room / HRIR)",
            Self::Surround => "5.1 / 7.1 Surround & Spatial",
            Self::PluginRack => "VST2 / VST3 Plugin Rack",
            Self::Dynamics => "Compressor & True-Peak Limiter",
        }
    }

    pub fn default_order() -> Vec<Self> {
        vec![
            Self::ParametricEq,
            Self::Convolver,
            Self::Surround,
            Self::PluginRack,
            Self::Dynamics,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FilterType {
    Peaking,
    LowShelf,
    HighShelf,
    LowPass,
    HighPass,
    BandPass,
    Notch,
    AllPass,
}

impl FilterType {
    pub const ALL: [FilterType; 8] = [
        FilterType::Peaking,
        FilterType::LowShelf,
        FilterType::HighShelf,
        FilterType::LowPass,
        FilterType::HighPass,
        FilterType::BandPass,
        FilterType::Notch,
        FilterType::AllPass,
    ];

    pub fn short_name(self) -> &'static str {
        match self {
            Self::Peaking => "PK",
            Self::LowShelf => "LS",
            Self::HighShelf => "HS",
            Self::LowPass => "LP",
            Self::HighPass => "HP",
            Self::BandPass => "BP",
            Self::Notch => "NO",
            Self::AllPass => "AP",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Peaking => "Peaking (Bell)",
            Self::LowShelf => "Low Shelf",
            Self::HighShelf => "High Shelf",
            Self::LowPass => "Low Pass",
            Self::HighPass => "High Pass",
            Self::BandPass => "Band Pass",
            Self::Notch => "Notch",
            Self::AllPass => "All Pass",
        }
    }

    pub fn uses_gain(self) -> bool {
        matches!(self, Self::Peaking | Self::LowShelf | Self::HighShelf)
    }
}

/// Bitmask of channels a Parametric EQ band applies to (up to 8-channel 7.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelTarget {
    All,
    LeftOnly,
    RightOnly,
    CenterOnly,
    LfeOnly,
    SurroundsOnly,
    CustomMask(u8),
}

impl ChannelTarget {
    pub fn matches(self, channel_idx: usize) -> bool {
        match self {
            Self::All => true,
            Self::LeftOnly => channel_idx == 0,
            Self::RightOnly => channel_idx == 1,
            Self::CenterOnly => channel_idx == 2,
            Self::LfeOnly => channel_idx == 3,
            Self::SurroundsOnly => channel_idx >= 4,
            Self::CustomMask(mask) => channel_idx < 8 && ((mask >> channel_idx) & 1) != 0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::LeftOnly => "Left (FL)",
            Self::RightOnly => "Right (FR)",
            Self::CenterOnly => "Center (FC)",
            Self::LfeOnly => "Sub (LFE)",
            Self::SurroundsOnly => "Surrounds",
            Self::CustomMask(_) => "Custom",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EqBand {
    pub id: Uuid,
    pub enabled: bool,
    pub filter_type: FilterType,
    pub freq_hz: f64,
    pub gain_db: f64,
    pub q: f64,
    pub channel_target: ChannelTarget,
}

impl EqBand {
    pub fn new(filter_type: FilterType, freq_hz: f64, gain_db: f64, q: f64) -> Self {
        Self {
            id: Uuid::new_v4(),
            enabled: true,
            filter_type,
            freq_hz: freq_hz.clamp(10.0, 24_000.0),
            gain_db: gain_db.clamp(-30.0, 30.0),
            q: q.clamp(0.1, 30.0),
            channel_target: ChannelTarget::All,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EqConfig {
    pub enabled: bool,
    pub preamp_db: f64,
    pub auto_headroom: bool,
    pub bands: Vec<EqBand>,
}

impl Default for EqConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            preamp_db: 0.0,
            auto_headroom: true,
            bands: vec![
                EqBand::new(FilterType::LowShelf, 80.0, 0.0, 0.707),
                EqBand::new(FilterType::Peaking, 250.0, 0.0, 1.0),
                EqBand::new(FilterType::Peaking, 1000.0, 0.0, 1.0),
                EqBand::new(FilterType::Peaking, 4000.0, 0.0, 1.0),
                EqBand::new(FilterType::HighShelf, 10000.0, 0.0, 0.707),
            ],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConvolverConfig {
    pub enabled: bool,
    /// Path to staged `.wav` impulse response (stereo, 4-ch true stereo, or 14-ch HeSuVi HRIR).
    pub ir_path: Option<PathBuf>,
    pub ir_display_name: String,
    pub wet_mix: f64,
    pub preamp_db: f64,
    pub auto_normalize: bool,
    pub partition_size: usize,
}

impl Default for ConvolverConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            ir_path: None,
            ir_display_name: "None loaded".to_string(),
            wet_mix: 1.0,
            preamp_db: 0.0,
            auto_normalize: true,
            partition_size: 512,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SurroundMode {
    /// No surround processing; optional per-channel trims still apply if enabled.
    PassThrough,
    /// High-fidelity 7.1/5.1 -> Binaural headphone virtualization (built-in parametric HRTF or HeSuVi 14-ch WAV).
    BinauralHrtf,
    /// Stereo -> 5.1 / 7.1 spatial upmix (mid/side center extraction + decorrelated surrounds + LFE).
    StereoToSurround,
    /// Multichannel room calibration (per-speaker trims, acoustic distance delays, LFE bass management).
    MultichannelRoom,
    /// Audiophile natural headphone crossfeed (BS2B-style interaural time + frequency shading).
    CrossfeedOnly,
}

impl SurroundMode {
    pub const ALL: [SurroundMode; 5] = [
        SurroundMode::PassThrough,
        SurroundMode::BinauralHrtf,
        SurroundMode::StereoToSurround,
        SurroundMode::MultichannelRoom,
        SurroundMode::CrossfeedOnly,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::PassThrough => "Pass-Through (Channel Trims Only)",
            Self::BinauralHrtf => "7.1 -> Binaural HRTF (Headphones)",
            Self::StereoToSurround => "Stereo -> 5.1/7.1 Spatial Upmix",
            Self::MultichannelRoom => "5.1/7.1 Speaker Room Calibration",
            Self::CrossfeedOnly => "Natural Headphone Crossfeed (BS2B)",
        }
    }
}

/// Standard Windows WAVEFORMATEXTENSIBLE 7.1 channel names.
pub const CHANNEL_NAMES_7_1: [&str; 8] = ["FL", "FR", "FC", "LFE", "BL", "BR", "SL", "SR"];

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ChannelTrim {
    pub gain_db: f64,
    /// Delay in milliseconds for speaker time alignment (0.0 to 50.0 ms).
    pub delay_ms: f64,
    pub invert_phase: bool,
    pub mute: bool,
}

impl Default for ChannelTrim {
    fn default() -> Self {
        Self {
            gain_db: 0.0,
            delay_ms: 0.0,
            invert_phase: false,
            mute: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SurroundConfig {
    pub enabled: bool,
    pub mode: SurroundMode,
    /// Optional 14-channel HeSuVi HRIR `.wav` file for BinauralHrtf mode.
    /// If `None`, uses PrismAPO's built-in high-fidelity parametric HRTF engine.
    pub hrir_wav_path: Option<PathBuf>,
    /// Virtual speaker room ambience / early-reflection depth (0.0 .. 1.0).
    pub room_ambience: f64,
    /// Stereo widening / surround ambience strength (0.0 .. 1.5).
    pub spatial_width: f64,
    /// Center dialogue extraction strength in StereoToSurround mode (0.0 .. 1.0).
    pub center_extract: f64,
    /// Enable Linkwitz-Riley 4th-order bass management to LFE channel.
    pub lfe_bass_management: bool,
    pub lfe_crossover_hz: f64,
    pub lfe_gain_db: f64,
    /// Crossfeed intensity (0.0 .. 1.0) for CrossfeedOnly mode.
    pub crossfeed_strength: f64,
    /// Per-channel trim/delay/phase for up to 7.1 (FL, FR, FC, LFE, BL, BR, SL, SR).
    pub channels: [ChannelTrim; 8],
}

impl Default for SurroundConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: SurroundMode::BinauralHrtf,
            hrir_wav_path: None,
            room_ambience: 0.25,
            spatial_width: 1.0,
            center_extract: 0.65,
            lfe_bass_management: false,
            lfe_crossover_hz: 80.0,
            lfe_gain_db: 0.0,
            crossfeed_strength: 0.45,
            channels: [ChannelTrim::default(); 8],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DynamicsConfig {
    pub compressor_enabled: bool,
    pub comp_threshold_db: f64,
    pub comp_ratio: f64,
    pub comp_attack_ms: f64,
    pub comp_release_ms: f64,
    pub comp_knee_db: f64,
    pub comp_makeup_db: f64,

    pub limiter_enabled: bool,
    pub limiter_ceiling_db: f64,
    pub limiter_release_ms: f64,
    pub limiter_lookahead_ms: f64,
    pub limiter_true_peak_4x: bool,

    pub soft_clip_enabled: bool,
    pub soft_clip_drive_db: f64,
}

impl Default for DynamicsConfig {
    fn default() -> Self {
        Self {
            compressor_enabled: false,
            comp_threshold_db: -18.0,
            comp_ratio: 2.5,
            comp_attack_ms: 10.0,
            comp_release_ms: 120.0,
            comp_knee_db: 6.0,
            comp_makeup_db: 0.0,
            limiter_enabled: true,
            limiter_ceiling_db: -0.3,
            limiter_release_ms: 60.0,
            limiter_lookahead_ms: 2.5,
            limiter_true_peak_4x: true,
            soft_clip_enabled: false,
            soft_clip_drive_db: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PluginFormat {
    Vst2,
    Vst3,
}

impl PluginFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::Vst2 => "VST2",
            Self::Vst3 => "VST3",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginSlotConfig {
    pub id: Uuid,
    pub name: String,
    pub vendor: String,
    pub path: PathBuf,
    pub format: PluginFormat,
    pub enabled: bool,
    pub wet_mix: f32,
    /// Optional binary state chunk encoded as base64 (VST2 FXB/FXP chunk or VST3 component state).
    pub state_b64: Option<String>,
    /// Explicit parameter overrides (index/id -> normalized 0.0..=1.0).
    pub params: BTreeMap<u32, f32>,
}

impl PluginSlotConfig {
    pub fn new(name: String, vendor: String, path: PathBuf, format: PluginFormat) -> Self {
        Self {
            id: Uuid::new_v4(),
            name,
            vendor,
            path,
            format,
            enabled: true,
            wet_mix: 1.0,
            state_b64: None,
            params: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginRackConfig {
    pub enabled: bool,
    pub bridge_to_apo: bool,
    pub search_paths: Vec<PathBuf>,
    pub slots: Vec<PluginSlotConfig>,
}

impl Default for PluginRackConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            bridge_to_apo: true,
            search_paths: default_plugin_search_paths(),
            slots: Vec::new(),
        }
    }
}

pub fn default_plugin_search_paths() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        vec![
            PathBuf::from(r"C:\Program Files\VSTPlugins"),
            PathBuf::from(r"C:\Program Files\VSTPlugins\ReaPlugs"),
            PathBuf::from(r"C:\Program Files\Steinberg\VSTPlugins"),
            PathBuf::from(r"C:\Program Files\Common Files\VST3"),
            PathBuf::from(r"C:\Program Files\Common Files\VST2"),
        ]
    }
    #[cfg(not(windows))]
    {
        vec![
            PathBuf::from("/usr/lib/vst"),
            PathBuf::from("/usr/lib/vst3"),
            PathBuf::from("/usr/local/lib/vst3"),
        ]
    }
}

/// Complete DSP Rack configuration applied to an audio stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RackConfig {
    pub schema_version: u32,
    pub master_bypass: bool,
    pub master_gain_db: f64,
    pub stage_order: Vec<StageKind>,
    pub eq: EqConfig,
    pub convolver: ConvolverConfig,
    pub surround: SurroundConfig,
    pub dynamics: DynamicsConfig,
    pub plugins: PluginRackConfig,
}

impl Default for RackConfig {
    fn default() -> Self {
        Self {
            schema_version: 1,
            master_bypass: false,
            master_gain_db: 0.0,
            stage_order: StageKind::default_order(),
            eq: EqConfig::default(),
            convolver: ConvolverConfig::default(),
            surround: SurroundConfig::default(),
            dynamics: DynamicsConfig::default(),
            plugins: PluginRackConfig::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NamedProfile {
    pub name: String,
    pub rack: RackConfig,
}

/// Windows 11 DWM desktop translucency material for the PrismAPO studio window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BackdropStyle {
    /// Smoked Windows 11 Acrylic frosted glass blur (default).
    #[default]
    Acrylic,
    /// Subtle Windows 11 Mica wallpaper tint.
    Mica,
    /// Richer Windows 11 Mica Alt tabbed backdrop.
    MicaAlt,
    /// Solid dark smoked prism aurora backdrop (no OS transparency).
    Solid,
}

impl BackdropStyle {
    pub const ALL: [BackdropStyle; 4] = [
        Self::Acrylic,
        Self::Mica,
        Self::MicaAlt,
        Self::Solid,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Acrylic => "Acrylic Blur",
            Self::Mica => "Mica Glass",
            Self::MicaAlt => "Mica Alt",
            Self::Solid => "Solid Dark",
        }
    }
}

/// Top-level persisted application configuration written to `C:\ProgramData\PrismAPO\active_config.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppConfig {
    pub active_profile: String,
    pub rack: RackConfig,
    /// Optional per-endpoint profile mapping (Windows MMDevice endpoint ID -> profile name).
    pub device_profiles: BTreeMap<String, String>,
    pub saved_profiles: Vec<NamedProfile>,
    #[serde(default)]
    pub backdrop_style: BackdropStyle,
}

impl Default for AppConfig {
    fn default() -> Self {
        let default_rack = RackConfig::default();
        Self {
            active_profile: "Flat Studio Reference".to_string(),
            rack: default_rack.clone(),
            device_profiles: BTreeMap::new(),
            saved_profiles: built_in_profiles(),
            backdrop_style: BackdropStyle::Acrylic,
        }
    }
}

impl AppConfig {
    pub fn load_or_default(paths: &PrismPaths) -> Self {
        Self::load_from(&paths.active_config_file).unwrap_or_default()
    }

    pub fn load_from(path: &Path) -> Result<Self, ConfigError> {
        let text = fs::read_to_string(path)?;
        let cfg = serde_json::from_str(&text)?;
        Ok(cfg)
    }

    pub fn save(&self, paths: &PrismPaths) -> Result<(), ConfigError> {
        paths.ensure_dirs()?;
        let json = serde_json::to_vec_pretty(self)?;
        PrismPaths::atomic_write(&paths.active_config_file, &json)?;
        Ok(())
    }

    /// Resolve the rack config for a specific Windows endpoint GUID (falls back to global active rack).
    pub fn rack_for_endpoint(&self, endpoint_id: &str) -> &RackConfig {
        if let Some(profile_name) = self.device_profiles.get(endpoint_id) {
            if let Some(profile) = self.saved_profiles.iter().find(|p| &p.name == profile_name) {
                return &profile.rack;
            }
        }
        &self.rack
    }
}

/// Curated factory presets covering headphones, cinema surround, and studio mastering.
pub fn built_in_profiles() -> Vec<NamedProfile> {
    let flat = RackConfig::default();

    let mut harman_hp = RackConfig::default();
    harman_hp.eq.bands = vec![
        EqBand::new(FilterType::LowShelf, 105.0, 4.5, 0.71),
        EqBand::new(FilterType::Peaking, 220.0, -1.5, 1.2),
        EqBand::new(FilterType::Peaking, 1800.0, 1.5, 1.4),
        EqBand::new(FilterType::Peaking, 3200.0, 2.5, 1.8),
        EqBand::new(FilterType::HighShelf, 10000.0, -1.0, 0.71),
    ];
    harman_hp.surround.enabled = true;
    harman_hp.surround.mode = SurroundMode::CrossfeedOnly;
    harman_hp.surround.crossfeed_strength = 0.35;

    let mut cinema_71 = RackConfig::default();
    cinema_71.eq.bands = vec![
        EqBand::new(FilterType::LowShelf, 65.0, 3.5, 0.707),
        EqBand::new(FilterType::Peaking, 280.0, -1.5, 1.1),
        EqBand::new(FilterType::Peaking, 2600.0, 2.0, 1.2),
        EqBand::new(FilterType::HighShelf, 9500.0, 1.5, 0.707),
    ];
    cinema_71.surround.enabled = true;
    cinema_71.surround.mode = SurroundMode::BinauralHrtf;
    cinema_71.surround.room_ambience = 0.30;
    cinema_71.surround.spatial_width = 1.15;
    cinema_71.dynamics.compressor_enabled = true;
    cinema_71.dynamics.comp_threshold_db = -20.0;
    cinema_71.dynamics.comp_ratio = 2.0;

    let mut voice_clarity = RackConfig::default();
    voice_clarity.eq.bands = vec![
        EqBand::new(FilterType::HighPass, 85.0, 0.0, 0.707),
        EqBand::new(FilterType::Peaking, 300.0, -2.5, 1.3),
        EqBand::new(FilterType::Peaking, 2800.0, 3.5, 1.2),
        EqBand::new(FilterType::Peaking, 6500.0, -1.5, 2.5),
    ];
    voice_clarity.dynamics.compressor_enabled = true;
    voice_clarity.dynamics.comp_threshold_db = -22.0;
    voice_clarity.dynamics.comp_ratio = 3.0;
    voice_clarity.dynamics.comp_makeup_db = 3.0;

    vec![
        NamedProfile {
            name: "Flat Studio Reference".to_string(),
            rack: flat,
        },
        NamedProfile {
            name: "Harman Headphone + Crossfeed".to_string(),
            rack: harman_hp,
        },
        NamedProfile {
            name: "7.1 Binaural Cinema / Gaming".to_string(),
            rack: cinema_71,
        },
        NamedProfile {
            name: "Voice & Dialogue Clarity".to_string(),
            rack: voice_clarity,
        },
    ]
}
