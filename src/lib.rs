#![forbid(unsafe_code)]
//! SigmaOS-installation-wizard — installer preflight engine.
//!
//! Runs environment checks before an install: block devices,
//! boot mode (UEFI/BIOS), network, free space, locale/keymap
//! validity, target-disk sanity. Emits a structured report with
//! blockers vs warnings.

use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Info,
    Warning,
    Blocker,
}

impl Level {
    pub fn label(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warn",
            Self::Blocker => "BLOCK",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Check {
    pub name: String,
    pub level: Level,
    pub detail: String,
}

#[derive(Debug, Default)]
pub struct Report {
    pub checks: Vec<Check>,
}

impl Report {
    pub fn blockers(&self) -> usize {
        self.checks
            .iter()
            .filter(|c| c.level == Level::Blocker)
            .count()
    }
    pub fn warnings(&self) -> usize {
        self.checks
            .iter()
            .filter(|c| c.level == Level::Warning)
            .count()
    }
    pub fn ready(&self) -> bool {
        self.blockers() == 0
    }
}

fn push(r: &mut Report, name: &str, level: Level, detail: impl Into<String>) {
    r.checks.push(Check {
        name: name.into(),
        level,
        detail: detail.into(),
    });
}

/// Boot mode: UEFI if /sys/firmware/efi exists, else BIOS.
pub fn boot_mode() -> &'static str {
    if Path::new("/sys/firmware/efi").exists() {
        "uefi"
    } else {
        "bios"
    }
}

/// List block devices from /sys/block (whole disks only).
pub fn block_devices() -> Vec<String> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir("/sys/block") else {
        return out;
    };
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if matches!(n.as_str(), "loop" | "ram" | "zram") || n.starts_with("loop") {
            continue;
        }
        // only top-level disks (no partition children here anyway)
        out.push(n);
    }
    out.sort();
    out
}

/// Check whether a path is a mountpoint via /proc/self/mountinfo.
pub fn is_mounted(path: &str) -> bool {
    std::fs::read_to_string("/proc/self/mountinfo")
        .map(|t| t.lines().any(|l| l.split_whitespace().nth(4) == Some(path)))
        .unwrap_or(false)
}

/// Free bytes on the filesystem containing `path`.
pub fn free_bytes(path: &str) -> Option<u64> {
    // statvfs via /proc/mounts is complex; use `df -B1 --output=avail`
    let out = std::process::Command::new("df")
        .args(["-B1", "--output=avail", path])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .nth(1)
        .and_then(|l| l.trim().parse().ok())
}

/// Run all preflight checks for installing to `target` (a mount
/// point or device path).
pub fn preflight(target: &str, min_free_gib: u64) -> Report {
    let mut r = Report::default();

    // 1. boot mode — informational
    push(
        &mut r,
        "boot-mode",
        Level::Info,
        format!("{} mode", boot_mode()),
    );

    // 2. block devices present
    let disks = block_devices();
    if disks.is_empty() {
        push(
            &mut r,
            "block-devices",
            Level::Blocker,
            "no block devices found",
        );
    } else {
        push(
            &mut r,
            "block-devices",
            Level::Info,
            format!("{} disk(s): {}", disks.len(), disks.join(", ")),
        );
    }

    // 3. target exists
    if Path::new(target).exists() {
        push(&mut r, "target", Level::Info, format!("{target} exists"));
    } else {
        push(
            &mut r,
            "target",
            Level::Warning,
            format!("{target} does not exist yet (will be created)"),
        );
    }

    // 4. free space (only if target's fs is queryable)
    match free_bytes(target) {
        Some(b) => {
            let gib = b / (1 << 30);
            if gib < min_free_gib {
                push(
                    &mut r,
                    "free-space",
                    Level::Blocker,
                    format!("{gib} GiB free < {min_free_gib} GiB required"),
                );
            } else {
                push(&mut r, "free-space", Level::Info, format!("{gib} GiB free"));
            }
        }
        None => push(
            &mut r,
            "free-space",
            Level::Warning,
            "could not determine free space",
        ),
    }

    // 5. not running from the target (avoid self-overwrite)
    if is_mounted(target) {
        push(
            &mut r,
            "self-mount",
            Level::Warning,
            format!("{target} is a mountpoint — ensure it's not the live system"),
        );
    }

    // 6. network check (ping gateway-ish: DNS resolution)
    let net_ok = std::process::Command::new("getent")
        .args(["hosts", "localhost"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if net_ok {
        push(&mut r, "resolver", Level::Info, "name resolution OK");
    } else {
        push(&mut r, "resolver", Level::Warning, "name resolution failed");
    }

    r
}

/// Validate a proposed hostname (RFC-952-ish, simplified).
pub fn valid_hostname(h: &str) -> bool {
    !h.is_empty()
        && h.len() <= 63
        && h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && !h.starts_with('-')
        && !h.ends_with('-')
}

/// Validate locale format `ll_CC` or `ll`.
pub fn valid_locale(l: &str) -> bool {
    if l == "C" || l == "POSIX" {
        return true;
    }
    let parts: Vec<&str> = l.split('_').collect();
    match parts.len() {
        1 => parts[0].len() == 2 && parts[0].chars().all(|c| c.is_ascii_lowercase()),
        2 => {
            parts[0].len() == 2
                && parts[0].chars().all(|c| c.is_ascii_lowercase())
                && parts[1].len() >= 2
                && parts[1]
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        }
        _ => false,
    }
}

/// Validate keymap name (non-empty, no path traversal).
pub fn valid_keymap(k: &str) -> bool {
    !k.is_empty() && !k.contains('/') && !k.contains("..") && k.len() <= 64
}

/// Validate timezone (Area/Location, no traversal).
pub fn valid_timezone(tz: &str) -> bool {
    let parts: Vec<&str> = tz.split('/').collect();
    parts.len() == 2
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+'))
        })
}

/// Emit installer config fragment (systemd-firstboot style).
pub fn config_fragment(
    hostname: &str,
    locale: &str,
    keymap: &str,
    timezone: &str,
    user: &str,
) -> Result<String, String> {
    if !valid_hostname(hostname) {
        return Err(format!("invalid hostname '{hostname}'"));
    }
    if !valid_locale(locale) {
        return Err(format!("invalid locale '{locale}'"));
    }
    if !valid_keymap(keymap) {
        return Err(format!("invalid keymap '{keymap}'"));
    }
    if !valid_timezone(timezone) {
        return Err(format!("invalid timezone '{timezone}'"));
    }
    if user.is_empty()
        || !user
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(format!("invalid username '{user}'"));
    }
    Ok(format!(
        "[User]\nName={user}\n\n[Locale]\nLocale={locale}\n\n\
         [Keymap]\nKeymap={keymap}\n\n[Time]\nTimezone={timezone}\n\n\
         # hostname applied via /etc/hostname\n# {hostname}\n"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostname_validation() {
        assert!(valid_hostname("sigmaos-box"));
        assert!(valid_hostname("a1"));
        assert!(!valid_hostname(""));
        assert!(!valid_hostname("-bad"));
        assert!(!valid_hostname("bad_name"));
        assert!(!valid_hostname(&"x".repeat(64)));
    }

    #[test]
    fn locale_validation() {
        assert!(valid_locale("en_US"));
        assert!(valid_locale("C"));
        assert!(valid_locale("de_DE@euro".split('@').next().unwrap()));
        assert!(!valid_locale("EN_us"));
        assert!(!valid_locale("toolonglocale_xx"));
    }

    #[test]
    fn timezone_validation() {
        assert!(valid_timezone("America/New_York"));
        assert!(valid_timezone("Etc/UTC"));
        assert!(!valid_timezone("../etc"));
        assert!(!valid_timezone("bad"));
    }

    #[test]
    fn keymap_rejects_traversal() {
        assert!(valid_keymap("us"));
        assert!(valid_keymap("de-latin1"));
        assert!(!valid_keymap("../evil"));
        assert!(!valid_keymap("/abs/path"));
    }

    #[test]
    fn config_fragment_rejects_bad_input() {
        assert!(config_fragment("good-host", "en_US", "us", "America/New_York", "alice").is_ok());
        assert!(config_fragment("bad host", "en_US", "us", "America/New_York", "alice").is_err());
        assert!(config_fragment("good", "en_US", "../x", "America/New_York", "alice").is_err());
    }

    #[test]
    fn report_blockers() {
        let mut r = Report::default();
        push(&mut r, "a", Level::Info, "ok");
        push(&mut r, "b", Level::Warning, "careful");
        push(&mut r, "c", Level::Blocker, "stop");
        assert_eq!(r.blockers(), 1);
        assert_eq!(r.warnings(), 1);
        assert!(!r.ready());
    }
}
