//! Put ANGLE's `libEGL.dll` and `libGLESv2.dll` (built by mozangle for Servo)
//! next to the executable, where Windows looks for them at startup.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let Some(out) = std::env::var_os("OUT_DIR").map(PathBuf::from) else {
        return;
    };
    // OUT_DIR is <profile>/build/<pkg>[/<hash>]/out; find <profile>.
    let Some(profile) = out
        .ancestors()
        .find(|p| p.file_name().is_some_and(|n| n == "build"))
        .and_then(Path::parent)
    else {
        return;
    };
    for dll in ["libEGL.dll", "libGLESv2.dll"] {
        match newest(&profile.join("build"), dll) {
            Some(src) => {
                let dest = profile.join(dll);
                if let Err(e) = std::fs::copy(&src, &dest) {
                    println!("cargo:warning=could not copy {dll}: {e}");
                }
                println!("cargo:rerun-if-changed={}", src.display());
            }
            None => {
                // mozangle may not have finished yet: Cargo does not order this
                // script after dependencies' build scripts. Watching a path that
                // does not exist yet makes Cargo run this again next build.
                println!(
                    "cargo:warning={dll} not built yet; build again to place it next to velocity.exe"
                );
                println!("cargo:rerun-if-changed={}", profile.join(dll).display());
            }
        }
    }
}

/// The most recently built copy of `name` under mozangle's build folders.
fn newest(build: &Path, name: &str) -> Option<PathBuf> {
    let mut best: Option<(SystemTime, PathBuf)> = None;
    let mut stack: Vec<(PathBuf, usize)> = std::fs::read_dir(build)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("mozangle"))
        .map(|e| (e.path(), 0))
        .collect();
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let path = e.path();
            if path.is_dir() && depth < 3 {
                stack.push((path, depth + 1));
            } else if e.file_name() == name {
                let time = e
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                if best.as_ref().is_none_or(|(t, _)| time > *t) {
                    best = Some((time, path));
                }
            }
        }
    }
    best.map(|(_, p)| p)
}
