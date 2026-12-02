// SPDX-License-Identifier: GPL-3.0-or-later
//
//! The handful of vector icons the connection manager needs, embedded so the
//! binary does not depend on an icon theme or runtime files.

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

pub struct Assets;

const MINIMIZE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><path d="M4 8h8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>"##;

const MAXIMIZE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><rect x="4.5" y="4.5" width="7" height="7" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.5"/></svg>"##;

const CLOSE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><path d="M5 5l6 6M11 5l-6 6" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>"##;

const PIN: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><path d="M4 2.5h8v11l-4-2.8-4 2.8z" fill="currentColor"/></svg>"##;

const VENTOX: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><rect x="3.5" y="4.5" width="17" height="15" rx="3.5" fill="none" stroke="currentColor" stroke-width="1.6"/><path d="M8 9.5l4 5.5 4-5.5" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>"##;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(match path {
            "icons/minimize.svg" => Some(Cow::Borrowed(MINIMIZE.as_bytes())),
            "icons/maximize.svg" => Some(Cow::Borrowed(MAXIMIZE.as_bytes())),
            "icons/close.svg" => Some(Cow::Borrowed(CLOSE.as_bytes())),
            "icons/pin.svg" => Some(Cow::Borrowed(PIN.as_bytes())),
            "icons/ventox.svg" => Some(Cow::Borrowed(VENTOX.as_bytes())),
            _ => None,
        })
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}
