use serde::{Deserialize, Serialize};

/// A workspace's accent, an sRGB hex colour such as `#8B5CF6`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AccentColor(String);

impl AccentColor {
    /// Accepts `#RRGGBB` (case-insensitive); anything else is rejected.
    pub fn parse(hex: &str) -> Option<Self> {
        let h = hex.trim();
        let digits = h.strip_prefix('#')?;
        (digits.len() == 6 && digits.chars().all(|c| c.is_ascii_hexdigit()))
            .then(|| Self(format!("#{}", digits.to_ascii_uppercase())))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn rgb(&self) -> (u8, u8, u8) {
        let p = |i: usize| u8::from_str_radix(&self.0[i..i + 2], 16).unwrap_or(0);
        (p(1), p(3), p(5))
    }

    /// Velocity 0.1's violet, kept to recognise workspaces saved before the
    /// reference palette.
    pub fn violet() -> Self {
        Self("#8B5CF6".into())
    }

    /// The default accent: its light half is the reference's "Sky" (#DCEBFF).
    pub fn sky() -> Self {
        Self("#509BFF".into())
    }

    /// The accents the workspace editor offers: Sky and the reference's
    /// Brand swatches (SpaceColorPresets.brand).
    pub fn presets() -> Vec<Self> {
        [
            "#509BFF", "#F29BBB", "#A6729D", "#F25E6B", "#FF8558", "#F8D558", "#34E895", "#6CBAD9",
            "#666789",
        ]
        .iter()
        .map(|h| Self((*h).into()))
        .collect()
    }
}

impl Default for AccentColor {
    fn default() -> Self {
        Self::violet()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_normalises_hex() {
        let c = AccentColor::parse("#8b5cf6").expect("valid");
        assert_eq!(c.as_str(), "#8B5CF6");
        assert_eq!(c.rgb(), (0x8B, 0x5C, 0xF6));
    }

    #[test]
    fn rejects_bad_hex() {
        assert!(AccentColor::parse("8B5CF6").is_none());
        assert!(AccentColor::parse("#8B5CF").is_none());
        assert!(AccentColor::parse("#GGGGGG").is_none());
    }
}
