//! Reads and watches rustyfiles' `look.json` (theme, colors, accent, font, text size, language, material, HyperGlass values).

use std::path::{Path, PathBuf};

use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Win32 `COLORREF` (`0x00BBGGRR`).
    pub const fn colorref(self) -> u32 {
        (self.r as u32) | ((self.g as u32) << 8) | ((self.b as u32) << 16)
    }

    /// Alpha-blends `self` over an opaque background `bg` so GDI `COLORREF` preserves transparency.
    pub const fn blend_over(self, bg: Rgba) -> Rgba {
        let a = self.a as u32;
        let inv = 255 - a;
        Rgba::new(
            ((self.r as u32 * a + bg.r as u32 * inv + 127) / 255) as u8,
            ((self.g as u32 * a + bg.g as u32 * inv + 127) / 255) as u8,
            ((self.b as u32 * a + bg.b as u32 * inv + 127) / 255) as u8,
            255,
        )
    }

    pub fn parse_hex(s: &str) -> Option<Self> {
        let hex = s.trim().strip_prefix('#')?;
        let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        match hex.len() {
            6 => Some(Self::new(byte(0)?, byte(2)?, byte(4)?, 255)),
            8 => Some(Self::new(byte(0)?, byte(2)?, byte(4)?, byte(6)?)),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassLook {
    pub frost: f32,
    pub tint: f32,
    pub refraction: f32,
    pub saturation: f32,
    pub surface: f32,
}

impl Default for GlassLook {
    fn default() -> Self {
        Self {
            frost: 50.0,
            tint: 50.0,
            refraction: 50.0,
            saturation: 50.0,
            surface: 50.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Material {
    Glass,
    Acrylic,
    Mica,
    MicaAlt,
    Solid,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub dark: bool,
    pub black: bool,
    pub language: String,
    pub font: String,
    pub text_percent: u32,
    pub material: Material,
    pub glass: GlassLook,
    pub window_bg: Rgba,
    pub text: Rgba,
    pub text_secondary: Rgba,
    pub accent: Rgba,
    pub accent_text: Rgba,
    pub hover: Rgba,
    pub border: Rgba,
}

impl Look {
    pub fn default_dark() -> Self {
        Self {
            dark: true,
            black: false,
            language: "en".into(),
            font: "Segoe UI Variable Text".into(),
            text_percent: 100,
            material: Material::Glass,
            glass: GlassLook::default(),
            window_bg: Rgba::new(0x18, 0x18, 0x1B, 0x90),
            text: Rgba::new(0xFF, 0xFF, 0xFF, 0xF0),
            text_secondary: Rgba::new(0xFF, 0xFF, 0xFF, 0x98),
            accent: Rgba::new(0x7A, 0xA2, 0xF7, 0xFF),
            accent_text: Rgba::new(0x0A, 0x0A, 0x0F, 0xF0),
            hover: Rgba::new(0xFF, 0xFF, 0xFF, 0x22),
            border: Rgba::new(0xFF, 0xFF, 0xFF, 0x24),
        }
    }

    pub fn default_light() -> Self {
        Self {
            dark: false,
            black: false,
            language: "en".into(),
            font: "Segoe UI Variable Text".into(),
            text_percent: 100,
            material: Material::Glass,
            glass: GlassLook::default(),
            window_bg: Rgba::new(0xF6, 0xF6, 0xF8, 0xB8),
            text: Rgba::new(0x14, 0x14, 0x18, 0xF0),
            text_secondary: Rgba::new(0x14, 0x14, 0x18, 0x8C),
            accent: Rgba::new(0x25, 0x63, 0xEB, 0xFF),
            accent_text: Rgba::new(0xFF, 0xFF, 0xFF, 0xF0),
            hover: Rgba::new(0x00, 0x00, 0x00, 0x14),
            border: Rgba::new(0x00, 0x00, 0x00, 0x18),
        }
    }

    pub fn from_json(json: &str) -> Option<Self> {
        let raw: RawLook = serde_json::from_str(json).ok()?;
        let theme = raw.theme.as_deref().unwrap_or("dark");
        let is_light = theme.eq_ignore_ascii_case("light");
        let is_black = theme.eq_ignore_ascii_case("black");
        let mut out = if is_light { Self::default_light() } else { Self::default_dark() };
        out.dark = !is_light;
        out.black = is_black;
        if let Some(lang) = raw.language.filter(|s| !s.trim().is_empty()) {
            out.language = lang;
        }
        if let Some(font) = raw.font.filter(|s| !s.trim().is_empty()) {
            out.font = font;
        }
        if let Some(pct) = raw.text_percent {
            out.text_percent = pct.clamp(75, 150);
        }
        out.material = match raw.material.as_deref().unwrap_or("glass") {
            "glass" => Material::Glass,
            "acrylic" => Material::Acrylic,
            "mica" => Material::Mica,
            "mica_alt" => Material::MicaAlt,
            _ => Material::Solid,
        };
        if is_black {
            out.material = Material::Solid;
            out.window_bg = Rgba::new(0, 0, 0, 255);
        }
        if let Some(g) = raw.glass {
            out.glass = GlassLook {
                frost: g.frost.unwrap_or(50.0).clamp(0.0, 100.0),
                tint: g.tint.unwrap_or(50.0).clamp(0.0, 100.0),
                refraction: g.refraction.unwrap_or(50.0).clamp(0.0, 100.0),
                saturation: g.saturation.unwrap_or(50.0).clamp(0.0, 100.0),
                surface: g.surface.unwrap_or(50.0).clamp(0.0, 100.0),
            };
        }
        if let Some(acc) = raw.accent.as_deref().and_then(Rgba::parse_hex) {
            out.accent = acc;
        }
        if let Some(c) = raw.colors {
            if let Some(v) = c.window.as_deref().and_then(Rgba::parse_hex) {
                out.window_bg = v;
            }
            if let Some(v) = c.text.as_deref().and_then(Rgba::parse_hex) {
                out.text = v;
            }
            if let Some(v) = c.text_secondary.as_deref().and_then(Rgba::parse_hex) {
                out.text_secondary = v;
            }
            if let Some(v) = c.accent.as_deref().and_then(Rgba::parse_hex) {
                out.accent = v;
            }
            if let Some(v) = c.accent_text.as_deref().and_then(Rgba::parse_hex) {
                out.accent_text = v;
            }
            if let Some(v) = c.hover.as_deref().and_then(Rgba::parse_hex) {
                out.hover = v;
            }
            if let Some(v) = c.border.as_deref().and_then(Rgba::parse_hex) {
                out.border = v;
            }
        }
        Some(out)
    }

    pub fn load(path: Option<&Path>, fallback_theme: Option<&str>, fallback_lang: Option<&str>) -> Self {
        if let Some(p) = path
            && let Ok(text) = std::fs::read_to_string(p)
            && let Some(look) = Self::from_json(&text)
        {
            return look;
        }
        let mut out = match fallback_theme {
            Some(t) if t.eq_ignore_ascii_case("light") => Self::default_light(),
            Some(t) if t.eq_ignore_ascii_case("black") => {
                let mut d = Self::default_dark();
                d.black = true;
                d.material = Material::Solid;
                d.window_bg = Rgba::new(0, 0, 0, 255);
                d
            }
            _ => Self::default_dark(),
        };
        if let Some(l) = fallback_lang.filter(|s| !s.trim().is_empty() && !s.eq_ignore_ascii_case("system")) {
            out.language = l.to_string();
        }
        out
    }
}

/// Resolves `look.json`: `RUSTYFILES_LOOK` first, else `<exe_dir>\..\..\look.json` (standard add-on layout).
pub fn find_look_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("RUSTYFILES_LOOK").filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(p));
    }
    let exe = std::env::current_exe().ok()?;
    let candidate = exe.parent()?.parent()?.parent()?.join("look.json");
    candidate.is_file().then_some(candidate)
}

#[derive(Deserialize)]
struct RawLook {
    theme: Option<String>,
    language: Option<String>,
    accent: Option<String>,
    font: Option<String>,
    text_percent: Option<u32>,
    material: Option<String>,
    glass: Option<RawGlass>,
    colors: Option<RawColors>,
}

#[derive(Deserialize)]
struct RawGlass {
    frost: Option<f32>,
    tint: Option<f32>,
    refraction: Option<f32>,
    saturation: Option<f32>,
    surface: Option<f32>,
}

#[derive(Deserialize)]
struct RawColors {
    window: Option<String>,
    text: Option<String>,
    text_secondary: Option<String>,
    accent: Option<String>,
    accent_text: Option<String>,
    hover: Option<String>,
    border: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_rgb_and_rgba() {
        assert_eq!(Rgba::parse_hex("#29F7FF"), Some(Rgba::new(0x29, 0xF7, 0xFF, 0xFF)));
        assert_eq!(Rgba::parse_hex("#20202066"), Some(Rgba::new(0x20, 0x20, 0x20, 0x66)));
        assert_eq!(Rgba::parse_hex("bad"), None);
    }

    #[test]
    fn blends_translucent_colors_over_background() {
        let dark_bg = Rgba::new(0x18, 0x18, 0x1B, 0xFF);
        let occupied = Rgba::new(0xFF, 0xFF, 0xFF, 0x16).blend_over(dark_bg);
        assert!(occupied.r < 0x40 && occupied.g < 0x40 && occupied.b < 0x40, "dark occupied pill must stay dark, got {occupied:?}");
        assert!(occupied.r > dark_bg.r, "dark occupied pill should be slightly lighter than bg");

        let light_bg = Rgba::new(0xF6, 0xF6, 0xF8, 0xFF);
        let hover = Rgba::new(0x00, 0x00, 0x00, 0x14).blend_over(light_bg);
        assert!(hover.r > 0xD0 && hover.r < light_bg.r, "light hover pill should be slightly darker than bg, got {hover:?}");
    }

    #[test]
    fn parses_look_json_with_glass_and_colors() {
        let sample = r##"{
          "version": 1,
          "theme": "light",
          "language": "fr",
          "accent": "#29F7FF",
          "font": "Inter",
          "text_percent": 112,
          "material": "glass",
          "glass": { "frost": 60, "tint": 40, "refraction": 70, "saturation": 55, "surface": 45 },
          "colors": { "text": "#111111FF", "hover": "#00000018" }
        }"##;
        let look = Look::from_json(sample).unwrap();
        assert!(!look.dark);
        assert_eq!(look.language, "fr");
        assert_eq!(look.font, "Inter");
        assert_eq!(look.text_percent, 112);
        assert_eq!(look.material, Material::Glass);
        assert_eq!(look.glass.frost, 60.0);
        assert_eq!(look.accent, Rgba::new(0x29, 0xF7, 0xFF, 0xFF));
        assert_eq!(look.text, Rgba::new(0x11, 0x11, 0x11, 0xFF));
    }
}
