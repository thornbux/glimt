//! The folders the XDG variables name, and whether Glimt runs in a Flatpak, where they point into
//! the sandbox.

use std::path::PathBuf;

/// Programs run on the host there through flatpak-spawn, portals stand in for some of them, and the
/// XDG folders point into the sandbox. This is the one way it is asked, also in a build without the
/// portals.
pub(crate) fn in_flatpak() -> bool {
    std::env::var_os("FLATPAK_ID").is_some()
}

/// The folder `app` under the XDG folder `var` (such as XDG_DATA_HOME), or under `home_fallback` in
/// the home. In a Flatpak the XDG folders point into the sandbox, so the host's own come from
/// HOST_XDG_*. The shared thumbnail cache and the trash are the host's.
pub fn host_xdg_dir(var: &str, home_fallback: &str, app: &str) -> Option<PathBuf> {
    let flatpak = in_flatpak();
    xdg_dir(&host_var(var, flatpak), home_fallback, app)
}

/// The variable that names the host's XDG folder: HOST_ before it in a Flatpak.
fn host_var(var: &str, flatpak: bool) -> String {
    match flatpak {
        true => format!("HOST_{var}"),
        false => var.to_owned(),
    }
}

pub fn xdg_dir(var: &str, home_fallback: &str, app: &str) -> Option<PathBuf> {
    // Tests have a home of their own, or an App made in a test would remove the user's recent list.
    #[cfg(test)]
    return {
        let _ = var;
        Some(test_home().join(home_fallback).join(app))
    };
    #[cfg(not(test))]
    return xdg_base(
        std::env::var_os(var),
        std::env::var_os("HOME"),
        home_fallback,
    )
    .map(|base| base.join(app));
}

/// From an XDG variable's value `set`, or else `home` joined with `home_fallback`. A relative
/// folder is ignored, as the XDG spec says. An empty $XDG_DATA_HOME would otherwise be the current
/// folder, where a downloaded folder could hold tools and added formats.
fn xdg_base(
    set: Option<std::ffi::OsString>,
    home: Option<std::ffi::OsString>,
    home_fallback: &str,
) -> Option<PathBuf> {
    (set.map(PathBuf::from))
        .filter(|p| p.is_absolute())
        .or_else(|| home.map(|h| PathBuf::from(h).join(home_fallback)))
        .filter(|p| p.is_absolute())
}

/// Under the temporary folder, for every XDG folder. There is one for every run, so what a test
/// leaves there is never more than one tree. The files in it have names of their own.
#[cfg(test)]
pub fn test_home() -> PathBuf {
    std::env::temp_dir().join("glimt-test-home")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    /// In a Flatpak the variable itself points into the sandbox.
    #[test]
    fn names_the_hosts_xdg_folder() {
        assert_eq!(super::host_var("XDG_DATA_HOME", true), "HOST_XDG_DATA_HOME");
        assert_eq!(super::host_var("XDG_DATA_HOME", false), "XDG_DATA_HOME");
    }

    /// One that is relative or empty is passed over for the home folder's default. With no absolute
    /// folder at all there is none.
    #[test]
    fn xdg_folders_are_absolute() {
        let base = |set: Option<&str>, home: Option<&str>| {
            super::xdg_base(set.map(Into::into), home.map(Into::into), ".local/share")
        };
        let home = Some("/home/u");
        let default = Some(PathBuf::from("/home/u/.local/share"));
        assert_eq!(base(Some("/data"), home), Some("/data".into()));
        assert_eq!(base(Some(""), home), default);
        assert_eq!(base(Some("share"), home), default);
        assert_eq!(base(None, home), default);
        assert_eq!(base(Some(""), Some("relative")), None);
    }
}
