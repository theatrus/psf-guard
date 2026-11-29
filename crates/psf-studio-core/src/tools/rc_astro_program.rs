//! Finding RC-Astro's `rc-astro` program on this computer, and reading its
//! tools.

use std::path::{Path, PathBuf};

use seiza_stacking::{ExternalToolSchema, RcAstroCli};

/// The tools PSF Guard and PSF Studio run, in the order a chain runs them.
pub const TOOLS: [&str; 3] = ["bxt", "nxt", "sxt"];

/// The installed rc-astro: the one `executable` gives, else the one
/// `PSF_GUARD_RC_ASTRO` gives, else the first on `PATH`, else the first
/// standard install (see [`standard_installs`]).
/// `PSF_GUARD_RC_ASTRO=off` finds none, which leaves rc-astro to PSF
/// Guard's connected workers. `host` is how the program that runs rc-astro
/// identifies itself to it, on every run.
pub fn locate(executable: Option<&Path>, host: &str) -> Option<RcAstroCli> {
    let variable = std::env::var_os("PSF_GUARD_RC_ASTRO").filter(|path| !path.is_empty());
    if executable.is_none() && turned_off() {
        return None;
    }
    // A service unit often runs with a minimal PATH; PSF_GUARD_RC_ASTRO
    // gives the executable directly.
    let configured = executable
        .map(Path::to_path_buf)
        .or_else(|| variable.map(PathBuf::from));
    let located = match configured {
        Some(path) => Some(RcAstroCli::with_executable(path)),
        // An app opened from the Finder, the Dock or the Start menu, and a
        // service, get a PATH without the folders a terminal adds, so the
        // installers' own folders are tried too.
        None => RcAstroCli::locate().or_else(|| {
            standard_installs(std::env::consts::OS, &|name| std::env::var_os(name))
                .into_iter()
                .find(|candidate| candidate.is_file())
                .map(RcAstroCli::with_executable)
        }),
    };
    located.map(|cli| cli.with_host(host))
}

/// Whether `PSF_GUARD_RC_ASTRO=off` turns rc-astro off on this computer.
pub fn turned_off() -> bool {
    std::env::var_os("PSF_GUARD_RC_ASTRO").is_some_and(|value| value.eq_ignore_ascii_case("off"))
}

/// Where rc-astro is on `os` when it is not on `PATH`, in the order tried:
/// the folders a terminal's `PATH` usually has, in that order, then the
/// installer's own folder, which a link in one of them usually points to.
/// `variable` reads an environment variable.
pub fn standard_installs(
    os: &str,
    variable: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> Vec<PathBuf> {
    let home = || {
        variable("HOME")
            .filter(|home| !home.is_empty())
            .map(PathBuf::from)
    };
    match os {
        "macos" => [
            Some(PathBuf::from("/opt/homebrew/bin/rc-astro")),
            Some(PathBuf::from("/usr/local/bin/rc-astro")),
            Some(PathBuf::from("/Applications/RC-Astro/CLI/rc-astro")),
            home().map(|home| home.join("Applications/RC-Astro/CLI/rc-astro")),
        ]
        .into_iter()
        .flatten()
        .collect(),
        "windows" => {
            let mut found: Vec<PathBuf> = ["ProgramFiles", "ProgramW6432"]
                .into_iter()
                .filter_map(|name| variable(name).filter(|folder| !folder.is_empty()))
                .map(|folder| {
                    PathBuf::from(folder)
                        .join("RC-Astro")
                        .join("CLI")
                        .join("rc-astro.exe")
                })
                .collect();
            found.dedup();
            found
        }
        // install.sh links /usr/local/bin/rc-astro to /opt/rc-astro.
        _ => [
            home().map(|home| home.join(".local/bin/rc-astro")),
            Some(PathBuf::from("/usr/local/bin/rc-astro")),
            Some(PathBuf::from("/opt/rc-astro/rc-astro")),
        ]
        .into_iter()
        .flatten()
        .collect(),
    }
}

/// Where [`locate`] looks when nothing names the executable, for a message
/// that says rc-astro was not found.
pub fn searched_places() -> String {
    let installs = standard_installs(std::env::consts::OS, &|name| std::env::var_os(name));
    let installs: Vec<String> = installs
        .iter()
        .map(|path| path.display().to_string())
        .collect();
    format!("PATH, {}", installs.join(", "))
}

/// Every tool's live schema, and the last problem reading one. Spawns
/// short-lived processes.
pub fn probe(cli: &RcAstroCli) -> (Vec<ExternalToolSchema>, Option<String>) {
    let mut tools = Vec::new();
    let mut problem = None;
    for tool in TOOLS {
        match cli.tool_schema(tool) {
            Ok(schema) => tools.push(schema),
            Err(error) => problem = Some(error.to_string()),
        }
    }
    (tools, problem)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_installers_own_folders_are_tried_on_each_system() {
        let variable = |name: &str| match name {
            "HOME" => Some(std::ffi::OsString::from("/home/ann")),
            "ProgramFiles" => Some(std::ffi::OsString::from("C:\\Program Files")),
            _ => None,
        };
        let mac = standard_installs("macos", &variable);
        assert_eq!(mac[0], PathBuf::from("/opt/homebrew/bin/rc-astro"));
        assert!(mac.contains(&PathBuf::from(
            "/home/ann/Applications/RC-Astro/CLI/rc-astro"
        )));
        let linux = standard_installs("linux", &variable);
        assert_eq!(linux[0], PathBuf::from("/home/ann/.local/bin/rc-astro"));
        let windows = standard_installs("windows", &variable);
        assert_eq!(windows.len(), 1);
        assert!(
            windows[0].ends_with("RC-Astro/CLI/rc-astro.exe")
                || windows[0].ends_with("rc-astro.exe")
        );
        // With no home folder, the fixed places are still tried.
        assert_eq!(standard_installs("linux", &|_| None).len(), 2);
    }
}
