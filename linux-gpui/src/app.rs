// SPDX-License-Identifier: GPL-3.0-or-later
//
//! The connection manager: a library sidebar on the left and the saved
//! connections as preview cards on the right, with the editor as a sheet
//! over it.
//!
//! The visual language follows the sheet-and-card patterns of RealVNC
//! Connect and macOS: one strong title, quiet metadata, cards that lift on
//! hover, and a single accent colour reserved for the primary action and the
//! current selection.

use crate::about;
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    PathPromptOptions, ScrollHandle, SharedString, Window, div, px, relative, rgba, svg,
};

use crate::model::{Connection, Protocol};
use crate::passwords::Passwords;
use crate::settings::{self, Settings};
use crate::store;
use crate::text_input::TextInput;
use crate::theme;

pub struct VentoxApp {
    connections: Vec<Connection>,
    /// Group names in display order. Empty groups are kept here.
    groups: Vec<String>,
    selected: Option<usize>,
    editor: Option<EditorState>,
    group_editor: Option<GroupEditor>,
    query_input: gpui::Entity<TextInput>,
    query: String,
    notice: Option<String>,
    context_menu: Option<ContextMenu>,
    quick_connect: Option<QuickConnect>,
    settings: Settings,
    settings_open: bool,
    persist: bool,
}

#[derive(Clone)]
struct QuickConnect {
    address: gpui::Entity<TextInput>,
    password: gpui::Entity<TextInput>,
    protocol: Protocol,
    notice: Option<String>,
}

#[derive(Clone, Copy)]
struct ContextMenu {
    index: usize,
    position: gpui::Point<gpui::Pixels>,
}

/// A machine being dragged from a card or the sidebar onto a group.
#[derive(Clone)]
struct DraggedConnection {
    index: usize,
    name: SharedString,
    protocol: Protocol,
}

impl DraggedConnection {
    fn preview(
        &self,
        position: gpui::Point<gpui::Pixels>,
        cx: &mut gpui::App,
    ) -> gpui::Entity<ConnectionDragPreview> {
        cx.new(|_| ConnectionDragPreview {
            name: self.name.clone(),
            protocol: self.protocol,
            position,
        })
    }
}

struct ConnectionDragPreview {
    name: SharedString,
    protocol: Protocol,
    position: gpui::Point<gpui::Pixels>,
}

impl Render for ConnectionDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .pl(self.position.x - px(100.))
            .pt(self.position.y - px(21.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .w(px(200.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded_lg()
                    .bg(theme::surface_raised())
                    .border_1()
                    .border_color(theme::border_strong())
                    .shadow_lg()
                    .child(protocol_tile(self.protocol, px(26.)))
                    .child(
                        div()
                            .truncate()
                            .text_size(theme::TEXT_SMALL)
                            .font_weight(theme::WEIGHT_MEDIUM)
                            .text_color(theme::text())
                            .child(self.name.clone()),
                    ),
            )
    }
}

const DEFAULT_GROUP: &str = "Default";

#[derive(Clone)]
struct EditorState {
    existing: Option<usize>,
    protocol: Protocol,
    name: gpui::Entity<TextInput>,
    host: gpui::Entity<TextInput>,
    port: gpui::Entity<TextInput>,
    username: gpui::Entity<TextInput>,
    password: gpui::Entity<TextInput>,
    group: Option<String>,
    send_clipboard: bool,
    receive_clipboard: bool,
    grab_keyboard: bool,
    save_password: bool,
    admin: bool,
    delete_armed: bool,
    scroll: ScrollHandle,
}

#[derive(Clone)]
struct GroupEditor {
    existing: Option<String>,
    name: gpui::Entity<TextInput>,
    notice: Option<String>,
}

impl VentoxApp {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let query_input = cx.new(|cx| TextInput::new("Search connections", "", cx).clearable(true));
        cx.observe(&query_input, |this, input, cx| {
            this.query = input.read(cx).content();
            cx.notify();
        })
        .detach();

        let demo = std::env::var_os("VENTOX_DEMO").is_some()
            || std::env::var_os("VENTOX_PREVIEW_EDITOR").is_some();
        let library = if demo {
            store::Library {
                groups: vec!["Home".into(), "Work".into()],
                connections: crate::model::sample_connections(),
            }
        } else {
            match store::load() {
                Ok(library) => library,
                Err(e) => {
                    log::warn!("could not read {}: {e}", store::path().display());
                    store::Library::default()
                }
            }
        };
        let store::Library {
            mut groups,
            mut connections,
        } = library;
        normalize_groups(&mut groups, &mut connections);
        let mut app = Self {
            connections,
            groups,
            selected: None,
            editor: None,
            group_editor: None,
            query_input,
            query: String::new(),
            notice: None,
            context_menu: None,
            quick_connect: None,
            settings: crate::settings::load(),
            settings_open: false,
            persist: !demo,
        };
        if std::env::var_os("VENTOX_PREVIEW_QUICK").is_some() {
            let address = cx.new(|cx| TextInput::new("host or host:port", "192.168.1.31:5900", cx));
            let password =
                cx.new(|cx| TextInput::new("VNC password (optional)", "", cx).masked(true));
            app.quick_connect = Some(QuickConnect {
                address,
                password,
                protocol: Protocol::VncTigerVnc,
                notice: None,
            });
        }
        if std::env::var_os("VENTOX_PREVIEW_ABOUT").is_some()
            || std::env::var_os("VENTOX_PREVIEW_SETTINGS").is_some()
        {
            app.settings_open = true;
        }
        if std::env::var_os("VENTOX_PREVIEW_EDITOR").is_some() {
            app.editor = Some(app.make_editor(
                cx,
                Some(0),
                Protocol::VncTigerVnc,
                "Studio Mac",
                "192.168.1.20",
                5900,
                "alex",
                Some("Home".into()),
                true,
                true,
                true,
                true,
                false,
            ));
        }
        app
    }

    fn make_editor(
        &self,
        cx: &mut Context<Self>,
        existing: Option<usize>,
        protocol: Protocol,
        name: &str,
        host: &str,
        port: u16,
        username: &str,
        group: Option<String>,
        send_clipboard: bool,
        receive_clipboard: bool,
        grab_keyboard: bool,
        save_password: bool,
        admin: bool,
    ) -> EditorState {
        let name: SharedString = name.to_owned().into();
        let host: SharedString = host.to_owned().into();
        let port: SharedString = port.to_string().into();
        let username: SharedString = username.to_owned().into();
        let address = format!("{host}:{port}");
        let cached_password: SharedString = cx
            .try_global::<Passwords>()
            .and_then(|passwords| passwords.get(&address))
            .or_else(|| {
                if save_password {
                    crate::secrets::load_password(&address)
                } else {
                    None
                }
            })
            .unwrap_or_default()
            .into();
        EditorState {
            existing,
            protocol,
            name: cx.new(move |cx| TextInput::new("Optional label", name, cx)),
            host: cx.new(move |cx| TextInput::new("hostname or IP", host, cx)),
            port: cx.new(move |cx| TextInput::new("5900", port, cx)),
            username: {
                let username_input = cx.new(move |cx| TextInput::new("Username", username, cx));
                cx.observe(&username_input, |_, _, cx| cx.notify()).detach();
                username_input
            },
            password: cx
                .new(move |cx| TextInput::new("Password", cached_password, cx).masked(true)),
            group,
            send_clipboard,
            receive_clipboard,
            grab_keyboard,
            save_password,
            admin,
            delete_armed: false,
            scroll: ScrollHandle::new(),
        }
    }

    fn editor_handles(&self, cx: &gpui::App) -> Vec<gpui::FocusHandle> {
        self.editor
            .as_ref()
            .map(|editor| {
                vec![
                    editor.name.read(cx).handle(),
                    editor.username.read(cx).handle(),
                    editor.host.read(cx).handle(),
                    editor.port.read(cx).handle(),
                    editor.password.read(cx).handle(),
                ]
            })
            .unwrap_or_default()
    }

    fn editor_password_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.editor
            .as_ref()
            .map(|editor| editor.password.read(cx).handle().is_focused(window))
            .unwrap_or(false)
    }

    fn editor_focus_next(&mut self, reverse: bool, window: &mut Window, cx: &mut Context<Self>) {
        let handles = self.editor_handles(cx);
        if handles.is_empty() {
            return;
        }
        let current = handles.iter().position(|handle| handle.is_focused(window));
        let next = match (current, reverse) {
            (Some(0), true) => handles.len() - 1,
            (Some(index), true) => index - 1,
            (Some(index), false) => (index + 1) % handles.len(),
            (None, _) => 0,
        };
        window.focus(&handles[next]);
        if let Some(editor) = &self.editor {
            // The body children are PROTOCOL, GROUP, NAME/USERNAME,
            // ADDRESS/PORT, PASSWORD and OPTIONS. Scroll the matching group
            // into view so a focused field cannot hide behind the fixed
            // footer on a short window.
            let item = match next {
                0 | 1 => 2,
                2 | 3 => 3,
                _ => 4,
            };
            editor.scroll.scroll_to_item(item);
        }
        cx.notify();
    }

    #[cfg(debug_assertions)]
    pub fn preview_editor_handle(&self, cx: &gpui::App) -> Option<gpui::FocusHandle> {
        self.editor
            .as_ref()
            .map(|editor| editor.name.read(cx).handle())
    }

    fn open_new_editor(
        &mut self,
        group: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = self.make_editor(
            cx,
            None,
            Protocol::VncTigerVnc,
            "",
            "",
            5900,
            "",
            group,
            self.settings.send_clipboard,
            self.settings.receive_clipboard,
            self.settings.grab_keyboard,
            true,
            false,
        );
        window.focus(&editor.name.read(cx).handle());
        self.notice = None;
        self.editor = Some(editor);
        cx.notify();
    }

    fn open_editor(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        let c = self.connections[index].clone();
        let editor = self.make_editor(
            cx,
            Some(index),
            c.protocol,
            &c.name,
            &c.host,
            c.port,
            &c.username,
            c.group.clone(),
            c.send_clipboard,
            c.receive_clipboard,
            c.grab_keyboard,
            c.save_password,
            c.admin,
        );
        window.focus(&editor.name.read(cx).handle());
        self.notice = None;
        self.editor = Some(editor);
        cx.notify();
    }

    fn close_editor(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        self.editor = None;
        cx.notify();
    }

    /// Write the editor back into the library, returning the saved row.
    /// `mark_used` is set when the save is immediately followed by a
    /// connection; saving for later keeps the previous last-used value.
    fn commit_editor(&mut self, mark_used: bool, cx: &mut Context<Self>) -> Option<Connection> {
        let editor = self.editor.clone()?;
        let name = editor.name.read(cx).content();
        let host = editor.host.read(cx).content().trim().to_string();
        if host.is_empty() {
            self.notice = Some("Address is required.".into());
            cx.notify();
            return None;
        }
        let port: u16 = match editor.port.read(cx).content().trim().parse() {
            Ok(port) if port > 0 => port,
            _ => {
                self.notice = Some("Port must be between 1 and 65535.".into());
                cx.notify();
                return None;
            }
        };
        let username = editor.username.read(cx).content();
        let name = if name.trim().is_empty() {
            host.clone()
        } else {
            name
        };
        let pinned = editor
            .existing
            .map(|index| self.connections[index].pinned)
            .unwrap_or(false);
        let last_used = if mark_used {
            "Just now".to_string()
        } else {
            editor
                .existing
                .map(|index| self.connections[index].last_used.clone())
                .unwrap_or_else(|| "Not connected yet".to_string())
        };
        let connection = Connection {
            name,
            host,
            port,
            protocol: editor.protocol,
            username,
            last_used,
            online: false,
            send_clipboard: editor.send_clipboard,
            receive_clipboard: editor.receive_clipboard,
            grab_keyboard: editor.grab_keyboard,
            save_password: editor.save_password,
            admin: editor.admin,
            pinned,
            group: editor.group.filter(|group| !group.trim().is_empty()),
        };
        if let Some(group) = &connection.group
            && !self
                .groups
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(group))
        {
            self.groups.push(group.clone());
        }
        // Saving a connection keeps its password for this run, and, when
        // asked to, across runs in the encrypted secrets file.
        let password = editor.password.read(cx).content();
        if password.is_empty() {
            cx.global::<Passwords>().forget(&connection.address());
            crate::secrets::forget_password(&connection.address());
        } else {
            cx.global::<Passwords>()
                .set(&connection.address(), &password);
            if self.persist {
                if editor.save_password {
                    if let Err(e) = crate::secrets::store_password(&connection.address(), &password)
                    {
                        log::warn!("could not save the password: {e}");
                    }
                } else {
                    crate::secrets::forget_password(&connection.address());
                }
            }
        }
        let index = match editor.existing {
            Some(index) => {
                self.connections[index] = connection.clone();
                index
            }
            None => {
                self.connections.insert(0, connection.clone());
                0
            }
        };
        self.selected = Some(index);
        self.save_library();
        Some(connection)
    }

    fn connect_connection(&mut self, index: usize, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.selected = Some(index);
        let connection = self.connections[index].clone();
        self.open_session_deferred(connection, String::new(), cx);
        cx.notify();
    }

    /// Open the session window after the current update finishes. Creating a
    /// second Wayland surface from inside an input callback (and therefore
    /// inside a frame) upsets blade on some drivers.
    fn open_session_deferred(
        &mut self,
        connection: Connection,
        password: String,
        cx: &mut Context<Self>,
    ) {
        let this = cx.entity().downgrade();
        let persist = self.persist;
        cx.defer(move |cx| {
            if let Err(e) = crate::session::open(connection, password, persist, cx) {
                log::error!("could not start the session: {e}");
                this.update(cx, |this, cx| {
                    this.notice = Some(format!("Could not start the session: {e}"));
                    cx.notify();
                })
                .ok();
            }
        });
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.notice = None;
        self.settings_open = true;
        if self.settings.theme == theme::ThemeChoice::Auto {
            let dark = theme::window_dark(window.appearance());
            theme::apply(theme::palette_for(self.settings.theme, Some(dark)));
            cx.refresh_windows();
        }
        cx.notify();
    }

    fn export_connections(&mut self, cx: &mut Context<Self>) {
        let dir = store::export_dir();
        if let Err(error) = std::fs::create_dir_all(&dir) {
            self.notice = Some(format!("Export failed: {error}"));
            cx.notify();
            return;
        }
        let suggested = store::suggested_export_name();
        let receiver = cx.prompt_for_new_path(&dir, Some(&suggested));
        let library = self.library();
        let connection_count = library.connections.len();
        cx.spawn(async move |this, cx| {
            let result = receiver.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(Ok(Some(path))) => {
                        this.notice = Some(match store::export_to(&path, &library) {
                            Ok(()) => format!(
                                "Exported {connection_count} connection(s) to {}",
                                path.display()
                            ),
                            Err(error) => format!("Export failed: {error}"),
                        });
                    }
                    Ok(Ok(None)) => {}
                    Ok(Err(error)) => this.notice = Some(format!("Export failed: {error}")),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn import_connections(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select a connections JSON".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = receiver.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.into_iter().next() {
                        this.import_from_path(&path, cx);
                    }
                }
                Ok(Ok(None)) => {}
                Ok(Err(error)) => {
                    this.notice = Some(format!("Import failed: {error}"));
                    cx.notify();
                }
                Err(_) => {}
            });
        })
        .detach();
    }

    fn import_from_path(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        match store::import(path) {
            Ok(imported) => {
                let store::Library {
                    groups: imported_groups,
                    connections: imported_connections,
                } = imported;
                for group in imported_groups {
                    let group = group.trim();
                    if !group.is_empty()
                        && !is_reserved_group_name(group)
                        && !self
                            .groups
                            .iter()
                            .any(|existing| existing.eq_ignore_ascii_case(group))
                    {
                        self.groups.push(group.to_string());
                    }
                }
                let (mut added, mut skipped) = (0usize, 0usize);
                for mut connection in imported_connections {
                    connection.group = connection
                        .group
                        .as_deref()
                        .map(str::trim)
                        .filter(|group| !group.is_empty() && !is_reserved_group_name(group))
                        .map(str::to_string);
                    if let Some(group) = connection.group.clone() {
                        match self
                            .groups
                            .iter()
                            .find(|existing| existing.eq_ignore_ascii_case(&group))
                            .cloned()
                        {
                            Some(existing) => connection.group = Some(existing),
                            None => self.groups.push(group),
                        }
                    }
                    let duplicate = self.connections.iter().any(|existing| {
                        existing.protocol == connection.protocol
                            && existing.host == connection.host
                            && existing.port == connection.port
                    });
                    if duplicate {
                        skipped += 1;
                    } else {
                        self.connections.push(connection);
                        added += 1;
                    }
                }
                self.save_library();
                self.notice = Some(format!(
                    "Imported {added} connection(s); {skipped} duplicate(s) skipped."
                ));
            }
            Err(error) => self.notice = Some(format!("Import failed: {error}")),
        }
        cx.notify();
    }

    fn set_theme(&mut self, choice: theme::ThemeChoice, window: &Window, cx: &mut Context<Self>) {
        self.settings.theme = choice;
        let dark = theme::window_dark(window.appearance());
        theme::apply(theme::palette_for(choice, Some(dark)));
        if self.persist
            && let Err(e) = settings::save(&self.settings)
        {
            log::warn!("could not write {}: {e}", settings::path().display());
        }
        cx.refresh_windows();
        cx.notify();
    }

    fn open_quick_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let address = cx.new(|cx| TextInput::new("host or host:port", "", cx));
        let password = cx.new(|cx| TextInput::new("VNC password (optional)", "", cx).masked(true));
        window.focus(&address.read(cx).handle());
        self.quick_connect = Some(QuickConnect {
            address,
            password,
            protocol: Protocol::VncTigerVnc,
            notice: None,
        });
        cx.notify();
    }

    fn close_quick_connect(&mut self, cx: &mut Context<Self>) {
        self.quick_connect = None;
        cx.notify();
    }

    fn submit_quick_connect(&mut self, cx: &mut Context<Self>) {
        let Some(quick) = self.quick_connect.clone() else {
            return;
        };
        let text = quick.address.read(cx).content();
        let result = crate::model::parse_address(&text);
        match result {
            Ok((host, port)) => {
                let connection = Connection {
                    name: text.clone(),
                    host,
                    port,
                    protocol: quick.protocol,
                    username: String::new(),
                    last_used: "Just now".into(),
                    online: false,
                    send_clipboard: self.settings.send_clipboard,
                    receive_clipboard: self.settings.receive_clipboard,
                    grab_keyboard: self.settings.grab_keyboard,
                    save_password: false,
                    admin: false,
                    pinned: false,
                    group: None,
                };
                let password = quick.password.read(cx).content();
                self.quick_connect = None;
                self.open_session_deferred(connection, password, cx);
            }
            Err(e) => {
                if let Some(quick) = &mut self.quick_connect {
                    quick.notice = Some(e);
                }
            }
        }
        cx.notify();
    }

    fn delete_connection(&mut self, index: usize, cx: &mut Context<Self>) {
        self.context_menu = None;
        if index < self.connections.len() {
            let address = self.connections[index].address();
            cx.global::<Passwords>().forget(&address);
            if self.persist {
                crate::secrets::forget_password(&address);
            }
            self.connections.remove(index);
        }
        self.selected = None;
        self.save_library();
        cx.notify();
    }

    fn toggle_pin(&mut self, index: usize, cx: &mut Context<Self>) {
        self.context_menu = None;
        let Some(connection) = self.connections.get_mut(index) else {
            return;
        };
        connection.pinned = !connection.pinned;
        self.save_library();
        cx.notify();
    }

    fn open_group_editor(
        &mut self,
        existing: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let initial = existing.clone().unwrap_or_default();
        let name = cx.new(|cx| TextInput::new("Group name", initial, cx));
        window.focus(&name.read(cx).handle());
        self.group_editor = Some(GroupEditor {
            existing,
            name,
            notice: None,
        });
        cx.notify();
    }

    fn close_group_editor(&mut self, cx: &mut Context<Self>) {
        self.group_editor = None;
        cx.notify();
    }

    fn commit_group_editor(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.group_editor.clone() else {
            return;
        };
        let name = editor.name.read(cx).content().trim().to_string();
        if name.is_empty() {
            if let Some(group_editor) = &mut self.group_editor {
                group_editor.notice = Some("Enter a group name.".into());
            }
            cx.notify();
            return;
        }
        if is_reserved_group_name(&name) {
            if let Some(group_editor) = &mut self.group_editor {
                group_editor.notice =
                    Some("“Default” is reserved for machines without a group.".into());
            }
            cx.notify();
            return;
        }
        let duplicate = self.groups.iter().any(|group| {
            group.eq_ignore_ascii_case(&name) && editor.existing.as_deref() != Some(group.as_str())
        });
        if duplicate {
            if let Some(group_editor) = &mut self.group_editor {
                group_editor.notice = Some(format!("“{name}” already exists."));
            }
            cx.notify();
            return;
        }

        match editor.existing.as_deref() {
            Some(old) => {
                if let Some(group) = self.groups.iter_mut().find(|group| group.as_str() == old) {
                    *group = name.clone();
                }
                for connection in &mut self.connections {
                    if connection.group.as_deref() == Some(old) {
                        connection.group = Some(name.clone());
                    }
                }
            }
            None => {
                self.groups.push(name);
                // A new group may be empty, and empty groups are hidden while
                // a search is active. Clear the search so the new section is
                // visible immediately.
                self.query_input
                    .update(cx, |input, cx| input.set_content("", cx));
                self.query.clear();
            }
        }
        self.group_editor = None;
        self.save_library();
        cx.notify();
    }

    fn delete_group(&mut self, group: &str, cx: &mut Context<Self>) {
        self.groups.retain(|existing| existing != group);
        for connection in &mut self.connections {
            if connection.group.as_deref() == Some(group) {
                connection.group = None;
            }
        }
        self.save_library();
        cx.notify();
    }

    fn set_card_size(&mut self, size: theme::CardSize, cx: &mut Context<Self>) {
        if self.settings.card_size == size {
            return;
        }
        self.settings.card_size = size;
        if self.persist
            && let Err(e) = settings::save(&self.settings)
        {
            log::warn!("could not write {}: {e}", settings::path().display());
        }
        cx.notify();
    }

    fn connect_editor(&mut self, cx: &mut Context<Self>) {
        let password = self
            .editor
            .as_ref()
            .map(|editor| editor.password.read(cx).content())
            .unwrap_or_default();
        let Some(connection) = self.commit_editor(true, cx) else {
            return;
        };
        self.editor = None;
        self.notice = None;
        self.open_session_deferred(connection, password, cx);
        cx.notify();
    }

    /// Save the editor without opening a session.
    fn save_editor(&mut self, cx: &mut Context<Self>) {
        if self.commit_editor(false, cx).is_some() {
            self.editor = None;
            self.notice = None;
            cx.notify();
        }
    }

    fn move_connection_to_group(
        &mut self,
        index: usize,
        group: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if assign_connection_group(&mut self.connections, &mut self.groups, index, group) {
            self.selected = Some(index);
            self.save_library();
            cx.notify();
        }
    }

    fn delete_editor(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else {
            return;
        };
        if let Some(index) = editor.existing {
            let address = self.connections[index].address();
            cx.global::<Passwords>().forget(&address);
            if self.persist {
                crate::secrets::forget_password(&address);
            }
            self.connections.remove(index);
            self.selected = None;
        }
        self.notice = None;
        self.editor = None;
        self.save_library();
        cx.notify();
    }

    fn library(&self) -> store::Library {
        store::Library {
            groups: self.groups.clone(),
            connections: self.connections.clone(),
        }
    }

    fn save_library(&self) {
        if self.persist
            && let Err(e) = store::save(&self.library())
        {
            log::warn!("could not write {}: {e}", store::path().display());
        }
    }

    fn filtered_indices(&self, connections: &[Connection]) -> Vec<usize> {
        let query = self.query.trim().to_lowercase();
        let mut indices: Vec<usize> = connections
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                query.is_empty()
                    || c.name.to_lowercase().contains(&query)
                    || c.host.to_lowercase().contains(&query)
                    || c.protocol.label().to_lowercase().contains(&query)
                    || (c.group.is_none() && DEFAULT_GROUP.to_ascii_lowercase().contains(&query))
                    || c.group
                        .as_ref()
                        .is_some_and(|group| group.to_lowercase().contains(&query))
            })
            .map(|(i, _)| i)
            .collect();
        // Stable: pinned connections first, everything else in its stored order.
        indices.sort_by_key(|&index| !connections[index].pinned);
        indices
    }
}

impl Render for VentoxApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let connections = self.connections.clone();
        let selected = self.selected;
        let editor = self.editor.clone();
        let filtered = self.filtered_indices(&connections);
        let context_menu = self.context_menu;

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::window_bg())
            .font_family(theme::FONT_FAMILY)
            .text_color(theme::text())
            .child(self.titlebar())
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(px(0.))
                    .child(self.sidebar(&connections, &filtered, selected, cx))
                    .child(self.main_area(&connections, &filtered, cx)),
            )
            .children(editor.map(|editor| self.editor_overlay(editor, cx)))
            .children(
                self.quick_connect
                    .clone()
                    .map(|quick| self.quick_connect_overlay(quick, cx)),
            )
            .children(
                self.group_editor
                    .clone()
                    .map(|group| self.group_editor_overlay(group, cx)),
            )
            .children(self.settings_open.then(|| {
                let dark = theme::window_dark(window.appearance());
                self.settings_overlay(dark, cx)
            }))
            .children(context_menu.map(|menu| self.context_menu_overlay(menu, window, cx)))
    }
}

impl VentoxApp {
    fn titlebar(&self) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .h(px(38.))
            .flex_shrink_0()
            .bg(theme::sidebar_bg())
            .child(
                div()
                    .id("titlebar-brand")
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .h_full()
                    .pl(px(14.))
                    .pr(px(14.))
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
                    .child(
                        svg()
                            .path("icons/ventox.svg")
                            .size(px(20.))
                            .text_color(theme::accent()),
                    )
                    .child(
                        div()
                            .text_size(theme::TEXT_CONTROL)
                            .font_weight(theme::WEIGHT_MEDIUM)
                            .text_color(theme::text())
                            .child("Ventox"),
                    ),
            )
            .child(
                div()
                    .id("titlebar-drag")
                    .flex_1()
                    .h_full()
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .pr(px(8.))
                    .child(window_button("icons/minimize.svg", WindowButton::Minimize))
                    .child(window_button("icons/maximize.svg", WindowButton::Zoom))
                    .child(window_button("icons/close.svg", WindowButton::Close)),
            )
    }

    fn sidebar(
        &self,
        connections: &[Connection],
        filtered: &[usize],
        selected: Option<usize>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .w(theme::SIDEBAR_WIDTH)
            .h_full()
            .flex_shrink_0()
            .bg(theme::sidebar_bg())
            // Search
            .child(
                div()
                    .px(px(12.))
                    .pt(px(12.))
                    .pb(px(10.))
                    .child(self.query_input.clone()),
            )
            .child(
                div()
                    .px(px(18.))
                    .pt(px(6.))
                    .pb(px(6.))
                    .text_size(theme::TEXT_MICRO)
                    .font_weight(theme::WEIGHT_SEMIBOLD)
                    .text_color(theme::text_tertiary())
                    .child("Connections"),
            )
            // Connection list
            .child(
                div()
                    .id("connection-list")
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .px(px(8.))
                    .overflow_y_scroll()
                    .children(filtered.iter().map(|&i| {
                        let c = &connections[i];
                        let active = selected == Some(i);
                        div()
                            .id(("connection", i))
                            .on_drag(
                                DraggedConnection {
                                    index: i,
                                    name: c.name.clone().into(),
                                    protocol: c.protocol,
                                },
                                |dragged: &DraggedConnection, position, _, cx| {
                                    dragged.preview(position, cx)
                                },
                            )
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .h(px(46.))
                            .px(px(8.))
                            .rounded_md()
                            .cursor_pointer()
                            .when(active, |s| s.bg(theme::surface_active()))
                            .hover(|s| s.bg(theme::surface_hover()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.connect_connection(i, cx);
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                    this.context_menu = Some(ContextMenu {
                                        index: i,
                                        position: event.position,
                                    });
                                    cx.notify();
                                }),
                            )
                            .child(protocol_tile(c.protocol, px(28.)))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .gap(px(1.))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(theme::TEXT_BODY)
                                            .font_weight(theme::WEIGHT_MEDIUM)
                                            .child(c.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(theme::TEXT_MICRO)
                                            .text_color(theme::text_tertiary())
                                            .child(c.address()),
                                    ),
                            )
                    })),
            )
            .child(div().flex_1())
            // Footer
            .child(
                div()
                    .p(px(8.))
                    .pt(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .id("settings")
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .h(px(34.))
                            .px(px(10.))
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::surface_hover()))
                            .text_size(theme::TEXT_CONTROL)
                            .text_color(theme::text_secondary())
                            .on_click(
                                cx.listener(|this, _, window, cx| this.open_settings(window, cx)),
                            )
                            .child(div().text_size(theme::TEXT_BODY).child("⚙"))
                            .child("Settings"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .h(px(28.))
                            .px(px(10.))
                            .text_size(theme::TEXT_MICRO)
                            .text_color(theme::text_tertiary())
                            .child(format!("Ventox {}", env!("CARGO_PKG_VERSION")))
                            .child("GPL-3.0"),
                    ),
            )
    }

    fn main_area(
        &self,
        connections: &[Connection],
        filtered: &[usize],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let searching = !self.query.trim().is_empty();
        let card_size = self.settings.card_size;
        let has_groups = !self.groups.is_empty();
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            // Header
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(theme::CONTENT_PADDING)
                    .pt(px(24.))
                    .pb(px(16.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(
                                        div()
                                            .text_size(theme::TEXT_LARGE_TITLE)
                                            .font_weight(theme::WEIGHT_SEMIBOLD)
                                            .child("Connections"),
                                    )
                                    .child(new_group_button(cx)),
                            )
                            .child(
                                div()
                                    .text_size(theme::TEXT_SMALL)
                                    .text_color(theme::text_tertiary())
                                    .child(connection_summary(connections.len())),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(quick_connect_button(cx))
                            .child(new_connection_button(cx)),
                    ),
            )
            // Cards
            .child(
                div()
                    .id("connection-cards")
                    .flex_1()
                    .overflow_y_scroll()
                    .px(theme::CONTENT_PADDING)
                    .pb(px(84.))
                    .child(if filtered.is_empty() && (!has_groups || searching) {
                        empty_state(searching, cx)
                    } else if has_groups {
                        let sections =
                            self.group_sections(connections, filtered, card_size, searching, cx);
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(26.))
                            .children(sections)
                            .into_any_element()
                    } else {
                        card_grid(connections, filtered, card_size, cx)
                    }),
            )
            .child(card_size_control(card_size, cx))
    }

    fn group_sections(
        &self,
        connections: &[Connection],
        filtered: &[usize],
        card_size: theme::CardSize,
        searching: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut sections = Vec::new();
        for (group_index, group) in self.groups.iter().enumerate() {
            let members: Vec<usize> = filtered
                .iter()
                .copied()
                .filter(|&index| connections[index].group.as_deref() == Some(group.as_str()))
                .collect();
            if searching && members.is_empty() {
                continue;
            }
            sections.push(group_section(
                connections,
                &members,
                Some(group.clone()),
                group_index,
                card_size,
                cx,
            ));
        }
        let ungrouped: Vec<usize> = filtered
            .iter()
            .copied()
            .filter(|&index| connections[index].group.is_none())
            .collect();
        if !ungrouped.is_empty() || !searching {
            sections.push(group_section(
                connections,
                &ungrouped,
                None,
                self.groups.len(),
                card_size,
                cx,
            ));
        }
        sections
    }

    fn context_menu_overlay(
        &self,
        menu: ContextMenu,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(connection) = self.connections.get(menu.index) else {
            return div().into_any_element();
        };
        let size = window.bounds().size;
        let window_w: f32 = size.width.into();
        let window_h: f32 = size.height.into();
        let x = f32::from(menu.position.x);
        let y = f32::from(menu.position.y);
        let menu_w = 208.0;
        let menu_h = 180.0;
        let left = if x + menu_w + 8.0 > window_w {
            (x - menu_w).max(8.0)
        } else {
            x
        };
        let top = if y + menu_h + 8.0 > window_h {
            (y - menu_h).max(8.0)
        } else {
            y
        };

        div()
            .id("context-scrim")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.context_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.context_menu = None;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .id("context-menu")
                    .occlude()
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(px(menu_w))
                    .py(px(6.))
                    .rounded_lg()
                    .bg(theme::surface_raised())
                    .border_1()
                    .border_color(theme::border_strong())
                    .shadow_lg()
                    .child(
                        div()
                            .px(px(14.))
                            .pt(px(4.))
                            .pb(px(8.))
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(theme::TEXT_BODY)
                                    .font_weight(theme::WEIGHT_SEMIBOLD)
                                    .child(connection.name.clone()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(theme::TEXT_MICRO)
                                            .text_color(connection.protocol.color())
                                            .child(connection.protocol.label()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(theme::TEXT_MICRO)
                                            .text_color(theme::text_tertiary())
                                            .child(connection.address()),
                                    ),
                            ),
                    )
                    .child(context_menu_item("Connect", 0, false, menu.index, cx))
                    .child(context_menu_item("Edit", 1, false, menu.index, cx))
                    .child(context_menu_item(
                        if connection.pinned {
                            "Unpin"
                        } else {
                            "Pin to top"
                        },
                        3,
                        false,
                        menu.index,
                        cx,
                    ))
                    .child(
                        div()
                            .mx(px(8.))
                            .my(px(4.))
                            .h(px(1.))
                            .bg(theme::border_soft()),
                    )
                    .child(context_menu_item("Delete", 2, true, menu.index, cx)),
            )
            .into_any_element()
    }

    fn quick_connect_overlay(&self, quick: QuickConnect, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("quick-scrim")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::overlay_scrim())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close_quick_connect(cx)),
            )
            .child(
                div()
                    .id("quick-sheet")
                    .occlude()
                    .flex()
                    .flex_col()
                    .w(px(460.))
                    .rounded_xl()
                    .overflow_hidden()
                    .bg(theme::surface_raised())
                    .border_1()
                    .border_color(theme::border_strong())
                    .shadow_lg()
                    .on_click(|_, _, _| {})
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        match event.keystroke.key.as_str() {
                            "enter" | "return" => this.submit_quick_connect(cx),
                            "escape" => this.close_quick_connect(cx),
                            "tab" => {
                                if let Some(quick) = &this.quick_connect {
                                    let address = quick.address.read(cx).handle();
                                    let password = quick.password.read(cx).handle();
                                    let next = if address.is_focused(window) {
                                        password
                                    } else {
                                        address
                                    };
                                    window.focus(&next);
                                }
                            }
                            _ => {}
                        }
                    }))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .justify_between()
                            .px(px(24.))
                            .pt(px(22.))
                            .pb(px(16.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .child(
                                        div()
                                            .text_size(theme::TEXT_MODAL_TITLE)
                                            .font_weight(theme::WEIGHT_SEMIBOLD)
                                            .child("Quick connect"),
                                    )
                                    .child(
                                        div()
                                            .text_size(theme::TEXT_SMALL)
                                            .text_color(theme::text_tertiary())
                                            .child("Connect without saving a connection"),
                                    ),
                            )
                            .child(quick_close_button(cx)),
                    )
                    .children(quick.notice.as_ref().map(|notice| {
                        div()
                            .mx(px(22.))
                            .mb(px(4.))
                            .px(px(12.))
                            .py(px(8.))
                            .rounded_md()
                            .bg(theme::fade(theme::red(), 0.12))
                            .text_size(theme::TEXT_SMALL)
                            .text_color(theme::red())
                            .child(notice.clone())
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(14.))
                            .px(px(24.))
                            .pb(px(18.))
                            .child(field("ADDRESS", quick.address.clone()))
                            .child(
                                div()
                                    .text_size(theme::TEXT_MICRO)
                                    .text_color(theme::text_tertiary())
                                    .child("Port defaults to 5900."),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.))
                                    .child(section_label("BACKEND"))
                                    .child(div().flex().gap(px(6.)).children(
                                        Protocol::VNC_IMPLEMENTATIONS.into_iter().map(|protocol| {
                                            quick_protocol_pill(protocol, quick.protocol, cx)
                                        }),
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(field("PASSWORD", quick.password.clone()))
                                    .child(password_hint(PASSWORD_HINT_OPTIONAL)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(8.))
                            .px(px(24.))
                            .py(px(14.))
                            .child(quick_cancel_button(cx))
                            .child(
                                div()
                                    .id("quick-submit")
                                    .flex()
                                    .items_center()
                                    .h(px(32.))
                                    .px(px(14.))
                                    .rounded_lg()
                                    .bg(theme::accent())
                                    .hover(|s| s.bg(theme::accent_hover()))
                                    .cursor_pointer()
                                    .text_size(theme::TEXT_CONTROL)
                                    .font_weight(theme::WEIGHT_SEMIBOLD)
                                    .text_color(theme::accent_text())
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.submit_quick_connect(cx)),
                                    )
                                    .child("Connect"),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn group_editor_overlay(&self, editor: GroupEditor, cx: &mut Context<Self>) -> AnyElement {
        let is_new = editor.existing.is_none();
        div()
            .id("group-scrim")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::overlay_scrim())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close_group_editor(cx)),
            )
            .child(
                div()
                    .id("group-sheet")
                    .occlude()
                    .flex()
                    .flex_col()
                    .w(px(430.))
                    .rounded_xl()
                    .overflow_hidden()
                    .bg(theme::surface_raised())
                    .border_1()
                    .border_color(theme::border_strong())
                    .shadow_lg()
                    .on_click(|_, _, _| {})
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                        match event.keystroke.key.as_str() {
                            "enter" | "return" => this.commit_group_editor(cx),
                            "escape" => this.close_group_editor(cx),
                            _ => {}
                        }
                    }))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .justify_between()
                            .px(px(24.))
                            .pt(px(22.))
                            .pb(px(16.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .child(
                                        div()
                                            .text_size(theme::TEXT_MODAL_TITLE)
                                            .font_weight(theme::WEIGHT_SEMIBOLD)
                                            .child(if is_new {
                                                "New group"
                                            } else {
                                                "Rename group"
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(theme::TEXT_SMALL)
                                            .text_color(theme::text_tertiary())
                                            .child(if is_new {
                                                "Group machines by place or purpose."
                                            } else {
                                                "Connections in this group move with it."
                                            }),
                                    ),
                            )
                            .child(group_close_button(cx)),
                    )
                    .children(editor.notice.as_ref().map(|notice| {
                        div()
                            .mx(px(22.))
                            .mb(px(4.))
                            .px(px(12.))
                            .py(px(8.))
                            .rounded_md()
                            .bg(theme::fade(theme::red(), 0.12))
                            .text_size(theme::TEXT_SMALL)
                            .text_color(theme::red())
                            .child(notice.clone())
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .px(px(24.))
                            .pb(px(18.))
                            .child(field("GROUP NAME", editor.name.clone()))
                            .child(
                                div()
                                    .text_size(theme::TEXT_MICRO)
                                    .text_color(theme::text_tertiary())
                                    .child("Use a location or a purpose, such as Guangzhou or Build lab."),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(8.))
                            .px(px(24.))
                            .py(px(14.))
                            .child(group_cancel_button(cx))
                            .child(group_submit_button(
                                if is_new {
                                    "Create group"
                                } else {
                                    "Save name"
                                },
                                cx,
                            )),
                    ),
            )
            .into_any_element()
    }

    fn settings_overlay(&self, dark: bool, cx: &mut Context<Self>) -> AnyElement {
        let about_rows: Vec<_> = about::rows()
            .into_iter()
            .filter(|(label, _)| !matches!(*label, "Source" | "Upstream" | "License"))
            .collect();
        let about_split = about_rows.len().div_ceil(2);
        div()
            .id("settings-scrim")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::overlay_scrim())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.settings_open = false;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .id("settings-sheet")
                    .occlude()
                    .flex()
                    .flex_col()
                    .w(px(640.))
                    .max_h(relative(0.9))
                    .rounded_xl()
                    .overflow_hidden()
                    .bg(theme::surface_raised())
                    .border_1()
                    .border_color(theme::border_strong())
                    .shadow_lg()
                    .on_click(|_, _, _| {})
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .justify_between()
                            .px(px(24.))
                            .pt(px(22.))
                            .pb(px(14.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .child(
                                        div()
                                            .text_size(theme::TEXT_MODAL_TITLE)
                                            .font_weight(theme::WEIGHT_SEMIBOLD)
                                            .child("Settings"),
                                    )
                                    .child(
                                        div()
                                            .text_size(theme::TEXT_SMALL)
                                            .text_color(theme::text_tertiary())
                                            .child("Appearance and versions"),
                                    ),
                            )
                            .child(settings_close_button(cx)),
                    )
                    .children(self.notice.as_ref().map(|notice| {
                        div()
                            .px(px(24.))
                            .pb(px(10.))
                            .text_size(theme::TEXT_SMALL)
                            .text_color(theme::text_secondary())
                            .child(notice.clone())
                    }))
                    .child(
                        div()
                            .id("settings-rows")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h(px(0.))
                            .gap(px(12.))
                            .px(px(24.))
                            .pb(px(18.))
                            .overflow_y_scroll()
                            .child(
                                div()
                                    .text_size(theme::TEXT_MICRO)
                                    .font_weight(theme::WEIGHT_SEMIBOLD)
                                    .text_color(theme::text_tertiary())
                                    .child("Appearance"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(10.))
                                    .children(theme::ThemeChoice::ALL.into_iter().map(|choice| {
                                        theme_card(choice, self.settings.theme, dark, cx)
                                    })),
                            )
                            .child(
                                div()
                                    .text_size(theme::TEXT_MICRO)
                                    .text_color(theme::text_tertiary())
                                    .child(
                                        "Auto uses omarchy's wallpaper colors, falling back to system light/dark.",
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(theme::TEXT_MICRO)
                                    .font_weight(theme::WEIGHT_SEMIBOLD)
                                    .text_color(theme::text_tertiary())
                                    .child("New connections"),
                            )
                            .child(settings_toggle_row(
                                "Send clipboard text",
                                self.settings.send_clipboard,
                                0,
                                cx,
                            ))
                            .child(settings_toggle_row(
                                "Receive clipboard text",
                                self.settings.receive_clipboard,
                                1,
                                cx,
                            ))
                            .child(settings_toggle_row(
                                "Grab keyboard",
                                self.settings.grab_keyboard,
                                2,
                                cx,
                            ))
                            .child(
                                div()
                                    .text_size(theme::TEXT_MICRO)
                                    .font_weight(theme::WEIGHT_SEMIBOLD)
                                    .text_color(theme::text_tertiary())
                                    .child("Data"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .id("import-connections")
                                            .flex()
                                            .items_center()
                                            .h(px(32.))
                                            .px(px(14.))
                                            .rounded_lg()
                                            .bg(theme::surface())
                                            .border_1()
                                            .border_color(theme::border())
                                            .hover(|s| s.bg(theme::surface_hover()))
                                            .cursor_pointer()
                                            .text_size(theme::TEXT_CONTROL)
                                            .text_color(theme::text_secondary())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.import_connections(cx)
                                            }))
                                            .child("Import connections"),
                                    )
                                    .child(
                                        div()
                                            .id("export-connections")
                                            .flex()
                                            .items_center()
                                            .h(px(32.))
                                            .px(px(14.))
                                            .rounded_lg()
                                            .bg(theme::surface())
                                            .border_1()
                                            .border_color(theme::border())
                                            .hover(|s| s.bg(theme::surface_hover()))
                                            .cursor_pointer()
                                            .text_size(theme::TEXT_CONTROL)
                                            .text_color(theme::text_secondary())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.export_connections(cx)
                                            }))
                                            .child("Export connections"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(theme::TEXT_MICRO)
                                    .text_color(theme::text_tertiary())
                                    .child("Connections only. Passwords are never exported."),
                            )
                            .child(
                                div()
                                    .my(px(2.))
                                    .h(px(1.))
                                    .bg(theme::border_soft()),
                            )
                            .child(
                                div()
                                    .text_size(theme::TEXT_MICRO)
                                    .font_weight(theme::WEIGHT_SEMIBOLD)
                                    .text_color(theme::text_tertiary())
                                    .child("About"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .child(
                                        div()
                                            .text_size(theme::TEXT_SMALL)
                                            .text_color(theme::text())
                                            .child("Free software."),
                                    )
                                    .child(about_link(
                                        "Source",
                                        "github.com/jianlongliu/vento",
                                        about::SOURCE_URL,
                                        cx,
                                    ))
                                    .child(about_link(
                                        "Upstream",
                                        "github.com/pgaskin/vento",
                                        about::UPSTREAM_URL,
                                        cx,
                                    ))
                                    .child(about_link(
                                        "License",
                                        "GPL-3.0-or-later",
                                        about::LICENSE_URL,
                                        cx,
                                    ))
                                    .child(
                                        div()
                                            .text_size(theme::TEXT_MICRO)
                                            .text_color(theme::text_tertiary())
                                            .child("If you paid for it, you were overcharged."),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(20.))
                                    .children([0, 1].into_iter().map(|column| {
                                        let rows = if column == 0 {
                                            &about_rows[..about_split]
                                        } else {
                                            &about_rows[about_split..]
                                        };
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .gap(px(2.))
                                            .children(rows.iter().map(|(label, value)| {
                                                div()
                                                    .flex()
                                                    .items_start()
                                                    .justify_between()
                                                    .gap(px(12.))
                                                    .child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .w(px(105.))
                                                            .text_size(theme::TEXT_SMALL)
                                                            .text_color(theme::text_tertiary())
                                                            .child(*label),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .text_size(theme::TEXT_SMALL)
                                                            .text_color(theme::text_secondary())
                                                            .child(value.clone()),
                                                    )
                                            }))
                                    })),
                            )
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .px(px(24.))
                            .py(px(14.))
                            .child(
                                div()
                                    .id("settings-close")
                                    .flex()
                                    .items_center()
                                    .h(px(32.))
                                    .px(px(14.))
                                    .rounded_lg()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::surface_hover()))
                                    .text_size(theme::TEXT_CONTROL)
                                    .text_color(theme::text_secondary())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings_open = false;
                                        cx.notify();
                                    }))
                                    .child("Close"),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn editor_overlay(&self, editor: EditorState, cx: &mut Context<Self>) -> AnyElement {
        let is_new = editor.existing.is_none();
        let password_hint_text = if matches!(
            editor.protocol,
            Protocol::VncRust | Protocol::VncLibVnc | Protocol::VncTigerVnc
        ) && editor.username.read(cx).content().trim().is_empty()
        {
            PASSWORD_HINT_VNC
        } else {
            PASSWORD_HINT_OPTIONAL
        };
        div()
            .id("editor-scrim")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::overlay_scrim())
            .on_click(cx.listener(|this, _, _, cx| this.close_editor(cx)))
            .child(
                div()
                    .id("editor-sheet")
                    .occlude()
                    .flex()
                    .flex_col()
                    .w(px(600.))
                    .max_h(relative(0.9))
                    .rounded_xl()
                    .overflow_hidden()
                    .bg(theme::surface_raised())
                    .border_1()
                    .border_color(theme::border_strong())
                    .shadow_lg()
                    .on_click(|_, _, _| {})
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        match event.keystroke.key.as_str() {
                            "tab" => {
                                this.editor_focus_next(event.keystroke.modifiers.shift, window, cx)
                            }
                            "enter" | "return" => {
                                if this.editor_password_focused(window, cx) {
                                    this.connect_editor(cx);
                                } else {
                                    this.editor_focus_next(false, window, cx);
                                }
                            }
                            "escape" => this.close_editor(cx),
                            _ => {}
                        }
                    }))
                    // Header
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .justify_between()
                            .px(px(24.))
                            .pt(px(22.))
                            .pb(px(16.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .child(
                                        div()
                                            .text_size(theme::TEXT_MODAL_TITLE)
                                            .font_weight(theme::WEIGHT_SEMIBOLD)
                                            .child(if is_new {
                                                "New connection"
                                            } else {
                                                "Edit connection"
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(theme::TEXT_SMALL)
                                            .text_color(theme::text_tertiary())
                                            .child("Connect to a remote desktop"),
                                    ),
                            )
                            .child(close_button(cx)),
                    )
                    .children(self.notice.as_ref().map(|notice| {
                        div()
                            .mx(px(24.))
                            .mb(px(4.))
                            .px(px(12.))
                            .py(px(8.))
                            .rounded_md()
                            .bg(theme::fade(theme::red(), 0.12))
                            .text_size(theme::TEXT_SMALL)
                            .text_color(theme::red())
                            .child(notice.clone())
                    }))
                    // Body
                    .child(
                        div()
                            .id("editor-body")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h(px(0.))
                            .gap(px(14.))
                            .px(px(24.))
                            .pb(px(20.))
                            .overflow_y_scroll()
                            .track_scroll(&editor.scroll)
                            .child(field("PROTOCOL", protocol_picker(editor.protocol, cx)))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.))
                                    .child(section_label("GROUP"))
                                    .child(group_picker(
                                        editor.group.as_deref(),
                                        &self.groups,
                                        cx,
                                    ))
                                    .when(self.groups.is_empty(), |s| {
                                        s.child(
                                            div()
                                                .text_size(theme::TEXT_MICRO)
                                                .text_color(theme::text_tertiary())
                                                .child("Create a group from the Connections page to assign one."),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(10.))
                                    .child(field("NAME", editor.name.clone()))
                                    .child(field("USERNAME", editor.username.clone())),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(10.))
                                    .child(field("ADDRESS", editor.host.clone()))
                                    .child(field_fixed("PORT", px(104.), editor.port.clone())),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(field("PASSWORD", editor.password.clone()))
                                    .child(password_hint(password_hint_text)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.))
                                    .child(section_label("OPTIONS"))
                                    .child(toggle_row(
                                        "Send clipboard text",
                                        editor.send_clipboard,
                                        0,
                                        cx,
                                    ))
                                    .child(toggle_row(
                                        "Receive clipboard text",
                                        editor.receive_clipboard,
                                        1,
                                        cx,
                                    ))
                                    .child(toggle_row("Grab keyboard", editor.grab_keyboard, 2, cx))
                                    .child(toggle_row("Save password", editor.save_password, 3, cx))
                                    .when(editor.protocol == Protocol::RdpFreeRdp, |s| {
                                        s.child(toggle_row(
                                            "Admin session (/admin)",
                                            editor.admin,
                                            4,
                                            cx,
                                        ))
                                    }),
                            ),
                    )
                    // Footer
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px(px(24.))
                            .py(px(14.))
                            .child(div().when(!is_new, |s| {
                                s.child(
                                    div()
                                        .id("delete-connection")
                                        .flex()
                                        .items_center()
                                        .h(px(32.))
                                        .px(px(14.))
                                        .rounded_lg()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(theme::fade(theme::red(), 0.12)))
                                        .text_size(theme::TEXT_CONTROL)
                                        .text_color(theme::red())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let Some(editor) = &mut this.editor else {
                                                return;
                                            };
                                            if editor.delete_armed {
                                                this.delete_editor(cx);
                                            } else {
                                                editor.delete_armed = true;
                                                cx.notify();
                                            }
                                        }))
                                        .child(if editor.delete_armed {
                                            "Confirm delete"
                                        } else {
                                            "Delete"
                                        }),
                                )
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .id("cancel-connection")
                                            .flex()
                                            .items_center()
                                            .h(px(32.))
                                            .px(px(14.))
                                            .rounded_lg()
                                            .bg(theme::surface())
                                            .border_1()
                                            .border_color(theme::border())
                                            .hover(|s| s.bg(theme::surface_hover()))
                                            .cursor_pointer()
                                            .text_size(theme::TEXT_CONTROL)
                                            .font_weight(theme::WEIGHT_MEDIUM)
                                            .text_color(theme::text_secondary())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.close_editor(cx)
                                            }))
                                            .child("Cancel"),
                                    )
                                    .child(
                                        div()
                                            .id("save-connection")
                                            .flex()
                                            .items_center()
                                            .h(px(32.))
                                            .px(px(14.))
                                            .rounded_lg()
                                            .bg(theme::surface())
                                            .border_1()
                                            .border_color(theme::border())
                                            .hover(|s| s.bg(theme::surface_hover()))
                                            .cursor_pointer()
                                            .text_size(theme::TEXT_CONTROL)
                                            .font_weight(theme::WEIGHT_MEDIUM)
                                            .text_color(theme::text_secondary())
                                            .on_click(
                                                cx.listener(|this, _, _, cx| this.save_editor(cx)),
                                            )
                                            .child("Save"),
                                    )
                                    .child(
                                        div()
                                            .id("connect-connection")
                                            .flex()
                                            .items_center()
                                            .h(px(32.))
                                            .px(px(14.))
                                            .rounded_lg()
                                            .bg(theme::accent())
                                            .hover(|s| s.bg(theme::accent_hover()))
                                            .cursor_pointer()
                                            .text_size(theme::TEXT_CONTROL)
                                            .font_weight(theme::WEIGHT_SEMIBOLD)
                                            .text_color(theme::accent_text())
                                            .on_click(
                                                cx.listener(|this, _, _, cx| {
                                                    this.connect_editor(cx)
                                                }),
                                            )
                                            .child("Save and Connect"),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }
}

#[derive(Clone, Copy)]
enum WindowButton {
    Minimize,
    Zoom,
    Close,
}

fn window_button(icon: &'static str, kind: WindowButton) -> AnyElement {
    let close = matches!(kind, WindowButton::Close);
    let id = match kind {
        WindowButton::Minimize => "window-minimize",
        WindowButton::Zoom => "window-zoom",
        WindowButton::Close => "window-close",
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(24.))
        .rounded_md()
        .cursor_pointer()
        .hover(move |s| {
            if close {
                s.bg(theme::fade(theme::red(), 0.18))
            } else {
                s.bg(theme::surface_hover())
            }
        })
        .on_mouse_down(MouseButton::Left, move |_, window, cx| match kind {
            WindowButton::Minimize => window.minimize_window(),
            WindowButton::Zoom => window.zoom_window(),
            WindowButton::Close => cx.quit(),
        })
        .child(
            svg()
                .path(icon)
                .size(px(14.))
                .text_color(theme::text_secondary()),
        )
        .into_any_element()
}

fn theme_card(
    choice: theme::ThemeChoice,
    selected: theme::ThemeChoice,
    dark: bool,
    cx: &mut Context<VentoxApp>,
) -> AnyElement {
    let palette = theme::palette_for(choice, Some(dark));
    let active = choice == selected;
    div()
        .id(("theme", choice as usize))
        .flex()
        .flex_col()
        .gap(px(7.))
        .w(px(285.))
        .p(px(12.))
        .rounded_lg()
        .bg(palette.surface)
        .border_1()
        .border_color(rgba(0x00000000))
        .cursor_pointer()
        .hover(move |s| s.border_color(palette.border_strong))
        .on_click(cx.listener(move |this, _, window, cx| this.set_theme(choice, window, cx)))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(theme::TEXT_CONTROL)
                        .font_weight(theme::WEIGHT_SEMIBOLD)
                        .text_color(palette.text)
                        .child(choice.label()),
                )
                .when(active, |s| {
                    s.child(div().size(px(8.)).rounded_full().bg(palette.accent))
                }),
        )
        .child(
            div()
                .text_size(theme::TEXT_MICRO)
                .text_color(palette.text_secondary)
                .child(choice.description()),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .child(swatch(palette.accent))
                .child(swatch(palette.protocol_tigervnc))
                .child(swatch(palette.green))
                .child(swatch(palette.yellow))
                .child(swatch(palette.red))
                .child(div().flex_1().h(px(12.)).rounded_sm().bg(palette.window_bg)),
        )
        .into_any_element()
}

fn swatch(color: gpui::Rgba) -> AnyElement {
    div()
        .size(px(12.))
        .rounded_sm()
        .bg(color)
        .into_any_element()
}

fn quick_connect_button(cx: &mut Context<VentoxApp>) -> AnyElement {
    div()
        .id("quick-connect")
        .flex()
        .items_center()
        .h(px(32.))
        .px(px(14.))
        .rounded_lg()
        .bg(theme::surface())
        .border_1()
        .border_color(theme::border())
        .hover(|s| s.bg(theme::surface_hover()))
        .cursor_pointer()
        .text_size(theme::TEXT_CONTROL)
        .font_weight(theme::WEIGHT_MEDIUM)
        .text_color(theme::text_secondary())
        .on_click(cx.listener(|this, _, window, cx| this.open_quick_connect(window, cx)))
        .child("Quick connect")
        .into_any_element()
}

fn quick_close_button(cx: &mut Context<VentoxApp>) -> AnyElement {
    div()
        .id("quick-close")
        .flex()
        .items_center()
        .justify_center()
        .size(px(26.))
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(theme::surface_hover()))
        .text_size(theme::TEXT_BODY)
        .text_color(theme::text_secondary())
        .on_click(cx.listener(|this, _, _, cx| this.close_quick_connect(cx)))
        .child("✕")
        .into_any_element()
}

fn settings_close_button(cx: &mut Context<VentoxApp>) -> AnyElement {
    div()
        .id("settings-close-icon")
        .flex()
        .items_center()
        .justify_center()
        .size(px(26.))
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(theme::surface_hover()))
        .text_size(theme::TEXT_BODY)
        .text_color(theme::text_secondary())
        .on_click(cx.listener(|this, _, _, cx| {
            this.settings_open = false;
            cx.notify();
        }))
        .child("✕")
        .into_any_element()
}

fn quick_cancel_button(cx: &mut Context<VentoxApp>) -> AnyElement {
    div()
        .id("quick-cancel")
        .flex()
        .items_center()
        .h(px(32.))
        .px(px(14.))
        .rounded_lg()
        .cursor_pointer()
        .hover(|s| s.bg(theme::surface_hover()))
        .text_size(theme::TEXT_CONTROL)
        .text_color(theme::text_secondary())
        .on_click(cx.listener(|this, _, _, cx| this.close_quick_connect(cx)))
        .child("Cancel")
        .into_any_element()
}

fn quick_protocol_pill(
    protocol: Protocol,
    selected: Protocol,
    cx: &mut Context<VentoxApp>,
) -> AnyElement {
    let active = protocol == selected;
    div()
        .id(("quick-protocol", protocol as usize))
        .flex()
        .flex_1()
        .flex_col()
        .gap(px(1.))
        .px(px(9.))
        .py(px(7.))
        .rounded_md()
        .bg(if active {
            theme::fade(protocol.color(), 0.10)
        } else {
            theme::surface()
        })
        .border_1()
        .border_color(if active {
            theme::fade(protocol.color(), 0.65)
        } else {
            theme::border()
        })
        .cursor_pointer()
        .hover(|s| s.bg(theme::surface_hover()))
        .on_click(cx.listener(move |this, _, _, cx| {
            if let Some(quick) = &mut this.quick_connect {
                quick.protocol = protocol;
            }
            cx.notify();
        }))
        .child(
            div()
                .text_size(theme::TEXT_MICRO)
                .font_weight(theme::WEIGHT_SEMIBOLD)
                .text_color(if active {
                    protocol.color()
                } else {
                    theme::text()
                })
                .child(protocol.label()),
        )
        .child(
            div()
                .truncate()
                .text_size(px(9.5))
                .text_color(theme::text_tertiary())
                .child(protocol.description()),
        )
        .into_any_element()
}

fn about_link(
    label: &'static str,
    text: &'static str,
    url: &'static str,
    cx: &mut Context<VentoxApp>,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(
            div()
                .w(px(64.))
                .text_size(theme::TEXT_SMALL)
                .text_color(theme::text_tertiary())
                .child(label),
        )
        .child(link_button(text, url, cx))
        .into_any_element()
}

fn link_button(label: &'static str, url: &'static str, cx: &mut Context<VentoxApp>) -> AnyElement {
    div()
        .id(label)
        .cursor_pointer()
        .text_size(theme::TEXT_SMALL)
        .text_color(theme::accent())
        .hover(|s| s.text_color(theme::accent_hover()).underline())
        .on_click(cx.listener(move |_, _, _, cx| cx.open_url(url)))
        .child(label)
        .into_any_element()
}

fn settings_toggle_row(
    label: &'static str,
    on: bool,
    kind: u8,
    cx: &mut Context<VentoxApp>,
) -> AnyElement {
    div()
        .id(("settings-toggle", kind as usize))
        .flex()
        .items_center()
        .justify_between()
        .h(px(30.))
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(theme::fade(theme::text(), 0.05)))
        .child(
            div()
                .px(px(4.))
                .text_size(theme::TEXT_CONTROL)
                .text_color(theme::text_secondary())
                .child(label),
        )
        .child(
            div()
                .flex()
                .items_center()
                .mr(px(4.))
                .w(px(34.))
                .h(px(20.))
                .p(px(2.))
                .rounded_full()
                .bg(if on {
                    theme::accent()
                } else {
                    theme::surface_active()
                })
                .child(
                    div()
                        .size(px(16.))
                        .rounded_full()
                        .bg(if on {
                            theme::accent_text()
                        } else {
                            theme::text_secondary()
                        })
                        .when(on, |s| s.ml(px(14.))),
                ),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            match kind {
                0 => this.settings.send_clipboard = !this.settings.send_clipboard,
                1 => this.settings.receive_clipboard = !this.settings.receive_clipboard,
                _ => this.settings.grab_keyboard = !this.settings.grab_keyboard,
            }
            if this.persist
                && let Err(e) = settings::save(&this.settings)
            {
                log::warn!("could not write {}: {e}", settings::path().display());
            }
            cx.notify();
        }))
        .into_any_element()
}

const PASSWORD_HINT_OPTIONAL: &str =
    "Optional. You can also leave this empty and enter it when prompted.";
const PASSWORD_HINT_VNC: &str = "For VNC, leave Username empty and enter the VNC password here.";

fn password_hint(text: &'static str) -> AnyElement {
    div()
        .text_size(theme::TEXT_MICRO)
        .text_color(theme::text_tertiary())
        .child(text)
        .into_any_element()
}

fn connection_summary(saved: usize) -> String {
    match saved {
        0 => "No saved connections".to_string(),
        1 => "1 saved connection".to_string(),
        count => format!("{count} saved connections"),
    }
}

fn is_reserved_group_name(name: &str) -> bool {
    name.eq_ignore_ascii_case(DEFAULT_GROUP)
}

/// Put a machine into `group`, or back into Default when it is `None`.
/// Returns whether anything changed.
fn assign_connection_group(
    connections: &mut [Connection],
    groups: &mut Vec<String>,
    index: usize,
    group: Option<String>,
) -> bool {
    let target = group.filter(|group| !group.trim().is_empty());
    let Some(connection) = connections.get_mut(index) else {
        return false;
    };
    if connection.group == target {
        return false;
    }
    if let Some(group) = &target
        && !groups
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(group))
    {
        groups.push(group.clone());
    }
    connection.group = target;
    true
}

fn normalize_groups(groups: &mut Vec<String>, connections: &mut [Connection]) {
    let mut normalized: Vec<String> = Vec::new();
    for group in groups.drain(..) {
        let group = group.trim();
        if group.is_empty()
            || is_reserved_group_name(group)
            || normalized
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(group))
        {
            continue;
        }
        normalized.push(group.to_string());
    }
    for connection in connections {
        let group = connection
            .group
            .as_deref()
            .map(str::trim)
            .filter(|group| !group.is_empty() && !is_reserved_group_name(group))
            .map(str::to_string);
        let Some(group) = group else {
            connection.group = None;
            continue;
        };
        if let Some(existing) = normalized
            .iter()
            .find(|existing| existing.eq_ignore_ascii_case(&group))
        {
            connection.group = Some(existing.clone());
        } else {
            normalized.push(group.clone());
            connection.group = Some(group);
        }
    }
    *groups = normalized;
}

fn new_group_button(cx: &mut Context<VentoxApp>) -> AnyElement {
    div()
        .id("new-group")
        .flex()
        .items_center()
        .gap(px(4.))
        .h(px(24.))
        .px(px(8.))
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(theme::surface_hover()))
        .text_size(theme::TEXT_MICRO)
        .font_weight(theme::WEIGHT_MEDIUM)
        .text_color(theme::text_tertiary())
        .on_click(cx.listener(|this, _, window, cx| this.open_group_editor(None, window, cx)))
        .child(div().text_size(px(12.)).child("+"))
        .child("New group")
        .into_any_element()
}

#[derive(Clone, Copy)]
enum GroupAction {
    AddMachine,
    Rename,
    Delete,
}

fn group_action_button(
    kind: GroupAction,
    group_index: usize,
    group: Option<String>,
    cx: &mut Context<VentoxApp>,
) -> AnyElement {
    let (label, danger) = match kind {
        GroupAction::AddMachine => ("+", false),
        GroupAction::Rename => ("✎", false),
        GroupAction::Delete => ("✕", true),
    };
    div()
        .id(("group-action", group_index * 3 + kind as usize))
        .flex()
        .items_center()
        .justify_center()
        .size(px(22.))
        .rounded_md()
        .cursor_pointer()
        .text_size(px(12.))
        .text_color(theme::text_tertiary())
        .hover(move |s| {
            if danger {
                s.bg(theme::fade(theme::red(), 0.12))
                    .text_color(theme::red())
            } else {
                s.bg(theme::surface_hover()).text_color(theme::text())
            }
        })
        .on_click(cx.listener(move |this, _, window, cx| match kind {
            GroupAction::AddMachine => this.open_new_editor(group.clone(), window, cx),
            GroupAction::Rename => this.open_group_editor(group.clone(), window, cx),
            GroupAction::Delete => {
                if let Some(group) = group.as_deref() {
                    this.delete_group(group, cx);
                }
            }
        }))
        .child(label)
        .into_any_element()
}

fn group_section(
    connections: &[Connection],
    members: &[usize],
    group: Option<String>,
    group_index: usize,
    card_size: theme::CardSize,
    cx: &mut Context<VentoxApp>,
) -> AnyElement {
    let group_name = group.clone().unwrap_or_else(|| DEFAULT_GROUP.into());
    let drop_group = group.clone();
    let mut header = div()
        .flex()
        .items_center()
        .gap(px(7.))
        .pb(px(10.))
        .child(
            div()
                .max_w(px(320.))
                .truncate()
                .text_size(theme::TEXT_BODY)
                .font_weight(theme::WEIGHT_SEMIBOLD)
                .text_color(theme::text())
                .child(group_name),
        )
        .child(
            div()
                .text_size(theme::TEXT_MICRO)
                .text_color(theme::text_tertiary())
                .child(members.len().to_string()),
        )
        .child(div().flex_1().h(px(1.)).bg(theme::border_soft()))
        .child(group_action_button(
            GroupAction::AddMachine,
            group_index,
            group.clone(),
            cx,
        ));
    if group.is_some() {
        header = header
            .child(group_action_button(
                GroupAction::Rename,
                group_index,
                group.clone(),
                cx,
            ))
            .child(group_action_button(
                GroupAction::Delete,
                group_index,
                group,
                cx,
            ));
    }

    let body = if members.is_empty() {
        div()
            .flex()
            .items_center()
            .justify_center()
            .h(px(64.))
            .rounded_lg()
            .border_1()
            .border_dashed()
            .border_color(theme::border_soft())
            .bg(theme::fade(theme::text(), 0.02))
            .text_size(theme::TEXT_SMALL)
            .text_color(theme::text_tertiary())
            .child("Drag a machine here, or use + to add one.")
            .into_any_element()
    } else {
        card_grid(connections, members, card_size, cx)
    };

    div()
        .id(("group-drop", group_index))
        .flex()
        .flex_col()
        .on_drop(
            cx.listener(move |this, dragged: &DraggedConnection, _, cx| {
                this.move_connection_to_group(dragged.index, drop_group.clone(), cx);
            }),
        )
        .child(header)
        .child(body)
        .into_any_element()
}

fn card_grid(
    connections: &[Connection],
    indices: &[usize],
    card_size: theme::CardSize,
    cx: &mut Context<VentoxApp>,
) -> AnyElement {
    let cards: Vec<AnyElement> = indices
        .iter()
        .map(|&index| connection_card(connections, index, card_size, cx).into_any_element())
        .collect();
    div()
        .flex()
        .flex_wrap()
        .gap(px(16.))
        .children(cards)
        .into_any_element()
}

fn card_size_control(card_size: theme::CardSize, cx: &mut Context<VentoxApp>) -> AnyElement {
    let active = card_size.index();
    let mut labels = Vec::new();
    let mut dots = Vec::new();
    for (index, size) in theme::CardSize::ALL.into_iter().enumerate() {
        let center = 7.0 + index as f32 * 45.0;
        labels.push(
            div()
                .absolute()
                .left(px(center - 7.0))
                .w(px(14.))
                .text_center()
                .text_size(px(9.))
                .font_weight(theme::WEIGHT_SEMIBOLD)
                .text_color(if index == active {
                    theme::accent()
                } else {
                    theme::text_tertiary()
                })
                .child(size.short_label())
                .into_any_element(),
        );
        dots.push(
            div()
                .absolute()
                .left(px(center - 2.0))
                .top(px(7.))
                .size(px(4.))
                .rounded_full()
                .bg(theme::text_tertiary())
                .into_any_element(),
        );
    }

    let thumb_center = 7.0 + active as f32 * 45.0;
    let mut track = div()
        .relative()
        .h(px(18.))
        .w(px(105.))
        .child(
            div()
                .absolute()
                .left(px(7.))
                .right(px(8.))
                .top(px(8.))
                .h(px(2.))
                .rounded_full()
                .bg(theme::surface_active()),
        )
        .children(dots)
        .child(
            div()
                .absolute()
                .left(px(thumb_center - 7.0))
                .top(px(2.))
                .size(px(14.))
                .rounded_full()
                .bg(theme::accent())
                .border_1()
                .border_color(theme::surface_raised()),
        );
    for (index, size) in theme::CardSize::ALL.into_iter().enumerate() {
        track = track.child(
            div()
                .id(("card-size-zone", index))
                .absolute()
                .left(px(index as f32 * 35.0))
                .top(px(0.))
                .w(px(35.))
                .h_full()
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| this.set_card_size(size, cx)),
                )
                .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                    if event.dragging() {
                        this.set_card_size(size, cx);
                    }
                })),
        );
    }

    div()
        .absolute()
        .right(px(24.))
        .bottom(px(22.))
        .occlude()
        .flex()
        .items_center()
        .gap(px(10.))
        .h(px(40.))
        .px(px(12.))
        .rounded_full()
        .bg(theme::surface_raised())
        .border_1()
        .border_color(theme::border_strong())
        .shadow_lg()
        .child(
            div()
                .text_size(px(9.5))
                .font_weight(theme::WEIGHT_SEMIBOLD)
                .text_color(theme::text_tertiary())
                .child("CARD SIZE"),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .w(px(105.))
                .child(div().relative().h(px(12.)).w(px(105.)).children(labels))
                .child(track),
        )
        .into_any_element()
}

fn group_close_button(cx: &mut Context<VentoxApp>) -> AnyElement {
    div()
        .id("group-close")
        .flex()
        .items_center()
        .justify_center()
        .size(px(26.))
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(theme::surface_hover()))
        .text_size(theme::TEXT_BODY)
        .text_color(theme::text_secondary())
        .on_click(cx.listener(|this, _, _, cx| this.close_group_editor(cx)))
        .child("✕")
        .into_any_element()
}

fn group_cancel_button(cx: &mut Context<VentoxApp>) -> AnyElement {
    div()
        .id("group-cancel")
        .flex()
        .items_center()
        .h(px(32.))
        .px(px(14.))
        .rounded_lg()
        .cursor_pointer()
        .hover(|s| s.bg(theme::surface_hover()))
        .text_size(theme::TEXT_CONTROL)
        .text_color(theme::text_secondary())
        .on_click(cx.listener(|this, _, _, cx| this.close_group_editor(cx)))
        .child("Cancel")
        .into_any_element()
}

fn group_submit_button(label: &'static str, cx: &mut Context<VentoxApp>) -> AnyElement {
    div()
        .id("group-submit")
        .flex()
        .items_center()
        .h(px(32.))
        .px(px(14.))
        .rounded_lg()
        .bg(theme::accent())
        .hover(|s| s.bg(theme::accent_hover()))
        .cursor_pointer()
        .text_size(theme::TEXT_CONTROL)
        .font_weight(theme::WEIGHT_SEMIBOLD)
        .text_color(theme::accent_text())
        .on_click(cx.listener(|this, _, _, cx| this.commit_group_editor(cx)))
        .child(label)
        .into_any_element()
}

fn group_picker(
    selected: Option<&str>,
    groups: &[String],
    cx: &mut Context<VentoxApp>,
) -> AnyElement {
    let mut row = div().flex().flex_wrap().gap(px(6.)).child(group_option(
        "No group",
        selected.is_none(),
        None,
        0,
        cx,
    ));
    for (index, group) in groups.iter().enumerate() {
        row = row.child(group_option(
            group.as_str(),
            selected == Some(group.as_str()),
            Some(group.clone()),
            index + 1,
            cx,
        ));
    }
    row.into_any_element()
}

fn group_option(
    label: &str,
    active: bool,
    value: Option<String>,
    option_index: usize,
    cx: &mut Context<VentoxApp>,
) -> AnyElement {
    div()
        .id(("group-option", option_index))
        .px(px(9.))
        .py(px(4.))
        .max_w(px(220.))
        .rounded_md()
        .cursor_pointer()
        .bg(if active {
            theme::fade(theme::accent(), 0.10)
        } else {
            theme::surface()
        })
        .border_1()
        .border_color(if active {
            theme::fade(theme::accent(), 0.65)
        } else {
            theme::border()
        })
        .hover(|s| s.bg(theme::surface_hover()))
        .text_size(theme::TEXT_SMALL)
        .font_weight(if active {
            theme::WEIGHT_SEMIBOLD
        } else {
            theme::WEIGHT_REGULAR
        })
        .text_color(if active {
            theme::accent()
        } else {
            theme::text_secondary()
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            if let Some(editor) = &mut this.editor {
                editor.group = value.clone();
            }
            cx.notify();
        }))
        .child(div().truncate().child(label.to_string()))
        .into_any_element()
}

fn new_connection_button(cx: &mut Context<VentoxApp>) -> AnyElement {
    div()
        .id("new-connection")
        .flex()
        .items_center()
        .gap(px(6.))
        .h(px(32.))
        .px(px(14.))
        .rounded_lg()
        .bg(theme::accent())
        .hover(|s| s.bg(theme::accent_hover()))
        .cursor_pointer()
        .text_size(theme::TEXT_CONTROL)
        .font_weight(theme::WEIGHT_SEMIBOLD)
        .text_color(theme::accent_text())
        .on_click(cx.listener(|this, _, window, cx| this.open_new_editor(None, window, cx)))
        .child(div().text_size(px(15.)).child("+"))
        .child("New connection")
        .into_any_element()
}

fn empty_state(searching: bool, cx: &mut Context<VentoxApp>) -> AnyElement {
    let (title, body) = if searching {
        (
            "No matches",
            "Nothing in your saved connections matches that search.",
        )
    } else {
        (
            "Start a remote session",
            "Open a saved host, or connect to an address right now.",
        )
    };

    let action = if searching {
        div()
            .id("clear-search")
            .flex()
            .items_center()
            .h(px(32.))
            .px(px(14.))
            .rounded_lg()
            .cursor_pointer()
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border())
            .hover(|s| s.bg(theme::surface_hover()))
            .text_size(theme::TEXT_CONTROL)
            .text_color(theme::text_secondary())
            .on_click(cx.listener(|this, _, _, cx| {
                this.query_input
                    .update(cx, |input, cx| input.set_content("", cx));
                this.query.clear();
                cx.notify();
            }))
            .child("Clear search")
            .into_any_element()
    } else {
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(new_connection_button(cx))
            .child(quick_connect_button(cx))
            .into_any_element()
    };

    div()
        .size_full()
        .min_h(px(380.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .w(px(420.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(theme::TEXT_TITLE)
                                .font_weight(theme::WEIGHT_SEMIBOLD)
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(theme::TEXT_SMALL)
                                .line_height(px(17.))
                                .text_color(theme::text_secondary())
                                .child(body),
                        ),
                )
                .child(action)
                .when(!searching, |s| {
                    s.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .pt(px(4.))
                            .child(
                                div()
                                    .text_size(theme::TEXT_MICRO)
                                    .text_color(theme::text_secondary())
                                    .child("Supports"),
                            )
                            .child(protocol_family(Protocol::VncTigerVnc))
                            .child(protocol_family(Protocol::RdpFreeRdp))
                            .child(protocol_family(Protocol::Spice)),
                    )
                }),
        )
        .into_any_element()
}

fn context_menu_item(
    label: &'static str,
    kind: u8,
    danger: bool,
    index: usize,
    cx: &mut Context<VentoxApp>,
) -> AnyElement {
    div()
        .id(("context-menu-item", kind as usize))
        .flex()
        .items_center()
        .h(px(30.))
        .mx(px(4.))
        .px(px(10.))
        .rounded_md()
        .cursor_pointer()
        .text_size(theme::TEXT_CONTROL)
        .text_color(if danger { theme::red() } else { theme::text() })
        .hover(move |s| {
            if danger {
                s.bg(theme::fade(theme::red(), 0.12))
            } else {
                s.bg(theme::surface_hover())
            }
        })
        .on_click(cx.listener(move |this, _, window, cx| match kind {
            0 => this.connect_connection(index, cx),
            1 => this.open_editor(index, window, cx),
            2 => this.delete_connection(index, cx),
            _ => this.toggle_pin(index, cx),
        }))
        .child(label)
        .into_any_element()
}

fn connection_card(
    connections: &[Connection],
    index: usize,
    size: theme::CardSize,
    cx: &mut Context<VentoxApp>,
) -> impl IntoElement {
    let connection = &connections[index];
    div()
        .id(("card", index))
        .on_drag(
            DraggedConnection {
                index,
                name: connection.name.clone().into(),
                protocol: connection.protocol,
            },
            |dragged: &DraggedConnection, position, _, cx| dragged.preview(position, cx),
        )
        .flex()
        .flex_col()
        .w(size.width())
        .rounded_xl()
        .overflow_hidden()
        .bg(theme::surface())
        .border_1()
        .border_color(theme::border())
        .cursor_pointer()
        .hover(|s| {
            s.bg(theme::surface_hover())
                .border_color(theme::border_strong())
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            this.connect_connection(index, cx);
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                this.context_menu = Some(ContextMenu {
                    index,
                    position: event.position,
                });
                cx.notify();
            }),
        )
        .child(preview(connection, size.preview_height()))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .px(px(14.))
                .py(px(12.))
                .child(
                    div()
                        .truncate()
                        .text_size(theme::TEXT_BODY)
                        .font_weight(theme::WEIGHT_SEMIBOLD)
                        .child(connection.name.clone()),
                )
                .child(if size == theme::CardSize::Large {
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(card_address(connection.address()))
                        .child(card_last_used(connection.last_used.clone(), true))
                        .into_any_element()
                } else {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .child(card_address(connection.address()))
                        .child(card_last_used(connection.last_used.clone(), false))
                        .into_any_element()
                }),
        )
}

fn card_address(address: String) -> AnyElement {
    div()
        .truncate()
        .text_size(theme::TEXT_MICRO)
        .font_family(theme::MONO_FAMILY)
        .text_color(theme::text_tertiary())
        .child(address)
        .into_any_element()
}

fn card_last_used(last_used: String, shrink: bool) -> AnyElement {
    div()
        .when(shrink, |s| s.flex_shrink_0())
        .truncate()
        .text_size(theme::TEXT_MICRO)
        .text_color(theme::text_tertiary())
        .child(last_used)
        .into_any_element()
}

fn protocol_tile(protocol: Protocol, size: gpui::Pixels) -> impl IntoElement {
    let mark = match protocol {
        Protocol::VncRust => "RV",
        Protocol::VncLibVnc => "LV",
        Protocol::VncTigerVnc => "TV",
        Protocol::RdpFreeRdp => "FD",
        Protocol::RdpIronRdp => "IR",
        Protocol::Spice => "S",
        Protocol::RustDesk => "RD",
    };
    div()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .size(size)
        .rounded_md()
        .bg(theme::fade(protocol.color(), 0.16))
        .text_size(px(
            if matches!(
                protocol,
                Protocol::RustDesk | Protocol::RdpFreeRdp | Protocol::RdpIronRdp
            ) {
                8.5
            } else {
                9.5
            },
        ))
        .font_weight(theme::WEIGHT_BOLD)
        .text_color(protocol.color())
        .child(mark)
}

fn protocol_chip(protocol: Protocol) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .px(px(6.))
        .py(px(2.))
        .rounded_sm()
        .bg(theme::fade(protocol.color(), 0.14))
        .text_size(theme::TEXT_MICRO)
        .font_weight(theme::WEIGHT_SEMIBOLD)
        .text_color(protocol.color())
        .child(protocol.label())
}

/// The large, clipped card watermark names the protocol family rather than a
/// concrete backend: three VNC backends should not read as three different
/// products, and a short mark fits every card size without losing letters.
fn protocol_watermark(protocol: Protocol) -> &'static str {
    match protocol {
        Protocol::VncRust | Protocol::VncLibVnc | Protocol::VncTigerVnc => "VNC",
        Protocol::RdpFreeRdp | Protocol::RdpIronRdp => "RDP",
        Protocol::Spice => "VM",
        Protocol::RustDesk => "RD",
    }
}

fn protocol_family(protocol: Protocol) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(5.))
        .child(div().size(px(5.)).rounded_full().bg(protocol.color()))
        .child(
            div()
                .text_size(theme::TEXT_MICRO)
                .text_color(theme::text_secondary())
                .child(protocol.family()),
        )
        .into_any_element()
}

fn preview(connection: &Connection, height: gpui::Pixels) -> impl IntoElement {
    let color = connection.protocol.color();
    div()
        .relative()
        .h(height)
        .w_full()
        .overflow_hidden()
        .child(div().absolute().inset_0().bg(theme::fade(color, 0.10)))
        .child(
            div()
                .absolute()
                .right(px(-18.))
                .bottom(px(-26.))
                .text_size(px(f32::from(height)))
                .font_weight(theme::WEIGHT_BOLD)
                .text_color(theme::fade(color, 0.08))
                .child(protocol_watermark(connection.protocol)),
        )
        .when(connection.pinned, |s| {
            s.child(
                div()
                    .absolute()
                    .right(px(10.))
                    .top(px(10.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(22.))
                    .rounded_md()
                    .bg(rgba(0x00000033))
                    .child(
                        svg()
                            .path("icons/pin.svg")
                            .size(px(12.))
                            .text_color(theme::accent()),
                    ),
            )
        })
        .child(
            div()
                .absolute()
                .left(px(14.))
                .bottom(px(12.))
                .right(px(14.))
                .flex()
                .items_center()
                .gap(px(7.))
                .child(protocol_chip(connection.protocol))
                .child(
                    div()
                        .truncate()
                        .text_size(theme::TEXT_MICRO)
                        .text_color(theme::text_secondary())
                        .child(connection.protocol.description()),
                ),
        )
}

fn field(label: &'static str, child: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .flex_1()
        .min_w(px(0.))
        .child(section_label(label))
        .child(child)
}

fn field_fixed(
    label: &'static str,
    width: gpui::Pixels,
    child: impl IntoElement,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .w(width)
        .flex_shrink_0()
        .child(section_label(label))
        .child(child)
}

fn section_label(label: &'static str) -> impl IntoElement {
    div()
        .text_size(theme::TEXT_MICRO)
        .font_weight(theme::WEIGHT_SEMIBOLD)
        .text_color(theme::text_tertiary())
        .child(label)
}

fn protocol_picker(selected: Protocol, cx: &mut Context<VentoxApp>) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div().flex().gap(px(6.)).children(
                Protocol::VNC_IMPLEMENTATIONS
                    .into_iter()
                    .map(|protocol| protocol_option(protocol, selected, cx)),
            ),
        )
        .child(
            div().flex().gap(px(6.)).children(
                Protocol::RDP_IMPLEMENTATIONS
                    .into_iter()
                    .chain(Protocol::OTHER_PROTOCOLS)
                    .map(|protocol| protocol_option(protocol, selected, cx)),
            ),
        )
}

fn protocol_option(
    protocol: Protocol,
    selected: Protocol,
    cx: &mut Context<VentoxApp>,
) -> AnyElement {
    let active = protocol == selected;
    div()
        .id(("protocol", protocol as usize))
        .flex()
        .flex_1()
        .flex_col()
        .gap(px(2.))
        .px(px(9.))
        .py(px(7.))
        .rounded_md()
        .bg(if active {
            theme::fade(protocol.color(), 0.10)
        } else {
            theme::surface()
        })
        .border_1()
        .border_color(if active {
            theme::fade(protocol.color(), 0.65)
        } else {
            theme::border()
        })
        .cursor_pointer()
        .hover(|s| s.bg(theme::surface_hover()))
        .on_click(cx.listener(move |this, _, _, cx| {
            if let Some(editor) = &mut this.editor {
                if editor.protocol != protocol {
                    let current_port = editor.port.read(cx).content();
                    let old_default = editor.protocol.default_port().to_string();
                    editor.protocol = protocol;
                    if current_port == old_default {
                        editor.port.update(cx, |input, cx| {
                            input.set_content(protocol.default_port().to_string(), cx)
                        });
                    }
                }
            }
            cx.notify();
        }))
        .child(
            div()
                .text_size(theme::TEXT_SMALL)
                .font_weight(theme::WEIGHT_SEMIBOLD)
                .text_color(if active {
                    protocol.color()
                } else {
                    theme::text()
                })
                .child(protocol.label()),
        )
        .child(
            div()
                .truncate()
                .text_size(px(9.5))
                .text_color(theme::text_tertiary())
                .child(protocol.description()),
        )
        .into_any_element()
}

fn toggle_row(
    label: &'static str,
    on: bool,
    kind: u8,
    cx: &mut Context<VentoxApp>,
) -> impl IntoElement {
    div()
        .id(("editor-toggle", kind as usize))
        .flex()
        .items_center()
        .justify_between()
        .h(px(30.))
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(theme::fade(theme::text(), 0.05)))
        .child(
            div()
                .px(px(4.))
                .text_size(theme::TEXT_CONTROL)
                .text_color(theme::text_secondary())
                .child(label),
        )
        .child(
            div()
                .flex()
                .items_center()
                .mr(px(4.))
                .w(px(34.))
                .h(px(20.))
                .p(px(2.))
                .rounded_full()
                .bg(if on {
                    theme::accent()
                } else {
                    theme::surface_active()
                })
                .child(
                    div()
                        .size(px(16.))
                        .rounded_full()
                        .bg(if on {
                            theme::accent_text()
                        } else {
                            theme::text_secondary()
                        })
                        .when(on, |s| s.ml(px(14.))),
                ),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            if let Some(editor) = &mut this.editor {
                match kind {
                    0 => editor.send_clipboard = !editor.send_clipboard,
                    1 => editor.receive_clipboard = !editor.receive_clipboard,
                    2 => editor.grab_keyboard = !editor.grab_keyboard,
                    3 => editor.save_password = !editor.save_password,
                    4 => editor.admin = !editor.admin,
                    _ => {}
                }
            }
            cx.notify();
        }))
}

fn close_button(cx: &mut Context<VentoxApp>) -> impl IntoElement {
    div()
        .id("close-editor")
        .flex()
        .items_center()
        .justify_center()
        .size(px(26.))
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(theme::surface_hover()))
        .text_size(theme::TEXT_BODY)
        .text_color(theme::text_secondary())
        .on_click(cx.listener(|this, _, _, cx| this.close_editor(cx)))
        .child("✕")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine(group: Option<&str>) -> Connection {
        Connection {
            name: "Machine".into(),
            host: "192.0.2.10".into(),
            port: 5900,
            protocol: Protocol::VncTigerVnc,
            username: String::new(),
            last_used: "Yesterday".into(),
            online: false,
            send_clipboard: true,
            receive_clipboard: true,
            grab_keyboard: true,
            save_password: false,
            admin: false,
            pinned: false,
            group: group.map(str::to_string),
        }
    }

    #[test]
    fn default_is_the_reserved_ungrouped_bucket() {
        assert!(is_reserved_group_name("Default"));
        assert!(is_reserved_group_name("default"));
        assert!(!is_reserved_group_name("Home"));
    }

    #[test]
    fn moving_a_machine_into_a_group_adds_the_group() {
        let mut connections = vec![machine(None)];
        let mut groups = vec!["Home".into()];
        assert!(assign_connection_group(
            &mut connections,
            &mut groups,
            0,
            Some("Build lab".into())
        ));
        assert_eq!(connections[0].group.as_deref(), Some("Build lab"));
        assert_eq!(groups, vec!["Home", "Build lab"]);
    }

    #[test]
    fn moving_a_machine_to_default_clears_its_group() {
        let mut connections = vec![machine(Some("Home"))];
        let mut groups = vec!["Home".into()];
        assert!(assign_connection_group(
            &mut connections,
            &mut groups,
            0,
            None
        ));
        assert!(connections[0].group.is_none());
        assert!(!assign_connection_group(
            &mut connections,
            &mut groups,
            0,
            None
        ));
    }

    #[test]
    fn moving_to_the_same_group_is_a_no_op() {
        let mut connections = vec![machine(Some("Home"))];
        let mut groups = vec!["Home".into()];
        assert!(!assign_connection_group(
            &mut connections,
            &mut groups,
            0,
            Some("Home".into())
        ));
        assert_eq!(connections[0].group.as_deref(), Some("Home"));
        assert_eq!(groups, vec!["Home"]);
    }

    #[test]
    fn an_unknown_index_is_ignored() {
        let mut connections = vec![machine(None)];
        let mut groups = vec!["Home".into()];
        assert!(!assign_connection_group(
            &mut connections,
            &mut groups,
            9,
            Some("Home".into())
        ));
        assert!(connections[0].group.is_none());
        assert_eq!(groups, vec!["Home"]);
    }

    #[test]
    fn card_watermarks_use_the_protocol_family() {
        for protocol in Protocol::VNC_IMPLEMENTATIONS {
            assert_eq!(protocol_watermark(protocol), "VNC");
        }
        for protocol in Protocol::RDP_IMPLEMENTATIONS {
            assert_eq!(protocol_watermark(protocol), "RDP");
        }
        assert_eq!(protocol_watermark(Protocol::Spice), "VM");
        assert_eq!(protocol_watermark(Protocol::RustDesk), "RD");
    }
}
