use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::id::{EffectId, TrackId, TransitionId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EffectCategory {
    Color,
    BlurSharpen,
    Transform,
    AlphaKeying,
    Stylize,
    GrainNoise,
    Motion,
    Generate,
    AudioEq,
    AudioDynamics,
    AudioModulation,
    AudioChannels,
}

impl EffectCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::Color => "Color & Image",
            Self::BlurSharpen => "Blur & Sharpen",
            Self::Transform => "Transform & Distort",
            Self::AlphaKeying => "Alpha & Keying",
            Self::Stylize => "Stylize",
            Self::GrainNoise => "Grain & Noise",
            Self::Motion => "Motion",
            Self::Generate => "Generate",
            Self::AudioEq => "Audio EQ & Filters",
            Self::AudioDynamics => "Audio Volume & Dynamics",
            Self::AudioModulation => "Audio Modulation",
            Self::AudioChannels => "Audio Stereo & Channels",
        }
    }
    pub fn is_audio(self) -> bool {
        matches!(self, Self::AudioEq | Self::AudioDynamics | Self::AudioModulation | Self::AudioChannels)
    }
    pub fn all() -> [Self; 12] {
        [
            Self::Color,
            Self::BlurSharpen,
            Self::Transform,
            Self::AlphaKeying,
            Self::Stylize,
            Self::GrainNoise,
            Self::Motion,
            Self::Generate,
            Self::AudioDynamics,
            Self::AudioEq,
            Self::AudioModulation,
            Self::AudioChannels,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InterpType { Linear, Discrete, Smooth, CubicIn, CubicOut }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Keyframe {
    pub frame: i64,
    pub value: f64,
    pub interp: InterpType,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct KeyframeTrack {
    pub keyframes: Vec<Keyframe>,
}

impl KeyframeTrack {
    pub fn insert(&mut self, frame: i64, value: f64, interp: InterpType) {
        if let Some(existing) = self.keyframes.iter_mut().find(|k| k.frame == frame) {
            existing.value = value;
            existing.interp = interp;
        } else {
            self.keyframes.push(Keyframe { frame, value, interp });
            self.keyframes.sort_by_key(|k| k.frame);
        }
    }
    pub fn evaluate(&self, frame: i64, fallback: f64) -> f64 {
        if self.keyframes.is_empty() { return fallback; }
        if frame <= self.keyframes[0].frame { return self.keyframes[0].value; }
        if let Some(last) = self.keyframes.last() {
            if frame >= last.frame { return last.value; }
        }
        for pair in self.keyframes.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            if frame >= a.frame && frame <= b.frame {
                let t = (frame - a.frame) as f64 / (b.frame - a.frame).max(1) as f64;
                return match a.interp {
                    InterpType::Discrete => a.value,
                    InterpType::Linear => a.value + (b.value - a.value) * t,
                    InterpType::Smooth => { let s = t * t * (3.0 - 2.0 * t); a.value + (b.value - a.value) * s }
                    InterpType::CubicIn => a.value + (b.value - a.value) * t * t * t,
                    InterpType::CubicOut => { let u = 1.0 - t; a.value + (b.value - a.value) * (1.0 - u * u * u) }
                };
            }
        }
        fallback
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParamSpec {
    pub id: String,
    pub label: String,
    pub default: f64,
    pub min: f64,
    pub max: f64,
    pub keyframable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EffectDescriptor {
    pub id: String,
    pub name: String,
    pub category: EffectCategory,
    pub params: Vec<ParamSpec>,
    pub avfilter_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EffectInstance {
    pub id: EffectId,
    pub descriptor_id: String,
    pub enabled: bool,
    pub params: BTreeMap<String, f64>,
    pub keyframes: BTreeMap<String, KeyframeTrack>,
}

impl EffectInstance {
    pub fn param_at(&self, param_id: &str, local_frame: i64, default: f64) -> f64 {
        let base = self.params.get(param_id).copied().unwrap_or(default);
        if let Some(track) = self.keyframes.get(param_id) {
            track.evaluate(local_frame, base)
        } else {
            base
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EffectStack {
    pub enabled: bool,
    pub items: Vec<EffectInstance>,
}

impl EffectStack {
    pub fn new() -> Self { Self { enabled: true, items: Vec::new() } }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ColorGrade {
    pub lift: f32,
    pub gamma: f32,
    pub gain: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
}

impl Default for ColorGrade {
    fn default() -> Self {
        Self { lift: 0.0, gamma: 1.0, gain: 1.0, brightness: 0.0, contrast: 1.0, saturation: 1.0 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransitionKind {
    // Classic Transitions
    Dissolve,
    Luma,
    Mix,
    AutoDuck,
    // Blend Mode Compositions (Kdenlive Blend Modes)
    Addition,
    AdditionAlpha,
    Burn,
    ColorOnly,
    Darken,
    Difference,
    Divide,
    Dodge,
    GrainExtract,
    GrainMerge,
    Hardlight,
    Hue,
    Lighten,
    Multiply,
    Overlay,
    Saturation,
    Screen,
    Softlight,
    Subtract,
    // Alpha Operation Compositions (Kdenlive Alpha Operations)
    AlphaAtop,
    AlphaIn,
    AlphaOut,
    AlphaOver,
    AlphaXor,
}

impl TransitionKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Dissolve => "Dissolve",
            Self::Luma => "Luma Wipe",
            Self::Mix => "Audio Mix",
            Self::AutoDuck => "Auto Duck",
            Self::Addition => "Addition",
            Self::AdditionAlpha => "Addition Alpha",
            Self::Burn => "Burn",
            Self::ColorOnly => "Color Only",
            Self::Darken => "Darken",
            Self::Difference => "Difference",
            Self::Divide => "Divide",
            Self::Dodge => "Dodge",
            Self::GrainExtract => "Grain Extract",
            Self::GrainMerge => "Grain Merge",
            Self::Hardlight => "Hardlight",
            Self::Hue => "Hue",
            Self::Lighten => "Lighten",
            Self::Multiply => "Multiply",
            Self::Overlay => "Overlay",
            Self::Saturation => "Saturation",
            Self::Screen => "Screen",
            Self::Softlight => "Softlight",
            Self::Subtract => "Subtract",
            Self::AlphaAtop => "Alpha ATOP",
            Self::AlphaIn => "Alpha IN",
            Self::AlphaOut => "Alpha OUT",
            Self::AlphaOver => "Alpha OVER",
            Self::AlphaXor => "Alpha XOR",
        }
    }
    pub fn transitions() -> [Self; 4] {
        [Self::Dissolve, Self::Luma, Self::Mix, Self::AutoDuck]
    }
    pub fn blend_modes() -> [Self; 19] {
        [
            Self::Addition, Self::AdditionAlpha, Self::Burn, Self::ColorOnly,
            Self::Darken, Self::Difference, Self::Divide, Self::Dodge,
            Self::GrainExtract, Self::GrainMerge, Self::Hardlight, Self::Hue,
            Self::Lighten, Self::Multiply, Self::Overlay, Self::Saturation,
            Self::Screen, Self::Softlight, Self::Subtract,
        ]
    }
    pub fn alpha_ops() -> [Self; 5] {
        [Self::AlphaAtop, Self::AlphaIn, Self::AlphaOut, Self::AlphaOver, Self::AlphaXor]
    }
    pub fn all() -> [Self; 28] {
        [
            Self::Dissolve, Self::Luma, Self::Mix, Self::AutoDuck,
            Self::Addition, Self::AdditionAlpha, Self::Burn, Self::ColorOnly,
            Self::Darken, Self::Difference, Self::Divide, Self::Dodge,
            Self::GrainExtract, Self::GrainMerge, Self::Hardlight, Self::Hue,
            Self::Lighten, Self::Multiply, Self::Overlay, Self::Saturation,
            Self::Screen, Self::Softlight, Self::Subtract,
            Self::AlphaAtop, Self::AlphaIn, Self::AlphaOut, Self::AlphaOver, Self::AlphaXor,
        ]
    }
    pub fn is_audio(self) -> bool {
        matches!(self, Self::Mix | Self::AutoDuck)
    }
    pub fn is_composition(self) -> bool {
        !matches!(self, Self::Dissolve | Self::Luma | Self::Mix | Self::AutoDuck)
    }
    pub fn is_alpha_op(self) -> bool {
        matches!(self, Self::AlphaAtop | Self::AlphaIn | Self::AlphaOut | Self::AlphaOver | Self::AlphaXor)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Transition {
    pub id: TransitionId,
    pub kind: TransitionKind,
    pub track_id: TrackId,
    pub position: i64,
    pub duration: i64,
    pub is_same_track_mix: bool,
}

impl Transition {
    pub fn end_position(&self) -> i64 { self.position + self.duration.max(1) }
}

fn p(id: &str, label: &str, default: f64, min: f64, max: f64) -> ParamSpec {
    ParamSpec { id: id.into(), label: label.into(), default, min, max, keyframable: true }
}

fn e(id: &str, name: &str, cat: EffectCategory, avf: Option<&str>, params: Vec<ParamSpec>) -> EffectDescriptor {
    EffectDescriptor { id: id.into(), name: name.into(), category: cat, params, avfilter_name: avf.map(|s| s.into()) }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EffectRegistry {
    descriptors: BTreeMap<String, EffectDescriptor>,
}

impl EffectRegistry {
    pub fn with_builtins() -> Self {
        let mut reg = Self::default();
        let list = vec![
            // --- Video: Color & Image Correction ---
            e("brightness", "Brightness", EffectCategory::Color, Some("eq=brightness"), vec![p("amount", "Amount", 0.0, -1.0, 1.0)]),
            e("contrast", "Contrast", EffectCategory::Color, Some("eq=contrast"), vec![p("amount", "Amount", 1.0, 0.1, 3.0)]),
            e("saturation", "Saturation", EffectCategory::Color, Some("eq=saturation"), vec![p("amount", "Amount", 1.0, 0.0, 3.0)]),
            e("gamma", "Gamma", EffectCategory::Color, Some("eq=gamma"), vec![p("amount", "Gamma", 1.0, 0.2, 3.0)]),
            e("exposure", "Exposure", EffectCategory::Color, Some("exposure"), vec![p("amount", "EV", 0.0, -3.0, 3.0)]),
            e("greyscale", "Greyscale / Bw0r", EffectCategory::Color, Some("hue=s=0"), vec![p("mix", "Mix", 1.0, 0.0, 1.0)]),
            e("invert", "Invert / Negate", EffectCategory::Color, Some("negate"), vec![p("mix", "Mix", 1.0, 0.0, 1.0)]),
            e("sepia", "Sepia", EffectCategory::Color, None, vec![p("amount", "Amount", 0.85, 0.0, 1.0)]),
            e("color_temperature", "Color Temperature", EffectCategory::Color, Some("colortemperature"), vec![p("warmth", "Warmth", 0.0, -1.0, 1.0)]),
            e("lift_gamma_gain", "Lift/Gamma/Gain", EffectCategory::Color, None, vec![p("lift", "Lift", 0.0, -0.5, 0.5), p("gamma", "Gamma", 1.0, 0.2, 2.5), p("gain", "Gain", 1.0, 0.2, 2.5)]),
            e("color_balance", "Color Balance", EffectCategory::Color, Some("colorbalance"), vec![p("r", "Red", 0.0, -0.5, 0.5), p("g", "Green", 0.0, -0.5, 0.5), p("b", "Blue", 0.0, -0.5, 0.5)]),
            e("color_levels", "Color Levels", EffectCategory::Color, Some("colorlevels"), vec![p("black", "Black", 0.0, 0.0, 0.5), p("white", "White", 1.0, 0.5, 1.0)]),
            e("tint0r", "Tint0r", EffectCategory::Color, None, vec![p("r", "R", 0.9, 0.0, 1.0), p("g", "G", 0.6, 0.0, 1.0), p("b", "B", 0.2, 0.0, 1.0), p("amount", "Amount", 0.4, 0.0, 1.0)]),
            e("vibrance", "Vibrance", EffectCategory::Color, Some("vibrance"), vec![p("intensity", "Intensity", 0.5, -2.0, 2.0)]),
            e("hue_shift", "Hue Shift", EffectCategory::Color, Some("hue"), vec![p("degrees", "Degrees", 0.0, -180.0, 180.0)]),
            e("technicolor", "Technicolor", EffectCategory::Color, None, vec![p("amount", "Amount", 0.7, 0.0, 1.0)]),
            e("equaliz0r", "Histogram Equalizer", EffectCategory::Color, Some("histeq"), vec![p("strength", "Strength", 0.2, 0.0, 1.0)]),
            e("normaliz0r", "Normalize RGB Video", EffectCategory::Color, Some("normalize"), vec![p("strength", "Strength", 0.5, 0.0, 1.0)]),
            e("white_balance", "White Balance (LMS)", EffectCategory::Color, None, vec![p("temp", "Temp", 0.0, -1.0, 1.0)]),
            e("chroma_hold", "Chroma Hold", EffectCategory::Color, Some("chromahold"), vec![p("similarity", "Similarity", 0.2, 0.01, 1.0)]),

            // --- Video: Transform, Distort & Perspective ---
            e("transform", "Transform", EffectCategory::Transform, None, vec![
                p("pos_x", "Pos X", 0.0, -1.0, 1.0),
                p("pos_y", "Pos Y", 0.0, -1.0, 1.0),
                p("scale", "Scale", 1.0, 0.1, 3.0),
                p("rotation", "Rotation (deg)", 0.0, -180.0, 180.0),
                p("opacity", "Opacity", 1.0, 0.0, 1.0),
            ]),
            e("hflip", "Flip Horizontally", EffectCategory::Transform, Some("hflip"), vec![p("on", "Enabled", 1.0, 0.0, 1.0)]),
            e("vflip", "Flip Vertically", EffectCategory::Transform, Some("vflip"), vec![p("on", "Enabled", 1.0, 0.0, 1.0)]),
            e("mirror", "Mirror", EffectCategory::Transform, None, vec![p("mode", "Mode", 0.0, 0.0, 3.0)]),
            e("crop_scale_tilt", "Crop, Scale & Tilt", EffectCategory::Transform, None, vec![p("crop_x", "Crop X", 0.0, 0.0, 0.45), p("crop_y", "Crop Y", 0.0, 0.0, 0.45)]),
            e("letterbox", "Letter-boxing", EffectCategory::Transform, None, vec![p("ratio", "Bar Size", 0.12, 0.0, 0.35)]),
            e("lens_correction", "Lens Correction", EffectCategory::Transform, Some("lenscorrection"), vec![p("k1", "Curvature", 0.0, -1.0, 1.0)]),
            e("defish", "Defish", EffectCategory::Transform, None, vec![p("amount", "Amount", 0.0, -1.0, 1.0)]),
            e("perspective_3d", "3D Perspective", EffectCategory::Transform, None, vec![p("tilt_x", "Tilt X", 0.0, -1.0, 1.0), p("tilt_y", "Tilt Y", 0.0, -1.0, 1.0)]),
            e("wave", "Wave", EffectCategory::Transform, None, vec![p("amp", "Amplitude", 8.0, 0.0, 40.0), p("freq", "Frequency", 0.08, 0.01, 0.5)]),
            e("whirl_pinch", "Whirl and Pinch", EffectCategory::Transform, None, vec![p("whirl", "Whirl", 0.0, -3.0, 3.0)]),
            e("zoom_pan", "Zoom Pan", EffectCategory::Transform, Some("zoompan"), vec![p("zoom", "Zoom", 1.2, 1.0, 4.0)]),
            e("shear", "Shear", EffectCategory::Transform, Some("shear"), vec![p("shx", "Shear X", 0.0, -1.0, 1.0)]),

            // --- Video: Alpha, Mask & Keying ---
            e("chroma_key", "Chroma Key: Basic", EffectCategory::AlphaKeying, Some("chromakey"), vec![
                p("key_r", "Key R", 0.0, 0.0, 1.0),
                p("key_g", "Key G", 1.0, 0.0, 1.0),
                p("key_b", "Key B", 0.0, 0.0, 1.0),
                p("similarity", "Similarity", 0.35, 0.01, 1.0),
                p("smoothness", "Smoothness", 0.08, 0.0, 0.5),
            ]),
            e("bluescreen0r", "Bluescreen0r", EffectCategory::AlphaKeying, None, vec![p("distance", "Distance", 0.35, 0.01, 1.0)]),
            e("despill", "Despill", EffectCategory::AlphaKeying, Some("despill"), vec![p("mix", "Mix", 0.5, 0.0, 1.0)]),
            e("lumakey", "Lumakey", EffectCategory::AlphaKeying, None, vec![p("threshold", "Threshold", 0.2, 0.0, 1.0)]),
            e("transparency", "Transparency", EffectCategory::AlphaKeying, None, vec![p("opacity", "Opacity", 0.8, 0.0, 1.0)]),
            e("alpha_shapes", "Alpha Shapes", EffectCategory::AlphaKeying, None, vec![p("radius", "Radius", 0.4, 0.05, 1.0)]),
            e("obscure", "Obscure (Mosaic)", EffectCategory::AlphaKeying, None, vec![p("block", "Block", 10.0, 2.0, 32.0)]),
            e("rotoscoping", "Rotoscoping", EffectCategory::AlphaKeying, None, vec![p("feather", "Feather", 2.0, 0.0, 20.0)]),

            // --- Video: Blur & Sharpen ---
            e("gblur", "Gaussian Blur", EffectCategory::BlurSharpen, Some("gblur"), vec![p("sigma", "Sigma", 2.0, 0.0, 12.0)]),
            e("boxblur", "BoxBlur", EffectCategory::BlurSharpen, Some("boxblur"), vec![p("radius", "Radius", 2.0, 0.0, 12.0)]),
            e("avgblur", "Average Blur", EffectCategory::BlurSharpen, Some("avgblur"), vec![p("size", "Size", 3.0, 1.0, 15.0)]),
            e("cas", "Contrast Adaptive Sharpen", EffectCategory::BlurSharpen, Some("cas"), vec![p("strength", "Strength", 0.5, 0.0, 1.0)]),
            e("unsharp", "Sharp/Unsharp", EffectCategory::BlurSharpen, Some("unsharp"), vec![p("amount", "Amount", 1.0, -2.0, 4.0)]),
            e("smartblur", "Smartblur", EffectCategory::BlurSharpen, Some("smartblur"), vec![p("luma_radius", "Radius", 1.5, 0.1, 5.0)]),
            e("dblur", "Directional Blur", EffectCategory::BlurSharpen, Some("dblur"), vec![p("angle", "Angle", 0.0, 0.0, 360.0), p("radius", "Radius", 4.0, 1.0, 20.0)]),

            // --- Video: Stylize ---
            e("threshold", "Threshold / Binarize", EffectCategory::Stylize, None, vec![p("level", "Level", 0.5, 0.0, 1.0)]),
            e("posterize", "Posterize", EffectCategory::Stylize, None, vec![p("levels", "Levels", 5.0, 2.0, 16.0)]),
            e("pixeliz0r", "Pixelize", EffectCategory::Stylize, None, vec![p("block", "Block Size", 8.0, 2.0, 40.0)]),
            e("rgb_split", "RGB Splitter", EffectCategory::Stylize, Some("rgbashift"), vec![p("offset", "Offset px", 6.0, 0.0, 30.0)]),
            e("edge_glow", "Edge Glow", EffectCategory::Stylize, None, vec![p("strength", "Strength", 0.8, 0.0, 2.0)]),
            e("edgedetect", "Edge Detection", EffectCategory::Stylize, Some("edgedetect"), vec![p("low", "Low", 0.1, 0.0, 1.0)]),
            e("emboss", "Emboss", EffectCategory::Stylize, None, vec![p("depth", "Depth", 1.0, 0.0, 3.0)]),
            e("cartoon", "Cartoon", EffectCategory::Stylize, None, vec![p("levels", "Levels", 6.0, 2.0, 16.0)]),
            e("charcoal", "Charcoal", EffectCategory::Stylize, None, vec![p("amount", "Amount", 0.8, 0.0, 1.0)]),
            e("glow", "Glow / Soft Glow", EffectCategory::Stylize, None, vec![p("amount", "Amount", 0.4, 0.0, 1.0)]),
            e("glitch0r", "Glitch (rows & color)", EffectCategory::Stylize, None, vec![p("amount", "Amount", 0.3, 0.0, 1.0)]),
            e("squigglevision", "SquiggleVision (26.12)", EffectCategory::Stylize, None, vec![p("strength", "Strength", 0.5, 0.0, 1.0)]),
            e("pixels0rt", "Pixels0rt (26.12)", EffectCategory::Stylize, None, vec![p("threshold", "Threshold", 0.5, 0.0, 1.0)]),
            e("slitscan0r", "Slitscan0r (26.12)", EffectCategory::Stylize, None, vec![p("speed", "Speed", 0.5, 0.0, 2.0)]),
            e("sobel", "Sobel", EffectCategory::Stylize, Some("sobel"), vec![p("strength", "Strength", 1.0, 0.0, 2.0)]),

            // --- Video: Grain, Motion & Generate ---
            e("filmgrain", "Film Grain / Noise", EffectCategory::GrainNoise, Some("noise"), vec![p("amount", "Amount", 0.2, 0.0, 1.0)]),
            e("hqdn3d", "HQ 3D Denoiser", EffectCategory::GrainNoise, Some("hqdn3d"), vec![p("strength", "Strength", 2.0, 0.0, 10.0)]),
            e("deband", "Deband", EffectCategory::GrainNoise, Some("deband"), vec![p("threshold", "Threshold", 0.02, 0.0, 0.2)]),
            e("fade_in", "Fade In", EffectCategory::Motion, None, vec![p("frames", "Duration (f)", 25.0, 1.0, 250.0)]),
            e("fade_out", "Fade Out", EffectCategory::Motion, None, vec![p("frames", "Duration (f)", 25.0, 1.0, 250.0)]),
            e("camerashake", "Camera Shake", EffectCategory::Motion, None, vec![p("amount", "Amount", 4.0, 0.0, 20.0)]),
            e("harris0r", "Harris Shutter Effect", EffectCategory::Motion, None, vec![p("delay", "Delay", 2.0, 1.0, 10.0)]),
            e("vignette", "Vignette", EffectCategory::Generate, Some("vignette"), vec![p("strength", "Strength", 0.55, 0.0, 1.0)]),
            e("scanline0r", "Scanline0r", EffectCategory::Generate, None, vec![p("intensity", "Intensity", 0.35, 0.0, 1.0)]),
            e("flarefx", "FlareFX", EffectCategory::Generate, None, vec![p("intensity", "Intensity", 0.4, 0.0, 1.0)]),
            e("shadertoy", "ShaderToy (26.12)", EffectCategory::Generate, None, vec![p("time_scale", "Time Scale", 1.0, 0.0, 4.0)]),

            // --- Audio: Volume & Dynamics ---
            e("volume", "Volume (keyframable)", EffectCategory::AudioDynamics, Some("volume"), vec![p("gain_db", "Gain (dB)", 0.0, -36.0, 12.0)]),
            e("audio_fade_in", "Audio Fade In", EffectCategory::AudioDynamics, Some("afade=t=in"), vec![p("seconds", "Seconds", 1.0, 0.1, 10.0)]),
            e("audio_fade_out", "Audio Fade Out", EffectCategory::AudioDynamics, Some("afade=t=out"), vec![p("seconds", "Seconds", 1.0, 0.1, 10.0)]),
            e("compressor", "Compressor/Expander", EffectCategory::AudioDynamics, Some("compand"), vec![p("threshold", "Threshold", -18.0, -48.0, 0.0)]),
            e("limiter", "Limiter", EffectCategory::AudioDynamics, Some("alimiter"), vec![p("limit", "Limit dB", -1.0, -18.0, 0.0)]),
            e("deesser", "De-Esser", EffectCategory::AudioDynamics, Some("deesser"), vec![p("intensity", "Intensity", 0.5, 0.0, 1.0)]),
            e("normalize", "Normalize (EBU R128)", EffectCategory::AudioDynamics, Some("loudnorm"), vec![p("target_lufs", "Target LUFS", -16.0, -30.0, -6.0)]),
            e("speechnorm", "Speechnorm", EffectCategory::AudioDynamics, Some("speechnorm"), vec![p("peak", "Peak", 0.95, 0.1, 1.0)]),
            e("asoftclip", "Soft Clipper", EffectCategory::AudioDynamics, Some("asoftclip"), vec![p("drive", "Drive", 1.0, 0.1, 4.0)]),

            // --- Audio: EQ & Filters ---
            e("bass", "Bass Boost/Cut", EffectCategory::AudioEq, Some("bass"), vec![p("gain_db", "Gain (dB)", 0.0, -18.0, 18.0)]),
            e("treble", "Treble Boost/Cut", EffectCategory::AudioEq, Some("treble"), vec![p("gain_db", "Gain (dB)", 0.0, -18.0, 18.0)]),
            e("highpass", "High-Pass", EffectCategory::AudioEq, Some("highpass"), vec![p("freq", "Freq (Hz)", 120.0, 20.0, 4000.0)]),
            e("lowpass", "Low-Pass", EffectCategory::AudioEq, Some("lowpass"), vec![p("freq", "Freq (Hz)", 4000.0, 200.0, 18000.0)]),
            e("bandpass", "Band-Pass", EffectCategory::AudioEq, Some("bandpass"), vec![p("freq", "Freq (Hz)", 1000.0, 100.0, 8000.0)]),
            e("equalizer", "Audio Equalizer", EffectCategory::AudioEq, Some("equalizer"), vec![p("freq", "Freq (Hz)", 1000.0, 60.0, 12000.0), p("gain_db", "Gain (dB)", 0.0, -18.0, 18.0)]),

            // --- Audio: Modulation & Stereo ---
            e("flanger", "Flanger", EffectCategory::AudioModulation, Some("flanger"), vec![p("depth", "Depth", 2.0, 0.0, 10.0)]),
            e("phaser", "Phaser", EffectCategory::AudioModulation, Some("aphaser"), vec![p("speed", "Speed", 0.5, 0.1, 2.0)]),
            e("vibrato", "Vibrato", EffectCategory::AudioModulation, Some("vibrato"), vec![p("freq", "Freq (Hz)", 5.0, 0.5, 16.0)]),
            e("pulsator", "Pulsator", EffectCategory::AudioModulation, Some("apulsator"), vec![p("hz", "Rate (Hz)", 2.0, 0.1, 10.0)]),
            e("pan", "Audio Pan / Balance", EffectCategory::AudioChannels, Some("pan"), vec![p("pan", "Pan", 0.0, -1.0, 1.0)]),
            e("extrastereo", "Extrastereo", EffectCategory::AudioChannels, Some("extrastereo"), vec![p("mult", "Multiplier", 2.0, 0.0, 5.0)]),
            e("stereowiden", "Stereo Widener", EffectCategory::AudioChannels, Some("stereowiden"), vec![p("delay", "Delay", 20.0, 1.0, 100.0)]),
            e("channelswap", "Swap Channels", EffectCategory::AudioChannels, None, vec![p("swap", "Swap", 1.0, 0.0, 1.0)]),
        ];
        for d in list {
            reg.descriptors.insert(d.id.clone(), d);
        }
        reg
    }
    pub fn get(&self, id: &str) -> Option<&EffectDescriptor> { self.descriptors.get(id) }
    pub fn all(&self) -> Vec<&EffectDescriptor> { self.descriptors.values().collect() }
}
