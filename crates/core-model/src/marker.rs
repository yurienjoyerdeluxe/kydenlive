use serde::{Deserialize, Serialize};

use crate::id::MarkerId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorTag {
    None, Blue, Green, Yellow, Orange, Red, Purple,
}

impl ColorTag {
    pub fn all() -> [ColorTag; 7] {
        [ColorTag::None, ColorTag::Blue, ColorTag::Green, ColorTag::Yellow, ColorTag::Orange, ColorTag::Red, ColorTag::Purple]
    }
    pub fn label(self) -> &'static str {
        match self {
            ColorTag::None => "None",
            ColorTag::Blue => "Blue",
            ColorTag::Green => "Green",
            ColorTag::Yellow => "Yellow",
            ColorTag::Orange => "Orange",
            ColorTag::Red => "Red",
            ColorTag::Purple => "Purple",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
    pub id: MarkerId,
    pub frame: i64,
    pub duration: i64,
    pub label: String,
    pub tag: ColorTag,
}

impl Marker {
    pub fn is_range(&self) -> bool { self.duration > 0 }
    pub fn end_frame(&self) -> i64 { self.frame + self.duration.max(0) }
}
