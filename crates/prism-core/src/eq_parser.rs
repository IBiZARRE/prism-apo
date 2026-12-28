use std::path::PathBuf;

use crate::config::{ChannelTarget, EqBand, EqConfig, FilterType};

/// Result of parsing an Equalizer APO or AutoEQ configuration text file.
#[derive(Debug, Clone, Default)]
pub struct ParsedApoFile {
    pub preamp_db: Option<f64>,
    pub bands: Vec<EqBand>,
    pub convolution_path: Option<PathBuf>,
    pub graphic_eq_points: Vec<(f64, f64)>,
    pub warnings: Vec<String>,
}

/// Parse Equalizer APO `.txt`, AutoEQ ParametricEQ `.txt`, or AutoEQ GraphicEQ `.txt`.
///
/// Supported directives:
/// - `Preamp: -4.2 dB`
/// - `Filter [N]: ON|OFF PK|LSC|LS|HSC|HS|LP|LPQ|HP|HPQ|BP|NO|AP Fc <Hz> [Hz] [Gain <dB> dB] [Q <val> | BW Oct <val>]`
/// - `GraphicEQ: 25 -1.2; 40 0.5; ...` (auto-converted into smooth peaking bands if no parametric bands exist)
/// - `Convolution: path/to/ir.wav`
/// - `Channel: L` / `R` / `ALL`
pub fn parse_equalizer_apo(input: &str) -> ParsedApoFile {
    let mut parsed = ParsedApoFile::default();
    let mut active_channel = ChannelTarget::All;

    for (line_idx, raw_line) in input.lines().enumerate() {
        let line = raw_line
            .split('#')
            .next()
            .unwrap_or("")
            .trim();
        if line.is_empty() {
            continue;
        }

        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key_trimmed = key.trim();
        let key_upper = key_trimmed.to_ascii_uppercase();
        let val = value.trim();

        if key_upper == "PREAMP" {
            if let Some(db) = parse_leading_number(val) {
                parsed.preamp_db = Some(db.clamp(-30.0, 30.0));
            }
        } else if key_upper == "CHANNEL" {
            active_channel = parse_channel_directive(val);
        } else if key_upper == "CONVOLUTION" {
            if !val.is_empty() {
                parsed.convolution_path = Some(PathBuf::from(val.trim_matches('"')));
            }
        } else if key_upper == "GRAPHICEQ" {
            for pair in val.split(';') {
                let parts: Vec<&str> = pair.split_whitespace().collect();
                if parts.len() >= 2 {
                    if let (Ok(freq), Ok(gain)) = (parts[0].parse::<f64>(), parts[1].parse::<f64>()) {
                        if freq >= 10.0 && freq <= 24_000.0 {
                            parsed.graphic_eq_points.push((freq, gain.clamp(-30.0, 30.0)));
                        }
                    }
                }
            }
        } else if key_upper.starts_with("FILTER") {
            match parse_filter_line(val, active_channel) {
                Some(band) => parsed.bands.push(band),
                None => parsed.warnings.push(format!(
                    "Line {}: skipped unsupported filter syntax `{}`",
                    line_idx + 1,
                    line
                )),
            }
        }
    }

    // If a GraphicEQ line was supplied without explicit parametric filters, synthesize
    // ISO-spaced peaking bands so users can import AutoEQ GraphicEQ files directly.
    if parsed.bands.is_empty() && !parsed.graphic_eq_points.is_empty() {
        let pts = &parsed.graphic_eq_points;
        // Downsample very dense 127-band AutoEQ curves to max 31 well-spaced bands if needed.
        let step = (pts.len() / 31).max(1);
        for chunk in pts.chunks(step) {
            let (freq, gain) = chunk[chunk.len() / 2];
            if gain.abs() > 0.05 {
                let q = if pts.len() > 20 { 4.3 } else { 1.41 };
                parsed.bands.push(EqBand::new(FilterType::Peaking, freq, gain, q));
            }
        }
    }

    parsed
}

fn parse_leading_number(s: &str) -> Option<f64> {
    s.split_whitespace().next()?.replace(',', ".").parse::<f64>().ok()
}

fn parse_channel_directive(val: &str) -> ChannelTarget {
    let tokens: Vec<String> = val
        .split_whitespace()
        .map(|t| t.to_ascii_uppercase())
        .collect();
    if tokens.is_empty() || tokens.iter().any(|t| t == "ALL") {
        return ChannelTarget::All;
    }
    if tokens.len() == 1 {
        match tokens[0].as_str() {
            "L" | "FL" | "1" => return ChannelTarget::LeftOnly,
            "R" | "FR" | "2" => return ChannelTarget::RightOnly,
            "C" | "FC" | "3" => return ChannelTarget::CenterOnly,
            "LFE" | "SUB" | "4" => return ChannelTarget::LfeOnly,
            _ => {}
        }
    }
    let mut mask: u8 = 0;
    for t in &tokens {
        match t.as_str() {
            "L" | "FL" | "1" => mask |= 1 << 0,
            "R" | "FR" | "2" => mask |= 1 << 1,
            "C" | "FC" | "3" => mask |= 1 << 2,
            "LFE" | "SUB" | "4" => mask |= 1 << 3,
            "RL" | "BL" | "5" => mask |= 1 << 4,
            "RR" | "BR" | "6" => mask |= 1 << 5,
            "SL" | "7" => mask |= 1 << 6,
            "SR" | "8" => mask |= 1 << 7,
            _ => {}
        }
    }
    if mask == 0 || mask == 0xFF {
        ChannelTarget::All
    } else {
        ChannelTarget::CustomMask(mask)
    }
}

fn parse_filter_line(val: &str, channel_target: ChannelTarget) -> Option<EqBand> {
    let tokens: Vec<&str> = val.split_whitespace().collect();
    if tokens.len() < 4 {
        return None;
    }

    let mut idx = 0;
    let enabled = match tokens[idx].to_ascii_uppercase().as_str() {
        "ON" => {
            idx += 1;
            true
        }
        "OFF" => {
            idx += 1;
            false
        }
        _ => true,
    };

    if idx >= tokens.len() {
        return None;
    }

    let filter_type = match tokens[idx].to_ascii_uppercase().as_str() {
        "PK" | "PEQ" | "PEAKING" => FilterType::Peaking,
        "LS" | "LSC" | "LOWSHELF" => FilterType::LowShelf,
        "HS" | "HSC" | "HIGHSHELF" => FilterType::HighShelf,
        "LP" | "LPQ" | "LOWPASS" => FilterType::LowPass,
        "HP" | "HPQ" | "HIGHPASS" => FilterType::HighPass,
        "BP" | "BANDPASS" => FilterType::BandPass,
        "NO" | "NOTCH" => FilterType::Notch,
        "AP" | "ALLPASS" => FilterType::AllPass,
        "NONE" => return None,
        _ => return None,
    };
    idx += 1;

    let mut freq_hz: Option<f64> = None;
    let mut gain_db: f64 = 0.0;
    let mut q: f64 = match filter_type {
        FilterType::LowShelf | FilterType::HighShelf | FilterType::LowPass | FilterType::HighPass => {
            0.7071
        }
        _ => 1.41,
    };

    while idx < tokens.len() {
        match tokens[idx].to_ascii_uppercase().as_str() {
            "FC" => {
                if let Some(next) = tokens.get(idx + 1) {
                    freq_hz = next.replace(',', ".").parse::<f64>().ok();
                    idx += 2;
                    continue;
                }
            }
            "GAIN" => {
                if let Some(next) = tokens.get(idx + 1) {
                    if let Ok(g) = next.replace(',', ".").parse::<f64>() {
                        gain_db = g;
                    }
                    idx += 2;
                    continue;
                }
            }
            "Q" => {
                if let Some(next) = tokens.get(idx + 1) {
                    if let Ok(qv) = next.replace(',', ".").parse::<f64>() {
                        q = qv;
                    }
                    idx += 2;
                    continue;
                }
            }
            "BW" => {
                // `BW Oct <octaves>` -> Q = sqrt(2^N) / (2^N - 1)
                let num_idx = if tokens
                    .get(idx + 1)
                    .is_some_and(|t| t.eq_ignore_ascii_case("OCT"))
                {
                    idx + 2
                } else {
                    idx + 1
                };
                if let Some(next) = tokens.get(num_idx) {
                    if let Ok(bw) = next.replace(',', ".").parse::<f64>() {
                        let two_bw = 2.0_f64.powf(bw.max(0.05));
                        q = two_bw.sqrt() / (two_bw - 1.0);
                    }
                    idx = num_idx + 1;
                    continue;
                }
            }
            _ => {}
        }
        idx += 1;
    }

    let freq = freq_hz?;
    let mut band = EqBand::new(filter_type, freq, gain_db, q);
    band.enabled = enabled;
    band.channel_target = channel_target;
    Some(band)
}

/// Export a PrismAPO `EqConfig` back to clean Equalizer APO `.txt` syntax.
pub fn export_equalizer_apo(eq: &EqConfig) -> String {
    let mut out = String::new();
    out.push_str("# Exported by PrismAPO\n");
    out.push_str(&format!("Preamp: {:.2} dB\n", eq.preamp_db));

    for (i, band) in eq.bands.iter().enumerate() {
        let state = if band.enabled { "ON" } else { "OFF" };
        let ftype = match band.filter_type {
            FilterType::Peaking => "PK",
            FilterType::LowShelf => "LSC",
            FilterType::HighShelf => "HSC",
            FilterType::LowPass => "LPQ",
            FilterType::HighPass => "HPQ",
            FilterType::BandPass => "BP",
            FilterType::Notch => "NO",
            FilterType::AllPass => "AP",
        };
        if band.filter_type.uses_gain() {
            out.push_str(&format!(
                "Filter {}: {} {} Fc {:.1} Hz Gain {:.2} dB Q {:.3}\n",
                i + 1,
                state,
                ftype,
                band.freq_hz,
                band.gain_db,
                band.q
            ));
        } else {
            out.push_str(&format!(
                "Filter {}: {} {} Fc {:.1} Hz Q {:.3}\n",
                i + 1,
                state,
                ftype,
                band.freq_hz,
                band.q
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_autoeq_parametric_file() {
        let sample = r#"
Preamp: -6.4 dB
Filter 1: ON LSC Fc 105 Hz Gain 5.5 dB Q 0.70
Filter 2: ON PK Fc 214 Hz Gain -2.3 dB Q 1.41
Filter 3: OFF HSC Fc 10000 Hz Gain -1.8 dB Q 0.71
Filter 4: ON HPQ Fc 20 Hz Q 0.707
"#;
        let parsed = parse_equalizer_apo(sample);
        assert_eq!(parsed.preamp_db, Some(-6.4));
        assert_eq!(parsed.bands.len(), 4);
        assert_eq!(parsed.bands[0].filter_type, FilterType::LowShelf);
        assert!((parsed.bands[0].freq_hz - 105.0).abs() < 1e-6);
        assert!((parsed.bands[0].gain_db - 5.5).abs() < 1e-6);
        assert!(!parsed.bands[2].enabled);
        assert_eq!(parsed.bands[3].filter_type, FilterType::HighPass);
    }

    #[test]
    fn round_trips_export_and_parse() {
        let mut cfg = EqConfig::default();
        cfg.preamp_db = -3.25;
        cfg.bands[1].gain_db = 4.5;
        let text = export_equalizer_apo(&cfg);
        let parsed = parse_equalizer_apo(&text);
        assert!((parsed.preamp_db.unwrap() - (-3.25)).abs() < 0.01);
        assert_eq!(parsed.bands.len(), cfg.bands.len());
        assert!((parsed.bands[1].gain_db - 4.5).abs() < 0.01);
    }
}
