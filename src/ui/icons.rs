use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

/// The few icons this app and its components draw. gpui-component ships only their names.
pub struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let svg: &[u8] = match path {
            "icons/check.svg" => include_bytes!("../../assets/icons/check.svg"),
            "icons/chevron-down.svg" => include_bytes!("../../assets/icons/chevron-down.svg"),
            "icons/circle-x.svg" => include_bytes!("../../assets/icons/circle-x.svg"),
            "icons/close.svg" => include_bytes!("../../assets/icons/close.svg"),
            "icons/ellipsis.svg" => include_bytes!("../../assets/icons/ellipsis.svg"),
            "icons/info.svg" => include_bytes!("../../assets/icons/info.svg"),
            "icons/loader.svg" => include_bytes!("../../assets/icons/loader.svg"),
            "icons/minus.svg" => include_bytes!("../../assets/icons/minus.svg"),
            "icons/plus.svg" => include_bytes!("../../assets/icons/plus.svg"),
            "icons/settings.svg" => include_bytes!("../../assets/icons/settings.svg"),
            "icons/square.svg" => include_bytes!("../../assets/icons/square.svg"),
            "icons/square-check.svg" => include_bytes!("../../assets/icons/square-check.svg"),
            "icons/triangle-alert.svg" => include_bytes!("../../assets/icons/triangle-alert.svg"),
            _ => return Ok(None),
        };
        Ok(Some(svg.into()))
    }

    fn list(&self, _: &str) -> Result<Vec<SharedString>> {
        Ok(vec![])
    }
}
