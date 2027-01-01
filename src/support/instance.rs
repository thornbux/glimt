//! Who this Glimt is among those that run: the ID in the names of its sockets, logs and hidden
//! files.

/// Found once (`find`), because every new thumbnail asks.
static INSTANCE_ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Finds it once, before any thread starts. `flatpak_info` gives the text of a Flatpak's
/// /.flatpak-info.
pub(crate) fn find(flatpak_info: impl FnOnce() -> Option<String>) {
    INSTANCE_ID.get_or_init(|| instance_id_from(flatpak_info().as_deref(), std::process::id()));
}

/// `info` is the text of a Flatpak's /.flatpak-info. The name goes into the names of files and
/// sockets, so the Flatpak's instance ID keeps only letters, digits, `-` and `_`, and at most 64 of
/// them, so that a crafted file cannot put a log in another folder or give it a hidden name.
fn instance_id_from(info: Option<&str>, pid: u32) -> String {
    let instance = info.and_then(|i| i.lines().find_map(|l| l.strip_prefix("instance-id=")));
    let is_plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    let name_part = |i: &str| -> String {
        (i.chars().take(64))
            .map(|c| if is_plain(c) { c } else { '_' })
            .collect()
    };
    instance.map_or_else(|| pid.to_string(), |i| format!("{}-{pid}", name_part(i)))
}

/// Its process ID, and in a Flatpak, where every instance can have the same process ID, the Flatpak
/// instance ID too (a new window from Ctrl+N shares the instance).
pub fn instance_id() -> &'static str {
    INSTANCE_ID.get_or_init(|| std::process::id().to_string())
}

#[cfg(test)]
mod tests {
    /// It goes into the names of logs and sockets. Risk: a crafted one with a `/`, a dot or a
    /// control character.
    #[test]
    fn an_instance_id_is_a_plain_name_part() {
        let info = "[Instance]\ninstance-id=../a/b\u{1}.c\n";
        assert_eq!(super::instance_id_from(Some(info), 7), "___a_b__c-7");
        let info = "instance-id=1234\n";
        assert_eq!(super::instance_id_from(Some(info), 7), "1234-7");
        assert_eq!(super::instance_id_from(None, 7), "7");
        let long = format!("instance-id={}", "x".repeat(300));
        assert_eq!(super::instance_id_from(Some(&long), 7).len(), 66);
    }
}
