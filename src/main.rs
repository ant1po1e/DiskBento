#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod app;
mod assets;
mod models;
mod responsive_box;
mod scanner;
mod treemap;

use gpui::{
    App, Bounds, SharedString, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size,
};
use gpui_platform::application;

use crate::app::{DiskBentoView, bind_app_keys};
use crate::assets::{EmbeddedAssets, load_window_icon};

fn main() {
    application()
        .with_assets(EmbeddedAssets)
        .run(|cx: &mut App| {
            bind_app_keys(cx);

            cx.on_window_closed(|cx, _window_id| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let bounds = Bounds::centered(None, size(px(1180.0), px(760.0)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(760.0), px(520.0))),
                titlebar: Some(TitlebarOptions {
                    title: Some(SharedString::from("Disk Bento")),
                    ..Default::default()
                }),
                app_id: Some("DiskBento".to_string()),
                icon: load_window_icon(),
                ..Default::default()
            };

            cx.open_window(options, |window, cx| {
                cx.new(|cx| DiskBentoView::new(window, cx))
            })
            .detach_and_log_err(cx);

            cx.activate(true);
        });
}
