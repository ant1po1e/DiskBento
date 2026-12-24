use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    Anchor, Animation, AnimationExt as _, AnyElement, AnyView, App, ColorSpace, Context,
    FocusHandle, FontWeight, KeyBinding, MouseButton, MouseDownEvent, Pixels, Point, Render,
    SharedString, Size, Stateful, Task, Window, actions, anchored, deferred, div, ease_in_out,
    linear_color_stop, linear_gradient, prelude::*, px, relative, rgb, rgba, svg,
};

use crate::assets::FOLDER_OPEN_ICON_PATH;
use crate::models::{
    BentoItem, DriveEntry, FolderNode, ScanContext, TileKind, crumb_display_name,
    file_manager_name, fmt_count, fmt_size, load_drives, normalize_cache_key,
};
use crate::responsive_box::responsive_box;
use crate::scanner;
use crate::treemap::{LayoutRect, build_drive_layout, build_folder_layout};

actions!(disk_bento, [NavigateUp, RescanCurrent, CancelOrDismiss]);

const BG_COLOR: u32 = 0x12141C;
const CARD_COLOR: u32 = 0x1B1E29;
const STROKE_COLOR: u32 = 0x2A2E3C;
const TEXT_COLOR: u32 = 0xEEF0F6;
const MUTED_COLOR: u32 = 0x8D93A8;
const ACCENT_COLOR: u32 = 0x7C8CFF;
const ACCENT_FG_COLOR: u32 = 0x0B0D14;
const OVERLAY_BG_RGBA: u32 = 0x12141CE6;

pub fn bind_app_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("alt-up", NavigateUp, Some("DiskBento")),
        KeyBinding::new("backspace", NavigateUp, Some("DiskBento")),
        KeyBinding::new("f5", RescanCurrent, Some("DiskBento")),
        KeyBinding::new("ctrl-r", RescanCurrent, Some("DiskBento")),
        KeyBinding::new("cmd-r", RescanCurrent, Some("DiskBento")),
        KeyBinding::new("escape", CancelOrDismiss, Some("DiskBento")),
    ]);
}

struct ActiveScan {
    id: u64,
    root_path: PathBuf,
    ctx: Arc<ScanContext>,
    _scan_task: Task<()>,
    _progress_task: Task<()>,
}

#[derive(Clone)]
struct ContextMenuState {
    position: Point<Pixels>,
    path: PathBuf,
}

struct TooltipCard {
    lines: Vec<SharedString>,
}

impl TooltipCard {
    fn build(text: impl Into<String>, cx: &mut App) -> AnyView {
        let raw = text.into();
        let lines: Vec<SharedString> = raw
            .lines()
            .map(|l| SharedString::from(l.to_string()))
            .collect();
        cx.new(|_| Self { lines }).into()
    }
}

impl Render for TooltipCard {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .px(px(11.0))
            .py(px(8.0))
            .max_w(px(420.0))
            .rounded(px(10.0))
            .bg(rgb(CARD_COLOR))
            .border_1()
            .border_color(rgb(STROKE_COLOR))
            .shadow_lg()
            .text_size(px(12.0))
            .text_color(rgb(TEXT_COLOR))
            .children(
                self.lines
                    .iter()
                    .enumerate()
                    .map(|(idx, line)| {
                        div()
                            .truncate()
                            .when(idx == 0 && self.lines.len() > 1, |d| {
                                d.font_weight(FontWeight::SEMIBOLD)
                            })
                            .when(idx > 0, |d| d.text_color(rgb(MUTED_COLOR)))
                            .child(line.clone())
                    })
                    .collect::<Vec<_>>(),
            )
    }
}

pub struct DiskBentoView {
    focus_handle: FocusHandle,
    drives: Vec<DriveEntry>,
    cache: HashMap<String, Arc<FolderNode>>,
    nav_stack: Vec<Arc<FolderNode>>,
    active_scan: Option<ActiveScan>,
    next_scan_id: u64,
    nav_generation: usize,
    context_menu: Option<ContextMenuState>,
}

impl DiskBentoView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_drives(load_drives(), window, cx)
    }

    pub fn with_drives(
        drives: Vec<DriveEntry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        Self {
            focus_handle,
            drives,
            cache: HashMap::new(),
            nav_stack: Vec::new(),
            active_scan: None,
            next_scan_id: 1,
            nav_generation: 1,
            context_menu: None,
        }
    }

    fn current(&self) -> Option<&Arc<FolderNode>> {
        self.nav_stack.last()
    }

    fn is_scanning(&self) -> bool {
        self.active_scan.is_some()
    }

    fn bump_animation(&mut self) {
        self.nav_generation = self.nav_generation.wrapping_add(1);
    }

    pub fn navigate_to_root(&mut self, cx: &mut Context<Self>) {
        if self.is_scanning() || self.nav_stack.is_empty() {
            return;
        }
        self.context_menu = None;
        self.nav_stack.clear();
        self.bump_animation();
        cx.notify();
    }

    pub fn navigate_to_depth(&mut self, depth: usize, cx: &mut Context<Self>) {
        if self.is_scanning() || depth + 1 >= self.nav_stack.len() {
            return;
        }
        self.context_menu = None;
        self.nav_stack.truncate(depth + 1);
        self.bump_animation();
        cx.notify();
    }

    pub fn navigate_up(&mut self, cx: &mut Context<Self>) {
        if self.is_scanning() || self.nav_stack.is_empty() {
            return;
        }
        self.context_menu = None;
        self.nav_stack.pop();
        self.bump_animation();
        cx.notify();
    }

    pub fn enter_folder(&mut self, node: Arc<FolderNode>, cx: &mut Context<Self>) {
        if self.is_scanning() {
            return;
        }
        self.context_menu = None;
        self.nav_stack.push(node);
        self.bump_animation();
        cx.notify();
    }

    pub fn on_tile_click(&mut self, item: &BentoItem, cx: &mut Context<Self>) {
        if self.is_scanning() {
            return;
        }
        self.context_menu = None;
        match item.kind {
            TileKind::Disk => {
                let Some(drive_root) = item.drive_root.clone() else {
                    return;
                };
                let key = normalize_cache_key(&drive_root);
                if let Some(cached) = self.cache.get(&key).cloned() {
                    self.nav_stack = vec![cached];
                    self.bump_animation();
                    cx.notify();
                } else {
                    self.start_scan(drive_root, cx);
                }
            }
            TileKind::Folder => {
                if let Some(node) = item.node.clone() {
                    self.enter_folder(node, cx);
                }
            }
            TileKind::Files | TileKind::Other => {}
        }
    }

    pub fn reload_or_rescan(&mut self, cx: &mut Context<Self>) {
        if self.is_scanning() {
            return;
        }
        self.context_menu = None;
        if let Some(root) = self.nav_stack.first() {
            let root_path = root.full_path.clone();
            self.start_scan(root_path, cx);
        } else {
            self.drives = load_drives();
            self.bump_animation();
            cx.notify();
        }
    }

    pub fn start_scan(&mut self, root_path: PathBuf, cx: &mut Context<Self>) {
        if let Some(prev) = self.active_scan.take() {
            prev.ctx.cancel();
        }
        self.context_menu = None;

        let scan_id = self.next_scan_id;
        self.next_scan_id += 1;

        let scan_ctx = Arc::new(ScanContext::new());
        let worker_ctx = Arc::clone(&scan_ctx);
        let worker_root = root_path.clone();

        let bg_work = cx
            .background_executor()
            .spawn(async move { scanner::scan(&worker_root, &worker_ctx) });

        let done_root = root_path.clone();
        let scan_task = cx.spawn(async move |this, cx| {
            let result = bg_work.await;
            let _ = this.update(cx, |view, cx| {
                view.finish_scan(scan_id, done_root, result, cx);
            });
        });

        let timer_exec = cx.background_executor().clone();
        let progress_task = cx.spawn(async move |this, cx| {
            loop {
                timer_exec.timer(Duration::from_millis(120)).await;
                let keep_going = this
                    .update(cx, |view, cx| {
                        let active = view.active_scan.as_ref().is_some_and(|s| s.id == scan_id);
                        if active {
                            cx.notify();
                        }
                        active
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        });

        self.active_scan = Some(ActiveScan {
            id: scan_id,
            root_path,
            ctx: scan_ctx,
            _scan_task: scan_task,
            _progress_task: progress_task,
        });
        cx.notify();
    }

    fn finish_scan(
        &mut self,
        scan_id: u64,
        root_path: PathBuf,
        result: Option<Arc<FolderNode>>,
        cx: &mut Context<Self>,
    ) {
        if !self.active_scan.as_ref().is_some_and(|s| s.id == scan_id) {
            return;
        }
        self.active_scan = None;
        if let Some(root) = result {
            let key = normalize_cache_key(&root_path);
            self.cache.insert(key, Arc::clone(&root));
            self.nav_stack = vec![root];
            self.bump_animation();
        }
        cx.notify();
    }

    pub fn cancel_scan(&mut self, cx: &mut Context<Self>) {
        if let Some(active) = &self.active_scan {
            active.ctx.cancel();
        }
        self.active_scan = None;
        cx.notify();
    }

    fn summary_text(&self) -> String {
        if let Some(curr) = self.current() {
            format!(
                "{}  ·  {} files",
                fmt_size(curr.size),
                fmt_count(curr.file_count)
            )
        } else {
            let total: u64 = self.drives.iter().map(|d| d.total_size).sum();
            let free: u64 = self.drives.iter().map(|d| d.free_space).sum();
            let used = total.saturating_sub(free);
            format!(
                "{} disks  ·  {} used of {}",
                self.drives.len(),
                fmt_size(used),
                fmt_size(total)
            )
        }
    }

    fn hint_text(&self) -> String {
        if self.current().is_none() {
            "Click a disk to scan its contents. Tile area follows disk capacity.".to_string()
        } else {
            format!(
                "Click a folder to drill down. Right-click to open it in {}. Tile area follows folder size.",
                file_manager_name()
            )
        }
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let up_enabled = !self.nav_stack.is_empty() && !self.is_scanning();
        let rescan_enabled = !self.is_scanning();
        let rescan_label = if self.current().is_none() {
            "Reload disks"
        } else {
            "Rescan"
        };

        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .w_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(28.0))
                            .line_height(px(34.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_COLOR))
                            .child("Disk Bento"),
                    )
                    .child(
                        div()
                            .mt(px(2.0))
                            .text_size(px(13.0))
                            .line_height(px(18.0))
                            .text_color(rgb(MUTED_COLOR))
                            .child("See where your storage space goes"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        pill_button("btn-up", "Up one level", up_enabled, false)
                            .debug_selector(|| "btn-up".into())
                            .when(up_enabled, |b| {
                                b.on_click(cx.listener(|view, _, _, cx| {
                                    view.navigate_up(cx);
                                }))
                            }),
                    )
                    .child(
                        pill_button("btn-rescan", rescan_label, rescan_enabled, true)
                            .debug_selector(|| "btn-rescan".into())
                            .when(rescan_enabled, |b| {
                                b.on_click(cx.listener(|view, _, _, cx| {
                                    view.reload_or_rescan(cx);
                                }))
                            }),
                    ),
            )
    }

    fn render_crumbs_and_summary(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let at_root = self.nav_stack.is_empty();
        let scanning = self.is_scanning();

        let mut crumbs: Vec<AnyElement> = Vec::with_capacity(1 + self.nav_stack.len() * 2);
        crumbs.push(
            crumb_button("crumb-root", "All disks", at_root, !scanning)
                .debug_selector(|| "crumb-root".into())
                .when(!at_root && !scanning, |b| {
                    b.on_click(cx.listener(|view, _, _, cx| {
                        view.navigate_to_root(cx);
                    }))
                })
                .into_any_element(),
        );

        let total_depth = self.nav_stack.len();
        for (depth, node) in self.nav_stack.iter().enumerate() {
            let is_last = depth + 1 == total_depth;
            crumbs.push(
                div()
                    .mx(px(2.0))
                    .text_size(px(14.0))
                    .text_color(rgb(MUTED_COLOR))
                    .child("›")
                    .into_any_element(),
            );
            let label = crumb_display_name(node);
            let selector = format!("crumb-{depth}");
            crumbs.push(
                crumb_button(("crumb-node", depth), &label, is_last, !scanning)
                    .debug_selector(move || selector.clone())
                    .when(!is_last && !scanning, |b| {
                        b.on_click(cx.listener(move |view, _, _, cx| {
                            view.navigate_to_depth(depth, cx);
                        }))
                    })
                    .into_any_element(),
            );
        }

        div()
            .mt(px(22.0))
            .mb(px(14.0))
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .child(
                div()
                    .ml(px(-6.0))
                    .flex_1()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .children(crumbs),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(13.0))
                    .text_color(rgb(MUTED_COLOR))
                    .child(self.summary_text()),
            )
    }

    fn render_bento_host(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let current = self.current().cloned();
        let drives = self.drives.clone();
        let generation = self.nav_generation;

        div()
            .flex_1()
            .w_full()
            .relative()
            .overflow_hidden()
            .child(responsive_box(
                "bento-canvas",
                move |host_size: Size<Pixels>, _window, _cx| {
                    let w = f64::from(f32::from(host_size.width));
                    let h = f64::from(f32::from(host_size.height));
                    if w < 80.0 || h < 80.0 {
                        return div().size_full().into_any_element();
                    }

                    let (items, rects) = if let Some(ref node) = current {
                        build_folder_layout(node, w, h)
                    } else {
                        build_drive_layout(&drives, w, h)
                    };

                    if items.is_empty() {
                        let empty_msg = if current.is_none() {
                            "No readable disks found."
                        } else {
                            "This folder is empty."
                        };
                        return div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(16.0))
                            .text_color(rgb(MUTED_COLOR))
                            .child(empty_msg)
                            .into_any_element();
                    }

                    let tiles: Vec<AnyElement> = items
                        .into_iter()
                        .zip(rects)
                        .enumerate()
                        .filter_map(|(index, (item, raw_rect))| {
                            render_tile(&entity, item, raw_rect, index, generation)
                        })
                        .collect();

                    div()
                        .size_full()
                        .relative()
                        .overflow_hidden()
                        .children(tiles)
                        .into_any_element()
                },
            ))
            .when_some(self.active_scan.as_ref(), |host, scan| {
                host.child(self.render_scan_overlay(scan, cx))
            })
    }

    fn render_scan_overlay(&self, scan: &ActiveScan, cx: &mut Context<Self>) -> impl IntoElement {
        let (files, bytes, current_path) = scan.ctx.snapshot();
        let stats_text = if files == 0 && bytes == 0 {
            "0 files".to_string()
        } else {
            format!("{} files  ·  {}", fmt_count(files), fmt_size(bytes))
        };

        div()
            .id("scan-overlay")
            .debug_selector(|| "scan-overlay".into())
            .absolute()
            .inset_0()
            .rounded(px(20.0))
            .bg(rgba(OVERLAY_BG_RGBA))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .w(px(520.0))
                    .max_w_full()
                    .px(px(16.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(
                        div()
                            .max_w_full()
                            .truncate()
                            .text_size(px(22.0))
                            .line_height(px(28.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_COLOR))
                            .child(format!("Scanning {}", scan.root_path.to_string_lossy())),
                    )
                    .child(
                        div()
                            .mt(px(6.0))
                            .mb(px(18.0))
                            .text_size(px(14.0))
                            .line_height(px(20.0))
                            .text_color(rgb(ACCENT_COLOR))
                            .child(stats_text),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(4.0))
                            .rounded(px(2.0))
                            .bg(rgb(STROKE_COLOR))
                            .relative()
                            .overflow_hidden()
                            .child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .h_full()
                                    .w(relative(0.32))
                                    .rounded(px(2.0))
                                    .bg(rgb(ACCENT_COLOR))
                                    .with_animation(
                                        ("scan-indeterminate", scan.id),
                                        Animation::new(Duration::from_millis(1250))
                                            .repeat()
                                            .with_easing(ease_in_out),
                                        |bar, delta| {
                                            // Sweep smoothly from -32% across to 100%
                                            let left_frac = -0.32 + delta * 1.32;
                                            bar.left(relative(left_frac))
                                        },
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .mt(px(14.0))
                            .mb(px(18.0))
                            .max_w(px(520.0))
                            .h(px(18.0))
                            .truncate()
                            .text_size(px(12.0))
                            .text_color(rgb(MUTED_COLOR))
                            .child(current_path),
                    )
                    .child(
                        pill_button("btn-cancel-scan", "Cancel", true, false)
                            .debug_selector(|| "btn-cancel-scan".into())
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.cancel_scan(cx);
                            })),
                    ),
            )
    }

    fn render_context_menu(
        &self,
        menu: &ContextMenuState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let open_path = menu.path.clone();
        let label = format!("Open in {}", file_manager_name());

        deferred(
            anchored()
                .position(menu.position)
                .anchor(Anchor::TopLeft)
                .snap_to_window_with_margin(px(8.0))
                .child(
                    div()
                        .id("tile-context-menu")
                        .min_w(px(176.0))
                        .p(px(5.0))
                        .rounded(px(10.0))
                        .bg(rgb(CARD_COLOR))
                        .border_1()
                        .border_color(rgb(STROKE_COLOR))
                        .shadow_lg()
                        .on_mouse_down_out(cx.listener(|view, _, _, cx| {
                            view.context_menu = None;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .id("ctx-open-explorer")
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(8.0))
                                .px(px(10.0))
                                .py(px(7.0))
                                .rounded(px(7.0))
                                .cursor_pointer()
                                .text_size(px(13.0))
                                .text_color(rgb(TEXT_COLOR))
                                .hover(|s| s.bg(rgb(STROKE_COLOR)))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    cx.open_with_system(&open_path);
                                    view.context_menu = None;
                                    cx.notify();
                                }))
                                .child(
                                    svg()
                                        .path(FOLDER_OPEN_ICON_PATH)
                                        .size(px(14.0))
                                        .text_color(rgb(TEXT_COLOR)),
                                )
                                .child(label),
                        ),
                ),
        )
        .priority(10)
    }
}

impl Render for DiskBentoView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .key_context("DiskBento")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|view, _: &NavigateUp, _, cx| {
                view.navigate_up(cx);
            }))
            .on_action(cx.listener(|view, _: &RescanCurrent, _, cx| {
                view.reload_or_rescan(cx);
            }))
            .on_action(cx.listener(|view, _: &CancelOrDismiss, _, cx| {
                if view.context_menu.take().is_some() {
                    cx.notify();
                } else if view.is_scanning() {
                    view.cancel_scan(cx);
                }
            }))
            .size_full()
            .bg(rgb(BG_COLOR))
            .text_color(rgb(TEXT_COLOR))
            .pt(px(22.0))
            .pr(px(28.0))
            .pb(px(24.0))
            .pl(px(28.0))
            .flex()
            .flex_col()
            .child(self.render_header(cx))
            .child(self.render_crumbs_and_summary(cx))
            .child(self.render_bento_host(cx))
            .child(
                div()
                    .mt(px(14.0))
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(rgb(MUTED_COLOR))
                    .child(self.hint_text()),
            )
            .when_some(self.context_menu.clone(), |root, menu| {
                root.child(self.render_context_menu(&menu, cx))
            })
    }
}

fn pill_button(
    id: impl Into<gpui::ElementId>,
    label: &str,
    enabled: bool,
    accent: bool,
) -> Stateful<gpui::Div> {
    let bg_col = if accent {
        rgb(ACCENT_COLOR)
    } else {
        rgb(CARD_COLOR)
    };
    let fg_col = if accent {
        rgb(ACCENT_FG_COLOR)
    } else {
        rgb(TEXT_COLOR)
    };

    div()
        .id(id)
        .px(px(16.0))
        .py(px(9.0))
        .rounded(px(12.0))
        .bg(bg_col)
        .border_1()
        .border_color(rgb(STROKE_COLOR))
        .text_size(px(13.0))
        .line_height(px(18.0))
        .text_color(fg_col)
        .when(accent, |d| d.font_weight(FontWeight::SEMIBOLD))
        .when(enabled, |d| {
            d.cursor_pointer()
                .hover(|s| s.opacity(0.82))
                .active(|s| s.opacity(0.72))
        })
        .when(!enabled, |d| d.opacity(0.35))
        .child(label.to_string())
}

fn crumb_button(
    id: impl Into<gpui::ElementId>,
    label: &str,
    is_last: bool,
    interactive: bool,
) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .px(px(6.0))
        .py(px(4.0))
        .rounded(px(8.0))
        .text_size(px(14.0))
        .line_height(px(20.0))
        .when(is_last, |d| {
            d.text_color(rgb(TEXT_COLOR))
                .font_weight(FontWeight::SEMIBOLD)
        })
        .when(!is_last, |d| {
            d.text_color(rgb(MUTED_COLOR)).when(interactive, |d| {
                d.cursor_pointer().hover(|s| s.text_color(rgb(TEXT_COLOR)))
            })
        })
        .child(label.to_string())
}

fn render_tile(
    entity: &gpui::Entity<DiskBentoView>,
    item: BentoItem,
    raw_rect: LayoutRect,
    index: usize,
    generation: usize,
) -> Option<AnyElement> {
    const GAP: f64 = 5.0;
    let r = raw_rect.inset(GAP);
    if r.w < 6.0 || r.h < 6.0 {
        return None;
    }

    let m = r.w.min(r.h);
    let corner_radius = (m / 6.0).clamp(8.0, 22.0) as f32;
    let pad = (m / 9.0).clamp(6.0, 20.0) as f32;

    let show_title = r.w > 64.0 && r.h > 36.0;
    let has_open = item.path.is_some() && r.w > 100.0 && r.h > 60.0;
    let show_size = r.w > 70.0 && r.h > 70.0;
    let show_sub = r.w > 150.0 && r.h > 105.0;

    let title_font_px = (m / 9.0).clamp(11.0, 20.0) as f32;
    let size_font_px = (m / 4.5).min(r.w / 6.5).clamp(14.0, 40.0) as f32;

    let tooltip_text = item.tooltip.clone();
    let clickable = item.clickable;
    let item_for_click = item.clone();
    let entity_for_click = entity.clone();

    let open_path_btn = item.path.clone();
    let open_path_ctx = item.path.clone();
    let entity_for_ctx = entity.clone();
    let open_tooltip_label = format!("Open in {}", file_manager_name());
    let debug_id = format!("bento-tile-{index}");

    let tile_bg = linear_gradient(
        135.0,
        linear_color_stop(item.c1, 0.0),
        linear_color_stop(item.c2, 1.0),
    )
    .color_space(ColorSpace::Srgb);

    let mut inner = div()
        .size_full()
        .relative()
        .flex()
        .flex_col()
        .justify_between();

    if show_title {
        inner = inner.child(
            div()
                .when(has_open, |d| d.mr(px(36.0)))
                .truncate()
                .text_size(px(title_font_px))
                .line_height(px((title_font_px * 1.25).round()))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(gpui::white())
                .child(item.title.clone()),
        );
    } else {
        inner = inner.child(div());
    }

    let mut bottom = div().w_full().flex().flex_col();
    if show_size {
        bottom = bottom.child(
            div()
                .w_full()
                .truncate()
                .text_size(px(size_font_px))
                .line_height(px((size_font_px * 1.12).round()))
                .font_weight(FontWeight::BOLD)
                .text_color(gpui::white())
                .child(item.size_text.clone()),
        );
    }
    if show_sub {
        bottom = bottom.child(
            div()
                .mt(px(2.0))
                .w_full()
                .truncate()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .text_color(rgba(0xFFFFFFCD))
                .child(item.subtitle.clone()),
        );
    }
    if let Some(raw_usage) = item.usage
        && r.h > 90.0
    {
        let u = raw_usage.clamp(0.002, 0.998) as f32;
        bottom = bottom.child(
            div()
                .mt(px(10.0))
                .w_full()
                .h(px(8.0))
                .rounded(px(4.0))
                .bg(rgba(0xFFFFFF46))
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(relative(u))
                        .rounded(px(4.0))
                        .bg(gpui::white()),
                ),
        );
    }
    inner = inner.child(bottom);

    if has_open && let Some(path_for_open) = open_path_btn {
        inner = inner.child(
            div()
                .id(("tile-open-btn", index))
                .absolute()
                .top_0()
                .right_0()
                .size(px(28.0))
                .rounded(px(14.0))
                .bg(rgba(0xFFFFFF37))
                .hover(|s| s.bg(rgba(0xFFFFFF7D)))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .tooltip(move |_, cx| TooltipCard::build(open_tooltip_label.clone(), cx))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    cx.open_with_system(&path_for_open);
                })
                .child(
                    svg()
                        .path(FOLDER_OPEN_ICON_PATH)
                        .size(px(14.0))
                        .text_color(gpui::white()),
                ),
        );
    }

    let base_x = r.x as f32;
    let base_y = r.y as f32;
    let base_w = r.w as f32;
    let base_h = r.h as f32;

    let tile = div()
        .id(("bento-tile", index))
        .debug_selector(move || debug_id.clone())
        .absolute()
        .left(px(base_x))
        .top(px(base_y))
        .w(px(base_w))
        .h(px(base_h))
        .rounded(px(corner_radius))
        .bg(tile_bg)
        .border_2()
        .border_color(gpui::transparent_black())
        .p(px(pad))
        .overflow_hidden()
        .tooltip(move |_, cx| TooltipCard::build(tooltip_text.clone(), cx))
        .when(clickable, |d| {
            d.cursor_pointer()
                .hover(|s| s.border_color(rgba(0xFFFFFFAA)))
                .on_click(move |_, _, cx| {
                    let item_clone = item_for_click.clone();
                    entity_for_click.update(cx, |view, cx| {
                        view.on_tile_click(&item_clone, cx);
                    });
                })
        })
        .when_some(open_path_ctx, |d, path| {
            d.on_mouse_down(MouseButton::Right, move |event: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let pos = event.position;
                let p = path.clone();
                entity_for_ctx.update(cx, |view, cx| {
                    view.context_menu = Some(ContextMenuState {
                        position: pos,
                        path: p,
                    });
                    cx.notify();
                });
            })
        })
        .child(inner);

    // Match WPF's staggered entrance animation:
    // delay = index * 45ms, duration = 380ms, CubicEase EaseOut, opacity 0->1 + scale 0.9->1.0 around center.
    let delay_ms = (index as u64) * 45;
    let dur_ms = 380u64;
    let total_ms = delay_ms + dur_ms;
    let delay_frac = delay_ms as f32 / total_ms as f32;

    let animated = tile.with_animation(
        ("tile-enter", generation * 64 + index),
        Animation::new(Duration::from_millis(total_ms)),
        move |el, raw_t| {
            if raw_t <= delay_frac {
                let scale = 0.9f32;
                let sw = base_w * scale;
                let sh = base_h * scale;
                el.opacity(0.0)
                    .left(px(base_x + (base_w - sw) * 0.5))
                    .top(px(base_y + (base_h - sh) * 0.5))
                    .w(px(sw))
                    .h(px(sh))
            } else {
                let local = ((raw_t - delay_frac) / (1.0 - delay_frac)).clamp(0.0, 1.0);
                // CubicEase EaseOut: 1 - (1 - t)^3
                let eased = 1.0 - (1.0 - local).powi(3);
                let scale = 0.9 + 0.1 * eased;
                let sw = base_w * scale;
                let sh = base_h * scale;
                el.opacity(eased)
                    .left(px(base_x + (base_w - sw) * 0.5))
                    .top(px(base_y + (base_h - sh) * 0.5))
                    .w(px(sw))
                    .h(px(sh))
            }
        },
    );

    Some(animated.into_any_element())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use gpui::{Modifiers, TestAppContext, size};

    use super::*;

    #[gpui::test]
    fn test_disk_click_scans_and_drills_down_with_breadcrumbs(cx: &mut TestAppContext) {
        cx.update(bind_app_keys);

        let tmp = tempfile::tempdir().expect("tempdir");
        let root_path = tmp.path().to_path_buf();
        let big_dir = root_path.join("Games");
        let nested_dir = big_dir.join("Cyberpunk");
        fs::create_dir_all(&nested_dir).unwrap();
        fs::write(nested_dir.join("archive.bin"), vec![1u8; 8000]).unwrap();
        fs::write(root_path.join("notes.txt"), vec![2u8; 2000]).unwrap();

        let fake_drive = DriveEntry {
            title: "Test Disk (T:)".to_string(),
            root_path: root_path.clone(),
            total_size: 100_000,
            free_space: 90_000,
        };

        let (view, cx) = cx
            .add_window_view(|window, cx| DiskBentoView::with_drives(vec![fake_drive], window, cx));
        cx.simulate_resize(size(px(1180.0), px(760.0)));
        cx.run_until_parked();

        // Initially at root ("All disks")
        assert!(cx.update(|_, cx| view.read(cx).nav_stack.is_empty()));

        // Click the disk tile to trigger async background scan
        let disk_bounds = cx
            .debug_bounds("bento-tile-0")
            .expect("disk tile should render");
        cx.simulate_click(disk_bounds.center(), Modifiers::default());
        cx.run_until_parked();

        // After scan finishes, we should be inside the scanned root with 2 tiles ("Games" + "Files in this folder")
        assert_eq!(cx.update(|_, cx| view.read(cx).nav_stack.len()), 1);
        assert_eq!(cx.update(|_, cx| view.read(cx).nav_stack[0].size), 10_000);

        // Click largest tile ("Games") to drill down one more level
        let folder_bounds = cx
            .debug_bounds("bento-tile-0")
            .expect("Games folder tile should render");
        cx.simulate_click(folder_bounds.center(), Modifiers::default());
        cx.run_until_parked();

        assert_eq!(cx.update(|_, cx| view.read(cx).nav_stack.len()), 2);
        assert_eq!(
            cx.update(|_, cx| view.read(cx).nav_stack[1].name.clone()),
            "Games"
        );

        // Click "Up one level" button
        let up_bounds = cx.debug_bounds("btn-up").expect("Up button should render");
        cx.simulate_click(up_bounds.center(), Modifiers::default());
        cx.run_until_parked();

        assert_eq!(cx.update(|_, cx| view.read(cx).nav_stack.len()), 1);

        // Click "All disks" breadcrumb to return to drives overview
        let root_crumb = cx
            .debug_bounds("crumb-root")
            .expect("All disks crumb should render");
        cx.simulate_click(root_crumb.center(), Modifiers::default());
        cx.run_until_parked();

        assert!(cx.update(|_, cx| view.read(cx).nav_stack.is_empty()));
    }
}
