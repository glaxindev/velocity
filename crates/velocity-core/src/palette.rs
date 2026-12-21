//! A workspace's colours, worked out the way the reference (Cra, after Arc)
//! does it in `Theme.swift`, `SpaceTheme.swift`, `OpaqueThemeLight.swift` and
//! `SidebarTones.swift`.
//!
//! A space has a light half and a dark half, each a two-stop gradient with an
//! intensity. The reference's first space is "Sky" (`#DCEBFF` → `#F2F7FF`,
//! intensity 0.55) on Light and "Graphite" (`#1E1F24` → `#2C2E36`, 0.9) on
//! Dark. Velocity's workspaces carry one accent colour, so both halves are
//! derived from it; the default accent `#509BFF` gives Sky exactly.

use crate::theme::AccentColor;

/// An sRGB colour with alpha, 0–255 per channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    fn from_f(c: (f64, f64, f64)) -> Self {
        let q = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        Self::rgb(q(c.0), q(c.1), q(c.2))
    }

    fn to_f(self) -> (f64, f64, f64) {
        (
            f64::from(self.r) / 255.0,
            f64::from(self.g) / 255.0,
            f64::from(self.b) / 255.0,
        )
    }

    /// White or black at `alpha` (0–1).
    fn tone(white: bool, alpha: f64) -> Self {
        let v = if white { 255 } else { 0 };
        Self {
            r: v,
            g: v,
            b: v,
            a: (alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
        }
    }

    pub fn hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    /// Linear blend toward `other` by `t` (0 = self).
    pub fn mix(self, other: Rgba, t: f64) -> Self {
        let (a, b) = (self.to_f(), other.to_f());
        let k = t.clamp(0.0, 1.0);
        Self::from_f((
            a.0 + (b.0 - a.0) * k,
            a.1 + (b.1 - a.1) * k,
            a.2 + (b.2 - a.2) * k,
        ))
    }
}

impl From<&AccentColor> for Rgba {
    fn from(c: &AccentColor) -> Self {
        let (r, g, b) = c.rgb();
        Rgba::rgb(r, g, b)
    }
}

/// One half of a space theme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThemeHalf {
    pub colors: [Rgba; 2],
    pub intensity: f64,
}

/// Both halves, derived from a workspace's accent.
pub fn space_halves(accent: &AccentColor) -> (ThemeHalf, ThemeHalf) {
    let a = Rgba::from(accent);
    let white = Rgba::rgb(255, 255, 255);
    let light = ThemeHalf {
        colors: [a.mix(white, 0.80), a.mix(white, 0.92)],
        intensity: 0.55,
    };
    let dark = ThemeHalf {
        colors: [
            a.mix(Rgba::rgb(0x1E, 0x1F, 0x24), 0.97),
            a.mix(Rgba::rgb(0x2C, 0x2E, 0x36), 0.97),
        ],
        intensity: 0.9,
    };
    (light, dark)
}

/// Every colour the chrome draws for one workspace in one appearance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub accent: Rgba,
    /// The window's wash behind the sidebar and around the page card.
    pub gradient_top: Rgba,
    pub gradient_bottom: Rgba,
    /// The band at the top of the page card, and what is drawn on it.
    pub toolbar: Rgba,
    pub toolbar_ink: Rgba,
    pub toolbar_ink_dim: Rgba,
    pub toolbar_hover: Rgba,
    pub text: Rgba,
    pub text_secondary: Rgba,
    pub text_tertiary: Rgba,
    pub hover: Rgba,
    pub selected: Rgba,
    pub separator: Rgba,
    pub pill: Rgba,
    pub pill_hover: Rgba,
    /// The page card's own ground (new-tab page, Settings, Library).
    pub card: Rgba,
    pub card_text: Rgba,
}

/// The reference's palette for `accent` on Light or Dark.
pub fn palette(accent: &AccentColor, dark: bool) -> Palette {
    let (light_half, dark_half) = space_halves(accent);
    let half = if dark { dark_half } else { light_half };
    let stops: Vec<Rgba> = if dark {
        // Opaque dark theme: pulled toward black by (1 − intensity) · 0.35.
        let pull = (1.0 - half.intensity) * 0.35;
        half.colors
            .iter()
            .map(|c| c.mix(Rgba::rgb(0, 0, 0), pull))
            .collect()
    } else {
        // Opaque light theme over Arc's grey (OpaqueThemeLight).
        half.colors
            .iter()
            .map(|c| over_arc_ground(*c, half.intensity))
            .collect()
    };
    let base = half.colors[0];
    let card = if dark {
        stops[0].mix(Rgba::rgb(255, 255, 255), 0.04)
    } else {
        Rgba::rgb(255, 255, 255)
    };
    Palette {
        dark,
        accent: Rgba::from(accent),
        gradient_top: stops[0],
        gradient_bottom: stops[1],
        toolbar: toolbar_color(base, dark),
        toolbar_ink: Rgba::tone(true, 0.92),
        toolbar_ink_dim: Rgba::tone(true, 0.38),
        toolbar_hover: Rgba::tone(true, 0.12),
        text: if dark {
            Rgba::tone(true, 0.92)
        } else {
            ink(base)
        },
        text_secondary: if dark {
            Rgba::tone(true, 0.6)
        } else {
            Rgba::tone(false, 0.5)
        },
        text_tertiary: Rgba::tone(dark, 0.38),
        hover: if dark {
            Rgba::tone(true, 0.07)
        } else {
            Rgba::tone(false, 0.045)
        },
        selected: if dark {
            Rgba::tone(true, 0.13)
        } else {
            Rgba::tone(true, 0.74)
        },
        separator: if dark {
            Rgba::tone(true, 0.12)
        } else {
            Rgba::tone(false, 0.09)
        },
        pill: if dark {
            Rgba::tone(true, 0.095)
        } else {
            Rgba::tone(false, 0.045)
        },
        pill_hover: if dark {
            Rgba::tone(true, 0.145)
        } else {
            Rgba::tone(false, 0.09)
        },
        card,
        card_text: if dark {
            Rgba::tone(true, 0.92)
        } else {
            Rgba::rgb(0x1F, 0x21, 0x26)
        },
    }
}

/// OpaqueThemeLight: each channel moved toward a 233 grey by a weight that
/// falls as the intensity rises.
fn over_arc_ground(c: Rgba, intensity: f64) -> Rgba {
    const GROUND: f64 = 233.0 / 255.0;
    const GROUND_LIFT: f64 = 31.25 / 255.0;
    let w = (light_shift(intensity) / GROUND_LIFT).min(1.0);
    let (r, g, b) = c.to_f();
    Rgba::from_f((
        r + (GROUND - r) * w,
        g + (GROUND - g) * w,
        b + (GROUND - b) * w,
    ))
}

/// OpaqueThemeInactive.lightShift: measured lifts, linear between them.
fn light_shift(intensity: f64) -> f64 {
    const LIFTS: [(f64, f64); 7] = [
        (0.0, 29.0),
        (0.2, 21.7),
        (0.35, 17.0),
        (0.5, 12.5),
        (0.65, 10.0),
        (0.8, 8.0),
        (1.0, 5.7),
    ];
    let i = intensity.clamp(0.0, 1.0);
    for pair in LIFTS.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if i <= b.0 {
            let t = (i - a.0) / (b.0 - a.0);
            return (a.1 + (b.1 - a.1) * t) / 255.0;
        }
    }
    LIFTS[LIFTS.len() - 1].1 / 255.0
}

/// SpaceTheme.toolbarColor: the first colour at 46 % brightness and +0.10
/// saturation on light themes; 60 % saturation and 80 % brightness on dark.
fn toolbar_color(c: Rgba, dark: bool) -> Rgba {
    let (h, mut s, mut v) = hsb(c.to_f());
    if dark {
        s *= 0.6;
        v *= 0.8;
    } else {
        s = (s + 0.10).min(1.0);
        v *= 0.46;
    }
    Rgba::from_f(rgb(h, s, v))
}

/// The light-theme ink: the colour at 13.5 % of its brightness, +0.10 saturation.
fn ink(c: Rgba) -> Rgba {
    let (h, s, v) = hsb(c.to_f());
    Rgba::from_f(rgb(h, (s + 0.10).min(1.0), v * 0.135))
}

fn hsb((r, g, b): (f64, f64, f64)) -> (f64, f64, f64) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let s = if max > 0.0 { d / max } else { 0.0 };
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0) / 6.0
    } else if max == g {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    (h, s, max)
}

fn rgb(h: f64, s: f64, v: f64) -> (f64, f64, f64) {
    let i = (h * 6.0).floor();
    let f = h * 6.0 - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - f * s), v * (1.0 - (1.0 - f) * s));
    match (i as i64).rem_euclid(6) {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sky_accent() -> AccentColor {
        AccentColor::parse("#509BFF").expect("valid")
    }

    #[test]
    fn default_accent_gives_the_reference_sky_theme() {
        let (light, _) = space_halves(&sky_accent());
        assert_eq!(light.colors[0].hex(), "#DCEBFF");
        // The reference's second stop is #F2F7FF; the derived one is within a step.
        let second = light.colors[1];
        assert!(
            (i32::from(second.r) - 0xF2).abs() <= 2 && second.g == 0xF7 && second.b == 0xFF,
            "{}",
            second.hex()
        );
    }

    #[test]
    fn light_stops_sit_over_arcs_grey() {
        // Sky at 0.55: weight 11.67 / 31.25 ≈ 0.373 toward 233.
        let p = palette(&sky_accent(), false);
        assert_eq!(p.gradient_top.hex(), "#E1EAF7");
    }

    #[test]
    fn toolbar_and_ink_follow_the_reference_formulas() {
        // Reference comment: Victor #F8D558 → toolbar #725F1D (light).
        let victor = AccentColor::parse("#F8D558").expect("valid");
        let p = toolbar_color(Rgba::from(&victor), false);
        assert!(
            (i32::from(p.r) - 0x72).abs() <= 1
                && (i32::from(p.g) - 0x5F).abs() <= 1
                && (i32::from(p.b) - 0x1D).abs() <= 1,
            "{}",
            p.hex()
        );
        // Reference: JYSK #010220 → #0A0B19 (dark).
        let jysk = AccentColor::parse("#010220").expect("valid");
        let d = toolbar_color(Rgba::from(&jysk), true);
        assert!((i32::from(d.b) - 0x19).abs() <= 1, "{}", d.hex());
    }

    #[test]
    fn dark_palette_uses_white_ink_and_fills() {
        let p = palette(&sky_accent(), true);
        assert!(p.dark);
        assert_eq!(
            p.text,
            Rgba {
                r: 255,
                g: 255,
                b: 255,
                a: 235
            }
        );
        assert_eq!(p.selected.a, 33);
        assert!(
            p.gradient_top.r < 40 && p.gradient_top.b < 50,
            "{}",
            p.gradient_top.hex()
        );
    }

    #[test]
    fn light_shift_interpolates_measurements() {
        assert!((light_shift(0.5) * 255.0 - 12.5).abs() < 1e-9);
        assert!((light_shift(0.55) * 255.0 - 11.666_666).abs() < 1e-4);
        assert!((light_shift(2.0) * 255.0 - 5.7).abs() < 1e-9);
    }
}
