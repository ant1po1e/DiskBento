use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use rayon::prelude::*;

use crate::models::{FolderNode, ScanContext};

pub fn scan(root_path: &Path, ctx: &ScanContext) -> Option<Arc<FolderNode>> {
    let name = root_path.to_string_lossy().into_owned();
    let root = scan_dir(root_path, name, ctx, 0);
    if ctx.is_cancelled() {
        None
    } else {
        Some(Arc::new(root))
    }
}

fn scan_dir(dir: &Path, name: String, ctx: &ScanContext, depth: usize) -> FolderNode {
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

    let mut own_size = 0u64;
    let mut own_count = 0u64;
    let mut sub_dirs: Vec<(PathBuf, String)> = Vec::new();

    if let Ok(entries) = fs::read_dir(dir) {
        for entry_res in entries {
            if ctx.is_cancelled() {
                return node;
            }
            let Ok(entry) = entry_res else {
                continue;
            };
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() || is_reparse_point(&entry) {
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
    }

    ctx.files.fetch_add(own_count, Ordering::Relaxed);
    ctx.bytes.fetch_add(own_size, Ordering::Relaxed);

    let kids: Vec<Arc<FolderNode>> = if depth < 2 && sub_dirs.len() > 1 {
        sub_dirs
            .into_par_iter()
            .map(|(path, child_name)| Arc::new(scan_dir(&path, child_name, ctx, depth + 1)))
            .collect()
    } else {
        sub_dirs
            .into_iter()
            .map(|(path, child_name)| Arc::new(scan_dir(&path, child_name, ctx, depth + 1)))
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

#[cfg(windows)]
fn is_reparse_point(entry: &fs::DirEntry) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    entry
        .metadata()
        .map(|m| (m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0)
        .unwrap_or(false)
}

#[cfg(not(windows))]
fn is_reparse_point(_entry: &fs::DirEntry) -> bool {
    false
}

#[cfg(test)]
mod tests {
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
