//! Which ConPTY hosts the terminals. The one in Windows 10 does not pass a program's mouse and
//! alternate screen requests on, so there a newer one, shipped in `conpty/` beside the exe, takes
//! its place. A subfolder, because `portable-pty` would load a DLL right beside the exe everywhere.

use std::sync::OnceLock;

/// First Windows 11 build. From here on the system ConPTY is current enough.
const WINDOWS_11: u32 = 22000;

#[cfg(windows)]
const CHOICE_ENV: &str = "AGENTORY_CONPTY";

/// Whether the bundled ConPTY is in use. Decided on the first call, which has to come before the
/// first pseudo-terminal is opened: `portable-pty` picks its DLL then and keeps it.
pub fn use_bundled() -> bool {
    static IN_USE: OnceLock<bool> = OnceLock::new();
    *IN_USE.get_or_init(load)
}

pub fn system_forwards_modes() -> bool {
    !cfg!(windows) || !wants_bundled(build(), None)
}

fn build() -> Option<u32> {
    sysinfo::System::kernel_version()?.trim().parse().ok()
}

fn wants_bundled(build: Option<u32>, choice: Option<&str>) -> bool {
    match choice {
        Some("bundled") => true,
        Some("system") => false,
        _ => build.is_some_and(|build| build < WINDOWS_11),
    }
}

#[cfg(windows)]
fn load() -> bool {
    use windows::Win32::System::LibraryLoader::{
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    use windows::core::HSTRING;

    let choice = std::env::var(CHOICE_ENV).ok();
    if !wants_bundled(build(), choice.as_deref()) {
        tracing::info!("using the system ConPTY");
        return false;
    }
    let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join("conpty")))
    else {
        tracing::warn!("using the system ConPTY: the folder of the exe is unknown");
        return false;
    };
    let dll = dir.join("conpty.dll");
    // Without its host beside it, `conpty.dll` silently starts the system one.
    if !dll.is_file() || !dir.join("OpenConsole.exe").is_file() {
        tracing::warn!(
            "using the system ConPTY: the bundled one is missing from {}",
            dir.display()
        );
        return false;
    }
    // Never freed: `portable-pty` asks for `conpty.dll` by name and gets this copy.
    let loaded = unsafe {
        LoadLibraryExW(
            &HSTRING::from(dll.as_os_str()),
            None,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    };
    match loaded {
        Ok(_) => {
            tracing::info!("using the bundled ConPTY: {}", dll.display());
            true
        }
        Err(e) => {
            tracing::warn!(
                "using the system ConPTY: could not load {}: {e}",
                dll.display()
            );
            false
        }
    }
}

#[cfg(not(windows))]
fn load() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_host_is_for_windows_10() {
        assert!(wants_bundled(Some(19045), None));
        assert!(!wants_bundled(Some(22000), None));
        assert!(!wants_bundled(Some(26300), None));
        assert!(!wants_bundled(None, None));
    }

    #[test]
    fn the_variable_overrides_the_build() {
        assert!(wants_bundled(Some(26300), Some("bundled")));
        assert!(!wants_bundled(Some(19045), Some("system")));
        assert!(wants_bundled(Some(19045), Some("something else")));
    }
}
