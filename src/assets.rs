use std::borrow::Cow;
use std::io::Cursor;
use std::sync::Arc;

use anyhow::Result;
use gpui::{AssetSource, SharedString};

pub const FOLDER_OPEN_ICON_PATH: &str = "icons/folder_open.svg";

const FOLDER_OPEN_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 14 1.5-2.9A2 2 0 0 1 9.24 10H20a2 2 0 0 1 1.94 2.5l-1.54 6a2 2 0 0 1-1.95 1.5H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H18a2 2 0 0 1 2 2v2"/></svg>"#;

const APP_ICON_ICO: &[u8] = include_bytes!("../assets/icon.ico");

pub struct EmbeddedAssets;

impl AssetSource for EmbeddedAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match path {
            FOLDER_OPEN_ICON_PATH => Ok(Some(Cow::Borrowed(FOLDER_OPEN_SVG.as_bytes()))),
            _ => Ok(None),
        }
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(vec![SharedString::from(FOLDER_OPEN_ICON_PATH)])
    }
}

pub fn load_window_icon() -> Option<Arc<image::RgbaImage>> {
    let img = image::load(Cursor::new(APP_ICON_ICO), image::ImageFormat::Ico).ok()?;
    Some(Arc::new(img.into_rgba8()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_window_icon_and_svg_assets_load() {
        let icon = load_window_icon().expect("assets/icon.ico should decode");
        assert!(icon.width() >= 32 && icon.height() >= 32);

        let svg_bytes = EmbeddedAssets
            .load(FOLDER_OPEN_ICON_PATH)
            .unwrap()
            .expect("folder_open.svg embedded");
        assert!(svg_bytes.starts_with(b"<svg"));
    }
}
