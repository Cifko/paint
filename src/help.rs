//! The Help & About window. It shows what applies to the device in use:
//! touch gestures on a phone or tablet, mouse and keyboard on a computer,
//! and how files work in the browser.

use eframe::egui::{self, Color32, RichText, Vec2};

use crate::icons;
use crate::platform;
use crate::settings::{ModifierKey, Settings};
use crate::shortcuts::Action;

const REPOSITORY: &str = "https://github.com/cifko/paint";
const WEB_VERSION: &str = "https://cifko.github.io/paint/";

/// What kind of device the help is for.
#[derive(Clone, Copy)]
pub struct Device {
    /// It has a touch screen (or was just used by touch).
    pub touch: bool,
    /// A phone-sized screen: no mouse or keyboard to explain.
    pub phone: bool,
}

pub fn ui(ui: &mut egui::Ui, device: Device, settings: &Settings, support_url: &str) {
    about(ui, support_url);
    ui.separator();
    if device.touch {
        touch_help(ui);
    }
    if !device.phone {
        mouse_help(ui, settings);
        keyboard_help(ui, settings);
    }
    if platform::WEB {
        web_help(ui, device);
    } else {
        desktop_help(ui);
    }
}

fn about(ui: &mut egui::Ui, support_url: &str) {
    ui.horizontal(|ui| {
        let icon = icons::png_texture(
            ui.ctx(),
            "app_icon",
            include_bytes!("../assets/icons/64.png"),
        );
        ui.add(egui::Image::new((icon.id(), Vec2::splat(44.0))));
        ui.vertical(|ui| {
            ui.label(RichText::new(concat!("Paint ", env!("CARGO_PKG_VERSION"))).heading());
            ui.label("A simple paint tool: fast to load, easy to use.");
        });
    });
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.hyperlink_to("Source code on GitHub", REPOSITORY);
        ui.label("·");
        if !platform::WEB {
            ui.hyperlink_to("Use it in the browser", WEB_VERSION);
            ui.label("·");
        }
        ui.hyperlink_to("Buy me a coffee", support_url);
    });
}

fn section(ui: &mut egui::Ui, title: &str, open: bool, body: impl FnOnce(&mut egui::Ui)) {
    egui::CollapsingHeader::new(RichText::new(title).strong())
        .default_open(open)
        .show(ui, body);
}

/// One line of help: what you do, and what it does.
fn line(ui: &mut egui::Ui, action: &str, effect: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(RichText::new(action).strong());
        ui.label(effect);
    });
}

fn touch_help(ui: &mut egui::Ui) {
    section(ui, "Touch", true, |ui| {
        line(ui, "One finger", "draws with the current tool.");
        line(ui, "Two fingers", "move and zoom the canvas.");
        line(
            ui,
            "Snap",
            "(in the toolbar) keeps shapes square or round, turns in steps and keeps proportions.",
        );
        line(ui, "Tap the shape or grid tool", "to choose its kind.");
        line(ui, "Tap “Layers”", "to open or close the layers panel.");
    });
    section(ui, "Colors", false, |ui| {
        line(ui, "Tap a palette color", "to paint with it (color 1).");
        line(ui, "Long-press a palette color", "to make it color 2.");
        line(
            ui,
            "Tap ⇄",
            "to swap the two colors: that's how you paint with color 2.",
        );
        line(
            ui,
            "Tap one of the two color squares",
            "to pick any color for it.",
        );
        line(
            ui,
            "Double-tap a palette color",
            "to change that palette color.",
        );
        line(
            ui,
            "The crossed-out color",
            "is Clear: tools erase instead of painting.",
        );
    });
    section(ui, "Tools", false, |ui| {
        line(
            ui,
            "Grid:",
            "drag for the size of one cell, then drag for the size of the whole grid.",
        );
        line(ui, "Polyline:", "tap to add points, double-tap to finish.");
        line(
            ui,
            "N-gon:",
            "tap where one corner goes, then where the opposite one goes.",
        );
        line(
            ui,
            "Text:",
            "tap the canvas and type; tap elsewhere to place the text.",
        );
        line(
            ui,
            "Fill:",
            "tap an area. Around shapes it changes the whole background.",
        );
    });
    selection_help(
        ui,
        "Tap inside it",
        "Tap outside it, or Place,",
        ("Arrow buttons below it:", "move it one pixel at a time."),
    );
}

/// Selecting and transforming, worded for a finger or for a mouse.
fn selection_help(ui: &mut egui::Ui, lift: &str, place: &str, nudge: (&str, &str)) {
    section(ui, "Selecting and moving", false, |ui| {
        line(ui, "Select tool:", "drag a rectangle around what you want.");
        line(ui, lift, "to pick the selection up; drag it to move it.");
        line(ui, nudge.0, nudge.1);
        line(ui, "Round handle:", "rotate.");
        line(ui, "Corner squares:", "scale.");
        line(ui, "Edge diamonds:", "skew.");
        line(
            ui,
            "Crosshair:",
            "the point that stays in place; drag it anywhere.",
        );
        line(ui, place, "puts it down; Cancel puts it back.");
        line(
            ui,
            "To another layer:",
            "pick the selection up, choose the layer in the layers panel, then put it down. \
             Or use Edit → Cut and Edit → Paste.",
        );
    });
}

fn mouse_help(ui: &mut egui::Ui, settings: &Settings) {
    let held = |key: ModifierKey| (key != ModifierKey::Disabled).then(|| key.label());
    section(ui, "Mouse", true, |ui| {
        line(ui, "Left button", "paints with color 1.");
        line(ui, "Right button", "paints with color 2.");
        line(ui, "Middle button, or Space + drag,", "moves the canvas.");
        line(ui, "Wheel", "zooms around the pointer.");
        if let Some(key) = held(settings.square_modifier) {
            line(
                ui,
                &format!("Hold {key}"),
                "for squares and circles, turning in steps, and keeping proportions.",
            );
        }
        if let Some(key) = held(settings.resize_modifier) {
            line(
                ui,
                &format!("Hold {key} and drag or scroll"),
                "to change the brush size.",
            );
        }
        line(ui, "Hover the shape or grid tool", "to choose its kind.");
    });
    section(ui, "Colors", false, |ui| {
        line(
            ui,
            "Click a palette color",
            "to set color 1; right-click to set color 2.",
        );
        line(
            ui,
            "Click one of the two color squares",
            "to pick any color for it.",
        );
        line(
            ui,
            "Double-click a palette color",
            "to change that palette color.",
        );
        line(
            ui,
            "The crossed-out color",
            "is Clear: tools erase instead of painting.",
        );
    });
    section(ui, "Tools", false, |ui| {
        line(
            ui,
            "Grid:",
            "click the corner, size one cell and click, size the grid and click.",
        );
        line(
            ui,
            "Polyline:",
            "click to add points; double-click or Enter finishes.",
        );
        line(
            ui,
            "N-gon:",
            "click where one corner goes, then where the opposite one goes.",
        );
        line(
            ui,
            "Text:",
            "click the canvas and type; Esc or a click elsewhere places it.",
        );
        line(
            ui,
            "Fill:",
            "click an area. Around shapes it changes the whole background.",
        );
    });
    selection_help(
        ui,
        "Drag inside it",
        "Enter, or a click outside it,",
        (
            "Arrow keys:",
            "move it one pixel at a time; with Shift they turn it by 1°.",
        ),
    );
}

fn keyboard_help(ui: &mut egui::Ui, settings: &Settings) {
    section(ui, "Keyboard shortcuts", false, |ui| {
        egui::Grid::new("help_shortcuts")
            .num_columns(2)
            .spacing([16.0, 2.0])
            .show(ui, |ui| {
                let mut group = "";
                for (action, in_group, name) in Action::ALL {
                    let Some(shortcut) = settings.binding(action) else {
                        continue;
                    };
                    if in_group != group {
                        group = in_group;
                        ui.label(RichText::new(group).weak());
                        ui.end_row();
                    }
                    ui.label(name);
                    ui.label(shortcut.label());
                    ui.end_row();
                }
                ui.label(RichText::new("Always").weak());
                ui.end_row();
                let command = if cfg!(target_os = "macos") {
                    "⌘"
                } else {
                    "Ctrl+"
                };
                for (name, keys) in [
                    (
                        "Copy / cut / paste",
                        format!("{command}C / {command}X / {command}V"),
                    ),
                    ("Delete the selection", "Delete".to_owned()),
                    ("Place / cancel a moved piece", "Enter / Esc".to_owned()),
                    (
                        "Move a piece by 1 px / turn it by 1°",
                        "Arrows / Shift+Arrows".to_owned(),
                    ),
                ] {
                    ui.label(name);
                    ui.label(keys);
                    ui.end_row();
                }
            });
        ui.add_space(2.0);
        ui.label(
            RichText::new("Change them in File → Settings → Keyboard shortcuts.")
                .small()
                .color(Color32::GRAY),
        );
    });
}

fn web_help(ui: &mut egui::Ui, device: Device) {
    section(ui, "In the browser", false, |ui| {
        ui.label("Paint runs entirely on this page. Your pictures are not uploaded anywhere.");
        line(ui, "Open", "asks the browser for a file.");
        line(
            ui,
            "Save",
            "downloads the picture after asking for its name.",
        );
        if !device.phone {
            line(ui, "Dropping a file", "on the page opens it.");
            line(
                ui,
                "Edit → Paste",
                "needs the browser's permission to read the clipboard; the paste shortcut doesn't.",
            );
        }
        ui.label("Settings and your palette are kept in this browser.");
    });
}

fn desktop_help(ui: &mut egui::Ui) {
    section(ui, "Files", false, |ui| {
        line(ui, "Open and save", "PNG, JPEG and BMP pictures.");
        line(ui, "Drop a file", "on the window to open it.");
        line(
            ui,
            "Saving",
            "keeps what's visible, cropped to what's drawn. PNG keeps transparency.",
        );
    });
}
