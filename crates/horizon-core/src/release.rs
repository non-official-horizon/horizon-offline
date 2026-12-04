//! Which Horizon release this build is (docs/versioning.md). Not Minecraft's version: that is
//! [`crate::version`], generated from the game's own files.

use std::sync::OnceLock;

struct Build {
    release: Option<&'static str>,
    nightly: Option<&'static str>,
}

static BUILD: OnceLock<Build> = OnceLock::new();

/// Set the metadata embedded by the executable before it starts the game or tool.
/// Only binaries read the build environment, so a new stamp doesn't rebuild their libraries.
pub fn init(release: Option<&'static str>, nightly: Option<&'static str>) {
    let _ = BUILD.set(Build {
        release: release.filter(|value| !value.is_empty()),
        nightly: nightly.filter(|value| !value.is_empty()),
    });
}

/// The release version (`0.2.3`, no `v`), if the executable embedded one.
pub fn release_version() -> Option<&'static str> {
    BUILD.get().and_then(|build| build.release)
}

/// The release version, or this crate's Cargo.toml version for a build from source.
pub fn version() -> &'static str {
    release_version().unwrap_or(env!("CARGO_PKG_VERSION"))
}

/// How a nightly names itself where players read it, so their reports say which build they come
/// from: `Nightly 2026-10-28 · 0c02067`. None for any other build.
pub fn nightly_label() -> Option<String> {
    BUILD.get().and_then(|build| build.nightly).map(label)
}

/// A nightly's version as the launcher installs it (`nightly-2026-10-28-0c02067`).
pub fn nightly_version() -> Option<String> {
    BUILD
        .get()
        .and_then(|build| build.nightly)
        .map(|n| format!("nightly-{}", n.replace(' ', "-")))
}

fn label(nightly: &str) -> String {
    match nightly.split_once(' ') {
        Some((date, commit)) => format!("Nightly {date} · {commit}"),
        None => format!("Nightly {nightly}"),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_nightly_names_its_date_and_commit() {
        assert_eq!(
            super::label("2026-10-28 0c02067"),
            "Nightly 2026-10-28 · 0c02067"
        );
        assert_eq!(super::label("2026-10-28"), "Nightly 2026-10-28");
    }

    #[test]
    fn an_unstamped_build_uses_the_crate_version() {
        assert_eq!(super::release_version(), None);
        assert_eq!(super::version(), env!("CARGO_PKG_VERSION"));
        assert_eq!(super::nightly_label(), None);
        assert_eq!(super::nightly_version(), None);
    }
}
