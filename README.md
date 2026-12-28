# PrismAPO

**Standalone Rust Windows Audio Processing Object (APO) & High-Fidelity DSP Studio**

PrismAPO is an open-source, modern Rust replacement for Equalizer APO—combining a native 64-bit Windows Audio Processing Object (`prism_apo.dll`) with an easy-launch desktop studio application (`prism-apo.exe`).

## Key Features

- **Native System-Wide Windows APO (`prism_apo.dll`):** Processes all shared-mode Windows audio directly inside `audiodg.exe` with ultra-low latency and zero virtual audio cables.
- **Windows 11 Acrylic / Mica Mastering Console UI (`prism-apo.exe`):** Borderless custom Windows 11 window with live OS-level DWM **Acrylic Blur / Mica / Mica Alt / Solid** backdrop switching, machined glowing rotary dials, segmented peak-hold LED meter bridge, and spectral 64-band RTA analyzer.
- **64-Bit Internal Precision DSP Core (`prism-dsp`):**
  - **Parametric EQ:** Unlimited bands (Peaking, Low/High Shelf, Low/High Pass, Band Pass, Notch, All Pass), per-channel targeting (up to 7.1), interactive draggable frequency response curve, automatic negative headroom protection, and **AutoEQ / Equalizer APO `.txt`** import & export.
  - **Partitioned FFT Convolver:** Low-latency overlap-save convolution for room correction (REW `.wav`), headphone profiles, True Stereo 4-channel IRs, and **14-channel HeSuVi 7.1 HRIRs** with automatic sample-rate resampling.
  - **5.1 / 7.1 Surround & Spatial Engine:**
    - Built-in **7.1 -> Binaural HRTF** headphone virtualizer (Woodworth-Schlosberg ITD, far-ear head-shadowing ILD, front/back pinna shading, early reflections) + optional external 14-channel HeSuVi `.wav` HRIRs.
    - **Stereo -> 5.1 / 7.1** spatial upmixer with dialogue extraction and phase-decorrelated surrounds.
    - **Speaker Room Calibration:** Per-channel gain trim, polarity invert, acoustic distance time-alignment delays, and Linkwitz-Riley 4th-order (LR4) LFE bass management.
    - **Natural Headphone Crossfeed (BS2B).**
  - **Mastering Dynamics:** Multichannel-linked soft-knee compressor, optional analog-style soft clipper, and a **4x oversampled True-Peak Lookahead Brickwall Limiter**.
  - **Live RTA & Metering:** Real-time 64-band logarithmic FFT spectrum analyzer and per-channel input/output/gain-reduction meters streamed lock-free from `audiodg.exe`.
- **Direct VST2 (ReaPlugs) & VST3 Plugin Hosting (`prism-plugins`):**
  - Import 64-bit `.dll` (including **Cockos ReaPlugs**: ReaEQ, ReaComp, ReaFir, ReaJS) and `.vst3` plugins directly inside the app or scan standard Windows plugin folders.
  - Open plugins' real native Windows UI windows directly from the rack and save/restore plugin presets.
  - **Crash-Isolated Shared-Memory Bridge:** Plugins run in your user session (so they can read user presets/licenses and open native GUIs, and a buggy plugin cleanly bypasses instead of crashing `audiodg.exe`).
- **One-Click Safe Windows Setup & Rollback:**
  - Automatically stages `prism_apo.dll`, active config, and imported `.wav` IRs into `C:\ProgramData\PrismAPO` so `NT AUTHORITY\LOCAL SERVICE` (`audiodg.exe`) always has read access—even if you launch the portable `.exe` from `Downloads`.
  - Backs up each endpoint's original `FxProperties` registry keys to JSON before making changes, with one-click **Install / Repair / Uninstall** and `Audiosrv` restart.

## Quick Start (Windows 10 / 11 x64)

1. Download the latest `PrismAPO-windows-x64.zip` from the [GitHub Releases](https://github.com/IBiZARRE/prism-apo/releases) or [Actions](https://github.com/IBiZARRE/prism-apo/actions) artifacts.
2. Extract `prism-apo.exe` and `prism_apo.dll` to any folder and double-click **`prism-apo.exe`**.
3. Open the **Windows Devices** tab, select your speakers or headphones, and click **Install & Enable PrismAPO** (accept the one-time UAC prompt).
4. Tweak EQ, import AutoEQ `.txt` or HeSuVi `.wav` files, configure 7.1 Surround, or drop in ReaPlugs VST2/VST3 plugins in the **VST2 / VST3 Rack** tab—changes apply live!

## Safety & Reversibility

- Before touching any Windows audio endpoint, PrismAPO saves a complete backup of its original `FxProperties` registry entries under `C:\ProgramData\PrismAPO\backups\`.
- Clicking **Uninstall & Restore OEM** restores every original OEM APO value and restarts the Windows Audio service cleanly.
- If a Windows or audio driver update resets endpoint registry entries, click **Repair PrismAPO** in the **Windows Devices** tab.

## Workspace Crates

| Crate | Purpose |
|---|---|
| `prism-core` | Config schema, factory presets, Equalizer APO & AutoEQ parser/exporter, WAV/HRIR loader & resampler, Windows Shared Memory IPC |
| `prism-dsp` | Pure 64-bit floating-point real-time DSP engine (Parametric EQ, Partitioned FFT Convolver, 5.1/7.1 Surround/HRTF, Compressor, 4x True-Peak Limiter, RTA Analyzer) |
| `prism-plugins` | 64-bit VST2 (ReaPlugs) & VST3 plugin scanner, host, native HWND editor launcher, and crash-isolated shared-memory bridge |
| `prism-apo` | Native Windows COM APO DLL (`prism_apo.dll`) implementing `IAudioProcessingObject*` / `IAudioSystemEffects*` + MMDevice endpoint installer/uninstaller |
| `prism-app` | Single-executable `egui`/`eframe` studio GUI (`prism-apo.exe`) with built-in UAC elevation helper and live audio auditioning |

## Building From Source

```bash
# Run DSP, parser, WAV, and IPC tests on Linux/macOS/Windows:
cargo test --workspace

# Build Windows x64 release binaries (.exe + .dll) on Windows:
cargo build --release --workspace
```

Outputs:
- `target/release/prism-apo.exe`
- `target/release/prism_apo.dll`

## License

MIT — see [LICENSE](LICENSE).
