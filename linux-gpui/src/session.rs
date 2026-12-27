// SPDX-License-Identifier: GPL-3.0-or-later
//
//! A live remote desktop session in its own window.
//!
//! The protocol runs on the backend's own thread and reports through the
//! mailbox. A wake channel turns each report into a GPUI task update; frames
//! are read from the backend's framebuffer into a `RenderImage`, and the
//! chrome around the picture stays out of its way: a floating toolbar, an
//! optional information panel, and sheets for credentials and trust.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClipboardItem, Context, FocusHandle, IntoElement, KeyDownEvent, KeyUpEvent,
    ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit,
    RenderImage, ScrollDelta, ScrollWheelEvent, Subscription, Task, Window, div, img, px, rgb,
    rgba, svg,
};

use api::Credentials;
use api::backend::{Backend, Facts};
use api::events::{Event, Identity, Mailbox};
use api::kind::{Connect, Dirs, Platform};
use api::options::Options;
use api::trust::{Decision, Pinned};
use platform_linux::ffmpeg::{FFmpeg, Hardware};

use crate::keys;
use crate::known_hosts::KnownHosts;
use crate::model::{Connection, Protocol};
use crate::passwords::Passwords;
use crate::store;
use crate::text_input::TextInput;
use crate::theme;

/// Synthetic key ids for the toolbar's Ctrl+Alt+Delete chord. Negative ids
/// cannot collide with `keys::key_id`, which always returns a non-negative
/// value.
const CTRL_ALT_DEL_KEYS: [(i64, u32); 3] =
    [(-1, keys::CONTROL_L), (-2, keys::ALT_L), (-3, keys::DELETE)];

struct BackendSession {
    backend: Arc<dyn Backend>,
    mailbox: Arc<Mailbox>,
    wake_rx: smol::channel::Receiver<()>,
    password: Option<String>,
    /// The address and policy this backend's server identity is filed under.
    pinned: Pinned,
}

fn start_backend(
    connection: &Connection,
    password: String,
    persist: bool,
    cx: &App,
) -> Result<BackendSession, String> {
    let (wake_tx, wake_rx) = smol::channel::unbounded::<()>();
    let mailbox = Mailbox::new(Some(Box::new(move || {
        let _ = wake_tx.try_send(());
    })));

    let kind = match connection.protocol {
        Protocol::VncTigerVnc => &remotedesktop_tigervnc::KIND,
        Protocol::VncLibVnc => &remotedesktop_libvnc::KIND,
        Protocol::VncRust => &remotedesktop_rfb::backend::KIND,
        Protocol::RdpFreeRdp => &remotedesktop_freerdp::KIND,
        Protocol::RdpIronRdp => &remotedesktop_ironrdp::backend::KIND,
        Protocol::Spice => &remotedesktop_spice::backend::KIND,
        Protocol::RustDesk => {
            return Err(format!(
                "{} is not wired up yet",
                Protocol::RustDesk.label()
            ));
        }
    };
    let mut options = Options::defaults(kind.options);
    for (key, value) in [("ViewOnly", "false"), ("Shared", "true")] {
        if kind.options.iter().any(|spec| spec.key == key) {
            options.set(key, value);
        }
    }
    if connection.admin && kind.options.iter().any(|spec| spec.key == "Admin") {
        options.set("Admin", "true");
    }

    let state_dir = store::state_dir();
    let dirs = Dirs {
        config: state_dir.clone(),
        state: state_dir,
        realvnc_libs: store::data_dir().join("realvnc"),
    };
    let address = connection.address();
    let client_name = client_name();
    // The same rule for every backend: the address as its `About` files it,
    // and whether a first sight is already vouched for.
    let pinned = api::trust::pinned_as(kind.about, &address, &options);
    // The editor's password wins; otherwise reuse one entered earlier in
    // this run, so a card click does not prompt twice.
    let password = if password.is_empty() {
        cx.try_global::<Passwords>()
            .and_then(|passwords| passwords.get(&address))
            .or_else(|| {
                if connection.save_password && persist {
                    crate::secrets::load_password(&address)
                } else {
                    None
                }
            })
    } else {
        Some(password)
    };
    if password.is_some() {
        log::debug!("password for {address}: reused");
    } else {
        log::debug!("password for {address}: will prompt");
    }
    let connect = Connect {
        address: &address,
        user: &connection.username,
        domain: "",
        password: password.as_deref(),
        options: &options,
        mailbox: Arc::clone(&mailbox),
        dirs: &dirs,
        screen: None,
        last_size: None,
        identity: None,
        client_name: &client_name,
        platform: Platform::Linux,
        decoders: Some(Arc::new(FFmpeg::new(Hardware::Auto))),
        audio: None,
    };
    let backend = kind.start(&connect)?;

    Ok(BackendSession {
        backend,
        mailbox,
        wake_rx,
        password,
        pinned,
    })
}

pub fn open(
    connection: Connection,
    password: String,
    persist: bool,
    cx: &mut App,
) -> Result<(), String> {
    let initial = start_backend(&connection, password, persist, cx)?;

    let bounds = gpui::Bounds::centered(None, gpui::size(px(1280.), px(820.)), cx);
    cx.open_window(
        gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
            window_min_size: Some(gpui::size(px(640.), px(420.))),
            window_decorations: Some(gpui::WindowDecorations::Client),
            app_id: Some("dev.ventox.Ventox".into()),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(connection.name.clone().into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        move |window, cx| {
            let session = cx.new(|cx| SessionWindow::new(cx, connection, initial, persist, 1));
            let handle = session.read(cx).focus_handle.clone();
            window.focus(&handle);
            session
        },
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

fn client_name() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "ventox".into())
}

#[derive(Debug, PartialEq)]
struct ImageLayout {
    scale: f32,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScaleMode {
    /// Fit the desktop to the window, up or down, keeping its aspect ratio.
    Auto,
    /// One desktop pixel per device pixel (sharp, may leave bars).
    Actual,
}

enum State {
    Connecting,
    Connected,
    Closed { detail: String },
}

enum Prompt {
    Credentials {
        needs_user: bool,
    },
    Trust {
        title: String,
        detail: String,
        /// The fingerprint to pin when this is answered with Trust, for a
        /// question that names one. A question without an identity (an
        /// anonymous TLS tunnel, or a library's own prompt) has none and is
        /// asked again next time.
        fingerprint: Option<String>,
    },
    Message {
        text: String,
        confirm: String,
        question: bool,
    },
}

pub struct SessionWindow {
    connection: Connection,
    backend: Arc<dyn Backend>,
    _mailbox: Arc<Mailbox>,
    /// The identity this session's server is pinned against, from the
    /// backend's `About` and the connection's address.
    pinned: Pinned,
    /// The pins themselves, shared with the existing Linux client.
    known_hosts: KnownHosts,
    state: State,
    status: Option<String>,
    facts: Facts,
    image: Option<Arc<RenderImage>>,
    old_images: VecDeque<Arc<RenderImage>>,
    buffer: Vec<u8>,
    prompt: Option<Prompt>,
    focus_password: bool,
    username: gpui::Entity<TextInput>,
    password: gpui::Entity<TextInput>,
    info_open: bool,
    scale: ScaleMode,
    /// The floating session toolbar: shown at first, then hidden after a few
    /// seconds unless the pointer is on it; moving to the top edge shows it
    /// again.
    toolbar_visible: bool,
    toolbar_hovered: bool,
    toolbar_generation: u64,
    /// The toolbar was collapsed with its chevron button. A small
    /// top-centre handle expands it again, and the top-edge hover does not.
    toolbar_collapsed: bool,
    last_frame: Option<Instant>,
    send_clipboard: bool,
    receive_clipboard: bool,
    grab_keyboard: bool,
    save_password: bool,
    persist: bool,
    pending_password: Option<String>,
    connected_at: Option<Instant>,
    /// The desktop size this window last asked an RDP server for, so that a
    /// window resize does not ask again. Reset when the session reconnects.
    remote_size: Option<(u32, u32)>,
    ever_connected: bool,
    reconnect_pending: bool,
    auto_reconnect_attempted: bool,
    generation: u64,
    event_task: Task<()>,
    focus_handle: FocusHandle,
    refocus: bool,
    buttons: i32,
    pointer: (i32, i32),
    /// The keysyms the far end has down, by key id. Keeping the keysym from
    /// the press lets a release (and an auto-repeat whose key was renamed by
    /// a Shift change) still use the character that went down.
    held_keys: HashMap<i64, u32>,
    /// The Ctrl/Alt/Super keys replayed around a key, by the key's id, so
    /// the release can find the press it belongs to.
    synthetic_modifiers: HashMap<i64, Vec<(i64, u32)>>,
    /// The Shift state GPUI last reported. `None` until the first frame,
    /// when it is seeded from the window, so Shift already held when the
    /// session opens is not sent as a press of its own.
    shift: Option<bool>,
    /// Kept alive so the window-activation callback stays registered.
    activation: Option<Subscription>,
}

fn spawn_events(
    cx: &mut Context<SessionWindow>,
    mailbox: &Arc<Mailbox>,
    wake_rx: smol::channel::Receiver<()>,
    generation: u64,
) -> Task<()> {
    let task_mailbox = Arc::clone(mailbox);
    cx.spawn(async move |this, cx| {
        while wake_rx.recv().await.is_ok() {
            let events = task_mailbox.take_all();
            if this
                .update(cx, |this, cx| {
                    if this.generation == generation {
                        this.handle_events(events, cx);
                    }
                })
                .is_err()
            {
                break;
            }
        }
    })
}

impl SessionWindow {
    fn new(
        cx: &mut Context<Self>,
        connection: Connection,
        initial: BackendSession,
        persist: bool,
        generation: u64,
    ) -> Self {
        let BackendSession {
            backend,
            mailbox,
            wake_rx,
            password: pending_password,
            pinned,
        } = initial;
        let send_clipboard = connection.send_clipboard;
        let receive_clipboard = connection.receive_clipboard;
        let grab_keyboard = connection.grab_keyboard;
        let save_password = connection.save_password;
        let username = cx.new(|cx| {
            TextInput::new(
                "Username (DOMAIN\\user for a domain account)",
                connection.username.clone(),
                cx,
            )
        });
        let password = cx.new(|cx| TextInput::new("Password", "", cx).masked(true));
        let focus_handle = cx.focus_handle();

        let event_task = spawn_events(cx, &mailbox, wake_rx, generation);

        let mut this = Self {
            connection,
            backend,
            _mailbox: mailbox,
            pinned,
            known_hosts: KnownHosts::in_dir(&store::state_dir()),
            state: State::Connecting,
            status: None,
            facts: Facts::NONE,
            image: None,
            old_images: VecDeque::new(),
            buffer: Vec::new(),
            prompt: None,
            focus_password: false,
            username,
            password,
            info_open: false,
            scale: ScaleMode::Auto,
            toolbar_visible: true,
            toolbar_hovered: false,
            toolbar_generation: 0,
            toolbar_collapsed: false,
            last_frame: None,
            send_clipboard,
            receive_clipboard,
            grab_keyboard,
            save_password,
            persist,
            pending_password,
            connected_at: None,
            remote_size: None,
            ever_connected: false,
            reconnect_pending: false,
            auto_reconnect_attempted: false,
            generation,
            event_task,
            focus_handle,
            refocus: false,
            buttons: 0,
            pointer: (0, 0),
            held_keys: HashMap::new(),
            synthetic_modifiers: HashMap::new(),
            shift: None,
            activation: None,
        };
        this.schedule_toolbar_hide(cx);
        this
    }

    fn show_toolbar(&mut self, cx: &mut Context<Self>) {
        if self.toolbar_collapsed {
            return;
        }
        if !self.toolbar_visible {
            self.toolbar_visible = true;
            cx.notify();
        }
        self.schedule_toolbar_hide(cx);
    }

    fn collapse_toolbar(&mut self, cx: &mut Context<Self>) {
        self.toolbar_collapsed = true;
        self.toolbar_visible = false;
        self.toolbar_hovered = false;
        self.toolbar_generation = self.toolbar_generation.wrapping_add(1);
        cx.notify();
    }

    fn expand_toolbar(&mut self, cx: &mut Context<Self>) {
        self.toolbar_collapsed = false;
        self.toolbar_visible = true;
        self.schedule_toolbar_hide(cx);
        cx.notify();
    }

    fn schedule_toolbar_hide(&mut self, cx: &mut Context<Self>) {
        self.toolbar_generation = self.toolbar_generation.wrapping_add(1);
        let generation = self.toolbar_generation;
        cx.spawn(async move |this, cx| {
            smol::Timer::after(Duration::from_secs(3)).await;
            let _ = this.update(cx, |this, cx| {
                if this.toolbar_generation == generation && !this.toolbar_hovered {
                    this.toolbar_visible = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn handle_events(&mut self, events: Vec<Event>, cx: &mut Context<Self>) {
        let mut frame = false;
        for event in events {
            match event {
                Event::Connected { .. } | Event::DesktopSize { .. } => {
                    self.facts = self.backend.facts();
                    self.state = State::Connected;
                    self.status = None;
                    self.ever_connected = true;
                    self.reconnect_pending = false;
                    if self.connected_at.is_none() {
                        self.connected_at = Some(Instant::now());
                    }
                    if let Some(password) = self.pending_password.take() {
                        cx.global::<Passwords>()
                            .set(&self.connection.address(), &password);
                    }
                }
                Event::Frame { .. } => frame = true,
                Event::Status(status) => self.status = status,
                Event::Closed { detail } => {
                    let was_connected = self.ever_connected;
                    let auth_failed = detail
                        .to_ascii_lowercase()
                        .contains("authentication failed");
                    if auth_failed {
                        self.pending_password = None;
                        cx.global::<Passwords>().forget(&self.connection.address());
                    }
                    self.state = State::Closed { detail };
                    self.status = None;
                    self.prompt = None;
                    self.info_open = false;
                    self.refocus = true;
                    if was_connected {
                        self.schedule_reconnect(cx);
                    }
                }
                Event::CredentialsNeeded { needs_user } => {
                    // A password from the editor or Quick Connect is only a
                    // guess until the server accepts it. Drop it, so a retry
                    // prompts instead of silently reusing the bad value.
                    self.pending_password = None;
                    cx.global::<Passwords>().forget(&self.connection.address());
                    self.show_prompt(Prompt::Credentials { needs_user });
                    self.focus_password = true;
                }
                Event::PromptWithdrawn => {
                    self.prompt = None;
                    self.refocus = true;
                }
                Event::TrustNeeded { fingerprint } => {
                    // One rule for every backend: a fingerprint this address
                    // was trusted with proceeds silently, and anything else
                    // is a question. The answer is pinned when it is Trust,
                    // so an accepted server is not asked about again.
                    self.answer_trust_fingerprint(fingerprint, "SHA-256 fingerprint");
                }
                Event::Unverified { why } => {
                    self.show_prompt(Prompt::Trust {
                        title: "Server not verified".into(),
                        detail: why,
                        fingerprint: None,
                    });
                }
                Event::Question { title, text } => {
                    if let Some(fingerprint) = question_fingerprint(&title, &text) {
                        // TigerVNC's RSA-AES host-key question carries the
                        // same identity as a certificate, only in its text.
                        self.answer_trust_fingerprint(fingerprint, "Server key fingerprint");
                    } else {
                        self.show_prompt(Prompt::Trust {
                            title,
                            detail: text,
                            fingerprint: None,
                        });
                    }
                }
                Event::SecurityNeeded {
                    identity,
                    encryption,
                    signature,
                    catchphrase,
                    matching_address,
                } => {
                    self.show_prompt(Prompt::Trust {
                        title: "Verify server identity".into(),
                        detail: format!(
                            "{identity:?} identity\n{encryption:?}\n\nSignature: {signature}\nCatchphrase: {catchphrase}\nAddress: {matching_address}"
                        ),
                        fingerprint: None,
                    });
                }
                Event::Message {
                    text,
                    question,
                    confirm_label,
                    ..
                } => {
                    self.show_prompt(Prompt::Message {
                        text,
                        confirm: confirm_label,
                        question,
                    });
                }
                Event::Clipboard(text) => {
                    if self.receive_clipboard {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                }
                _ => {}
            }
        }
        if frame {
            self.read_frame(cx);
        }
        cx.notify();
    }

    /// Checks a fingerprint against the pins, answers silently when it
    /// matches, and otherwise asks the user. On Trust the answer pins the
    /// fingerprint, so the next connection to this address is silent.
    fn answer_trust_fingerprint(&mut self, fingerprint: String, label: &str) {
        match api::trust::decide(&self.known_hosts, &self.pinned, &fingerprint) {
            Decision::Matches | Decision::FirstSight => {
                log::info!(
                    "server key for {} matches its pin",
                    self.connection.address()
                );
                self.backend.answer_trust(true);
            }
            Decision::Ask {
                identity,
                matching_address,
            } => {
                let (title, detail) =
                    trust_prompt(identity, &matching_address, &fingerprint, label);
                self.show_prompt(Prompt::Trust {
                    title,
                    detail,
                    fingerprint: Some(fingerprint),
                });
            }
        }
    }

    fn read_frame(&mut self, cx: &mut Context<Self>) {
        let width = self.facts.width;
        let height = self.facts.height;
        if width == 0 || height == 0 {
            return;
        }
        let stride = width * 4;
        let mut buffer = std::mem::take(&mut self.buffer);
        buffer.resize(stride * height, 0);
        if !self
            .backend
            .read_region(0, 0, width, height, &mut buffer, stride, 0, 0)
        {
            self.buffer = buffer;
            return;
        }
        // GPUI's sprite atlas is BGRA; the backend hands us RGBA.
        for pixel in buffer.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        let Some(buffer) =
            image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(width as u32, height as u32, buffer)
        else {
            return;
        };
        let new_image = Arc::new(RenderImage::new([image::Frame::new(buffer)]));
        if let Some(old) = self.image.replace(new_image) {
            // Do not free the atlas texture immediately: blade may still have
            // the previous frame in flight, and destroying it can hang the
            // Intel driver. Keep a short history so the atlas is retired after
            // the GPU has moved on.
            self.old_images.push_back(old);
            while self.old_images.len() > IMAGE_HISTORY {
                if let Some(old) = self.old_images.pop_front() {
                    cx.drop_image(old, None);
                }
            }
        }
        self.last_frame = Some(Instant::now());
    }

    /// Sends Ctrl+Alt+Delete as one chord for a Windows server that must
    /// receive the secure attention sequence; the local compositor or logind
    /// may never deliver the chord to this window.
    fn send_ctrl_alt_del(&mut self) {
        if !matches!(self.state, State::Connected) {
            return;
        }
        for (id, keysym) in CTRL_ALT_DEL_KEYS {
            self.backend.key_down(keysym, id);
        }
        for (id, _) in CTRL_ALT_DEL_KEYS.into_iter().rev() {
            self.backend.key_up(id);
        }
    }

    /// A dropped session gets one automatic retry. A failed attempt leaves the
    /// card with an explicit Reconnect button instead of retrying forever.
    fn schedule_reconnect(&mut self, cx: &mut Context<Self>) {
        if self.reconnect_pending || self.auto_reconnect_attempted {
            return;
        }
        self.reconnect_pending = true;
        self.auto_reconnect_attempted = true;
        self.state = State::Connecting;
        self.status = Some("Connection lost. Reconnecting…".into());
        cx.spawn(async move |this, cx| {
            smol::Timer::after(Duration::from_secs(1)).await;
            let _ = this.update(cx, |this, cx| {
                this.reconnect_pending = false;
                this.reconnect(cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn reconnect(&mut self, cx: &mut Context<Self>) {
        let connection = self.connection.clone();
        let persist = self.persist;
        // One automatic attempt per drop. A failed attempt must land on the
        // Reconnect/Close card instead of scheduling itself again from the
        // new backend's Closed event.
        self.ever_connected = false;
        self.connected_at = None;
        match start_backend(&connection, String::new(), persist, cx) {
            Ok(next) => {
                self.backend.disconnect();
                self.generation = self.generation.wrapping_add(1);
                self.backend = next.backend;
                self._mailbox = next.mailbox;
                self.pending_password = next.password;
                self.pinned = next.pinned;
                self.event_task = spawn_events(cx, &self._mailbox, next.wake_rx, self.generation);
                self.state = State::Connecting;
                self.status = Some("Reconnecting…".into());
                self.facts = Facts::NONE;
                self.remote_size = None;
                self.prompt = None;
                self.focus_password = false;
                self.last_frame = None;
                self.buffer.clear();
                self.buttons = 0;
                self.held_keys.clear();
                self.synthetic_modifiers.clear();
                // The new backend has no keys down; let the first frame seed
                // the modifier state from the window rather than replaying it.
                self.shift = None;
                cx.notify();
            }
            Err(e) => {
                self.state = State::Closed {
                    detail: format!("Could not reconnect: {e}"),
                };
                self.status = None;
                self.info_open = false;
                cx.notify();
            }
        }
    }

    fn answer_credentials(&mut self, cx: &mut Context<Self>) {
        let needs_user = matches!(
            self.prompt.as_ref(),
            Some(Prompt::Credentials { needs_user: true })
        );
        let user = if needs_user {
            let user = self.username.read(cx).content().trim().to_string();
            self.connection.username = user.clone();
            user
        } else {
            self.connection.username.clone()
        };
        let password = self.password.read(cx).content();
        cx.global::<Passwords>()
            .set(&self.connection.address(), &password);
        if self.save_password
            && !password.is_empty()
            && let Err(e) = crate::secrets::store_password(&self.connection.address(), &password)
        {
            log::warn!("could not save the password: {e}");
        }
        self.backend.answer_credentials(Some(Credentials {
            user,
            domain: String::new(),
            password,
        }));
        self.prompt = None;
        cx.notify();
    }

    fn cancel_prompt(&mut self, cx: &mut Context<Self>) {
        match self.prompt.take() {
            Some(Prompt::Credentials { .. }) => self.backend.answer_credentials(None),
            Some(_) => self.backend.answer_trust(false),
            None => {}
        }
        self.refocus = true;
        cx.notify();
    }

    fn accept_prompt(&mut self, cx: &mut Context<Self>) {
        match self.prompt.take() {
            Some(Prompt::Credentials { .. }) => self.answer_credentials(cx),
            Some(Prompt::Trust {
                fingerprint: Some(fingerprint),
                ..
            }) => {
                // Trust pins: the next connection to this address is silent
                // while the key matches, and warns when it does not.
                api::trust::answered(&self.known_hosts, &self.pinned, &fingerprint, true, true);
                self.backend.answer_trust(true);
            }
            Some(Prompt::Trust {
                fingerprint: None, ..
            })
            | Some(Prompt::Message {
                question: false, ..
            }) => {
                self.backend.answer_trust(true);
            }
            Some(Prompt::Message { .. }) => self.backend.answer_trust(true),
            None => {}
        }
        self.refocus = true;
        cx.notify();
    }

    /// RDP can change the far end's desktop size; VNC and the rest scale the
    /// picture locally instead. Ask once for the client display's resolution,
    /// capped at 1920 on the long edge so a 4K screen does not double the
    /// stream for a picture that is scaled up anyway. Window resizes do not
    /// ask again: the display, not the window, is what this follows.
    fn request_remote_size(&mut self, window: &Window, cx: &App) {
        if !matches!(self.state, State::Connected) || !self.facts.can_resize {
            return;
        }
        if !matches!(
            self.connection.protocol,
            Protocol::RdpFreeRdp | Protocol::RdpIronRdp
        ) {
            return;
        }
        let Some(display) = window.display(cx) else {
            return;
        };
        let bounds = display.bounds().size;
        let scale = window.scale_factor();
        let width = (f32::from(bounds.width) * scale).round() as u32;
        let height = (f32::from(bounds.height) * scale).round() as u32;
        let Some(size) = cap_desktop_size((width, height)) else {
            return;
        };
        if self.remote_size == Some(size) {
            return;
        }
        log::info!(
            "asking for a {}×{} desktop for the client display",
            size.0,
            size.1
        );
        self.backend.request_desktop_size(size.0, size.1);
        self.remote_size = Some(size);
    }

    /// Where the desktop is drawn, in window coordinates: the scale (logical
    /// pixels per desktop pixel), its origin, and its size. Painting and
    /// pointer mapping both go through this, so they cannot disagree.
    fn image_layout(&self, window: &Window) -> Option<ImageLayout> {
        let size = window.bounds().size;
        let titlebar = if window.is_fullscreen() { 0. } else { 38. };
        let mut layout = layout_for(
            self.scale,
            (self.facts.width as f32, self.facts.height as f32),
            (
                size.width.into(),
                (f32::from(size.height) - titlebar).max(1.),
            ),
            window.scale_factor(),
        )?;
        // Mouse events are in window coordinates; the canvas starts below the
        // titlebar, so the painting side takes it back off again.
        layout.y += titlebar;
        Some(layout)
    }

    fn remote_point(
        &self,
        window: &Window,
        position: gpui::Point<gpui::Pixels>,
    ) -> Option<(i32, i32)> {
        let layout = self.image_layout(window)?;
        remote_point_in_layout(
            &layout,
            (self.facts.width as f32, self.facts.height as f32),
            position,
        )
    }

    fn send_pointer(&mut self, window: &Window, position: gpui::Point<gpui::Pixels>, mask: i32) {
        if let Some((x, y)) = self.remote_point(window, position) {
            self.pointer = (x, y);
            self.backend.pointer(x, y, mask);
        }
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prompt.is_some() {
            return;
        }
        if event.position.y <= px(64.) {
            self.show_toolbar(cx);
        }
        self.send_pointer(window, event.position, self.buttons);
    }

    fn on_mouse_down(&mut self, button: MouseButton, event: &MouseDownEvent, window: &mut Window) {
        if self.prompt.is_some() {
            return;
        }
        // A press in the black bars must not turn into a click at the nearest
        // remote edge, nor be remembered for a drag that later enters the
        // picture.
        let Some((x, y)) = self.remote_point(window, event.position) else {
            return;
        };
        self.pointer = (x, y);
        self.buttons |= mouse_mask(button);
        self.backend.pointer(x, y, self.buttons);
    }

    fn on_mouse_up(&mut self, button: MouseButton, event: &MouseUpEvent, window: &mut Window) {
        let mask = mouse_mask(button);
        if self.buttons & mask == 0 {
            return;
        }
        self.buttons &= !mask;
        // A release in the black bars has no remote coordinate of its own,
        // but it must still lift the button where it was last pressed.
        if let Some((x, y)) = self.remote_point(window, event.position) {
            self.pointer = (x, y);
        }
        self.send_pointer_at_last();
    }

    fn on_mouse_up_out(&mut self, button: MouseButton) {
        let mask = mouse_mask(button);
        if self.buttons & mask == 0 {
            return;
        }
        self.buttons &= !mask;
        self.send_pointer_at_last();
    }

    fn send_pointer_at_last(&mut self) {
        let (x, y) = self.pointer;
        self.backend.pointer(x, y, self.buttons);
    }

    fn on_scroll(&mut self, event: &ScrollWheelEvent, window: &mut Window) {
        let (dx, dy) = scroll_notches(event.delta);
        let mask = wheel_mask(dx, dy);
        if mask == 0 {
            return;
        }
        let steps = dx.abs().max(dy.abs()).ceil().clamp(1.0, 5.0) as usize;
        if let Some((x, y)) = self.remote_point(window, event.position) {
            for _ in 0..steps {
                self.backend.pointer(x, y, self.buttons | mask);
                self.backend.pointer(x, y, self.buttons);
            }
        }
    }

    /// The far end's id for a key event: the key's own, or the other Shift
    /// level of the pair when the character changed while the key was held.
    fn held_id(&self, key: &str) -> Option<i64> {
        let exact = keys::key_id(key);
        if self.held_keys.contains_key(&exact) {
            return Some(exact);
        }
        let twin = keys::shift_twin(key).map(keys::key_id)?;
        self.held_keys.contains_key(&twin).then_some(twin)
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        // While a prompt is open, Enter answers it and Escape cancels it.
        // Every other key belongs to the prompt, not the far end.
        if self.prompt.is_some() {
            match event.keystroke.key.as_str() {
                "enter" | "return" => {
                    self.accept_prompt(cx);
                }
                "escape" => {
                    self.cancel_prompt(cx);
                }
                _ => {}
            }
            return;
        }
        // Ctrl+V offers the local clipboard before the key goes to the far
        // end, so a paste there sees the latest local text.
        if self.send_clipboard
            && event.keystroke.modifiers.control
            && !event.keystroke.modifiers.alt
            && event.keystroke.key == "v"
        {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.backend.clipboard(&text);
            }
        }
        // A local shortcut, not sent to the far end: the panel is this
        // client's chrome. With Grab keyboard on, it is forwarded like any
        // other key.
        if !self.grab_keyboard
            && event.keystroke.modifiers.control
            && !event.keystroke.modifiers.alt
            && event.keystroke.key == "i"
        {
            self.info_open = !self.info_open;
            cx.notify();
            return;
        }
        if let Some(id) = self.held_id(&event.keystroke.key) {
            // A key already down is auto-repeating: its modifiers are still
            // down at the far end, and the repeat must use the keysym the
            // press went down with, not one renamed by a Shift change.
            if let Some(keysym) = self.held_keys.get(&id).copied() {
                self.backend.key_down(keysym, id);
            }
            return;
        }
        let Some(keysym) = keys::keysym(&event.keystroke) else {
            return;
        };
        let id = keys::key_id(&event.keystroke.key);
        let modifiers = keys::chord_modifiers(&event.keystroke);
        for (modifier_id, keysym) in &modifiers {
            self.backend.key_down(*keysym, *modifier_id);
        }
        self.held_keys.insert(id, keysym);
        self.backend.key_down(keysym, id);
        self.synthetic_modifiers.insert(id, modifiers);
    }

    fn on_key_up(&mut self, event: &KeyUpEvent) {
        let Some(id) = self.held_id(&event.keystroke.key) else {
            return;
        };
        self.held_keys.remove(&id);
        self.backend.key_up(id);
        if let Some(modifiers) = self.synthetic_modifiers.remove(&id) {
            for (modifier_id, _) in modifiers {
                self.backend.key_up(modifier_id);
            }
        }
    }

    /// Sends Shift from its state changes, so a tap of it reaches the far
    /// end and its input method can switch. Ctrl, Alt and Super stay
    /// synthetic (see `keys::chord_modifiers`): replaying them around each
    /// key keeps a local Super or Alt chord from leaking a lone tap.
    fn on_modifiers_changed(&mut self, event: &ModifiersChangedEvent) {
        let shift = event.modifiers.shift;
        let Some(previous) = self.shift.replace(shift) else {
            // The first report is the state the window opened with, which
            // the first frame already seeded: there is no edge to send.
            return;
        };
        if previous == shift {
            return;
        }
        if shift {
            if !self.held_keys.contains_key(&keys::SHIFT_ID) {
                self.held_keys.insert(keys::SHIFT_ID, keys::SHIFT_L);
                self.backend.key_down(keys::SHIFT_L, keys::SHIFT_ID);
            }
        } else if self.held_keys.remove(&keys::SHIFT_ID).is_some() {
            self.backend.key_up(keys::SHIFT_ID);
        }
    }

    /// Lets go of every key the far end has down. The keys stay down here
    /// until released; a modifier still held when the window comes back is
    /// not pressed again, so the far end starts from a clean state.
    fn release_keys(&mut self) {
        if !self.held_keys.is_empty() || !self.synthetic_modifiers.is_empty() {
            self.held_keys.clear();
            self.synthetic_modifiers.clear();
            self.backend.release_all_keys();
        }
    }

    fn show_prompt(&mut self, prompt: Prompt) {
        // The prompt takes the keyboard: a key still down would not see its
        // release here, so let go of it at the far end now.
        self.release_keys();
        self.prompt = Some(prompt);
    }

    fn status_text(&self) -> &'static str {
        match &self.state {
            State::Connecting => {
                if self
                    .status
                    .as_deref()
                    .is_some_and(|status| status.contains("Reconnecting"))
                {
                    "Reconnecting"
                } else {
                    "Connecting"
                }
            }
            State::Connected => "Connected",
            State::Closed { detail } => closed_label(detail),
        }
    }

    fn status_color(&self) -> gpui::Rgba {
        match self.state {
            State::Connecting => theme::yellow(),
            State::Connected => theme::green(),
            State::Closed { .. } => theme::red(),
        }
    }
}

impl Drop for SessionWindow {
    fn drop(&mut self) {
        self.backend.disconnect();
    }
}

impl Render for SessionWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fullscreen = window.is_fullscreen();
        // GPUI's Linux backends report modifier keys only as a modifier
        // state, never as key events. Turn Shift's changes into the press or
        // release the far end needs, so it can switch its input method.
        if self.shift.is_none() {
            self.shift = Some(window.modifiers().shift);
        }
        if self.activation.is_none() {
            self.activation = Some(cx.observe_window_activation(window, |this, window, _cx| {
                if window.is_window_active() {
                    // While the window was away Shift may have changed
                    // without an event; take the current state as the
                    // baseline rather than replaying a stale edge.
                    this.shift = Some(window.modifiers().shift);
                } else {
                    this.release_keys();
                }
            }));
        }
        self.request_remote_size(window, cx);
        // The credentials prompt takes the keyboard as soon as it appears, so
        // typing and then Enter work without touching the mouse: the username
        // when it is empty and the protocol needs one, the password otherwise.
        let credentials = matches!(self.prompt.as_ref(), Some(Prompt::Credentials { .. }));
        if self.focus_password && credentials {
            let needs_user = matches!(
                self.prompt.as_ref(),
                Some(Prompt::Credentials { needs_user: true })
            );
            self.focus_password = false;
            let focus = if needs_user && self.username.read(cx).content().trim().is_empty() {
                self.username.read(cx).handle()
            } else {
                self.password.read(cx).handle()
            };
            window.focus(&focus);
        }
        // Prompt handlers have no window of their own; hand the keyboard back
        // to the session once the sheet is gone.
        if self.refocus && self.prompt.is_none() {
            self.refocus = false;
            window.focus(&self.focus_handle);
        }
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(0x000000))
            .font_family(theme::FONT_FAMILY)
            .text_color(theme::text())
            .on_modifiers_changed(
                cx.listener(|this, event, _, _cx| this.on_modifiers_changed(event)),
            )
            .children((!fullscreen).then(|| self.titlebar()))
            .child(
                div()
                    .id("session-canvas")
                    .flex_1()
                    .relative()
                    .overflow_hidden()
                    .bg(rgb(0x050506))
                    .track_focus(&self.focus_handle)
                    .on_key_down(cx.listener(|this, event, _, cx| this.on_key_down(event, cx)))
                    .on_key_up(cx.listener(|this, event, _, _cx| this.on_key_up(event)))
                    .on_mouse_move(
                        cx.listener(|this, event, window, cx| {
                            this.on_mouse_move(event, window, cx)
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event, window, _cx| {
                            this.on_mouse_down(MouseButton::Left, event, window)
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(|this, event, window, _cx| {
                            this.on_mouse_down(MouseButton::Middle, event, window)
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, event, window, _cx| {
                            this.on_mouse_down(MouseButton::Right, event, window)
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, event, window, _cx| {
                            this.on_mouse_up(MouseButton::Left, event, window)
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Middle,
                        cx.listener(|this, event, window, _cx| {
                            this.on_mouse_up(MouseButton::Middle, event, window)
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Right,
                        cx.listener(|this, event, window, _cx| {
                            this.on_mouse_up(MouseButton::Right, event, window)
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _cx| this.on_mouse_up_out(MouseButton::Left)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Middle,
                        cx.listener(|this, _, _, _cx| this.on_mouse_up_out(MouseButton::Middle)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Right,
                        cx.listener(|this, _, _, _cx| this.on_mouse_up_out(MouseButton::Right)),
                    )
                    .on_scroll_wheel(
                        cx.listener(|this, event, window, _cx| this.on_scroll(event, window)),
                    )
                    .child(match &self.state {
                        State::Connected => match (&self.image, self.image_layout(window)) {
                            (Some(image), Some(layout)) => div()
                                .absolute()
                                .left(px(layout.x))
                                .top(px(layout.y - if fullscreen { 0. } else { 38. }))
                                .w(px(layout.width))
                                .h(px(layout.height))
                                .child(
                                    img(Arc::clone(image))
                                        .object_fit(ObjectFit::Fill)
                                        .size_full(),
                                )
                                .into_any_element(),
                            _ => centered_note("Waiting for the first frame…"),
                        },
                        State::Connecting => centered_note(
                            self.status
                                .as_deref()
                                .unwrap_or("Connecting to the remote desktop…"),
                        ),
                        State::Closed { detail } => self.closed_card(detail, cx),
                    })
                    .child(self.toolbar(window, cx))
                    .children(self.info_open.then(|| self.info_panel(cx)))
                    .children(self.prompt.as_ref().map(|_| self.prompt_overlay(cx))),
            )
    }
}

impl SessionWindow {
    fn titlebar(&self) -> impl IntoElement {
        let address = self.connection.address();
        let show_address = address != self.connection.name;
        div()
            .flex()
            .items_center()
            .h(px(38.))
            .flex_shrink_0()
            .bg(theme::sidebar_bg())
            .border_b_1()
            .border_color(theme::border_soft())
            .child(
                div()
                    .id("session-title-drag")
                    .flex()
                    .flex_1()
                    .items_center()
                    .gap(px(8.))
                    .h_full()
                    .pl(px(14.))
                    .min_w(px(0.))
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
                    .child(
                        div()
                            .flex_shrink_0()
                            .size(px(6.))
                            .rounded_full()
                            .bg(self.status_color()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .font_weight(theme::WEIGHT_MEDIUM)
                            .child(self.connection.name.clone()),
                    )
                    .children(show_address.then(|| {
                        div()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(theme::text_tertiary())
                            .child(address)
                            .into_any_element()
                    }))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(10.))
                            .text_color(theme::text_tertiary())
                            .child(self.status_text()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .pr(px(8.))
                    .child(session_window_button("−", 0))
                    .child(session_window_button("□", 1))
                    .child(session_window_button("✕", 2)),
            )
    }

    fn toolbar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if matches!(self.state, State::Closed { .. }) {
            return div().into_any_element();
        }
        if !self.toolbar_visible {
            if !self.toolbar_collapsed {
                return div().into_any_element();
            }
            return self.toolbar_reveal(cx);
        }
        let fullscreen = window.is_fullscreen();
        let connected = matches!(self.state, State::Connected);
        div()
            .absolute()
            .top(px(12.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .id("session-toolbar")
                    .occlude()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .h(px(38.))
                    .px(px(6.))
                    .rounded_full()
                    .bg(rgba(0x151518e6))
                    .border_1()
                    .border_color(rgba(0xffffff14))
                    .shadow_lg()
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        this.toolbar_hovered = *hovered;
                        if *hovered {
                            // A pointer on the toolbar keeps it up; cancel
                            // any hide that was already on its way.
                            this.toolbar_visible = true;
                            this.toolbar_generation = this.toolbar_generation.wrapping_add(1);
                        } else {
                            this.schedule_toolbar_hide(cx);
                        }
                    }))
                    .child(toolbar_collapse_button(cx))
                    .child(divider())
                    .child(toolbar_button("Auto", 0, self.scale == ScaleMode::Auto, cx))
                    .child(toolbar_button(
                        "1:1",
                        1,
                        self.scale == ScaleMode::Actual,
                        cx,
                    ))
                    .child(divider())
                    .child(toolbar_button(
                        if fullscreen {
                            "Exit fullscreen"
                        } else {
                            "Fullscreen"
                        },
                        2,
                        fullscreen,
                        cx,
                    ))
                    .child(divider())
                    .children(connected.then(|| toolbar_button("Ctrl+Alt+Del", 5, false, cx)))
                    .child(toolbar_button("Info", 3, self.info_open, cx))
                    .child(toolbar_button("Disconnect", 4, false, cx)),
            )
            .into_any_element()
    }

    /// A small top-centre handle that expands the toolbar while collapsed.
    fn toolbar_reveal(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .absolute()
            .top(px(0.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .id("session-toolbar-reveal")
                    .occlude()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(56.))
                    .h(px(20.))
                    .rounded_b_full()
                    .bg(rgba(0x151518cc))
                    .border_1()
                    .border_color(rgba(0xffffff14))
                    .shadow_md()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0x25252be6)))
                    .on_click(cx.listener(|this, _, _, cx| this.expand_toolbar(cx)))
                    .child(
                        svg()
                            .path("icons/chevron-down.svg")
                            .size(px(14.))
                            .text_color(theme::SESSION_TEXT_SECONDARY),
                    ),
            )
            .into_any_element()
    }

    fn info_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut rows: Vec<(String, String)> = Vec::new();
        for fact in self.backend.info() {
            if !fact.diagnostic {
                rows.push((fact.label.to_string(), fact.value));
            }
        }
        rows.push((
            "Desktop".into(),
            format!("{} × {}", self.facts.width, self.facts.height),
        ));
        if !self.facts.monitors.is_empty() {
            rows.push(("Monitors".into(), self.facts.monitors.len().to_string()));
        }
        if let Some(traffic) = self.backend.traffic() {
            rows.push(("Received".into(), format_bytes(traffic.received)));
            if let Some(sent) = traffic.sent {
                rows.push(("Sent".into(), format_bytes(sent)));
            }
        }
        if let Some(status) = self.backend.decoder_status() {
            rows.push(("Decoder".into(), status));
        }
        if let Some(at) = self.last_frame {
            rows.push((
                "Last frame".into(),
                format!("{:.0} ms ago", at.elapsed().as_secs_f64() * 1000.),
            ));
        }

        div()
            .id("session-info")
            .occlude()
            .absolute()
            .top(px(62.))
            .right(px(12.))
            .bottom(px(12.))
            .w(px(292.))
            .flex()
            .flex_col()
            .rounded_xl()
            .bg(rgba(0x1a1a1ef2))
            .border_1()
            .border_color(rgba(0xffffff14))
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(16.))
                    .pt(px(14.))
                    .pb(px(10.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(theme::WEIGHT_SEMIBOLD)
                            .text_color(theme::SESSION_TEXT)
                            .child("Session"),
                    )
                    .child(
                        div()
                            .id("info-close")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(22.))
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgba(0xffffff14)))
                            .text_size(px(12.))
                            .text_color(theme::SESSION_TEXT_SECONDARY)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.info_open = false;
                                cx.notify();
                            }))
                            .child("✕"),
                    ),
            )
            .child(
                div()
                    .id("info-rows")
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .px(px(16.))
                    .pb(px(14.))
                    .overflow_y_scroll()
                    .children(rows.into_iter().map(|(label, value)| {
                        div()
                            .flex()
                            .justify_between()
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(11.))
                                    .text_color(theme::SESSION_TEXT_TERTIARY)
                                    .child(label),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(theme::SESSION_TEXT_SECONDARY)
                                    .child(value),
                            )
                    })),
            )
            .into_any_element()
    }

    fn closed_card(&self, detail: &str, cx: &mut Context<Self>) -> AnyElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .child(
                div()
                    .text_size(px(17.))
                    .font_weight(theme::WEIGHT_SEMIBOLD)
                    .text_color(theme::SESSION_TEXT)
                    .child(closed_label(detail)),
            )
            .children((!detail.is_empty()).then(|| {
                div()
                    .max_w(px(520.))
                    .px(px(16.))
                    .text_size(px(12.))
                    .text_color(theme::SESSION_TEXT_SECONDARY)
                    .child(detail.to_string())
                    .into_any_element()
            }))
            .child(
                div()
                    .mt(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .id("closed-reconnect")
                            .flex()
                            .items_center()
                            .h(px(32.))
                            .px(px(16.))
                            .rounded_lg()
                            .bg(theme::accent())
                            .hover(|s| s.bg(theme::accent_hover()))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .font_weight(theme::WEIGHT_SEMIBOLD)
                            .text_color(theme::accent_text())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reconnect_pending = false;
                                this.auto_reconnect_attempted = false;
                                this.reconnect(cx);
                            }))
                            .child("Reconnect"),
                    )
                    .child(
                        div()
                            .id("closed-close")
                            .flex()
                            .items_center()
                            .h(px(32.))
                            .px(px(16.))
                            .rounded_lg()
                            .bg(theme::surface())
                            .border_1()
                            .border_color(theme::border())
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::surface_hover()))
                            .text_size(px(12.))
                            .text_color(theme::text_secondary())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.backend.disconnect();
                                window.remove_window();
                                cx.notify();
                            }))
                            .child("Close"),
                    ),
            )
            .into_any_element()
    }

    fn prompt_overlay(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(prompt) = &self.prompt else {
            return div().into_any_element();
        };
        let (title, detail) = match prompt {
            Prompt::Credentials { needs_user } => (
                if *needs_user {
                    "Credentials required".to_string()
                } else {
                    "Password required".to_string()
                },
                if *needs_user {
                    format!(
                        "{} needs a username and password.",
                        self.connection.address()
                    )
                } else {
                    String::new()
                },
            ),
            Prompt::Trust { title, detail, .. } => (title.clone(), detail.clone()),
            Prompt::Message { text, .. } => ("Message from the server".to_string(), text.clone()),
        };
        let is_credentials = matches!(prompt, Prompt::Credentials { .. });
        let needs_user = matches!(prompt, Prompt::Credentials { needs_user: true });
        let accept_label = match prompt {
            Prompt::Credentials { .. } => "Connect".to_string(),
            Prompt::Trust { .. } => "Trust".to_string(),
            Prompt::Message { confirm, .. } => confirm.clone(),
        };

        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::overlay_scrim())
            .child(
                div()
                    .occlude()
                    .flex()
                    .flex_col()
                    .w(px(440.))
                    .rounded_xl()
                    .overflow_hidden()
                    .bg(theme::surface_raised())
                    .border_1()
                    .border_color(theme::border_strong())
                    .shadow_lg()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .px(px(22.))
                            .pt(px(20.))
                            .pb(px(14.))
                            .child(
                                div()
                                    .text_size(px(17.))
                                    .font_weight(theme::WEIGHT_SEMIBOLD)
                                    .child(title),
                            )
                            .children((!detail.is_empty()).then(|| {
                                div()
                                    .text_size(px(11.5))
                                    .text_color(theme::text_secondary())
                                    .child(detail)
                                    .into_any_element()
                            })),
                    )
                    .children(is_credentials.then(|| {
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .px(px(22.))
                            .pb(px(16.))
                            .children(needs_user.then(|| self.username.clone()))
                            .child(self.password.clone())
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(theme::text_tertiary())
                                    .child(if needs_user {
                                        "RDP credentials. Use DOMAIN\\user for a domain account. Press Enter to connect."
                                    } else {
                                        "VNC password — no username needed. Press Enter to connect."
                                    }),
                            )
                            .into_any_element()
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(8.))
                            .px(px(22.))
                            .py(px(14.))
                            .border_t_1()
                            .border_color(theme::border_soft())
                            .child(
                                div()
                                    .id("prompt-cancel")
                                    .flex()
                                    .items_center()
                                    .h(px(32.))
                                    .px(px(14.))
                                    .rounded_lg()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::surface_hover()))
                                    .text_size(px(12.5))
                                    .text_color(theme::text_secondary())
                                    .on_click(cx.listener(|this, _, _, cx| this.cancel_prompt(cx)))
                                    .child("Cancel"),
                            )
                            .child(
                                div()
                                    .id("prompt-accept")
                                    .flex()
                                    .items_center()
                                    .h(px(32.))
                                    .px(px(16.))
                                    .rounded_lg()
                                    .bg(theme::accent())
                                    .hover(|s| s.bg(theme::accent_hover()))
                                    .cursor_pointer()
                                    .text_size(px(12.5))
                                    .font_weight(theme::WEIGHT_SEMIBOLD)
                                    .text_color(theme::accent_text())
                                    .on_click(cx.listener(|this, _, _, cx| this.accept_prompt(cx)))
                                    .child(accept_label),
                            ),
                    ),
            )
            .into_any_element()
    }
}

fn session_window_button(glyph: &'static str, kind: u8) -> AnyElement {
    let close = kind == 2;
    div()
        .id(("session-window-button", kind as usize))
        .flex()
        .items_center()
        .justify_center()
        .size(px(24.))
        .rounded_md()
        .cursor_pointer()
        .text_size(px(11.))
        .text_color(theme::text_secondary())
        .hover(move |s| {
            if close {
                s.bg(theme::red()).text_color(theme::text())
            } else {
                s.bg(theme::surface_hover()).text_color(theme::text())
            }
        })
        .on_mouse_down(MouseButton::Left, move |_, window, _| match kind {
            0 => window.minimize_window(),
            1 => window.zoom_window(),
            _ => window.remove_window(),
        })
        .child(glyph)
        .into_any_element()
}

fn toolbar_button(
    label: &'static str,
    kind: u8,
    active: bool,
    cx: &mut Context<SessionWindow>,
) -> AnyElement {
    let danger = kind == 4;
    div()
        .id(("session-toolbar", kind as usize))
        .flex()
        .items_center()
        .h(px(28.))
        .px(px(10.))
        .rounded_full()
        .cursor_pointer()
        .text_size(px(11.))
        .font_weight(theme::WEIGHT_MEDIUM)
        .text_color(if active {
            theme::SESSION_ACCENT
        } else {
            theme::SESSION_TEXT_SECONDARY
        })
        .when(active, |s| s.bg(theme::fade(theme::SESSION_ACCENT, 0.16)))
        .hover(move |s| {
            if danger {
                s.bg(theme::fade(theme::red(), 0.18))
                    .text_color(theme::red())
            } else {
                s.bg(theme::surface_hover()).text_color(theme::text())
            }
        })
        .on_click(cx.listener(move |this, _, window, cx| match kind {
            0 => {
                this.scale = ScaleMode::Auto;
                cx.notify();
            }
            1 => {
                this.scale = ScaleMode::Actual;
                cx.notify();
            }
            2 => {
                window.toggle_fullscreen();
                cx.notify();
            }
            3 => {
                this.info_open = !this.info_open;
                cx.notify();
            }
            4 => {
                // A user-initiated disconnect should leave the session, not
                // park on a "Disconnected" card that only offers Close.
                this.backend.disconnect();
                window.remove_window();
            }
            5 => this.send_ctrl_alt_del(),
            _ => {}
        }))
        .child(label)
        .into_any_element()
}

/// Collapses the toolbar to the top-centre handle. An icon rather than a
/// word, matching the window controls and the remote-desktop toolbars this
/// session chrome lives beside.
fn toolbar_collapse_button(cx: &mut Context<SessionWindow>) -> AnyElement {
    div()
        .id("session-toolbar-collapse")
        .flex()
        .items_center()
        .justify_center()
        .size(px(28.))
        .rounded_full()
        .cursor_pointer()
        .hover(|s| s.bg(rgba(0xffffff14)))
        .on_click(cx.listener(|this, _, _, cx| this.collapse_toolbar(cx)))
        .child(
            svg()
                .path("icons/chevron-up.svg")
                .size(px(14.))
                .text_color(theme::SESSION_TEXT_SECONDARY),
        )
        .into_any_element()
}

fn divider() -> AnyElement {
    div()
        .w(px(1.))
        .h(px(16.))
        .mx(px(4.))
        .bg(rgba(0xffffff14))
        .into_any_element()
}

fn centered_note(text: &str) -> AnyElement {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(12.5))
        .text_color(theme::SESSION_TEXT_SECONDARY)
        .child(text.to_string())
        .into_any_element()
}

fn layout_for(
    mode: ScaleMode,
    desktop: (f32, f32),
    content: (f32, f32),
    scale_factor: f32,
) -> Option<ImageLayout> {
    let (desktop_w, desktop_h) = desktop;
    if desktop_w <= 0. || desktop_h <= 0. {
        return None;
    }
    let content_w = content.0.max(1.0);
    let content_h = content.1.max(1.0);
    let fit = (content_w / desktop_w).min(content_h / desktop_h);
    let native = 1.0 / scale_factor.max(0.01);
    let scale = match mode {
        ScaleMode::Auto => fit,
        ScaleMode::Actual => native,
    };
    if scale <= 0.0 {
        return None;
    }
    Some(ImageLayout {
        scale,
        x: (content_w - desktop_w * scale) / 2.0,
        y: (content_h - desktop_h * scale) / 2.0,
        width: desktop_w * scale,
        height: desktop_h * scale,
    })
}

/// The RDP desktop size to ask for: the client display's resolution, with its
/// long edge capped at 1920 so a 4K screen does not double the stream for a
/// picture Auto scales up anyway. Both edges are made even, which RDP servers
/// expect, and a zero-sized display asks for nothing.
fn cap_desktop_size((width, height): (u32, u32)) -> Option<(u32, u32)> {
    const LONG_EDGE: f32 = 1920.0;
    if width == 0 || height == 0 {
        return None;
    }
    let scale = (LONG_EDGE / width.max(height) as f32).min(1.0);
    let even = |value: u32| value.max(2) & !1;
    Some((
        even((width as f32 * scale).round() as u32),
        even((height as f32 * scale).round() as u32),
    ))
}

/// RFB's wheel button bits, which every backend takes.
/// How many frame atlases to keep alive before retiring one. Destroying an
/// atlas that the GPU may still be reading hangs Intel i915; a slow VNC feed
/// survived eight frames, but a high-rate feed needs a wider window. Thirty-two
/// 1024x1024 atlases cap the extra GPU memory at roughly 128 MiB.
const IMAGE_HISTORY: usize = 32;

const WHEEL_UP: i32 = 8;
const WHEEL_DOWN: i32 = 16;
const WHEEL_LEFT: i32 = 32;
const WHEEL_RIGHT: i32 = 64;

/// GPUI's pixel scroll deltas are measured in these many points per notch.
const PIXELS_PER_NOTCH: f32 = 40.0;

/// Positive deltas mean the content moves down or right: the wheel rolled up
/// or left. This is the same sign convention the GTK client uses.
fn wheel_mask(dx: f32, dy: f32) -> i32 {
    let mut mask = 0;
    if dy > 0.0 {
        mask |= WHEEL_UP;
    } else if dy < 0.0 {
        mask |= WHEEL_DOWN;
    }
    if dx > 0.0 {
        mask |= WHEEL_LEFT;
    } else if dx < 0.0 {
        mask |= WHEEL_RIGHT;
    }
    mask
}

fn scroll_notches(delta: ScrollDelta) -> (f32, f32) {
    match delta {
        ScrollDelta::Lines(delta) => (delta.x, delta.y),
        ScrollDelta::Pixels(delta) => (
            f32::from(delta.x) / PIXELS_PER_NOTCH,
            f32::from(delta.y) / PIXELS_PER_NOTCH,
        ),
    }
}

/// Map a window point to the remote desktop, but only while it is over the
/// picture. The bars around it belong to the local chrome, not the far end.
fn remote_point_in_layout(
    layout: &ImageLayout,
    desktop: (f32, f32),
    position: gpui::Point<gpui::Pixels>,
) -> Option<(i32, i32)> {
    let x = f32::from(position.x);
    let y = f32::from(position.y);
    if layout.scale <= 0.0
        || desktop.0 <= 0.0
        || desktop.1 <= 0.0
        || x < layout.x
        || x >= layout.x + layout.width
        || y < layout.y
        || y >= layout.y + layout.height
    {
        return None;
    }
    Some((
        ((x - layout.x) / layout.scale).clamp(0.0, desktop.0 - 1.0) as i32,
        ((y - layout.y) / layout.scale).clamp(0.0, desktop.1 - 1.0) as i32,
    ))
}

/// The blocking question shown for a fingerprint that is not the one this
/// address was trusted with, worded by what kind of difference it is.
fn trust_prompt(
    identity: Identity,
    matching_address: &str,
    fingerprint: &str,
    label: &str,
) -> (String, String) {
    match identity {
        Identity::New => (
            "Unrecognised server".to_string(),
            format!(
                "This client has not seen this server before. Check the key before trusting it.\n\n{label}\n{fingerprint}"
            ),
        ),
        Identity::Changed => (
            "Server key changed".to_string(),
            format!(
                "The key is different from the one this address was trusted with. That can be a reinstalled server, or something impersonating it.\n\n{label}\n{fingerprint}"
            ),
        ),
        Identity::MatchesAnother => (
            "Server key seen elsewhere".to_string(),
            format!(
                "The same key is already trusted for {matching_address}.\n\n{label}\n{fingerprint}"
            ),
        ),
        _ => (
            "Verify server identity".to_string(),
            format!("{label}\n{fingerprint}"),
        ),
    }
}

/// TigerVNC's RSA-AES host-key question prints the key's fingerprint in
/// its text as `Fingerprint: xx-xx-…`, in RealVNC's format. A fingerprint
/// on that line is the identity the same pin store can answer; anything
/// else stays a plain question with no pin.
fn question_fingerprint(title: &str, text: &str) -> Option<String> {
    if title != "Verify server key" {
        return None;
    }
    let fingerprint = text.lines().find_map(|line| {
        line.trim_start()
            .strip_prefix("Fingerprint:")
            .map(str::trim)
    })?;
    let hex = fingerprint
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .count();
    (hex >= 16).then(|| fingerprint.to_string())
}

/// Authentication failures arrive as backend-specific English text. Match the
/// known families instead of only TigerVNC's wording, so a rejected saved
/// password is never silently reused by RDP or the Rust VNC client.
fn looks_like_auth_failure(detail: &str) -> bool {
    let detail = detail.to_ascii_lowercase();
    [
        "authentication failed",
        "authentication error",
        "auth failed",
        "logon failed",
        "login failed",
        "invalid password",
        "password was not accepted",
        "password not accepted",
    ]
    .iter()
    .any(|needle| detail.contains(needle))
}

fn closed_label(detail: &str) -> &'static str {
    if detail.is_empty() {
        "Disconnected"
    } else {
        "Connection failed"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn auto_fills_the_content_box_and_keeps_the_aspect_ratio() {
        let layout = layout_for(ScaleMode::Auto, (1024., 768.), (1580., 894.), 2.).unwrap();
        assert!(close(layout.scale, 1.1640625));
        assert!(close(layout.width, 1192.));
        assert!(close(layout.height, 894.));
        assert!(close(layout.x, 194.));
        assert!(close(layout.y, 0.));
    }

    #[test]
    fn actual_is_one_desktop_pixel_per_device_pixel() {
        let layout = layout_for(ScaleMode::Actual, (1024., 768.), (1580., 894.), 2.).unwrap();
        assert!(close(layout.scale, 0.5));
        assert!(close(layout.width, 512.));
        assert!(close(layout.height, 384.));
        assert!(close(layout.x, 534.));
        assert!(close(layout.y, 255.));
    }

    #[test]
    fn auto_scales_a_large_desktop_down_to_fit() {
        let layout = layout_for(ScaleMode::Auto, (3840., 2160.), (1580., 894.), 2.).unwrap();
        assert!(close(layout.scale, 1580. / 3840.));
        assert!(close(layout.width, 1580.));
        assert!(close(layout.x, 0.));
        assert!(close(layout.y, 2.625));
    }

    #[test]
    fn the_remote_size_keeps_the_display_shape_and_caps_the_long_edge() {
        assert_eq!(cap_desktop_size((3200, 2000)), Some((1920, 1200)));
        assert_eq!(cap_desktop_size((2560, 1440)), Some((1920, 1080)));
        assert_eq!(cap_desktop_size((1920, 1200)), Some((1920, 1200)));
        assert_eq!(cap_desktop_size((1600, 1000)), Some((1600, 1000)));
        assert_eq!(cap_desktop_size((1366, 768)), Some((1366, 768)));
        assert_eq!(cap_desktop_size((0, 1080)), None);
    }

    #[test]
    fn a_zero_sized_desktop_has_no_layout() {
        assert!(layout_for(ScaleMode::Auto, (0., 0.), (1580., 894.), 2.).is_none());
    }

    #[test]
    fn the_wheel_uses_rfb_button_bits_in_the_pointer_convention() {
        assert_eq!(wheel_mask(0., 1.), WHEEL_UP);
        assert_eq!(wheel_mask(0., -1.), WHEEL_DOWN);
        assert_eq!(wheel_mask(1., 0.), WHEEL_LEFT);
        assert_eq!(wheel_mask(-1., 0.), WHEEL_RIGHT);
        assert_eq!(wheel_mask(1., -1.), WHEEL_DOWN | WHEEL_LEFT);
        assert_eq!(wheel_mask(0., 0.), 0);
    }

    #[test]
    fn pixel_scroll_is_measured_in_forty_point_notches() {
        let (dx, dy) = scroll_notches(ScrollDelta::Pixels(gpui::point(px(80.), px(-40.))));
        assert!(close(dx, 2.));
        assert!(close(dy, -1.));
    }

    #[test]
    fn pointer_outside_the_picture_is_not_moved_to_its_edge() {
        let layout = ImageLayout {
            scale: 0.5,
            x: 100.,
            y: 200.,
            width: 400.,
            height: 300.,
        };
        let desktop = (800., 600.);
        assert_eq!(
            remote_point_in_layout(&layout, desktop, gpui::point(px(100.), px(200.))),
            Some((0, 0))
        );
        assert_eq!(
            remote_point_in_layout(&layout, desktop, gpui::point(px(499.), px(499.))),
            Some((798, 598))
        );
        assert_eq!(
            remote_point_in_layout(&layout, desktop, gpui::point(px(0.), px(0.))),
            None
        );
        assert_eq!(
            remote_point_in_layout(&layout, desktop, gpui::point(px(500.), px(300.))),
            None
        );
        assert_eq!(
            remote_point_in_layout(&layout, desktop, gpui::point(px(300.), px(500.))),
            None
        );
    }

    #[test]
    fn the_closed_label_matches_the_detail() {
        assert_eq!(closed_label(""), "Disconnected");
        assert_eq!(closed_label("authentication failed"), "Connection failed");
    }

    #[test]
    fn auth_failures_are_recognised_across_backends() {
        assert!(looks_like_auth_failure(
            "Authentication failed: bad password"
        ));
        assert!(looks_like_auth_failure("Logon failed."));
        assert!(looks_like_auth_failure("The password was not accepted."));
        assert!(looks_like_auth_failure("Invalid password"));
        assert!(!looks_like_auth_failure("Connection refused"));
        assert!(!looks_like_auth_failure("Authentication cancelled"));
    }

    #[test]
    fn tigervnc_host_key_fingerprint_is_read_from_the_question() {
        let text = "The server has provided the following identifying information:\n\nFingerprint: 1a-2b-3c-4d-5e-6f-70-81\n\nDo you want to continue connecting to this server?";
        assert_eq!(
            question_fingerprint("Verify server key", text).as_deref(),
            Some("1a-2b-3c-4d-5e-6f-70-81")
        );
        assert_eq!(
            question_fingerprint("Verify server key", "no fingerprint"),
            None
        );
        assert_eq!(question_fingerprint("Other title", text), None);
        assert_eq!(
            question_fingerprint("Verify server key", "Fingerprint: 1a-2b"),
            None
        );
    }

    #[test]
    fn ctrl_alt_del_is_control_alt_delete() {
        assert_eq!(
            CTRL_ALT_DEL_KEYS.map(|(_, keysym)| keysym),
            [keys::CONTROL_L, keys::ALT_L, keys::DELETE]
        );
        assert_eq!(keys::DELETE, 0xffff);
        assert!(CTRL_ALT_DEL_KEYS.iter().all(|(id, _)| *id < 0));
        for (index, (id, _)) in CTRL_ALT_DEL_KEYS.iter().enumerate() {
            assert!(
                !CTRL_ALT_DEL_KEYS[..index]
                    .iter()
                    .any(|(other, _)| other == id)
            );
        }
    }
}

fn mouse_mask(button: MouseButton) -> i32 {
    match button {
        MouseButton::Left => 1,
        MouseButton::Middle => 2,
        MouseButton::Right => 4,
        MouseButton::Navigate(_) => 0,
    }
}

fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024. && unit < UNITS.len() - 1 {
        value /= 1024.;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}
