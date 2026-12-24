use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use gpui::Rgba;
use sysinfo::{DiskKind, Disks};

#[derive(Debug, Clone)]
pub struct FolderNode {
    pub name: String,
    pub full_path: PathBuf,
    pub size: u64,
    pub file_count: u64,
    pub is_files_bucket: bool,
    pub children: Vec<Arc<FolderNode>>,
}

#[derive(Debug)]
pub struct ScanContext {
    pub files: AtomicU64,
    pub bytes: AtomicU64,
    dirs: AtomicU64,
    pub current_path: Mutex<String>,
    pub cancelled: AtomicBool,
}

impl Default for ScanContext {
    fn default() -> Self {
        Self::new()
    }
}

impl ScanContext {
    pub fn new() -> Self {
        Self {
            files: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            dirs: AtomicU64::new(0),
            current_path: Mutex::new(String::new()),
            cancelled: AtomicBool::new(false),
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn set_current_path(&self, path: &Path) {
        if (self.dirs.fetch_add(1, Ordering::Relaxed) & 0x7F) == 0
            && let Ok(mut guard) = self.current_path.try_lock()
        {
            *guard = path.to_string_lossy().into_owned();
        }
    }

    pub fn snapshot(&self) -> (u64, u64, String) {
        let files = self.files.load(Ordering::Relaxed);
        let bytes = self.bytes.load(Ordering::Relaxed);
        let path = self
            .current_path
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        (files, bytes, path)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TileKind {
    Disk,
    Folder,
    Files,
    Other,
}

#[derive(Debug, Clone)]
pub struct BentoItem {
    pub title: String,
    pub size_text: String,
    pub subtitle: String,
    pub tooltip: String,
    pub value: u64,
    pub usage: Option<f64>,
    pub kind: TileKind,
    pub node: Option<Arc<FolderNode>>,
    pub drive_root: Option<PathBuf>,
    pub path: Option<PathBuf>,
    pub c1: Rgba,
    pub c2: Rgba,
    pub clickable: bool,
}

#[derive(Debug, Clone)]
pub struct DriveEntry {
    pub title: String,
    pub root_path: PathBuf,
    pub total_size: u64,
    pub free_space: u64,
}

impl DriveEntry {
    pub fn used_space(&self) -> u64 {
        self.total_size.saturating_sub(self.free_space)
    }
}

pub fn normalize_cache_key(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if cfg!(windows) {
        raw.to_ascii_lowercase()
    } else {
        raw.into_owned()
    }
}

pub fn load_drives() -> Vec<DriveEntry> {
    let Ok(disks) = Disks::new_with_refreshed_list() else {
        return Vec::new();
    };
    let mut seen_mounts = HashSet::new();
    #[cfg(not(windows))]
    let mut seen_devices = HashSet::new();

    let mut entries = Vec::new();
    for disk in &disks {
        let total_size = disk.total_space();
        if total_size == 0 {
            continue;
        }

        // Skip optical / CD-ROM style pseudo-filesystems matching `DriveType != CDRom`.
        let fs = disk.file_system().to_string_lossy().to_ascii_lowercase();
        if matches!(
            fs.as_str(),
            "iso9660" | "udf" | "cdfs" | "squashfs" | "devtmpfs" | "proc" | "sysfs"
        ) {
            continue;
        }
        if matches!(disk.kind(), DiskKind::Unknown(_)) && total_size == 0 {
            continue;
        }

        let mount = disk.mount_point().to_path_buf();
        if !seen_mounts.insert(mount.clone()) {
            continue;
        }

        // On Unix/container systems bind mounts often repeat the same block device multiple times.
        #[cfg(not(windows))]
        {
            let dev_name = disk.name().to_string_lossy().into_owned();
            if !dev_name.is_empty() && mount != Path::new("/") && !seen_devices.insert(dev_name) {
                continue;
            }
            if mount == Path::new("/") {
                let dev_root = disk.name().to_string_lossy().into_owned();
                if !dev_root.is_empty() {
                    seen_devices.insert(dev_root);
                }
            }
        }

        if std::fs::metadata(&mount).is_err() {
            continue;
        }

        let free_space = disk.available_space().min(total_size);
        let raw_label = disk.name().to_string_lossy().trim().to_string();
        let title = format_drive_title(&raw_label, &mount);

        entries.push(DriveEntry {
            title,
            root_path: mount,
            total_size,
            free_space,
        });
    }

    entries
}

pub fn format_drive_title(volume_label: &str, mount: &Path) -> String {
    let mount_str = mount.to_string_lossy();
    let trimmed_mount = mount_str.trim_end_matches('\\');

    if cfg!(windows) {
        let label = if volume_label.is_empty() {
            "Local Disk"
        } else {
            volume_label
        };
        let display_mount = if trimmed_mount.is_empty() {
            mount_str.as_ref()
        } else {
            trimmed_mount
        };
        format!("{label} ({display_mount})")
    } else {
        let display_mount = if mount_str.is_empty() {
            "/"
        } else {
            mount_str.as_ref()
        };
        let looks_like_dev_path = volume_label.starts_with("/dev/");
        let label =
            if volume_label.is_empty() || looks_like_dev_path || volume_label == display_mount {
                if display_mount == "/" {
                    "Local Disk"
                } else {
                    mount
                        .file_name()
                        .and_then(|s| s.to_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or("Local Disk")
                }
            } else {
                volume_label
            };
        format!("{label} ({display_mount})")
    }
}

pub fn crumb_display_name(node: &FolderNode) -> String {
    let trimmed = node.name.trim_end_matches('\\');
    if trimmed.is_empty() {
        node.name.clone()
    } else {
        trimmed.to_string()
    }
}

pub fn file_manager_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "Explorer"
    } else if cfg!(target_os = "macos") {
        "Finder"
    } else {
        "File Manager"
    }
}

pub fn fmt_size(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut v = bytes as f64;
    let mut i = 0usize;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} B")
    } else {
        format!("{} {}", fmt_one_decimal(v), UNITS[i])
    }
}

/// Formats a floating-point number matching C#'s `0.#` specifier (up to 1 decimal place, no trailing `.0`).
pub fn fmt_one_decimal(v: f64) -> String {
    let tenths = (v * 10.0).round() as i64;
    let whole = tenths / 10;
    let frac = (tenths % 10).abs();
    if frac == 0 {
        format!("{whole}")
    } else {
        format!("{whole}.{frac}")
    }
}

/// Formats an integer with comma thousands separators matching C#'s `:N0`.
pub fn fmt_count(n: u64) -> String {
    let s = n.to_string();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (idx, &ch) in bytes.iter().enumerate() {
        if idx > 0 && (bytes.len() - idx).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fmt_size_matches_wpf() {
        assert_eq!(fmt_size(0), "0 B");
        assert_eq!(fmt_size(512), "512 B");
        assert_eq!(fmt_size(1024), "1 KB");
        assert_eq!(fmt_size(1536), "1.5 KB");
        assert_eq!(fmt_size(1024 * 1024 * 10), "10 MB");
        assert_eq!(fmt_size(1_610_612_736), "1.5 GB");
    }

    #[test]
    fn test_fmt_count_thousands() {
        assert_eq!(fmt_count(0), "0");
        assert_eq!(fmt_count(999), "999");
        assert_eq!(fmt_count(1_000), "1,000");
        assert_eq!(fmt_count(1_234_567), "1,234,567");
    }
}
