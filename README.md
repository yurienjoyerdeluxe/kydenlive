# kydenlive-rs (Alpha v0.1.0)

An unofficial, experimental Rust desktop video editor inspired by **Kdenlive**, built with `eframe`/`egui` and backed by `FFmpeg`.
<img width="2172" height="724" alt="4d73fa93-9aa3-490c-bbe7-1cac76cdddd0" src="https://github.com/user-attachments/assets/8b3bad57-29b1-46d2-b242-e18b2639cd41" />

> **Status:** Early Alpha (`v0.1.0-alpha`). Expect rough edges, ongoing performance tuning, and breaking changes while core workflows stabilize.

## Features

- **Multitrack Timeline**
  - Video and audio tracks with add/remove (`✕`, undoable), lock, mute, and hide controls
  - Linked video + audio clip insertion, grouping/ungrouping (`Ctrl+G`), and mirrored cross-track dragging
  - **Select**, **Razor** (click to split at cursor), and **Spacer** (drag forward/backward from any point) tools
  - Edge trimming with expanded handles, live preview, and edge-to-edge snapping
  - Copy/Cut/Paste (`Ctrl+C` / `Ctrl+X` / `Ctrl+V`) onto the selected target track at the playhead, preserving groups
  - Drag-and-drop directly from File Explorer or the browser into either the Project Bin or Timeline
  - `Ctrl + Scroll Wheel` timeline zoom (plus optional slider)
- **Dual Monitors & Proxies**
  - Clip Monitor and Project Monitor with selectable preview qualities (`144p`–`4K` and `1:1`)
  - Fast intra-frame video proxies and low-res image proxies (`-g 1` for quick seeking)
  - Optional FFmpeg hardware acceleration toggle (**View → Hardware Acceleration**)
- **Audio Engine**
  - Low-latency in-memory PCM playback via `rodio` (zero-copy playback slices)
  - Per-track mixer gain, mute, solo, and live level meters
- **Effects, Transitions & Color**
  - 75+ video and audio effects organized by category with keyframe support and interpolation modes
  - Draggable and resizable track transitions and blend/alpha compositions
  - Color grading (Lift, Gamma, Gain, Brightness, Contrast, Saturation) with live **RGB Histogram**, connected **Luma Waveform**, and **BT.709 Vectorscope**
  - Extended slider ranges (~10×) and unclamped numeric input for creative/extreme adjustments
- **Titles & Subtitles**
  - Live **Title Preview Window** using installed system fonts (`fontdue`) with text/background color, alpha, drag-to-position, and searchable font dropdown
  - SRT subtitle import/export and speech-to-text `[Experimental]` (requires Whisper on `PATH`)
- **Export**
  - H.264 MP4, H.265/HEVC MP4, VP9 WebM, and ProRes MOV presets
  - Configurable resolution, FPS (`24`–`60`), audio bitrate, and CPU thread cap (detected from your system)

## Requirements

- **Windows 10/11** (64-bit)
- **FFmpeg** installed and available on your system `PATH` (required for decoding, proxies, audio PCM extraction, and export)
- *(Optional)* **Whisper** (`openai-whisper` or `whisper-cli`) on `PATH` for experimental Speech-to-Text subtitles
- *(Building from source only)* **Rust** (`cargo`) toolchain

## Download & Run (Pre-built Alpha)

1. Grab the latest `.zip` from the **Releases** page.
2. Extract it to a folder of your choice.
3. Make sure `ffmpeg` is on your `PATH`, then run `kdenlive-rs.exe`.

## Building from Source (Windows PowerShell)

Inspired by Kdenlive and its documentation. This is an independent project and is not affiliated with KDE or the Kdenlive team.
