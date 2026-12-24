use std::sync::Arc;

use gpui::{Rgba, rgb};

use crate::models::{
    BentoItem, DriveEntry, FolderNode, TileKind, fmt_count, fmt_one_decimal, fmt_size,
};

pub const MAX_TILES: usize = 12;
pub const MIN_FRACTION: f64 = 0.02;
pub const MIN_TILE_W: f64 = 120.0;
pub const MIN_TILE_H: f64 = 80.0;

pub const PALETTE: [(u32, u32); 12] = [
    (0x5B6CFF, 0x8F5BFF),
    (0x00B8A9, 0x0F7BFF),
    (0xFF7A59, 0xFF4D8D),
    (0xF2B33D, 0xFF7F3D),
    (0x2BCB9B, 0x0E9AA7),
    (0xA855F7, 0xEC4899),
    (0x38BDF8, 0x6366F1),
    (0xF43F5E, 0xFB923C),
    (0x7BC62D, 0x12B886),
    (0x14B8A6, 0x3B82F6),
    (0xE879F9, 0x7C3AED),
    (0xFBBF24, 0xEF4444),
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl LayoutRect {
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    pub fn inset(&self, gap: f64) -> Self {
        Self {
            x: self.x + gap,
            y: self.y + gap,
            w: self.w - gap * 2.0,
            h: self.h - gap * 2.0,
        }
    }
}

/// Squarified treemap layout ported directly from `Treemap.cs`.
pub fn layout_treemap(values: &[f64], bounds: LayoutRect) -> Vec<LayoutRect> {
    let n = values.len();
    let mut result = vec![LayoutRect::new(0.0, 0.0, 0.0, 0.0); n];
    if n == 0 || bounds.w <= 0.0 || bounds.h <= 0.0 {
        return Vec::new();
    }

    let total: f64 = values.iter().sum();
    if total <= 0.0 {
        return Vec::new();
    }

    let scale = bounds.w * bounds.h / total;
    let areas: Vec<f64> = values.iter().map(|&v| v * scale).collect();

    let mut rem = bounds;
    let mut i = 0;
    while i < n {
        let side = rem.w.min(rem.h);
        if side <= 0.0 {
            break;
        }
        let mut j = i;
        let mut sum = 0.0;
        let mut best_worst = f64::MAX;

        while j < n {
            let s = sum + areas[j];
            let w = worst(s, areas[i], areas[j], side);
            if j > i && w > best_worst {
                break;
            }
            sum = s;
            best_worst = w;
            j += 1;
        }

        if rem.w >= rem.h {
            let col_w = if rem.h > 0.0 { sum / rem.h } else { 0.0 };
            let mut y = rem.y;
            for k in i..j {
                let h = if col_w > 0.0 { areas[k] / col_w } else { 0.0 };
                result[k] = LayoutRect::new(rem.x, y, col_w, h);
                y += h;
            }
            rem = LayoutRect::new(rem.x + col_w, rem.y, (rem.w - col_w).max(0.0), rem.h);
        } else {
            let row_h = if rem.w > 0.0 { sum / rem.w } else { 0.0 };
            let mut x = rem.x;
            for k in i..j {
                let w = if row_h > 0.0 { areas[k] / row_h } else { 0.0 };
                result[k] = LayoutRect::new(x, rem.y, w, row_h);
                x += w;
            }
            rem = LayoutRect::new(rem.x, rem.y + row_h, rem.w, (rem.h - row_h).max(0.0));
        }

        i = j;
    }

    result
}

fn worst(sum: f64, max: f64, min: f64, side: f64) -> f64 {
    if sum <= 0.0 || min <= 0.0 || side <= 0.0 {
        return f64::MAX;
    }
    let s2 = side * side;
    (s2 * max / (sum * sum)).max((sum * sum) / (s2 * min))
}

pub fn palette_colors(index: usize) -> (Rgba, Rgba) {
    let (a, b) = PALETTE[index % PALETTE.len()];
    (rgb(a), rgb(b))
}

pub fn build_drive_layout(
    drives: &[DriveEntry],
    w: f64,
    h: f64,
) -> (Vec<BentoItem>, Vec<LayoutRect>) {
    let mut items: Vec<BentoItem> = drives
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let used = d.used_space();
            let pct = if d.total_size > 0 {
                used as f64 / d.total_size as f64
            } else {
                0.0
            };
            let pct_whole = (pct * 100.0).round() as u64;
            let (c1, c2) = palette_colors(i);
            BentoItem {
                title: d.title.clone(),
                size_text: fmt_size(used),
                subtitle: format!(
                    "{pct_whole}% used  ·  {} free of {}",
                    fmt_size(d.free_space),
                    fmt_size(d.total_size)
                ),
                tooltip: format!(
                    "{}\nCapacity {}\nUsed {}\nFree {}",
                    d.title,
                    fmt_size(d.total_size),
                    fmt_size(used),
                    fmt_size(d.free_space)
                ),
                value: d.total_size,
                usage: Some(pct),
                kind: TileKind::Disk,
                node: None,
                drive_root: Some(d.root_path.clone()),
                path: Some(d.root_path.clone()),
                c1,
                c2,
                clickable: true,
            }
        })
        .collect();

    items.sort_by_key(|a| std::cmp::Reverse(a.value));
    let values: Vec<f64> = items.iter().map(|it| it.value.max(1) as f64).collect();
    let rects = layout_treemap(&values, LayoutRect::new(0.0, 0.0, w, h));
    (items, rects)
}

pub fn build_folder_layout(node: &FolderNode, w: f64, h: f64) -> (Vec<BentoItem>, Vec<LayoutRect>) {
    let mut kids: Vec<Arc<FolderNode>> = node
        .children
        .iter()
        .filter(|c| c.size > 0)
        .cloned()
        .collect();
    kids.sort_by_key(|a| std::cmp::Reverse(a.size));

    if kids.is_empty() || node.size == 0 {
        return (Vec::new(), Vec::new());
    }

    let mut main = Vec::new();
    let mut rest = Vec::new();
    for k in kids {
        if main.len() < MAX_TILES && (k.size as f64 / node.size as f64) >= MIN_FRACTION {
            main.push(k);
        } else {
            rest.push(k);
        }
    }
    if rest.len() == 1 {
        main.push(rest.remove(0));
    }

    loop {
        let mut items: Vec<BentoItem> = main
            .iter()
            .enumerate()
            .map(|(i, child)| folder_item(child, i, node))
            .collect();
        if !rest.is_empty() {
            items.push(other_item(&rest, node));
        }
        items.sort_by_key(|a| std::cmp::Reverse(a.value));

        let values: Vec<f64> = items.iter().map(|it| it.value.max(1) as f64).collect();
        let rects = layout_treemap(&values, LayoutRect::new(0.0, 0.0, w, h));

        let too_small = rects.iter().any(|r| r.w < MIN_TILE_W || r.h < MIN_TILE_H);
        if !too_small || main.len() <= 1 {
            return (items, rects);
        }

        if let Some(smallest) = main.pop() {
            rest.push(smallest);
        } else {
            return (items, rects);
        }
    }
}

fn folder_item(k: &Arc<FolderNode>, rank: usize, parent: &FolderNode) -> BentoItem {
    let pct = (k.size as f64 / parent.size as f64) * 100.0;
    let pct_str = fmt_one_decimal(pct);
    let (c1, c2) = if k.is_files_bucket {
        (rgb(0x4D556B), rgb(0x363C4E))
    } else {
        palette_colors(rank)
    };
    BentoItem {
        title: k.name.clone(),
        size_text: fmt_size(k.size),
        subtitle: format!("{pct_str}%  ·  {} files", fmt_count(k.file_count)),
        tooltip: format!(
            "{}\n{}  ({pct_str}%)",
            k.full_path.to_string_lossy(),
            fmt_size(k.size)
        ),
        value: k.size,
        usage: None,
        kind: if k.is_files_bucket {
            TileKind::Files
        } else {
            TileKind::Folder
        },
        node: Some(Arc::clone(k)),
        drive_root: None,
        path: Some(k.full_path.clone()),
        c1,
        c2,
        clickable: !k.is_files_bucket && !k.children.is_empty(),
    }
}

fn other_item(rest: &[Arc<FolderNode>], parent: &FolderNode) -> BentoItem {
    let sum: u64 = rest.iter().map(|r| r.size).sum();
    let pct = (sum as f64 / parent.size as f64) * 100.0;
    let pct_str = fmt_one_decimal(pct);
    BentoItem {
        title: format!("Others ({} items)", rest.len()),
        size_text: fmt_size(sum),
        subtitle: format!("{pct_str}%"),
        tooltip: format!("{} small items\n{}", rest.len(), fmt_size(sum)),
        value: sum,
        usage: None,
        kind: TileKind::Other,
        node: None,
        drive_root: None,
        path: None,
        c1: rgb(0x2E3344),
        c2: rgb(0x242836),
        clickable: false,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn test_squarified_treemap_preserves_total_area() {
        let values = vec![60.0, 20.0, 15.0, 5.0];
        let bounds = LayoutRect::new(0.0, 0.0, 1000.0, 600.0);
        let rects = layout_treemap(&values, bounds);
        assert_eq!(rects.len(), 4);

        let total_area: f64 = rects.iter().map(|r| r.w * r.h).sum();
        assert!((total_area - 600_000.0).abs() < 1e-6);
        assert!((rects[0].w * rects[0].h - 360_000.0).abs() < 1e-6);
    }

    #[test]
    fn test_folder_layout_groups_small_items_into_others() {
        let mut children = Vec::new();
        children.push(Arc::new(FolderNode {
            name: "Huge".into(),
            full_path: PathBuf::from("/root/Huge"),
            size: 950,
            file_count: 10,
            is_files_bucket: false,
            children: vec![Arc::new(FolderNode {
                name: "Inner".into(),
                full_path: PathBuf::from("/root/Huge/Inner"),
                size: 950,
                file_count: 10,
                is_files_bucket: false,
                children: Vec::new(),
            })],
        }));
        for idx in 0..5 {
            children.push(Arc::new(FolderNode {
                name: format!("Tiny{idx}"),
                full_path: PathBuf::from(format!("/root/Tiny{idx}")),
                size: 10,
                file_count: 1,
                is_files_bucket: false,
                children: Vec::new(),
            }));
        }

        let root = FolderNode {
            name: "root".into(),
            full_path: PathBuf::from("/root"),
            size: 1000,
            file_count: 15,
            is_files_bucket: false,
            children,
        };

        let (items, rects) = build_folder_layout(&root, 1000.0, 600.0);
        assert_eq!(items.len(), 2);
        assert_eq!(rects.len(), 2);
        assert_eq!(items[0].title, "Huge");
        assert!(items[0].clickable);
        assert_eq!(items[1].title, "Others (5 items)");
        assert_eq!(items[1].kind, TileKind::Other);
        assert!(!items[1].clickable);
    }
}
