use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use rayon::prelude::*;

use crate::models::{FolderNode, ScanContext};

pub fn scan(root_path: &Path, ctx: &ScanContext) -> Option<Arc<FolderNode>> {
    let name = root_path.to_string_lossy().into_owned();
    let root = scan_dir(root_path, name, ctx);
    if ctx.is_cancelled() {
        None
    } else {
        Some(Arc::new(root))
    }
}

fn scan_dir(dir: &Path, name: String, ctx: &ScanContext) -> FolderNode {
    let mut node = FolderNode {
        name,
        full_path: dir.to_path_buf(),
        size: 0,
        file_count: 0,
        is_files_bucket: false,
        children: Vec::new(),
    };

    if ctx.is_cancelled() {
        return node;
    }

    ctx.set_current_path(dir);

    let (own_size, own_count, sub_dirs) = read_dir_entries(dir, ctx);
    if ctx.is_cancelled() {
        return node;
    }

    if own_count > 0 {
        ctx.files.fetch_add(own_count, Ordering::Relaxed);
    }
    if own_size > 0 {
        ctx.bytes.fetch_add(own_size, Ordering::Relaxed);
    }

    let kids: Vec<Arc<FolderNode>> = if sub_dirs.len() > 1 {
        sub_dirs
            .into_par_iter()
            .map(|(path, child_name)| Arc::new(scan_dir(&path, child_name, ctx)))
            .collect()
    } else {
        sub_dirs
            .into_iter()
            .map(|(path, child_name)| Arc::new(scan_dir(&path, child_name, ctx)))
            .collect()
    };

    let kids_size: u64 = kids.iter().map(|k| k.size).sum();
    let kids_files: u64 = kids.iter().map(|k| k.file_count).sum();

    let has_subdirs = !kids.is_empty();
    node.children = kids;

    if own_size > 0 && has_subdirs {
        node.children.push(Arc::new(FolderNode {
            name: "Files in this folder".to_string(),
            full_path: dir.to_path_buf(),
            size: own_size,
            file_count: own_count,
            is_files_bucket: true,
            children: Vec::new(),
        }));
    }

    node.size = own_size.saturating_add(kids_size);
    node.file_count = own_count.saturating_add(kids_files);
    node
}

/// Fast Windows directory enumeration using `FindFirstFileExW` with `FindExInfoBasic` and
/// `FIND_FIRST_EX_LARGE_FETCH`. Reads file sizes and reparse-point attributes directly from
/// `WIN32_FIND_DATAW` with zero per-file `metadata()` syscalls and never follows junctions or
/// symlinks.
#[cfg(windows)]
fn read_dir_entries(dir: &Path, ctx: &ScanContext) -> (u64, u64, Vec<(PathBuf, String)>) {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FIND_FIRST_EX_LARGE_FETCH,
        FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
        WIN32_FIND_DATAW,
    };

    struct FindHandle(HANDLE);
    impl Drop for FindHandle {
        fn drop(&mut self) {
            // SAFETY: `self.0` is a valid search handle returned by `FindFirstFileExW`.
            unsafe {
                FindClose(self.0);
            }
        }
    }

    let pattern = build_windows_search_pattern(dir);
    let mut find_data = WIN32_FIND_DATAW::default();

    // SAFETY: `pattern` is NUL-terminated UTF-16 and `find_data` is a valid writable struct.
    let raw_handle = unsafe {
        FindFirstFileExW(
            pattern.as_ptr(),
            FindExInfoBasic,
            (&mut find_data as *mut WIN32_FIND_DATAW).cast(),
            FindExSearchNameMatch,
            std::ptr::null(),
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };

    if raw_handle == INVALID_HANDLE_VALUE {
        return (0, 0, Vec::new());
    }
    let handle = FindHandle(raw_handle);

    let mut own_size = 0u64;
    let mut own_count = 0u64;
    let mut sub_dirs = Vec::new();
    let mut seen = 0u32;

    loop {
        if (seen & 0x1FF) == 0 && ctx.is_cancelled() {
            break;
        }
        seen = seen.wrapping_add(1);

        let attrs = find_data.dwFileAttributes;
        if (attrs & FILE_ATTRIBUTE_REPARSE_POINT) == 0 {
            if (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0 {
                let name_len = find_data
                    .cFileName
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(find_data.cFileName.len());
                let name_slice = &find_data.cFileName[..name_len];

                let is_dot =
                    name_slice == [b'.' as u16] || name_slice == [b'.' as u16, b'.' as u16];
                if !is_dot && !name_slice.is_empty() {
                    let os_name = OsString::from_wide(name_slice);
                    let child_name = os_name.to_string_lossy().into_owned();
                    sub_dirs.push((dir.join(&os_name), child_name));
                }
            } else {
                let file_size =
                    ((find_data.nFileSizeHigh as u64) << 32) | (find_data.nFileSizeLow as u64);
                own_size = own_size.saturating_add(file_size);
                own_count += 1;
            }
        }

        // SAFETY: `handle.0` is valid and `find_data` is a valid writable `WIN32_FIND_DATAW`.
        let has_next = unsafe { FindNextFileW(handle.0, &mut find_data) };
        if has_next == 0 {
            break;
        }
    }

    (own_size, own_count, sub_dirs)
}

#[cfg(windows)]
fn build_windows_search_pattern(dir: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;

    let mut wide: Vec<u16> = Vec::with_capacity(dir.as_os_str().len() + 8);
    let raw: Vec<u16> = dir.as_os_str().encode_wide().collect();

    const BACKSLASH: u16 = b'\\' as u16;
    const SLASH: u16 = b'/' as u16;
    const QUESTION: u16 = b'?' as u16;
    const ASTERISK: u16 = b'*' as u16;

    let already_prefixed = raw.len() >= 4
        && raw[0] == BACKSLASH
        && raw[1] == BACKSLASH
        && raw[2] == QUESTION
        && raw[3] == BACKSLASH;

    if already_prefixed {
        wide.extend_from_slice(&raw);
    } else if raw.len() >= 2 && raw[0] == BACKSLASH && raw[1] == BACKSLASH {
        // UNC path \\server\share -> \\?\UNC\server\share\*
        wide.extend("\\\\?\\UNC\\".encode_utf16());
        wide.extend(
            raw[2..]
                .iter()
                .map(|&c| if c == SLASH { BACKSLASH } else { c }),
        );
    } else if dir.is_absolute() {
        wide.extend("\\\\?\\".encode_utf16());
        wide.extend(raw.iter().map(|&c| if c == SLASH { BACKSLASH } else { c }));
    } else {
        wide.extend_from_slice(&raw);
    }

    if wide.last().copied() != Some(BACKSLASH) {
        wide.push(BACKSLASH);
    }
    wide.push(ASTERISK);
    wide.push(0);
    wide
}

#[cfg(not(windows))]
fn read_dir_entries(dir: &Path, ctx: &ScanContext) -> (u64, u64, Vec<(PathBuf, String)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (0, 0, Vec::new());
    };

    let mut own_size = 0u64;
    let mut own_count = 0u64;
    let mut sub_dirs = Vec::new();
    let mut seen = 0u32;

    for entry_res in entries {
        if (seen & 0x1FF) == 0 && ctx.is_cancelled() {
            break;
        }
        seen = seen.wrapping_add(1);

        let Ok(entry) = entry_res else {
            continue;
        };
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }

        if file_type.is_dir() {
            let child_name = entry.file_name().to_string_lossy().into_owned();
            sub_dirs.push((entry.path(), child_name));
        } else if file_type.is_file()
            && let Ok(meta) = entry.metadata()
        {
            own_size = own_size.saturating_add(meta.len());
            own_count += 1;
        }
    }

    (own_size, own_count, sub_dirs)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn test_scanner_creates_files_bucket_and_aggregates_sizes() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        fs::write(root.join("root_a.bin"), vec![0u8; 400]).unwrap();
        fs::write(root.join("root_b.bin"), vec![0u8; 600]).unwrap();

        let sub = root.join("SubFolder");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("sub.bin"), vec![0u8; 2000]).unwrap();

        let ctx = ScanContext::new();
        let tree = scan(root, &ctx).expect("scan succeeded");

        assert_eq!(tree.size, 3000);
        assert_eq!(tree.file_count, 3);
        assert_eq!(tree.children.len(), 2);
        assert!(
            tree.children
                .iter()
                .any(|c| c.is_files_bucket && c.size == 1000 && c.file_count == 2)
        );
        assert!(
            tree.children
                .iter()
                .any(|c| c.name == "SubFolder" && c.size == 2000 && c.file_count == 1)
        );
    }

    #[test]
    fn test_scanner_cancellation_returns_none() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let ctx = ScanContext::new();
        ctx.cancel();
        assert!(scan(tmp.path(), &ctx).is_none());
    }
}
