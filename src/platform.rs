//! What differs between the desktop app and the browser: picking, reading
//! and writing files, and the system clipboard.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Sender;

use crate::canvas::Image;
use crate::file;

/// Whether this build runs in a browser.
pub const WEB: bool = cfg!(target_arch = "wasm32");

/// A file to open. On the desktop it's read from `path`; in the browser the
/// page is handed the contents and `path` is only the file's name.
#[derive(Clone, Debug)]
pub struct Source {
    pub path: PathBuf,
    pub bytes: Option<Arc<[u8]>>,
}

impl Source {
    pub fn path(path: PathBuf) -> Self {
        Self { path, bytes: None }
    }

    pub fn load(&self) -> Result<Image, String> {
        match &self.bytes {
            Some(bytes) => file::decode(bytes),
            None => file::load(&self.path),
        }
    }
}

/// An image arriving from the system clipboard outside egui's own events
/// (browser only), or a request to paste what the app itself copied.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub enum Paste {
    Image(Image),
    Internal,
}

pub use imp::*;

#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use super::*;

    /// Nothing to set up on the desktop.
    pub fn install(_ctx: &eframe::egui::Context) {}

    /// Only known once a finger touches the window.
    pub fn has_touch_screen() -> bool {
        false
    }

    /// The desktop app asks about unsaved changes itself.
    pub fn set_unsaved(_unsaved: bool) {}

    /// Runs a dialog off the UI thread, which must never block on it (on
    /// Linux it goes through the desktop portal, which may be slow or missing).
    fn run_dialog(
        tx: Sender<Option<Source>>,
        run: impl FnOnce() -> Option<PathBuf> + Send + 'static,
    ) {
        let run = move || tx.send(run().map(Source::path)).ok();
        if cfg!(target_os = "macos") {
            // macOS only allows dialogs on the main thread; they can't hang there.
            run();
        } else {
            std::thread::spawn(run);
        }
    }

    /// Asks for an image to open; the answer arrives on `tx`.
    pub fn pick_image(tx: Sender<Option<Source>>) {
        let dialog = rfd::FileDialog::new().add_filter("Images", &file::EXTENSIONS);
        run_dialog(tx, move || dialog.pick_file());
    }

    /// Asks where to save, suggesting `name`; the answer arrives on `tx`.
    pub fn pick_save_path(name: String, tx: Sender<Option<Source>>) {
        let mut dialog = rfd::FileDialog::new().set_file_name(name);
        for (label, extensions) in file::FILTERS {
            dialog = dialog.add_filter(label, extensions);
        }
        run_dialog(tx, move || dialog.save_file());
    }

    /// Opens a file dropped onto the window.
    pub fn read_dropped(file: eframe::egui::DroppedFileHandle, tx: Sender<Option<Source>>) {
        tx.send(Some(Source::path(file.path().to_path_buf()))).ok();
    }

    pub fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
        std::fs::write(path, bytes).map_err(|e| e.to_string())
    }

    /// The image on the system clipboard, if there is one.
    pub fn clipboard_image() -> Option<Image> {
        let image = arboard::Clipboard::new().ok()?.get_image().ok()?;
        Some(Image {
            width: image.width,
            height: image.height,
            pixels: image.bytes.as_chunks::<4>().0.to_vec(),
        })
    }

    /// Pastes are delivered as egui events on the desktop.
    pub fn take_pastes() -> Vec<Paste> {
        Vec::new()
    }

    pub fn read_clipboard() {}
}

#[cfg(target_arch = "wasm32")]
mod imp {
    use std::cell::RefCell;

    use eframe::egui;
    use wasm_bindgen::prelude::*;
    use wasm_bindgen_futures::{JsFuture, spawn_local};

    use super::*;

    thread_local! {
        /// Pastes seen by the page, waiting for the app to pick them up.
        static PASTES: RefCell<Vec<Paste>> = const { RefCell::new(Vec::new()) };
        static CONTEXT: RefCell<Option<egui::Context>> = const { RefCell::new(None) };
        /// Whether closing the page would lose work.
        static UNSAVED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// Whether the device has a touch screen (a phone, tablet or touch laptop).
    pub fn has_touch_screen() -> bool {
        web_sys::window().is_some_and(|w| w.navigator().max_touch_points() > 0)
    }

    /// Tells the page whether to warn before it's closed or reloaded.
    pub fn set_unsaved(unsaved: bool) {
        UNSAVED.set(unsaved);
    }

    fn queue(paste: Paste) {
        PASTES.with_borrow_mut(|p| p.push(paste));
        repaint();
    }

    async fn blob_bytes(blob: &web_sys::Blob) -> Option<Vec<u8>> {
        let buffer = JsFuture::from(blob.array_buffer()).await.ok()?;
        Some(js_sys::Uint8Array::new(&buffer).to_vec())
    }

    /// Queues the image in `blob`, or the app's own clipboard if it isn't one.
    async fn queue_blob(blob: web_sys::Blob) {
        let image = blob_bytes(&blob).await.and_then(|b| file::decode(&b).ok());
        queue(image.map_or(Paste::Internal, Paste::Image));
    }

    /// Listens for pastes: eframe itself only passes on pasted text, so
    /// images (e.g. screenshots) are picked out of the paste event here.
    pub fn install(ctx: &egui::Context) {
        CONTEXT.set(Some(ctx.clone()));
        let on_paste =
            Closure::<dyn FnMut(web_sys::ClipboardEvent)>::new(|event: web_sys::ClipboardEvent| {
                let files = event.clipboard_data().and_then(|data| data.files());
                let image = files.and_then(|files| {
                    (0..files.length())
                        .filter_map(|i| files.get(i))
                        .find(|file| file.type_().starts_with("image/"))
                });
                match image {
                    Some(file) => spawn_local(queue_blob(file.into())),
                    None => queue(Paste::Internal),
                }
            });
        if let Some(document) = web_sys::window().and_then(|w| w.document()) {
            let _ = document
                .add_event_listener_with_callback("paste", on_paste.as_ref().unchecked_ref());
        }
        // The listener lives as long as the page.
        on_paste.forget();

        // eframe leaves these to the browser, which would reset the page
        // zoom (Ctrl+0) or select the whole page (Ctrl+A) under our shortcuts.
        let on_key =
            Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(|event: web_sys::KeyboardEvent| {
                let ours = matches!(
                    event.key().as_str(),
                    "0" | "a" | "A" | "y" | "Y" | "z" | "Z"
                );
                if ours && (event.ctrl_key() || event.meta_key()) {
                    event.prevent_default();
                }
            });
        // The browser asks before closing a page with unsaved work.
        let on_close = Closure::<dyn FnMut(web_sys::Event)>::new(|event: web_sys::Event| {
            if UNSAVED.get() {
                event.prevent_default();
            }
        });
        if let Some(window) = web_sys::window() {
            // In the capture phase: eframe stops the event further down.
            let _ = window.add_event_listener_with_callback_and_bool(
                "keydown",
                on_key.as_ref().unchecked_ref(),
                true,
            );
            let _ = window.add_event_listener_with_callback(
                "beforeunload",
                on_close.as_ref().unchecked_ref(),
            );
        }
        on_key.forget();
        on_close.forget();
    }

    pub fn take_pastes() -> Vec<Paste> {
        PASTES.take()
    }

    /// Reads the system clipboard on request (the Paste menu item). Browsers
    /// may ask for permission or refuse; then the app's own copy is pasted.
    pub fn read_clipboard() {
        spawn_local(async {
            match clipboard_image_blob().await {
                Some(blob) => queue_blob(blob).await,
                None => queue(Paste::Internal),
            }
        });
    }

    async fn clipboard_image_blob() -> Option<web_sys::Blob> {
        let clipboard = web_sys::window()?.navigator().clipboard();
        let items = JsFuture::from(clipboard.read()).await.ok()?;
        for item in js_sys::Array::from(&items) {
            let item: web_sys::ClipboardItem = item.dyn_into().ok()?;
            for kind in item.types() {
                let Some(kind) = kind.as_string().filter(|k| k.starts_with("image/")) else {
                    continue;
                };
                let blob = JsFuture::from(item.get_type(&kind)).await.ok()?;
                return blob.dyn_into().ok();
            }
        }
        None
    }

    /// Not available synchronously in a browser; see [`take_pastes`].
    pub fn clipboard_image() -> Option<Image> {
        None
    }

    /// Asks for an image to open; the answer arrives on `tx`.
    pub fn pick_image(tx: Sender<Option<Source>>) {
        spawn_local(async move {
            let dialog = rfd::AsyncFileDialog::new().add_filter("Images", &file::EXTENSIONS);
            let source = match dialog.pick_file().await {
                Some(file) => Some(Source {
                    path: file.file_name().into(),
                    bytes: Some(file.read().await.into()),
                }),
                None => None,
            };
            tx.send(source).ok();
            repaint();
        });
    }

    fn repaint() {
        CONTEXT.with_borrow(|ctx| {
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        });
    }

    /// Opens a file dropped onto the page.
    pub fn read_dropped(file: egui::DroppedFileHandle, tx: Sender<Option<Source>>) {
        spawn_local(async move {
            let source = file.bytes_async().await.ok().map(|bytes| Source {
                path: file.path().to_path_buf(),
                bytes: Some(bytes.into()),
            });
            tx.send(source).ok();
            repaint();
        });
    }

    /// A browser can't ask where to save: the app asks for the name itself
    /// and the file is downloaded.
    pub fn pick_save_path(name: String, tx: Sender<Option<Source>>) {
        tx.send(Some(Source::path(name.into()))).ok();
    }

    /// "Writes" a file by downloading it under the path's file name.
    pub fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
        let name = path
            .file_name()
            .map_or("image.png".into(), |n| n.to_string_lossy().into_owned());
        download(&name, bytes).map_err(|e| format!("{e:?}"))
    }

    fn download(name: &str, bytes: &[u8]) -> Result<(), JsValue> {
        let document = web_sys::window()
            .and_then(|w| w.document())
            .ok_or("no document")?;
        let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
        let blob = web_sys::Blob::new_with_u8_array_sequence(&parts)?;
        let url = web_sys::Url::create_object_url_with_blob(&blob)?;
        let link: web_sys::HtmlAnchorElement = document.create_element("a")?.dyn_into()?;
        link.set_href(&url);
        link.set_download(name);
        link.click();
        web_sys::Url::revoke_object_url(&url)
    }
}
