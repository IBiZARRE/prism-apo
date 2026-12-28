//! Stable COM CLSIDs, APO interface IIDs, and Windows MMDevice `FxProperties`
//! registry property key names used by PrismAPO.

/// Primary COM CLSID for `PrismApo` (`prism_apo.dll`).
pub const PRISM_APO_CLSID_STR: &str = "{8B4E2D1A-9C3F-4B7E-A1D5-6F8C9E2B4A10}";

/// System Effect ID reported via `IAudioSystemEffects2::GetEffectsList`.
pub const PRISM_APO_EFFECT_ID_STR: &str = "{8B4E2D1A-9C3F-4B7E-A1D5-6F8C9E2B4A11}";

#[cfg(windows)]
pub const PRISM_APO_CLSID: windows_core::GUID =
    windows_core::GUID::from_u128(0x8B4E2D1A_9C3F_4B7E_A1D5_6F8C9E2B4A10);

#[cfg(windows)]
pub const PRISM_APO_EFFECT_ID: windows_core::GUID =
    windows_core::GUID::from_u128(0x8B4E2D1A_9C3F_4B7E_A1D5_6F8C9E2B4A11);

/// Standard Windows APO interface IIDs registered under
/// `HKLM\SOFTWARE\Classes\AudioEngine\AudioProcessingObjects\{CLSID}`.
pub const APO_INTERFACE_IIDS: [&str; 5] = [
    "{FD7F2B29-24D0-4B5C-B177-592C39F9CA10}", // IAudioProcessingObject
    "{0E5ED805-ABA6-49C3-8F9A-2B8C889C4FA8}", // IAudioProcessingObjectConfiguration
    "{9E1D6A6D-DDBC-4E95-A4C7-AD64BA37846C}", // IAudioProcessingObjectRT
    "{5FA00F27-ADD6-499A-8A9D-6B98521FA75B}", // IAudioSystemEffects
    "{BAFE99D2-7436-44CE-9E0E-4D89AFBFFF56}", // IAudioSystemEffects2
];

/// Windows Audio Signal Processing Modes supported by PrismAPO.
pub const SUPPORTED_PROCESSING_MODES: [&str; 6] = [
    "{C18E2F7E-933D-4965-B7D1-1EEF228D2AF3}", // AUDIO_SIGNALPROCESSINGMODE_DEFAULT
    "{4780004E-7133-41D8-8C74-660DADD2C0EE}", // AUDIO_SIGNALPROCESSINGMODE_MEDIA
    "{B26FEB0D-EC94-477C-9494-D1AB8E753F6E}", // AUDIO_SIGNALPROCESSINGMODE_MOVIE
    "{98951333-B9CD-48B1-A0A3-FF40682D73F7}", // AUDIO_SIGNALPROCESSINGMODE_COMMUNICATIONS
    "{FC1CFC9B-B9D6-4CFA-B5E0-4BB2166878B2}", // AUDIO_SIGNALPROCESSINGMODE_SPEECH
    "{9CF2A70B-F377-403B-BD6B-360863E0355C}", // AUDIO_SIGNALPROCESSINGMODE_NOTIFICATION
];

// `FxProperties` registry value names (`{fmtid},pid`).
pub const REG_PKEY_FX_PREMIX: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},1";
pub const REG_PKEY_FX_POSTMIX: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},2";
pub const REG_PKEY_FX_FRIENDLY_NAME: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},4";
pub const REG_PKEY_FX_STREAM_EFFECT: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},5";
pub const REG_PKEY_FX_MODE_EFFECT: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},6";
pub const REG_PKEY_FX_ENDPOINT_EFFECT: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},7";

pub const REG_PKEY_COMPOSITE_FX_STREAM: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},13";
pub const REG_PKEY_COMPOSITE_FX_MODE: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},14";
pub const REG_PKEY_COMPOSITE_FX_ENDPOINT: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},15";

pub const REG_PKEY_SFX_MODES: &str = "{d3993a3f-99c2-4402-b5ec-a92a0367664b},5";
pub const REG_PKEY_MFX_MODES: &str = "{d3993a3f-99c2-4402-b5ec-a92a0367664b},6";
pub const REG_PKEY_EFX_MODES: &str = "{d3993a3f-99c2-4402-b5ec-a92a0367664b},7";

pub const REG_PKEY_DISABLE_SYSFX: &str = "{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},5";
pub const REG_PRISM_MARKER: &str = "PrismAPO_InstallMode";

pub const MMDEVICES_RENDER_REG_PATH: &str =
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Render";
