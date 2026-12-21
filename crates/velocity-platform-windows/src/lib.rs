//! Platform integration. On Windows, data lives under `%LOCALAPPDATA%\Velocity`:
//!
//! ```text
//! %LOCALAPPDATA%\Velocity\
//!   profiles\<profile>\database\velocity.db
//!   profiles\<profile>\cache\
//!   profiles\<profile>\site-data\      (Servo's config dir: cookies, storage)
//!   logs\
//!   config\
//! ```
//!
//! Other platforms use the XDG/Apple equivalents so the rest of Velocity never
//! has to care; they are not supported targets yet.

use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum PathError {
    #[error("could not find the local application data folder")]
    NoDataDir,
    #[error("invalid profile name {0:?}")]
    BadProfileName(String),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}

/// The root data folder, or `VELOCITY_DATA_DIR` when set (tests, portable mode).
pub fn data_root() -> Result<PathBuf, PathError> {
    if let Some(dir) = std::env::var_os("VELOCITY_DATA_DIR") {
        return Ok(PathBuf::from(dir));
    }
    base_dir()
        .map(|b| b.join("Velocity"))
        .ok_or(PathError::NoDataDir)
}

#[cfg(windows)]
fn base_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
}

#[cfg(target_os = "macos")]
fn base_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn base_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
}

/// Folders for one profile.
#[derive(Clone, Debug)]
pub struct ProfilePaths {
    pub root: PathBuf,
    pub database: PathBuf,
    pub cache: PathBuf,
    pub site_data: PathBuf,
}

impl ProfilePaths {
    pub fn new(data_root: &Path, profile: &str) -> Result<Self, PathError> {
        let valid = !profile.is_empty()
            && profile.len() <= 64
            && profile
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !valid {
            return Err(PathError::BadProfileName(profile.to_string()));
        }
        let root = data_root.join("profiles").join(profile);
        Ok(Self {
            database: root.join("database").join("velocity.db"),
            cache: root.join("cache"),
            site_data: root.join("site-data"),
            root,
        })
    }

    pub fn create_dirs(&self) -> Result<(), PathError> {
        for d in [
            self.root.as_path(),
            self.cache.as_path(),
            self.site_data.as_path(),
        ] {
            std::fs::create_dir_all(d)?;
        }
        if let Some(db_dir) = self.database.parent() {
            std::fs::create_dir_all(db_dir)?;
        }
        Ok(())
    }
}

pub fn logs_dir(data_root: &Path) -> PathBuf {
    data_root.join("logs")
}

/// Working-set size of this process in bytes (what Task Manager shows as memory).
#[cfg(windows)]
pub fn process_memory_bytes() -> Option<u64> {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    // SAFETY: GetCurrentProcess returns a pseudo-handle valid for this call, and
    // `counters` is a correctly sized, writable PROCESS_MEMORY_COUNTERS.
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) }.ok()?;
    Some(counters.WorkingSetSize as u64)
}

#[cfg(not(windows))]
pub fn process_memory_bytes() -> Option<u64> {
    None
}

/// Whether Windows is set to dark mode for apps (Settings > Personalization > Colors).
#[cfg(windows)]
pub fn system_prefers_dark() -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::w;
    let mut value: u32 = 1;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: valid null-terminated wide strings; `value`/`size` describe a u32 buffer.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(std::ptr::from_mut(&mut value).cast()),
            Some(&mut size),
        )
    };
    status.is_ok() && value == 0
}

#[cfg(not(windows))]
pub fn system_prefers_dark() -> bool {
    true
}

/// Open a folder in the system file manager.
pub fn reveal_folder(path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    let program = "explorer.exe";
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(all(unix, not(target_os = "macos")))]
    let program = "xdg-open";
    std::process::Command::new(program)
        .arg(path)
        .spawn()
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_layout() {
        let p = ProfilePaths::new(Path::new("R"), "default").unwrap();
        assert_eq!(
            p.database,
            Path::new("R/profiles/default/database/velocity.db")
        );
        assert_eq!(p.site_data, Path::new("R/profiles/default/site-data"));
    }

    #[test]
    fn profile_names_cannot_escape_the_data_folder() {
        for bad in ["", "..", "a/b", "a\\b", "C:"] {
            assert!(ProfilePaths::new(Path::new("R"), bad).is_err(), "{bad:?}");
        }
    }
}
