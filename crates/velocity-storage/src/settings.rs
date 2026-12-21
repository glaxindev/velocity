use crate::{Result, Store};
use rusqlite::{OptionalExtension, params};
use velocity_core::Settings;

const SETTINGS_KEY: &str = "settings.v1";

impl Store {
    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO settings(key, value) VALUES(?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// The saved preferences, or defaults if none or unreadable (logged).
    pub fn load_settings(&self) -> Result<Settings> {
        let Some(json) = self.get_setting(SETTINGS_KEY)? else {
            // Nothing saved yet: a new profile, or one from before settings were
            // stored. Either way it has not been through `Settings::migrated`.
            return Ok(Settings {
                defaults_version: 0,
                ..Settings::default()
            });
        };
        match serde_json::from_str::<Settings>(&json) {
            Ok(s) => Ok(s.sanitized()),
            Err(e) => {
                tracing::warn!(error = %e, "settings unreadable; using defaults");
                Ok(Settings::default())
            }
        }
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        self.set_setting(SETTINGS_KEY, &serde_json::to_string(settings)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velocity_core::ThemeMode;

    #[test]
    fn settings_round_trip() {
        let s = Store::open_in_memory().unwrap();
        let fresh = s.load_settings().unwrap();
        assert_eq!(fresh.defaults_version, 0, "unsaved settings still need migrating");
        assert_eq!(fresh.migrated().0, Settings::default());
        let v = Settings {
            theme: ThemeMode::Light,
            sidebar_width: 300.0,
            ..Settings::default()
        };
        s.save_settings(&v).unwrap();
        assert_eq!(s.load_settings().unwrap(), v);
    }

    #[test]
    fn corrupt_settings_fall_back_to_defaults() {
        let s = Store::open_in_memory().unwrap();
        s.set_setting(SETTINGS_KEY, "{not json").unwrap();
        assert_eq!(s.load_settings().unwrap(), Settings::default());
    }
}
