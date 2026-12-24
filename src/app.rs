use std::collections::HashMap;
use std::path::PathBuf;
use web_time::{Duration, Instant};

use eframe::egui::{
    self, Align2, Color32, ColorImage, CursorIcon, Key, Modifiers, PointerButton, Pos2, Rect,
    Sense, Shape, Stroke, TextureFilter, TextureHandle, TextureOptions, TextureWrapMode, Vec2,
};

use crate::canvas::{
    self, GridKind, IRect, Image, Layer, LayerId, PaintMode, PaintOp, ShapeKind, TILE, TileKey,
};
use crate::color_picker;
use crate::file;
use crate::floating::{Floating, Frame, Handle};
use crate::help;
use crate::history::{Action, History};
use crate::icons::{self, Icon};
use crate::platform::{self, Source};
use crate::settings::{self, Settings};
use crate::shortcuts::{Action as Command, Shortcut};
use crate::text::{self, FontFace, TextStyle};
use crate::titlebar;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tool {
    Brush,
    Eraser,
    Fill,
    Shape,
    Grid,
    Select,
    Text,
}

impl Tool {
    const ALL: [(Tool, &'static str, Command, Icon); 7] = [
        (Tool::Brush, "Brush", Command::ToolBrush, Icon::Brush),
        (Tool::Eraser, "Eraser", Command::ToolEraser, Icon::Eraser),
        (Tool::Fill, "Fill", Command::ToolFill, Icon::Fill),
        (Tool::Shape, "Shape", Command::ToolShape, Icon::Rectangle),
        (Tool::Grid, "Grid", Command::ToolGrid, Icon::Grid),
        (Tool::Select, "Select", Command::ToolSelect, Icon::Select),
        (Tool::Text, "Text", Command::ToolText, Icon::Text),
    ];
}

#[derive(Clone, Copy, Debug)]
struct Brush {
    /// Pen width, or font size for text, in canvas pixels.
    size: f32,
    opacity: f32,
}

/// Text being typed with the Text tool, not yet placed onto the layer.
struct TextEdit {
    /// Top-left corner of the first line.
    origin: [i32; 2],
    buffer: text::Buffer,
    /// Characters at the caret that an on-screen keyboard is still composing.
    composing: usize,
}

/// What the preview layer currently shows.
#[derive(Clone, Debug, PartialEq)]
enum PreviewKey {
    Shape {
        shape: ShapeSpec,
        color: [u8; 4],
        opacity: f32,
    },
    Text {
        origin: [i32; 2],
        text: String,
        style: TextStyle,
        color: [u8; 4],
        opacity: f32,
    },
}

/// What a file dialog was opened for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DialogPurpose {
    Open,
    /// Open an image onto a new layer of the current document.
    OpenLayer,
    SaveAs,
}

/// A file dialog that answers later, so the UI never blocks on it.
struct FileDialog {
    purpose: DialogPurpose,
    result: std::sync::mpsc::Receiver<Option<Source>>,
}

/// Something that would discard unsaved changes, waiting for confirmation.
#[derive(Clone, Debug)]
enum PendingAction {
    New,
    Open(Source),
}

/// Where the Buy Me a Coffee button in the toolbar leads.
const SUPPORT_URL: &str = "https://www.buymeacoffee.com/cifko";

/// Shortcuts that pick a shape (and the Shape tool).
const SHAPE_ACTIONS: [(Command, ShapeKind); 6] = [
    (Command::ShapeRectangle, ShapeKind::Rectangle),
    (Command::ShapeEllipse, ShapeKind::Ellipse),
    (Command::ShapeNGon, ShapeKind::NGon),
    (Command::ShapeLine, ShapeKind::Line),
    (Command::ShapeArrow, ShapeKind::Arrow),
    (Command::ShapePolyline, ShapeKind::Polyline),
];

/// A polyline being clicked out point by point.
struct Polyline {
    points: Vec<[f32; 2]>,
}

/// A shape rendered into the preview layer.
#[derive(Clone, Debug, PartialEq)]
enum ShapeSpec {
    Ellipse(IRect, f32, bool),
    /// A convex polygon (triangle, n-gon).
    Polygon(Vec<[f32; 2]>, f32, bool),
    Polyline(Vec<[f32; 2]>, f32),
}

impl ShapeSpec {
    fn draw(&self, op: &mut PaintOp, layer: &mut Layer) {
        match self {
            Self::Ellipse(r, size, filled) => {
                if r.width() > 0 && r.height() > 0 {
                    op.ellipse(layer, *r, *size, *filled);
                }
            }
            Self::Polygon(points, size, filled) => op.polygon(layer, points, *size, *filled),
            Self::Polyline(points, size) => op.polyline(layer, points, *size),
        }
    }
}

/// Progress of the click-by-click grid tool.
#[derive(Clone, Copy, Debug)]
enum GridState {
    /// First click done; the pointer sizes the cell.
    Cell { origin: [i32; 2] },
    /// Cell fixed; the pointer sizes the whole grid.
    Grid { origin: [i32; 2], cell: [i32; 2] },
}

/// A small keyboard adjustment of the floating piece.
#[derive(Clone, Copy)]
enum Nudge {
    /// By whole pixels.
    Move(i32, i32),
    /// Around the pivot, in degrees (clockwise when positive).
    Turn(f32),
}

/// An in-progress interaction with the canvas.
enum Gesture {
    Stroke {
        op: PaintOp,
        last: [f32; 2],
        /// Curves the path through the samples, if smoothing is on.
        smoother: Option<canvas::StrokeSmoother>,
    },
    /// Dragging out a rectangle, ellipse or triangle.
    Shape {
        start: [i32; 2],
    },
    Line {
        start: [f32; 2],
    },
    /// Placing an n-gon: `start` is vertex 0, `press` where the mouse went down.
    NGon {
        start: [f32; 2],
        press: Pos2,
    },
    Select {
        start: [i32; 2],
    },
    /// Dragging a transform handle of the floating piece.
    Transform {
        handle: Handle,
        start: [f32; 2],
        frame: Frame,
    },
    /// Dragging the floating piece; `grab` is the pointer's offset from its center.
    MoveFloating {
        grab: [f32; 2],
    },
    /// Changing the brush size with the resize modifier held.
    Resize {
        anchor: Pos2,
        start_size: f32,
    },
    Pan {
        button: PointerButton,
        last: Pos2,
    },
}

const TEXTURE_OPTIONS: TextureOptions = TextureOptions {
    magnification: TextureFilter::Nearest,
    minification: TextureFilter::Linear,
    wrap_mode: TextureWrapMode::ClampToEdge,
    mipmap_mode: None,
};

const MIN_SIZE: f32 = 1.0;
/// Width of the tool options panel on the left.
const PANEL_WIDTH: f32 = 64.0;
const MAX_SIZE: f32 = 300.0;
/// Resolution of layer thumbnails in pixels.
const THUMB: usize = 64;
/// Max side of a floating-image texture chunk.
const CHUNK: usize = 2048;

pub struct PaintApp {
    layers: Vec<Layer>,
    /// Index into `layers` (0 = bottom).
    active: usize,
    next_layer_id: LayerId,
    history: History,

    tool: Tool,
    /// Color 1 (left mouse button) and color 2 (right mouse button).
    primary: Color32,
    secondary: Color32,
    /// Whether the last canvas click used the right button, i.e. color 2.
    use_secondary: bool,
    /// Mouse button that started the current gesture.
    gesture_button: PointerButton,
    /// Size and opacity, kept separately for painting tools, the eraser and text.
    paint_brush: Brush,
    eraser_brush: Brush,
    text_brush: Brush,
    fill_tolerance: u8,
    fill_shapes: bool,

    settings: Settings,
    settings_open: bool,

    selection: Option<IRect>,
    floating: Option<Floating>,
    text_edit: Option<TextEdit>,
    text_face: FontFace,
    grid: Option<GridState>,
    grid_kind: GridKind,
    shape_kind: ShapeKind,
    /// Number of sides of the n-gon shape.
    ngon_sides: u32,
    /// Vertex 0 of an n-gon waiting for the click that places its far vertex.
    ngon_start: Option<[f32; 2]>,
    polyline: Option<Polyline>,

    /// Where the image was last opened from / saved to.
    file_path: Option<PathBuf>,
    /// History version at the last save or open, to detect unsaved changes.
    saved_version: u64,
    pending: Option<PendingAction>,
    /// Action to run once a save asked for by the confirmation dialog is done.
    after_save: Option<PendingAction>,
    dialog: Option<FileDialog>,
    /// The file name being asked for before a download (browser only).
    save_name: Option<String>,
    help_open: bool,
    /// The device is known to have a touch screen.
    touch_screen: bool,
    /// The last input came from a finger, not a mouse.
    touch: bool,
    /// Two fingers are (or were, until all lift) panning and zooming the
    /// view; pointer input is ignored meanwhile.
    view_gesture: bool,
    /// Snapping stays on without holding its key (for touch screens).
    snap_lock: bool,
    /// Where the grid tool was pressed, and whether that press placed the
    /// grid's first corner.
    grid_press: Option<(Pos2, bool)>,
    /// A finger's press being held back (since when, and the pointer events
    /// from it on); see `hold_first_touch`.
    held_touch: Option<(f64, Vec<egui::Event>)>,
    /// The next paste goes onto a new layer (it may arrive later: a browser
    /// reads the clipboard asynchronously).
    paste_new_layer: bool,
    /// The next floating image appears in the middle of the view, not
    /// under the pointer (which is on the menu that asked for it).
    float_at_center: bool,
    /// The screen is phone-sized: tool options go into the top bar.
    compact: bool,
    /// Mouse buttons (or the finger) currently pressed; see `raw_input_hook`.
    buttons_down: Vec<PointerButton>,
    /// When a finger last touched the screen.
    last_touch: f64,
    /// A short notice shown at the bottom of the canvas.
    message: Option<(String, Instant)>,
    /// Window title last sent to the OS.
    title: String,
    /// Canvas area to bring into view once the canvas size is known.
    center_on: Option<IRect>,
    /// Screen areas of the floating panels last frame, kept clear when fitting.
    panel_rects: [Option<Rect>; 2],
    /// Last copied image, used if the system clipboard can't be read.
    clipboard: Option<Image>,
    /// Top-left corner on the canvas of what `clipboard` was copied from.
    clipboard_origin: Option<[i32; 2]>,

    /// Canvas coordinate shown at the top-left corner of the canvas area.
    offset: Vec2,
    /// Canvas pixels per physical screen pixel (1.0 = 100%, pixel for pixel).
    zoom: f32,
    /// Physical pixels per egui point (the OS display scaling).
    pixels_per_point: f32,
    /// Modifier keys held during the current frame.
    modifiers: Modifiers,
    /// Screen area of the canvas during the last frame.
    canvas_rect: Rect,
    /// Pointer position if it was over the canvas during the last frame.
    canvas_hover: Option<Pos2>,

    gesture: Option<Gesture>,
    textures: HashMap<(LayerId, TileKey), TextureHandle>,

    /// Scratch layer showing the shape being dragged out, rendered with the
    /// same code as the final shape so the preview matches it exactly.
    preview: Layer,
    preview_textures: HashMap<TileKey, TextureHandle>,
    /// Inputs of the current preview, to skip re-rendering when unchanged.
    preview_key: Option<PreviewKey>,

    thumbs: HashMap<LayerId, TextureHandle>,
    /// Tight bounds of the painted pixels in each tile, for framing thumbnails.
    content_bounds: HashMap<(LayerId, TileKey), IRect>,
    thumbs_dirty: bool,
    thumbs_updated_at: f64,
    /// The window decorations last requested (custom title bar off = shown).
    decorations: Option<bool>,
    /// Where the toolbar ends; the layers window sits just below it.
    toolbar_bottom: f32,
    /// The window edges resize the window (no system borders).
    window_edges: bool,
    /// The layers window's width collapsed and expanded, for animating between them.
    layers_widths: (Option<f32>, Option<f32>),
    /// Width of the expanded layers window's contents.
    layers_inner_width: Option<f32>,
    /// Height of the visible part of the layer list, and the most it may take.
    layers_list_height: f32,
    layers_list_max_height: f32,
}

impl PaintApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        platform::install(&cc.egui_ctx);
        let settings: Settings = cc
            .storage
            .and_then(|s| eframe::get_value(s, Settings::STORAGE_KEY))
            .unwrap_or_default();
        let d = settings.tool_defaults.clone();
        let color = |[r, g, b, a]: [u8; 4]| Color32::from_rgba_unmultiplied(r, g, b, a);
        Self {
            layers: vec![Layer::new(1, "Layer 1")],
            active: 0,
            next_layer_id: 2,
            history: History::new(d.undo_steps),
            tool: Tool::Brush,
            primary: color(d.color1),
            secondary: color(d.color2),
            use_secondary: false,
            gesture_button: PointerButton::Primary,
            paint_brush: Brush {
                size: d.brush_size,
                opacity: d.brush_opacity,
            },
            eraser_brush: Brush {
                size: d.eraser_size,
                opacity: d.eraser_opacity,
            },
            text_brush: Brush {
                size: d.text_size,
                opacity: d.text_opacity,
            },
            fill_tolerance: d.fill_tolerance,
            fill_shapes: d.filled_shapes,
            settings,
            settings_open: false,
            selection: None,
            floating: None,
            text_edit: None,
            text_face: d.font,
            grid: None,
            grid_kind: GridKind::Rectangle,
            shape_kind: ShapeKind::Rectangle,
            ngon_sides: d.ngon_sides,
            ngon_start: None,
            polyline: None,
            file_path: None,
            saved_version: 0,
            pending: None,
            after_save: None,
            dialog: None,
            save_name: None,
            help_open: false,
            touch_screen: platform::has_touch_screen(),
            touch: platform::has_touch_screen(),
            view_gesture: false,
            snap_lock: false,
            grid_press: None,
            held_touch: None,
            paste_new_layer: false,
            float_at_center: false,
            compact: false,
            buttons_down: Vec::new(),
            last_touch: f64::NEG_INFINITY,
            message: None,
            title: String::new(),
            center_on: None,
            panel_rects: [None; 2],
            clipboard: None,
            clipboard_origin: None,
            offset: Vec2::ZERO,
            zoom: 1.0,
            pixels_per_point: cc.egui_ctx.pixels_per_point(),
            modifiers: Modifiers::NONE,
            canvas_rect: Rect::NOTHING,
            canvas_hover: None,
            gesture: None,
            textures: HashMap::new(),
            preview: Layer::new(0, "preview"),
            preview_textures: HashMap::new(),
            preview_key: None,
            thumbs: HashMap::new(),
            content_bounds: HashMap::new(),
            thumbs_dirty: true,
            thumbs_updated_at: 0.0,
            decorations: None,
            toolbar_bottom: 40.0,
            window_edges: false,
            layers_widths: (None, None),
            layers_inner_width: None,
            layers_list_height: 0.0,
            layers_list_max_height: f32::INFINITY,
        }
    }
}

impl eframe::App for PaintApp {
    /// In a browser a finger is reported twice, once through pointer events
    /// and again through touch events, so every tap would press and release
    /// twice. Drop a press of a button that's already down, and a release of
    /// one that's already up.
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        let down = &mut self.buttons_down;
        raw_input.events.retain(|event| match event {
            egui::Event::PointerButton {
                button, pressed, ..
            } => {
                let was_down = down.contains(button);
                if *pressed && !was_down {
                    down.push(*button);
                } else if !*pressed && was_down {
                    down.retain(|b| b != button);
                }
                *pressed != was_down
            }
            _ => true,
        });
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.pixels_per_point = ctx.pixels_per_point();
        if self.tool != Tool::Grid {
            self.grid = None;
        }
        if self.tool != Tool::Text {
            self.commit_text();
        }
        if self.tool != Tool::Shape || self.shape_kind != ShapeKind::Polyline {
            self.finish_polyline();
        }
        if self.tool != Tool::Shape || self.shape_kind != ShapeKind::NGon {
            self.ngon_start = None;
        }
        // Whether a finger or a mouse is in use. A quick tap can begin and end
        // within one frame, so look at the events, not only at what's down.
        // Only a mouse moves the pointer without touching; a tap's first
        // event may arrive before the one that says it's a touch.
        let (touched, moved, now) = ctx.input(|i| {
            let touched = i.any_touches()
                || i.events
                    .iter()
                    .any(|e| matches!(e, egui::Event::Touch { .. }));
            let moved = i
                .events
                .iter()
                .any(|e| matches!(e, egui::Event::PointerMoved(_)));
            (touched, moved, i.time)
        });
        if touched {
            self.touch = true;
            self.last_touch = now;
        } else if moved && now - self.last_touch > 0.5 {
            self.touch = false;
        }
        self.shortcuts(&ctx);
        let dropped = ctx.input(|i| i.raw.dropped_files.first().cloned());
        if let Some(file) = dropped {
            // Answers like a file dialog: a browser reads the file later.
            self.show_dialog(DialogPurpose::Open, |tx| platform::read_dropped(file, tx));
        }

        let custom_title_bar =
            titlebar::AVAILABLE && (!self.settings.system_title_bar || !titlebar::DRAWS_CONTROLS);
        if titlebar::DRAWS_CONTROLS && self.decorations != Some(!custom_title_bar) {
            self.decorations = Some(!custom_title_bar);
            ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(!custom_title_bar));
        }
        self.window_edges = custom_title_bar && titlebar::DRAWS_CONTROLS;
        let title = self.title.clone();
        // On a phone-sized screen the tool's options go into the top bar
        // instead of a panel over the canvas.
        self.compact = is_small_screen(&ctx);
        let toolbar = egui::Panel::top("toolbar").show(ui, |ui| {
            titlebar::show(ui, custom_title_bar, &title, |ui| self.toolbar(ui));
        });
        self.toolbar_bottom = toolbar.response.rect.bottom();
        egui::CentralPanel::no_frame().show(ui, |ui| self.canvas_area(ui));
        self.brush_window(&ctx);
        self.layers_window(&ctx);
        self.settings_window(&ctx);
        self.help_window(&ctx);
        self.poll_dialog(&ctx);
        self.save_name_window(&ctx);
        self.transform_bar(&ctx);
        self.confirm_window(&ctx);
        self.message_popup(&ctx);
        self.update_title(&ctx);
        platform::set_unsaved(self.unsaved());
        if self.window_edges {
            titlebar::resize_edges(&ctx);
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, Settings::STORAGE_KEY, &self.settings);
    }
}

impl PaintApp {
    fn active_layer_id(&self) -> LayerId {
        self.layers[self.active].id
    }

    fn undo(&mut self) {
        // While clicking out a polyline, undo takes back its last point.
        if let Some(poly) = &mut self.polyline {
            poly.points.pop();
            if poly.points.is_empty() {
                self.polyline = None;
            }
            return;
        }
        // Undoing while typing drops the text that isn't placed yet.
        if self.text_edit.take().is_some() {
            return;
        }
        // An n-gon waiting for its second corner, or a grid being sized,
        // goes back one step.
        if self.ngon_start.take().is_some() {
            return;
        }
        match self.grid {
            Some(GridState::Grid { origin, .. }) => {
                self.grid = Some(GridState::Cell { origin });
                return;
            }
            Some(GridState::Cell { .. }) => {
                self.grid = None;
                return;
            }
            None => {}
        }
        // While a paste or lifted selection floats, undo takes back what was
        // done to it (move, rotate, scale, …) one step at a time, and only
        // then the paste or lift itself.
        if let Some(f) = &mut self.floating
            && f.undo()
        {
            self.gesture = None;
            return;
        }
        if self.cancel_floating() {
            return;
        }
        self.finish_gesture();
        self.history.undo(&mut self.layers);
        self.clamp_active();
    }

    fn redo(&mut self) {
        if let Some(f) = &mut self.floating {
            f.redo();
            return;
        }
        self.finish_gesture();
        self.history.redo(&mut self.layers);
        self.clamp_active();
    }

    /// Whether Undo has something to take back, including steps of
    /// something still in progress.
    fn can_undo(&self) -> bool {
        self.history.can_undo()
            || self.floating.is_some()
            || self.polyline.is_some()
            || self.text_edit.is_some()
            || self.grid.is_some()
            || self.ngon_start.is_some()
    }

    fn can_redo(&self) -> bool {
        match &self.floating {
            Some(f) => f.can_redo(),
            None => self.history.can_redo(),
        }
    }

    fn clamp_active(&mut self) {
        self.active = self.active.min(self.layers.len().saturating_sub(1));
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        // Taken even when they end up ignored below, so none pile up.
        let pastes = platform::take_pastes();
        // While a shortcut is being chosen in the settings, keys go there.
        if self.settings.capturing.is_some() || ctx.egui_wants_keyboard_input() {
            if !pastes.is_empty() {
                self.paste_new_layer = false;
            }
            return;
        }
        let events = ctx.input(|i| i.events.clone());
        let pressed = |a: Command| self.settings.binding(a).is_some_and(|s| s.pressed(&events));
        let save_as = pressed(Command::SaveAs);
        let (save, open, new) = (
            pressed(Command::Save),
            pressed(Command::Open),
            pressed(Command::New),
        );
        let (undo, redo) = (
            pressed(Command::Undo),
            pressed(Command::Redo) || pressed(Command::RedoAlternative),
        );
        let (select_all, copy_merged, swap) = (
            pressed(Command::SelectAll),
            pressed(Command::CopyMerged),
            pressed(Command::SwapColors),
        );
        let (fit, reset_view) = (pressed(Command::FitToWindow), pressed(Command::ResetView));
        let tool = Tool::ALL
            .into_iter()
            .find(|(_, _, action, _)| pressed(*action))
            .map(|(tool, ..)| tool);
        let shape = SHAPE_ACTIONS
            .into_iter()
            .find(|(action, _)| pressed(*action))
            .map(|(_, kind)| kind);

        if save_as || save {
            self.save(save_as);
        }
        if open {
            self.open_dialog();
        }
        if new {
            self.request(PendingAction::New);
        }
        if self.text_edit.is_some() {
            // While typing, the keyboard belongs to the text; undo drops it.
            if undo {
                self.text_edit = None;
            } else {
                self.text_keys(ctx);
            }
            return;
        }
        if select_all {
            self.select_all();
        }
        if copy_merged {
            self.copy(ctx, true);
        }
        if redo {
            self.redo();
        } else if undo {
            self.undo();
        }
        if let Some(tool) = tool {
            // Pressing the key of the current tool cycles through its kinds.
            if tool == self.tool {
                match tool {
                    Tool::Shape => self.shape_kind = next_of(&ShapeKind::ALL, self.shape_kind),
                    Tool::Grid => {
                        self.grid_kind = next_of(&GridKind::ALL, self.grid_kind);
                        self.grid = None;
                    }
                    _ => {}
                }
            }
            self.tool = tool;
        }
        if let Some(kind) = shape {
            self.tool = Tool::Shape;
            self.shape_kind = kind;
        }
        if swap {
            std::mem::swap(&mut self.primary, &mut self.secondary);
        }
        if fit {
            self.fit_to_window();
        }
        if reset_view {
            self.reset_view();
        }
        // Arrow keys move the floating piece (or pick up the selection and
        // move it) a pixel at a time; with Shift they turn it by a degree.
        // Key repeat counts.
        let nudges: Vec<Nudge> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } => {
                        let (dx, dy) = match key {
                            Key::ArrowLeft => (-1, 0),
                            Key::ArrowRight => (1, 0),
                            Key::ArrowUp => (0, -1),
                            Key::ArrowDown => (0, 1),
                            _ => return None,
                        };
                        Some(if modifiers.shift {
                            // Right and down turn clockwise.
                            Nudge::Turn((dx + dy) as f32)
                        } else {
                            Nudge::Move(dx, dy)
                        })
                    }
                    _ => None,
                })
                .collect()
        });
        for nudge in nudges {
            self.nudge(nudge);
        }
        let (enter, escape, delete) = ctx.input(|i| {
            (
                i.key_pressed(Key::Enter),
                i.key_pressed(Key::Escape),
                i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace),
            )
        });
        if enter {
            self.place_floating();
            self.finish_polyline();
        }
        // Esc cancels an unfinished grid, polyline or paste first, otherwise
        // clears the selection.
        if escape
            && self.grid.take().is_none()
            && self.polyline.take().is_none()
            && self.ngon_start.take().is_none()
            && !self.cancel_floating()
        {
            self.selection = None;
        }
        if delete && !self.discard_floating() {
            self.delete_selection();
        }

        // egui-winit turns the platform copy/cut/paste shortcuts into events.
        let events = ctx.input(|i| i.events.clone());
        for event in events {
            match event {
                egui::Event::Copy => self.copy(ctx, false),
                egui::Event::Cut => {
                    self.copy(ctx, false);
                    if !self.discard_floating() {
                        self.delete_selection();
                    }
                }
                egui::Event::PasteImage(image) => self.paste(image_from_egui(&image)),
                // The clipboard had text; it may still hold an image as well.
                // (In the browser every paste arrives below instead.)
                egui::Event::Paste(_) if !platform::WEB => self.paste_from_clipboard(),
                _ => {}
            }
        }
        let answered = !pastes.is_empty();
        for paste in pastes {
            match paste {
                platform::Paste::Image(image) => self.paste(image),
                platform::Paste::Internal => self.paste_from_clipboard(),
            }
        }
        if answered {
            // Also when there was nothing to paste: a request for a new
            // layer mustn't linger and catch a later paste.
            self.paste_new_layer = false;
            self.float_at_center = false;
        }
    }

    fn text_keys(&mut self, ctx: &egui::Context) {
        if let Some(edit) = &self.text_edit {
            // Tells the platform that text is being typed here, which brings
            // up the on-screen keyboard on phones and tablets.
            let at = self.to_screen(self.canvas_rect, edit.origin.map(|v| v as f32));
            let caret = Rect::from_min_size(at, Vec2::new(1.0, 20.0));
            ctx.output_mut(|o| {
                o.ime = Some(egui::output::IMEOutput {
                    purpose: Default::default(),
                    rect: caret,
                    cursor_rect: caret,
                    should_interrupt_composition: false,
                });
            });
        }
        let events = ctx.input(|i| i.events.clone());
        for event in events {
            let Some(edit) = &mut self.text_edit else {
                return;
            };
            let b = &mut edit.buffer;
            // What an on-screen keyboard is composing (a word in progress)
            // is shown as typed and replaced as it changes.
            let uncompose = |b: &mut text::Buffer, composing: &mut usize| {
                for _ in 0..std::mem::take(composing) {
                    b.backspace();
                }
            };
            match event {
                egui::Event::Ime(egui::ImeEvent::Preedit { text, .. }) => {
                    uncompose(b, &mut edit.composing);
                    b.insert(&text);
                    edit.composing = text.chars().count();
                }
                egui::Event::Ime(egui::ImeEvent::Commit(text)) => {
                    uncompose(b, &mut edit.composing);
                    b.insert(&text);
                }
                egui::Event::Ime(egui::ImeEvent::DeleteSurrounding { before_chars, .. }) => {
                    uncompose(b, &mut edit.composing);
                    for _ in 0..before_chars {
                        b.backspace();
                    }
                }
                egui::Event::Text(s) | egui::Event::Paste(s) => {
                    let s: String = s
                        .chars()
                        .filter(|c| !c.is_control() || *c == '\n')
                        .collect();
                    b.insert(&s);
                }
                egui::Event::Key {
                    key, pressed: true, ..
                } => match key {
                    Key::Enter => b.insert("\n"),
                    Key::Tab => b.insert("    "),
                    Key::Backspace => b.backspace(),
                    Key::Delete => b.delete(),
                    Key::ArrowLeft => b.left(),
                    Key::ArrowRight => b.right(),
                    Key::ArrowUp => b.vertical(false),
                    Key::ArrowDown => b.vertical(true),
                    Key::Home => b.home(),
                    Key::End => b.end(),
                    Key::Escape => self.commit_text(),
                    _ => {}
                },
                _ => {}
            }
        }
    }

    /// Places the text being typed onto the active layer.
    fn commit_text(&mut self) {
        let Some(edit) = self.text_edit.take() else {
            return;
        };
        let style = self.text_style();
        let mode = self.color_mode(self.text_brush.opacity);
        let mut op = PaintOp::new(self.active_layer_id(), mode);
        draw_text(
            &mut op,
            &mut self.layers[self.active],
            edit.origin,
            style,
            &edit.buffer.text,
        );
        self.commit(op);
    }

    /// Color 1 in front, color 2 behind it, like in MS Paint. Clicking either
    /// opens its color picker; the arrow swaps them.
    fn color_pair(&mut self, ui: &mut egui::Ui) {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(46.0, 26.0), Sense::hover());
        let size = Vec2::splat(18.0);
        let front = Rect::from_min_size(rect.min, size);
        let back = Rect::from_min_size(rect.min + Vec2::new(10.0, 8.0), size);
        let swap = Rect::from_min_size(rect.min + Vec2::new(31.0, 0.0), Vec2::splat(14.0));
        // The whole strip beside the swatches swaps: easier to hit with a finger.
        let swap_area = Rect::from_min_max(Pos2::new(swap.left() - 2.0, rect.top()), rect.max);

        // Register the back swatch first so the front one wins where they overlap.
        let back_resp = ui
            .interact(back, ui.scope_id().with("color2"), Sense::click())
            .on_hover_text("Color 2 (right mouse button). Click to change.");
        let front_resp = ui
            .interact(front, ui.scope_id().with("color1"), Sense::click())
            .on_hover_text("Color 1 (left mouse button). Click to change.");
        let swap_resp = ui
            .interact(swap_area, ui.scope_id().with("swap_colors"), Sense::click())
            .on_hover_text("Swap colors (X)");

        let painter = ui.painter();
        let frame = Stroke::new(1.0, Color32::from_gray(150));
        swatch(painter, back, self.secondary);
        painter.rect_stroke(back, 2.0, frame, egui::StrokeKind::Outside);
        swatch(painter, front, self.primary);
        painter.rect_stroke(front, 2.0, frame, egui::StrokeKind::Outside);
        let arrow = if swap_resp.hovered() {
            ui.visuals().strong_text_color()
        } else {
            ui.visuals().text_color()
        };
        painter.text(
            swap.center(),
            Align2::CENTER_CENTER,
            "⇄",
            egui::FontId::proportional(13.0),
            arrow,
        );
        if swap_resp.clicked() {
            std::mem::swap(&mut self.primary, &mut self.secondary);
        }

        let mode = &mut self.settings.color_mode;
        for (resp, color) in [
            (front_resp, &mut self.primary),
            (back_resp, &mut self.secondary),
        ] {
            egui::Popup::from_toggle_button_response(&resp)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    // The picker can't show "clear"; start from white instead.
                    if *color == Color32::TRANSPARENT {
                        *color = Color32::WHITE;
                    }
                    color_picker::show(ui, color, mode);
                });
        }
    }

    // ----- Files -----

    fn unsaved(&self) -> bool {
        self.history.version() != self.saved_version
    }

    fn notify(&mut self, text: impl Into<String>) {
        self.message = Some((text.into(), Instant::now()));
    }

    /// Runs `action` now, or asks first if it would discard unsaved changes.
    fn request(&mut self, action: PendingAction) {
        if self.unsaved() {
            self.pending = Some(action);
        } else {
            self.run(action);
        }
    }

    fn run(&mut self, action: PendingAction) {
        match action {
            PendingAction::New => self.reset_document(),
            PendingAction::Open(source) => self.open(source),
        }
    }

    /// Starts over with one empty layer.
    fn reset_document(&mut self) {
        self.gesture = None;
        self.floating = None;
        self.text_edit = None;
        self.grid = None;
        self.selection = None;
        let id = self.next_layer_id;
        self.next_layer_id += 1;
        self.layers = vec![Layer::new(id, "Layer 1")];
        self.active = 0;
        self.history = History::new(self.settings.tool_defaults.undo_steps);
        self.saved_version = self.history.version();
        self.file_path = None;
        self.offset = Vec2::ZERO;
        self.zoom = 1.0;
    }

    /// Opens an image as a new document, its top-left corner at the origin.
    pub fn open(&mut self, source: Source) {
        let path = source.path.clone();
        let image = match source.load() {
            Ok(image) => image,
            Err(e) => {
                let name = path.file_name().unwrap_or(path.as_os_str());
                self.notify(format!("Couldn't open {}: {e}", name.to_string_lossy()));
                return;
            }
        };
        self.reset_document();
        let layer = &mut self.layers[0];
        if let Some(name) = path.file_name() {
            layer.name = name.to_string_lossy().into_owned();
        }
        let mode = PaintMode::Paint {
            color: [0; 4],
            opacity: 1.0,
        };
        PaintOp::new(layer.id, mode).blit(layer, &image, 0, 0);
        self.center_on = Some(IRect {
            x0: 0,
            y0: 0,
            x1: image.width as i32,
            y1: image.height as i32,
        });
        // Only remember formats we can write back to.
        self.file_path = file::Format::from_path(&path).map(|_| path);
    }

    /// Adds an image file to the current document, on a layer of its own
    /// named after the file. It floats until placed, so it can be positioned.
    fn open_as_layer(&mut self, source: Source) {
        let name = source
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned());
        match source.load() {
            Ok(image) => {
                self.float_at_center = true;
                self.float_image(image, false, true, name, None);
            }
            Err(e) => {
                let name = name.unwrap_or_else(|| "the file".to_owned());
                self.notify(format!("Couldn't open {name}: {e}"));
            }
        }
    }

    fn open_dialog(&mut self) {
        self.show_dialog(DialogPurpose::Open, platform::pick_image);
    }

    fn show_dialog(
        &mut self,
        purpose: DialogPurpose,
        ask: impl FnOnce(std::sync::mpsc::Sender<Option<Source>>),
    ) {
        if self.dialog.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        ask(tx);
        self.dialog = Some(FileDialog {
            purpose,
            result: rx,
        });
    }

    /// Acts on a file dialog's answer once it arrives.
    fn poll_dialog(&mut self, ctx: &egui::Context) {
        let Some(dialog) = &self.dialog else {
            return;
        };
        let answer = match dialog.result.try_recv() {
            Ok(answer) => answer,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => None,
        };
        let purpose = dialog.purpose;
        self.dialog = None;
        match (purpose, answer) {
            (DialogPurpose::Open, Some(source)) => self.request(PendingAction::Open(source)),
            (DialogPurpose::OpenLayer, Some(source)) => self.open_as_layer(source),
            (DialogPurpose::SaveAs, Some(source)) => {
                self.save_to(file::with_image_extension(source.path))
            }
            (_, None) => self.after_save = None,
        }
    }

    /// The area covered by the visible layers' drawing.
    fn drawn_bounds(&self) -> Option<IRect> {
        let visible = |id: LayerId| self.layers.iter().any(|l| l.id == id && l.visible);
        let floating = self.floating.as_ref().map(|f| f.rect());
        self.content_bounds
            .iter()
            .filter(|((id, _), _)| visible(*id))
            .map(|(_, b)| *b)
            .chain(floating)
            .reduce(|a, b| a.union(&b))
    }

    /// Zooms and scrolls so everything drawn is in view, at most at 100%.
    fn fit_to_window(&mut self) {
        match self.drawn_bounds() {
            Some(bounds) => self.center_on = Some(bounds),
            None => self.reset_view(),
        }
    }

    /// The canvas area not covered by the side panels (falls back to the
    /// whole canvas if they leave too little room).
    fn free_view(&self, rect: Rect) -> Rect {
        let mut free = rect;
        for panel in self.panel_rects.iter().flatten() {
            if !panel.intersects(rect) {
                continue;
            }
            // Panels hug the left or right edge; trim that side.
            if panel.center().x < rect.center().x {
                free.min.x = free.min.x.max(panel.max.x + 8.0);
            } else {
                free.max.x = free.max.x.min(panel.min.x - 8.0);
            }
        }
        if free.width() < rect.width() * 0.3 {
            rect
        } else {
            free
        }
    }

    fn reset_view(&mut self) {
        self.offset = Vec2::ZERO;
        self.zoom = 1.0;
    }

    /// The visible layers flattened, cropped to what's drawn.
    fn export_image(&self) -> Option<Image> {
        let visible = |id: LayerId| self.layers.iter().any(|l| l.id == id && l.visible);
        let drawn = self
            .content_bounds
            .iter()
            .filter(|((id, _), _)| visible(*id))
            .map(|(_, b)| *b)
            .reduce(|a, b| a.union(&b));
        // With only a filled background there's no edge; save the view.
        let area = drawn.or_else(|| {
            let filled = self.layers.iter().any(|l| l.visible && l.default[3] > 0);
            filled.then(|| self.visible_canvas_rect(self.canvas_rect))
        })?;
        Some(canvas::copy_region_merged(&self.layers, area))
    }

    /// Saves to the current file, or asks where with `save_as` or for a new image.
    fn save(&mut self, save_as: bool) {
        match (&self.file_path, save_as) {
            (Some(path), false) => self.save_to(path.clone()),
            _ => {
                let name = self
                    .file_path
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map_or("untitled.png".into(), |n| n.to_string_lossy().into_owned());
                if platform::WEB {
                    // A browser has no "save as" dialog: ask for the name here.
                    self.save_name = Some(name);
                } else {
                    self.show_dialog(DialogPurpose::SaveAs, |tx| {
                        platform::pick_save_path(name, tx)
                    });
                }
            }
        }
    }

    fn save_to(&mut self, path: PathBuf) {
        self.commit_text();
        self.place_floating();
        let Some(image) = self.export_image() else {
            self.after_save = None;
            self.notify("Nothing to save yet: the canvas is empty.");
            return;
        };
        let name = path.file_name().map_or(path.display().to_string(), |n| {
            n.to_string_lossy().into_owned()
        });
        match file::save(&path, &image) {
            Ok(()) => {
                self.notify(format!("Saved {name} ({} × {})", image.width, image.height));
                self.file_path = Some(path);
                self.saved_version = self.history.version();
                if let Some(action) = self.after_save.take() {
                    self.run(action);
                }
            }
            Err(e) => {
                self.after_save = None;
                self.notify(format!("Couldn't save {name}: {e}"));
            }
        }
    }

    /// Asks for the file name of a download, in place of a "save as" dialog.
    fn save_name_window(&mut self, ctx: &egui::Context) {
        let Some(name) = &mut self.save_name else {
            return;
        };
        let mut choice = None;
        egui::Window::new("Save as")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label("File name (.png, .jpg or .bmp):");
                let field = ui.add(egui::TextEdit::singleline(name).desired_width(260.0));
                if !field.has_focus() && !field.lost_focus() {
                    field.request_focus();
                }
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Download").clicked() || enter {
                        choice = Some(true);
                    }
                    if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                        choice = Some(false);
                    }
                });
            });
        match choice {
            Some(true) => {
                let name = self.save_name.take().unwrap_or_default();
                let name = if name.trim().is_empty() {
                    "untitled.png".to_owned()
                } else {
                    name.trim().to_owned()
                };
                self.save_to(file::with_image_extension(name.into()));
            }
            Some(false) => {
                self.save_name = None;
                self.after_save = None;
            }
            None => {}
        }
    }

    fn confirm_window(&mut self, ctx: &egui::Context) {
        let Some(action) = self.pending.clone() else {
            return;
        };
        let mut choice = None;
        egui::Window::new("Unsaved changes")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label("The image has unsaved changes. Save them first?");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Save").clicked() {
                        choice = Some("save");
                    }
                    if ui.button("Don't save").clicked() {
                        choice = Some("discard");
                    }
                    if ui.button("Cancel").clicked() {
                        choice = Some("cancel");
                    }
                });
            });
        match choice {
            Some("save") => {
                // Runs the action once saving finishes (possibly after a dialog).
                self.pending = None;
                self.after_save = Some(action);
                self.save(false);
            }
            Some("discard") => {
                self.pending = None;
                self.run(action);
            }
            Some(_) => self.pending = None,
            None => {}
        }
    }

    fn message_popup(&mut self, ctx: &egui::Context) {
        let Some((text, at)) = &self.message else {
            return;
        };
        const SHOW_FOR: Duration = Duration::from_secs(4);
        if at.elapsed() > SHOW_FOR {
            self.message = None;
            return;
        }
        ctx.request_repaint_after(SHOW_FOR - at.elapsed());
        egui::Window::new("message")
            .title_bar(false)
            .resizable(false)
            .anchor(Align2::CENTER_BOTTOM, [0.0, -16.0])
            .show(ctx, |ui| ui.label(text.as_str()));
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let name = self
            .file_path
            .as_ref()
            .and_then(|p| p.file_name())
            .map_or("Untitled".into(), |n| n.to_string_lossy().into_owned());
        let title = format!("{}{name} – Paint", if self.unsaved() { "*" } else { "" });
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        // Flat buttons that only light up on hover, like a title bar's menus.
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        widgets.inactive.bg_stroke = Stroke::NONE;
        widgets.hovered.bg_stroke = Stroke::NONE;
        // Text buttons as tall as the tool icons, so everything lines up.
        ui.spacing_mut().interact_size.y = 28.0;
        if self.compact {
            // Tighter, so a phone-width screen needs one row less.
            ui.spacing_mut().item_spacing.x = 4.0;
        }
        // Wraps onto a second row when the window is too narrow.
        ui.horizontal_wrapped(|ui| {
            self.file_menu(ui);
            self.edit_menu(ui);
            self.view_menu(ui);
            ui.separator();

            if ui
                .add_enabled(self.can_undo(), egui::Button::new("Undo"))
                .on_hover_text(self.settings.with_shortcut("Undo", Command::Undo))
                .clicked()
            {
                self.undo();
            }
            if ui
                .add_enabled(self.can_redo(), egui::Button::new("Redo"))
                .on_hover_text(self.settings.with_shortcut("Redo", Command::Redo))
                .clicked()
            {
                self.redo();
            }
            ui.separator();

            if ui
                .button("Fit")
                .on_hover_text(self.settings.with_shortcut(
                    "Fit everything drawn into the window (up to 100%)",
                    Command::FitToWindow,
                ))
                .clicked()
            {
                self.fit_to_window();
            }
            // Fixed width so the tools don't shift as the zoom changes.
            ui.add_sized(
                [44.0, 28.0],
                egui::Label::new(format!("{:.0}%", self.zoom * 100.0)),
            );
            if self.touch_screen || self.touch || self.snap_lock {
                // Stands in for holding the snap key, which a touch screen lacks.
                ui.toggle_value(&mut self.snap_lock, "Snap").on_hover_text(
                    "Keep snapping on: squares and circles, angle steps, proportions",
                );
            }
            ui.separator();
            for (tool, name, key, icon) in Tool::ALL {
                // The grid and shape buttons show the chosen kind.
                let icon = match tool {
                    Tool::Grid => grid_icon(self.grid_kind),
                    Tool::Shape => shape_icon(self.shape_kind),
                    _ => icon,
                };
                let title = self.settings.with_shortcut(name, key);
                let button = icon_button(ui, icon, self.tool == tool);
                // Tools with kinds show a menu on hover instead of a tooltip.
                let has_menu = matches!(tool, Tool::Grid | Tool::Shape);
                let button = if has_menu {
                    button
                } else {
                    button.on_hover_text(&title)
                };
                if button.clicked() {
                    self.tool = tool;
                }
                if tool == Tool::Grid
                    && let Some(kind) = hover_menu(
                        ui,
                        self.touch,
                        &button,
                        &title,
                        &GridKind::ALL,
                        self.grid_kind,
                        |kind| (grid_icon(kind), kind.label()),
                    )
                {
                    if self.grid_kind != kind {
                        self.grid = None;
                    }
                    self.grid_kind = kind;
                    self.tool = Tool::Grid;
                }
                if tool == Tool::Shape
                    && let Some(kind) = hover_menu(
                        ui,
                        self.touch,
                        &button,
                        &title,
                        &ShapeKind::ALL,
                        self.shape_kind,
                        |kind| (shape_icon(kind), kind.label()),
                    )
                {
                    self.shape_kind = kind;
                    self.tool = Tool::Shape;
                }
            }
            ui.separator();

            self.color_pair(ui);
            // The palette's colors can be changed; "clear" after them can't.
            let slots = (0..self.settings.palette.len()).map(Some).chain([None]);
            for slot in slots {
                let c = match slot {
                    Some(i) => {
                        let [r, g, b] = self.settings.palette[i];
                        Color32::from_rgb(r, g, b)
                    }
                    None => Color32::TRANSPARENT,
                };
                let (rect, resp) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
                swatch(ui.painter(), rect, c);
                let marked = if c == self.primary {
                    Some(ui.visuals().selection.bg_fill)
                } else if c == self.secondary {
                    Some(Color32::from_gray(200))
                } else {
                    None
                };
                if let Some(mark) = marked {
                    ui.painter().rect_stroke(
                        rect,
                        3.0,
                        Stroke::new(2.0, mark),
                        egui::StrokeKind::Inside,
                    );
                }
                if resp.clicked() {
                    self.primary = c;
                }
                // A long press is the touch screen's right click.
                if resp.secondary_clicked() || resp.long_touched() {
                    self.secondary = c;
                }
                match slot {
                    Some(i) => self.palette_editor(&resp, i),
                    None => {
                        resp.on_hover_text(
                            "Clear: fill, brush, shapes and text erase instead of painting",
                        );
                    }
                }
            }
            ui.separator();
            if coffee_button(ui).clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(SUPPORT_URL));
            }
            if self.compact && self.has_tool_options() {
                // Continues on the last row if size and opacity fit there
                // (a phone held sideways), otherwise on a row of its own.
                if ui.available_size_before_wrap().x >= 330.0 {
                    ui.separator();
                } else {
                    ui.end_row();
                }
                self.options_bar(ui);
            }
        });
    }

    fn file_menu(&mut self, ui: &mut egui::Ui) {
        let shortcut = |a: Command| {
            self.settings
                .binding(a)
                .map_or(String::new(), |s| s.label())
        };
        let [new, open, save, save_as] =
            [Command::New, Command::Open, Command::Save, Command::SaveAs].map(shortcut);
        ui.menu_button("File", |ui| {
            if menu_item(ui, true, "New", &new) {
                self.request(PendingAction::New);
            }
            if menu_item(ui, true, "Open…", &open) {
                self.open_dialog();
            }
            if menu_item(ui, true, "Open as new layer…", "") {
                self.show_dialog(DialogPurpose::OpenLayer, platform::pick_image);
            }
            if menu_item(ui, true, "Save", &save) {
                self.save(false);
            }
            if menu_item(ui, true, "Save As…", &save_as) {
                self.save(true);
            }
            ui.separator();
            if menu_item(ui, true, "Settings…", "") {
                self.settings_open = true;
            }
            if menu_item(ui, true, "Help & About…", "") {
                self.help_open = true;
            }
        });
    }

    /// The picker that changes palette color `i`, opened by double-clicking
    /// its swatch.
    fn palette_editor(&mut self, swatch: &egui::Response, i: usize) {
        let open = swatch
            .double_clicked()
            .then_some(egui::SetOpenCommand::Bool(true));
        let popup = egui::Popup::from_response(swatch)
            .open_memory(open)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        if !popup.is_open() {
            swatch
                .clone()
                .on_hover_text("Double-click to change this color");
        }
        popup.show(|ui| {
            let [r, g, b] = self.settings.palette[i];
            let old = Color32::from_rgb(r, g, b);
            let mut color = old;
            color_picker::show(ui, &mut color, &mut self.settings.color_mode);
            let default = settings::DEFAULT_PALETTE[i];
            ui.horizontal(|ui| {
                let changed = self.settings.palette[i] != default;
                if ui
                    .add_enabled(changed, egui::Button::new("Reset this color"))
                    .clicked()
                {
                    color = Color32::from_rgb(default[0], default[1], default[2]);
                }
            });
            if color != old {
                self.settings.palette[i] = [color.r(), color.g(), color.b()];
                // Colors picked from this swatch follow it.
                for picked in [&mut self.primary, &mut self.secondary] {
                    if *picked == old {
                        *picked = color;
                    }
                }
            }
        });
    }

    /// Clipboard and selection actions.
    fn edit_menu(&mut self, ui: &mut egui::Ui) {
        let can_copy = self.active_selection().is_some() || self.floating.is_some();
        let shortcut = |a: Command| {
            self.settings
                .binding(a)
                .map_or(String::new(), |s| s.label())
        };
        let [undo, redo, select_all, copy_merged] = [
            Command::Undo,
            Command::Redo,
            Command::SelectAll,
            Command::CopyMerged,
        ]
        .map(shortcut);
        let (can_undo, can_redo) = (self.can_undo(), self.can_redo());
        ui.menu_button("Edit", |ui| {
            if menu_item(ui, can_undo, "Undo", &undo) {
                self.undo();
            }
            if menu_item(ui, can_redo, "Redo", &redo) {
                self.redo();
            }
            ui.separator();
            if menu_item(
                ui,
                can_copy,
                "Cut",
                &Shortcut::command(egui::Key::X).label(),
            ) {
                self.copy(ui.ctx(), false);
                if !self.discard_floating() {
                    self.delete_selection();
                }
            }
            if menu_item(
                ui,
                can_copy,
                "Copy",
                &Shortcut::command(egui::Key::C).label(),
            ) {
                self.copy(ui.ctx(), false);
            }
            if menu_item(ui, can_copy, "Copy merged", &copy_merged) {
                self.copy(ui.ctx(), true);
            }
            if menu_item(ui, true, "Paste", &Shortcut::command(egui::Key::V).label()) {
                self.float_at_center = true;
                if platform::WEB {
                    // Answers later, through `platform::take_pastes`.
                    platform::read_clipboard();
                } else {
                    self.paste_from_clipboard();
                    // Nothing to paste: don't leave it pending for later.
                    self.float_at_center = false;
                }
            }
            if menu_item(ui, true, "Paste to new layer", "") {
                self.paste_new_layer = true;
                self.float_at_center = true;
                if platform::WEB {
                    platform::read_clipboard();
                } else {
                    self.paste_from_clipboard();
                    // Nothing to paste: don't leave it pending for later.
                    self.paste_new_layer = false;
                    self.float_at_center = false;
                }
            }
            if menu_item(ui, can_copy, "Delete", "Del") && !self.discard_floating() {
                self.delete_selection();
            }
            ui.separator();
            if menu_item(ui, true, "Select all", &select_all) {
                self.select_all();
            }
        });
    }

    /// Zoom and panning.
    fn view_menu(&mut self, ui: &mut egui::Ui) {
        let shortcut = |a: Command| {
            self.settings
                .binding(a)
                .map_or(String::new(), |s| s.label())
        };
        let [fit, reset] = [Command::FitToWindow, Command::ResetView].map(shortcut);
        ui.menu_button("View", |ui| {
            if menu_item(ui, true, "Fit to window", &fit) {
                self.fit_to_window();
            }
            if menu_item(ui, true, "Reset view (100%)", &reset) {
                self.reset_view();
            }
        });
    }

    /// The side panel with the current tool's options. It only shows what
    /// the tool uses, hides when there's nothing to show, and animates its
    /// height (and fades) when that changes.
    /// Whether the current tool has anything to show in its options.
    fn has_tool_options(&self) -> bool {
        self.tool != Tool::Select || self.floating.is_some()
    }

    /// What the grid tool expects next.
    fn grid_hint(&self) -> &'static str {
        match (&self.grid, self.touch) {
            (None, false) => "Click to start the first cell",
            (Some(GridState::Cell { .. }), false) => "Click to set the cell size",
            (Some(GridState::Grid { .. }), false) => "Click to set the grid size",
            (None, true) => "Drag to size one cell",
            (Some(GridState::Cell { .. }), true) => "Tap to set the cell size",
            (Some(GridState::Grid { .. }), true) => "Drag to size the grid",
        }
    }

    /// A reminder of how the current tool works, shown over the canvas on
    /// small screens (where the side panel that normally has it is gone).
    fn tool_hint(&self) -> Option<&'static str> {
        match self.tool {
            Tool::Grid => Some(self.grid_hint()),
            Tool::Shape if self.shape_kind == ShapeKind::Polyline => {
                Some("Tap to add points; double-tap to finish")
            }
            _ => None,
        }
    }

    /// The current tool's options as compact controls that flow along the
    /// toolbar's rows, for small screens. The same controls as
    /// [`Self::brush_panel`].
    fn options_bar(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().slider_width = 56.0;
        ui.spacing_mut().item_spacing.x = 4.0;
        if self.tool != Tool::Select {
            let uses_size = self.tool != Tool::Fill;
            let brush = match self.tool {
                Tool::Eraser => &mut self.eraser_brush,
                Tool::Text => &mut self.text_brush,
                _ => &mut self.paint_brush,
            };
            if uses_size {
                ui.label("Size");
                ui.add(
                    egui::Slider::new(&mut brush.size, MIN_SIZE..=MAX_SIZE)
                        .logarithmic(true)
                        .max_decimals(0),
                );
            }
            ui.label("Opacity");
            let mut pct = brush.opacity * 100.0;
            ui.add(
                egui::Slider::new(&mut pct, 1.0..=100.0)
                    .max_decimals(0)
                    .suffix("%"),
            );
            brush.opacity = pct / 100.0;
            if self.tool == Tool::Shape && self.shape_kind == ShapeKind::NGon {
                ui.label("Sides");
                ui.add(egui::Slider::new(&mut self.ngon_sides, 3..=20));
            }
        }
        match self.tool {
            Tool::Fill => {
                ui.label("Tolerance");
                ui.add(egui::DragValue::new(&mut self.fill_tolerance).range(0..=255));
            }
            Tool::Shape if self.shape_kind.can_fill() => {
                ui.checkbox(&mut self.fill_shapes, "Filled");
            }
            Tool::Text => {
                egui::ComboBox::from_id_salt("font")
                    .width(64.0)
                    .selected_text(self.text_face.label())
                    .show_ui(ui, |ui| {
                        for f in FontFace::ALL {
                            ui.selectable_value(&mut self.text_face, f, f.label());
                        }
                    });
            }
            // Hints are shown over the canvas instead: see `tool_hint`.
            _ => {}
        }
        if let Some(f) = &self.floating {
            if f.keyable {
                ui.checkbox(
                    &mut self.settings.paste_secondary_transparent,
                    "Color 2 → clear",
                );
            }
            if ui.button("Place").clicked() {
                self.place_floating();
            }
            if ui.button("Cancel").clicked() {
                self.cancel_floating();
            }
        }
    }

    fn brush_window(&mut self, ctx: &egui::Context) {
        if self.compact {
            // Shown in the top bar instead: see `options_bar`.
            self.panel_rects[0] = None;
            return;
        }
        let has_content = self.has_tool_options();
        let height_id = egui::Id::unique("brush_panel_height");
        let measured: Option<f32> = ctx.data(|d| d.get_temp(height_id));
        let target = if has_content {
            measured.unwrap_or(0.0)
        } else {
            0.0
        };
        let shown = ctx.animate_value_with_time(height_id.with("animated"), target, 0.18);
        let mut open = has_content;
        let shown_panel = egui::Window::new("Brush")
            .title_bar(false)
            .resizable(false)
            .open(&mut open)
            .anchor(Align2::LEFT_CENTER, [10.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(PANEL_WIDTH);
                // Lay the contents out at full height but only show (and
                // take up) the animated height.
                let (rect, _) =
                    ui.allocate_exact_size(Vec2::new(PANEL_WIDTH, shown), Sense::hover());
                let mut content = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(Rect::from_min_size(
                            rect.min,
                            Vec2::new(PANEL_WIDTH, f32::INFINITY),
                        ))
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                content.set_clip_rect(rect.intersect(ui.clip_rect()));
                if has_content {
                    self.brush_panel(&mut content);
                    let height = content.min_rect().height();
                    ctx.data_mut(|d| d.insert_temp(height_id, height));
                }
            });
        self.panel_rects[0] = shown_panel.map(|r| r.response.rect);
    }

    fn brush_panel(&mut self, ui: &mut egui::Ui) {
        // Separators go between sections, not before the first one.
        let mut sections = 0;
        let mut section = |ui: &mut egui::Ui| {
            if sections > 0 {
                ui.separator();
            }
            sections += 1;
        };
        if self.tool != Tool::Select {
            section(ui);
            // The slider's built-in value box would pull it to the left, so
            // the value gets its own box below the slider.
            let uses_size = self.tool != Tool::Fill;
            let brush = match self.tool {
                Tool::Eraser => &mut self.eraser_brush,
                Tool::Text => &mut self.text_brush,
                _ => &mut self.paint_brush,
            };
            ui.vertical_centered(|ui| {
                if uses_size {
                    ui.label("Size");
                    centered_slider(
                        ui,
                        egui::Slider::new(&mut brush.size, MIN_SIZE..=MAX_SIZE)
                            .vertical()
                            .logarithmic(true)
                            .show_value(false),
                    );
                    ui.add(
                        egui::DragValue::new(&mut brush.size)
                            .range(MIN_SIZE..=MAX_SIZE)
                            .max_decimals(0),
                    );
                    ui.add_space(8.0);
                }
                ui.label("Opacity");
                let mut pct = brush.opacity * 100.0;
                centered_slider(
                    ui,
                    egui::Slider::new(&mut pct, 1.0..=100.0)
                        .vertical()
                        .show_value(false),
                );
                ui.add(
                    egui::DragValue::new(&mut pct)
                        .range(1.0..=100.0)
                        .max_decimals(0)
                        .suffix("%"),
                );
                brush.opacity = pct / 100.0;
                if self.tool == Tool::Shape && self.shape_kind == ShapeKind::NGon {
                    ui.add_space(8.0);
                    ui.label("Sides");
                    centered_slider(
                        ui,
                        egui::Slider::new(&mut self.ngon_sides, 3..=20)
                            .vertical()
                            .show_value(false),
                    );
                    ui.add(egui::DragValue::new(&mut self.ngon_sides).range(3..=20));
                }
            });
        }
        match self.tool {
            Tool::Fill => {
                section(ui);
                ui.label("Tolerance");
                ui.add(egui::DragValue::new(&mut self.fill_tolerance).range(0..=255));
            }
            Tool::Shape if self.shape_kind.can_fill() => {
                section(ui);
                ui.checkbox(&mut self.fill_shapes, "Filled");
            }
            Tool::Shape if self.shape_kind == ShapeKind::Polyline => {
                section(ui);
                ui.small(
                    "Click to add points. Double-click or Enter to finish; \
                     click the first point to close.",
                );
            }
            Tool::Text => {
                section(ui);
                ui.label("Font");
                egui::ComboBox::from_id_salt("font")
                    .width(52.0)
                    .selected_text(self.text_face.label())
                    .show_ui(ui, |ui| {
                        for f in FontFace::ALL {
                            ui.selectable_value(&mut self.text_face, f, f.label());
                        }
                    });
            }
            Tool::Grid => {
                section(ui);
                ui.small(self.grid_hint());
            }
            _ => {}
        }
        if let Some(f) = &self.floating {
            section(ui);
            // Only pasted images can key out color 2.
            if f.keyable {
                ui.checkbox(
                    &mut self.settings.paste_secondary_transparent,
                    "Color 2 → clear",
                )
                .on_hover_text("Treat pixels of color 2 in the pasted image as transparent");
            }
            ui.vertical_centered_justified(|ui| {
                if ui.button("Place").on_hover_text("Enter").clicked() {
                    self.place_floating();
                }
                if ui.button("Cancel").on_hover_text("Esc").clicked() {
                    self.cancel_floating();
                }
            });
        }
    }

    fn layers_window(&mut self, ctx: &egui::Context) {
        // Collapsing animates the height; animate the width alongside it,
        // between the collapsed (title only) and expanded widths.
        let id = egui::Id::unique("layers_window");
        // On a phone-sized screen the panel would cover the canvas: it starts
        // collapsed there.
        let default_open = !is_small_screen(ctx);
        let openness = egui::collapsing_header::CollapsingState::load(ctx, id.with("collapsing"))
            .map_or(if default_open { 1.0 } else { 0.0 }, |state| {
                state.openness(ctx)
            });
        let (collapsed, expanded) = self.layers_widths;
        // Until the window has been collapsed once, estimate that width from
        // its title bar: collapse button, gap, title and margins.
        let collapsed = collapsed.unwrap_or_else(|| collapsed_window_width(ctx, "Layers"));
        // The window stays over the canvas, keeping its margin from the
        // toolbar and the bottom; the layer list scrolls to make it fit.
        let margin = 8.0;
        let area = Rect::from_min_max(
            Pos2::new(ctx.content_rect().left(), self.toolbar_bottom),
            ctx.content_rect().max,
        );
        let mut window = egui::Window::new("Layers")
            .id(id)
            .default_open(default_open)
            .constrain_to(area);
        let mut animating = false;
        if openness > 0.0
            && openness < 1.0
            && let Some(expanded) = expanded
        {
            let width = egui::lerp(collapsed..=expanded, openness);
            window = window.min_width(width).max_width(width);
            animating = true;
        }
        let layers = window
            .resizable(false)
            .collapsible(true)
            .anchor(Align2::RIGHT_TOP, [-10.0, margin])
            .show(ctx, |ui| {
                let Some(full_width) = animating.then_some(self.layers_inner_width).flatten()
                else {
                    self.layers_contents(ui);
                    if openness == 1.0 {
                        self.layers_inner_width = Some(ui.min_rect().width());
                    }
                    return;
                };
                // Mid-animation the window is narrower than its contents: lay
                // them out at full width and show only what fits.
                let origin = ui.cursor().min;
                let visible =
                    Rect::from_min_size(origin, Vec2::new(ui.available_width(), f32::INFINITY));
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(Rect::from_min_size(
                            origin,
                            Vec2::new(full_width, f32::INFINITY),
                        ))
                        .layout(*ui.layout()),
                );
                child.set_clip_rect(ui.clip_rect().intersect(visible));
                self.layers_contents(&mut child);
                ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), child.min_rect().height()),
                    Sense::hover(),
                );
            });
        if let Some(r) = &layers {
            if openness == 1.0 {
                // Everything but the list, which is what has to fit around it.
                let rest = r.response.rect.height() - self.layers_list_height;
                self.layers_list_max_height = (area.height() - 2.0 * margin - rest).max(48.0);
            }
            match openness {
                0.0 => self.layers_widths.0 = Some(r.response.rect.width()),
                1.0 => self.layers_widths.1 = Some(r.response.rect.width()),
                _ => {}
            }
        }
        self.panel_rects[1] = layers.map(|r| r.response.rect);
    }

    fn layers_contents(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("+").on_hover_text("New layer").clicked() {
                self.add_layer();
            }
            if ui
                .add_enabled(self.layers.len() > 1, egui::Button::new("−"))
                .on_hover_text("Delete layer")
                .clicked()
            {
                self.history
                    .perform(Action::RemoveLayer { index: self.active }, &mut self.layers);
                self.clamp_active();
            }
            let top = self.layers.len() - 1;
            if ui
                .add_enabled(self.active < top, egui::Button::new("⬆"))
                .on_hover_text("Move up")
                .clicked()
            {
                self.move_layer(self.active + 1);
            }
            if ui
                .add_enabled(self.active > 0, egui::Button::new("⬇"))
                .on_hover_text("Move down")
                .clicked()
            {
                self.move_layer(self.active - 1);
            }
        });
        ui.separator();

        // Topmost layer first; scrolls when the window would leave the canvas.
        let list = egui::ScrollArea::vertical()
            .max_height(self.layers_list_max_height)
            .show(ui, |ui| {
                for i in (0..self.layers.len()).rev() {
                    ui.horizontal(|ui| {
                        let layer = &mut self.layers[i];
                        ui.checkbox(&mut layer.visible, "").on_hover_text("Visible");
                        let thumb = self.thumbs.get(&layer.id).map(|t| t.id());
                        let clicked_thumb = layer_thumbnail(ui, thumb, i == self.active).clicked();
                        let clicked_name = ui
                            .selectable_label(i == self.active, layer.name.as_str())
                            .clicked();
                        if clicked_thumb || clicked_name {
                            self.active = i;
                        }
                    });
                }
            });
        self.layers_list_height = list.inner_rect.height();
        ui.separator();

        let layer = &mut self.layers[self.active];
        ui.horizontal(|ui| {
            ui.label("Name");
            ui.add(egui::TextEdit::singleline(&mut layer.name).desired_width(120.0));
        });
        ui.horizontal(|ui| {
            ui.label("Opacity");
            ui.add(egui::Slider::new(&mut layer.opacity, 0.0..=1.0));
        });
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        let settings = &mut self.settings;
        egui::Window::new("Settings")
            .open(&mut self.settings_open)
            .collapsible(false)
            .resizable(false)
            .pivot(Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| settings.ui(ui));
        if !self.settings_open {
            self.settings.capturing = None;
        }
    }

    /// Help for the device in use, and what Paint is.
    fn help_window(&mut self, ctx: &egui::Context) {
        let device = help::Device {
            touch: self.touch_screen || self.touch,
            phone: self.touch_screen && self.compact,
        };
        // Fits a phone screen, in either orientation.
        let screen = ctx.content_rect().size();
        let width = (screen.x - 32.0).min(420.0);
        egui::Window::new("Help & About")
            .open(&mut self.help_open)
            .collapsible(false)
            .resizable(false)
            .pivot(Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                ui.set_width(width);
                egui::ScrollArea::vertical()
                    .max_height((screen.y - 120.0).max(120.0))
                    .show(ui, |ui| help::ui(ui, device, &self.settings, SUPPORT_URL));
            });
    }

    fn add_layer(&mut self) {
        let id = self.next_layer_id;
        self.next_layer_id += 1;
        let index = self.active + 1;
        let layer = Box::new(Layer::new(id, format!("Layer {id}")));
        self.history
            .perform(Action::InsertLayer { index, layer }, &mut self.layers);
        self.active = index;
    }

    fn move_layer(&mut self, to: usize) {
        self.history.perform(
            Action::MoveLayer {
                from: self.active,
                to,
            },
            &mut self.layers,
        );
        self.active = to;
    }

    // ----- Selection & clipboard -----

    /// Copies the selection (or the pending paste) to the clipboard. With
    /// `merged`, copies what's visible across all layers instead of just the
    /// active one.
    fn copy(&mut self, ctx: &egui::Context, merged: bool) {
        let (image, origin) = match (&self.floating, self.active_selection()) {
            (Some(f), _) => (f.image.clone(), [f.x(), f.y()]),
            (None, Some(sel)) if merged => (
                canvas::copy_region_merged(&self.layers, sel),
                [sel.x0, sel.y0],
            ),
            (None, Some(sel)) => (
                canvas::copy_region(&self.layers[self.active], sel),
                [sel.x0, sel.y0],
            ),
            (None, None) => return,
        };
        self.clipboard_origin = Some(origin);
        ctx.copy_image(ColorImage::from_rgba_unmultiplied(
            [image.width, image.height],
            image.pixels.as_flattened(),
        ));
        self.clipboard = Some(image);
    }

    fn delete_selection(&mut self) {
        let Some(sel) = self.active_selection() else {
            return;
        };
        let mut op = PaintOp::new(self.active_layer_id(), PaintMode::Erase { strength: 1.0 });
        op.apply(&mut self.layers[self.active], sel, |_, _| 1.0);
        self.commit(op);
    }

    fn paste_from_clipboard(&mut self) {
        let image = platform::clipboard_image().or_else(|| self.clipboard.clone());
        if let Some(image) = image {
            self.paste(image);
        }
    }

    /// Pastes onto the active layer, or onto a new one if that was asked for
    /// (see `paste_new_layer`).
    fn paste(&mut self, image: Image) {
        let new_layer = std::mem::take(&mut self.paste_new_layer);
        // What was copied or cut here goes back where it came from; an image
        // from elsewhere (e.g. a screenshot) has no such place.
        let ours = self
            .clipboard
            .as_ref()
            .is_some_and(|copied| same_image(copied, &image));
        let at = self.clipboard_origin.filter(|_| ours);
        self.float_image(image, true, new_layer, None, at);
    }

    /// Shows `image` as a floating piece centered under the pointer (or the
    /// view). `pasted` images can have color 2 keyed out. With `new_layer`
    /// the piece goes onto a new layer (called `name`, if given) above the
    /// active one.
    fn float_image(
        &mut self,
        image: Image,
        pasted: bool,
        new_layer: bool,
        name: Option<String>,
        at: Option<[i32; 2]>,
    ) {
        if image.width == 0 || image.height == 0 {
            return;
        }
        self.place_floating();
        if new_layer {
            self.add_layer();
            if let Some(name) = name {
                self.layers[self.active].name = name;
            }
        }
        let rect = self.canvas_rect;
        // Started from a menu, the pointer is on that menu: use the middle
        // of the view instead.
        let hover = self
            .canvas_hover
            .filter(|_| !std::mem::take(&mut self.float_at_center));
        let center = self.to_canvas(rect, hover.unwrap_or(self.free_view(rect).center()));
        let centered = [
            (center[0] - image.width as f32 / 2.0).round() as i32,
            (center[1] - image.height as f32 / 2.0).round() as i32,
        ];
        // The original position, unless that's scrolled out of view: a paste
        // nobody can see would look like nothing happened.
        let view = self.visible_canvas_rect(rect);
        let in_view = |[x, y]: [i32; 2]| {
            x < view.x1
                && y < view.y1
                && x + image.width as i32 > view.x0
                && y + image.height as i32 > view.y0
        };
        let [x, y] = at.filter(|&p| in_view(p)).unwrap_or(centered);
        self.floating = Some(if pasted {
            Floating::pasted(image, x, y, self.paste_transparent_color())
        } else {
            Floating::opened(image, x, y)
        });
        self.selection = None;
    }

    /// Commits the floating piece onto the active layer. For a lifted
    /// selection, lifting and placing become one undo step.
    fn place_floating(&mut self) {
        let Some(f) = self.floating.take() else {
            return;
        };
        let layer_id = self.active_layer_id();
        let mode = PaintMode::Paint {
            color: [0; 4],
            opacity: 1.0,
        };
        let mut op = PaintOp::new(layer_id, mode);
        op.blit(&mut self.layers[self.active], &f.image, f.x(), f.y());
        let mut tiles = op.finish().unwrap_or_default();
        let placed = f.rect();
        match f.lifted {
            Some((lifted_from, lifted)) if lifted_from == layer_id => {
                // The tiles' state from before the lift wins over the
                // in-between state the blit recorded.
                let keys: std::collections::HashSet<TileKey> =
                    lifted.iter().map(|(k, _)| *k).collect();
                tiles.retain(|(k, _)| !keys.contains(k));
                tiles.extend(lifted);
                self.push_tiles(layer_id, tiles);
            }
            Some((lifted_from, lifted)) => {
                self.push_tiles(lifted_from, lifted);
                self.push_tiles(layer_id, tiles);
            }
            None => self.push_tiles(layer_id, tiles),
        }
        self.selection = Some(placed);
    }

    fn push_tiles(&mut self, layer_id: LayerId, tiles: Vec<(TileKey, Option<Vec<canvas::Rgba>>)>) {
        if !tiles.is_empty() {
            self.history.push(Action::Tiles {
                layer_id,
                tiles,
                default: None,
            });
        }
    }

    /// Drops the floating piece, putting a lifted selection back where it was.
    fn cancel_floating(&mut self) -> bool {
        let Some(f) = self.floating.take() else {
            return false;
        };
        if let Some((layer_id, lifted)) = f.lifted
            && let Some(layer) = self.layers.iter_mut().find(|l| l.id == layer_id)
        {
            for (key, tile) in lifted {
                layer.swap_tile(key, tile);
            }
        }
        true
    }

    /// Drops the floating piece for good (Delete / Cut): a lifted selection
    /// stays removed from its layer, as an undoable edit.
    fn discard_floating(&mut self) -> bool {
        let Some(f) = self.floating.take() else {
            return false;
        };
        if let Some((layer_id, lifted)) = f.lifted {
            self.push_tiles(layer_id, lifted);
        }
        true
    }

    /// Cuts the active selection out of its layer into a floating piece, so
    /// it can be moved and transformed.
    fn lift_selection(&mut self) -> bool {
        let Some(sel) = self.active_selection() else {
            return false;
        };
        let layer = &mut self.layers[self.active];
        let image = canvas::copy_region(layer, sel);
        let mut op = PaintOp::new(layer.id, PaintMode::Erase { strength: 1.0 });
        op.apply(layer, sel, |_, _| 1.0);
        let undo = op.finish().unwrap_or_default();
        self.floating = Some(Floating::lifted(image, sel.x0, sel.y0, layer.id, undo));
        self.selection = None;
        true
    }

    /// The box the transform handles sit on: the floating piece, or the
    /// selection while the Select tool is active.
    fn transform_frame(&self) -> Option<Frame> {
        match (&self.floating, self.active_selection()) {
            (Some(f), _) => Some(f.frame()),
            (None, Some(sel)) if sel.width() > 0 && sel.height() > 0 => Some(Frame::of_rect(sel)),
            _ => None,
        }
    }

    /// The frame's handles in canvas coordinates. On a piece that's small on
    /// screen the centered pivot is left out: it would be in the way of
    /// dragging the piece itself.
    fn shown_handles(&self, frame: &Frame) -> Vec<(Handle, [f32; 2])> {
        let corners = frame.corners();
        let side = |a: usize, b: usize| {
            (corners[a][0] - corners[b][0]).hypot(corners[a][1] - corners[b][1]) * self.scale()
        };
        let small = side(0, 1).min(side(1, 2)) < 48.0;
        let hide_pivot = small && frame.pivot == [0.0, 0.0];
        frame
            .handles(self.scale())
            .into_iter()
            .filter(|(h, _)| !(hide_pivot && *h == Handle::Pivot))
            .collect()
    }

    fn info_at(&self, canvas: Rect, pointer: Pos2) -> InfoAt {
        if self.touch {
            InfoAt::Top(canvas)
        } else {
            InfoAt::Pointer(pointer)
        }
    }

    /// The transform handle under screen point `pos`, if any.
    fn handle_at(&self, rect: Rect, pos: Pos2) -> Option<Handle> {
        let frame = self.transform_frame()?;
        self.shown_handles(&frame)
            .into_iter()
            .map(|(h, at)| (h, self.to_screen(rect, at).distance(pos)))
            // Fingers are less precise than a mouse pointer.
            .filter(|&(_, d)| d <= if self.touch { 18.0 } else { 8.0 })
            // A pivot parked on another handle (e.g. a corner) wins, so it
            // can always be picked up again.
            .min_by_key(|&(h, d)| (h != Handle::Pivot, (d * 16.0) as i32))
            .map(|(h, _)| h)
    }

    /// Applies `m` (in screen orientation) on top of the current transform,
    /// lifting the selection first if nothing floats yet.
    /// The pivot stays in place.
    fn transform_by(&mut self, m: canvas::Matrix) {
        if self.floating.is_none() && !self.lift_selection() {
            return;
        }
        if let Some(f) = &mut self.floating {
            f.begin_change();
            let fixed = f.frame().pivot_point();
            f.set_matrix(canvas::mat_mul(m, f.matrix));
            let v = canvas::mat_apply(f.matrix, f.pivot);
            f.center = [fixed[0] - v[0], fixed[1] - v[1]];
            f.end_change();
        }
    }

    /// Fine-tunes the floating piece, picking up the selection first if
    /// nothing floats yet.
    fn nudge(&mut self, nudge: Nudge) {
        if self.floating.is_none() && !self.lift_selection() {
            return;
        }
        if let Some(f) = &mut self.floating {
            match nudge {
                Nudge::Move(dx, dy) => f.nudge(dx, dy),
                Nudge::Turn(degrees) => f.nudge_rotation(degrees),
            }
        }
    }

    /// Mirror and quarter-turn buttons under the floating piece or selection.
    fn transform_bar(&mut self, ctx: &egui::Context) {
        let Some(frame) = self.transform_frame() else {
            return;
        };
        if matches!(
            self.gesture,
            Some(Gesture::Transform { .. } | Gesture::MoveFloating { .. } | Gesture::Select { .. })
        ) {
            return;
        }
        let rect = self.canvas_rect;
        let corners = frame.corners().map(|c| self.to_screen(rect, c));
        let bottom = corners.iter().map(|c| c.y).fold(f32::MIN, f32::max);
        let cx = corners.iter().map(|c| c.x).sum::<f32>() / 4.0;
        let quarter = std::f32::consts::FRAC_PI_2;
        let actions: [(Icon, &str, canvas::Matrix); 4] = [
            (
                Icon::FlipHorizontal,
                "Mirror left ↔ right",
                [-1.0, 0.0, 0.0, 1.0],
            ),
            (
                Icon::FlipVertical,
                "Mirror top ↕ bottom",
                [1.0, 0.0, 0.0, -1.0],
            ),
            (
                Icon::RotateLeft,
                "Rotate 90° left",
                canvas::rotation(-quarter),
            ),
            (
                Icon::RotateRight,
                "Rotate 90° right",
                canvas::rotation(quarter),
            ),
        ];
        let mut picked = None;
        let mut nudged = None;
        // A touch screen has no arrow keys to move the piece pixel by pixel.
        let arrows = self.touch_screen || self.touch;
        egui::Area::new(egui::Id::unique("transform_bar"))
            .order(egui::Order::Foreground)
            .pivot(Align2::CENTER_TOP)
            .fixed_pos(Pos2::new(cx, bottom + 10.0))
            .show(ctx, |ui| {
                egui::Frame::menu(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for (icon, tip, m) in actions {
                            if icon_button(ui, icon, false).on_hover_text(tip).clicked() {
                                picked = Some(m);
                            }
                        }
                        if arrows {
                            ui.separator();
                            for step in [[-1, 0], [0, -1], [0, 1], [1, 0]] {
                                if arrow_button(ui, step)
                                    .on_hover_text("Move by one pixel")
                                    .clicked()
                                {
                                    nudged = Some(step);
                                }
                            }
                        }
                    });
                });
            });
        if let Some(m) = picked {
            self.transform_by(m);
        }
        if let Some([dx, dy]) = nudged {
            self.nudge(Nudge::Move(dx, dy));
        }
    }

    // ----- Canvas -----

    /// Screen points per canvas pixel. egui works in points, which are larger
    /// than physical pixels when the OS display scaling is above 100%.
    fn scale(&self) -> f32 {
        self.zoom / self.pixels_per_point
    }

    fn to_canvas(&self, rect: Rect, p: Pos2) -> [f32; 2] {
        let v = (p - rect.min) / self.scale() + self.offset;
        [v.x, v.y]
    }

    fn to_screen(&self, rect: Rect, p: [f32; 2]) -> Pos2 {
        rect.min + (Vec2::new(p[0], p[1]) - self.offset) * self.scale()
    }

    /// Screen rectangle of a canvas rectangle, snapped to physical pixels so
    /// images stay sharp at 100% and neighboring tiles meet exactly.
    fn screen_rect_of(&self, rect: Rect, r: IRect) -> Rect {
        let ppp = self.pixels_per_point;
        let snap = |p: Pos2| Pos2::new((p.x * ppp).round() / ppp, (p.y * ppp).round() / ppp);
        Rect::from_min_max(
            snap(self.to_screen(rect, [r.x0 as f32, r.y0 as f32])),
            snap(self.to_screen(rect, [r.x1 as f32, r.y1 as f32])),
        )
    }

    /// The selection, which only exists for the user while the Select tool is
    /// active: other tools neither show it nor act on it.
    fn active_selection(&self) -> Option<IRect> {
        self.selection.filter(|_| self.tool == Tool::Select)
    }

    /// Selects everything painted on any layer.
    fn select_all(&mut self) {
        self.place_floating();
        let all = self
            .content_bounds
            .values()
            .copied()
            .reduce(|a, b| a.union(&b));
        if all.is_some() {
            self.tool = Tool::Select;
            self.selection = all;
        }
    }

    /// Size and opacity for the current tool.
    fn brush(&self) -> Brush {
        match self.tool {
            Tool::Eraser => self.eraser_brush,
            Tool::Text => self.text_brush,
            _ => self.paint_brush,
        }
    }

    fn brush_mut(&mut self) -> &mut Brush {
        match self.tool {
            Tool::Eraser => &mut self.eraser_brush,
            Tool::Text => &mut self.text_brush,
            _ => &mut self.paint_brush,
        }
    }

    fn text_style(&self) -> TextStyle {
        TextStyle {
            face: self.text_face,
            size: self.text_brush.size,
        }
    }

    /// Corner of a grid cell under `p`; with the snap key held the cell
    /// becomes regular (square, equilateral triangle, regular hexagon).
    fn cell_end(&self, origin: [i32; 2], p: [f32; 2]) -> [i32; 2] {
        self.regular_end(origin, p, self.grid_kind.regular_ratio())
    }

    /// Corner of a rectangle, ellipse or triangle's box; with the snap key
    /// held it becomes a square, circle or equilateral triangle.
    fn shape_end(&self, origin: [i32; 2], p: [f32; 2]) -> [i32; 2] {
        self.regular_end(origin, p, self.shape_kind.regular_ratio())
    }

    /// The pixel corner under `p`; with the snap key held, moved so the box
    /// from `origin` has height / width `ratio`.
    fn regular_end(&self, origin: [i32; 2], p: [f32; 2], ratio: f32) -> [i32; 2] {
        let end = [p[0].round() as i32, p[1].round() as i32];
        if !self.square_held() {
            return end;
        }
        let (dx, dy) = (end[0] - origin[0], end[1] - origin[1]);
        let w = (dx.abs() as f32).max(dy.abs() as f32 / ratio);
        let sign = |v: i32| if v < 0 { -1.0 } else { 1.0 };
        [
            origin[0] + (sign(dx) * w).round() as i32,
            origin[1] + (sign(dy) * w * ratio).round() as i32,
        ]
    }

    /// Corners of the triangle or n-gon filling `r`.
    fn polygon_points(&self, r: IRect) -> Vec<[f32; 2]> {
        if r.width() <= 0 || r.height() <= 0 {
            return Vec::new();
        }
        canvas::triangle_points(r).to_vec()
    }

    /// Where an n-gon's far vertex goes for pointer `p`; the snap key turns
    /// it in steps (15° unless changed in the settings) around vertex 0.
    fn ngon_end(&self, v0: [f32; 2], p: [f32; 2]) -> [f32; 2] {
        if self.square_held() {
            canvas::snap_rotation(v0, p, self.settings.rotation_snap_degrees)
        } else {
            p
        }
    }

    fn commit_ngon(&mut self, v0: [f32; 2], vk: [f32; 2]) {
        let pts = canvas::ngon_from_vertices(v0, vk, self.ngon_sides);
        if pts.is_empty() {
            return;
        }
        let mut op = PaintOp::new(self.active_layer_id(), self.paint_mode());
        let (size, filled) = (self.paint_brush.size, self.fill_shapes);
        op.polygon(&mut self.layers[self.active], &pts, size, filled);
        self.commit(op);
    }

    /// End of a line from `start`, snapped to 45° steps with the snap key.
    fn line_end(&self, start: [f32; 2], p: [f32; 2]) -> [f32; 2] {
        let end = pixel_center(p);
        if self.square_held() {
            canvas::snap_angle(start, end)
        } else {
            end
        }
    }

    /// What a line gesture draws: the line itself, or an arrow.
    fn line_path(&self, start: [f32; 2], end: [f32; 2]) -> Vec<[f32; 2]> {
        if self.shape_kind == ShapeKind::Arrow {
            canvas::arrow_path(start, end, self.brush().size)
        } else {
            vec![start, end]
        }
    }

    /// Adds a polyline point; clicking the last point again (a double click)
    /// finishes it, clicking the first point closes it.
    fn polyline_click(&mut self, rect: Rect, p: [f32; 2]) {
        let Some(poly) = &self.polyline else {
            self.polyline = Some(Polyline {
                points: vec![pixel_center(p)],
            });
            return;
        };
        let last = *poly.points.last().expect("polylines have a point");
        let first = poly.points[0];
        let point = self.line_end(last, p);
        let near = |a: [f32; 2]| {
            self.to_screen(rect, a)
                .distance(self.to_screen(rect, point))
                < 6.0
        };
        if near(last) {
            self.finish_polyline();
        } else if poly.points.len() >= 3 && near(first) {
            if let Some(poly) = &mut self.polyline {
                poly.points.push(first);
            }
            self.finish_polyline();
        } else if let Some(poly) = &mut self.polyline {
            poly.points.push(point);
        }
    }

    fn finish_polyline(&mut self) {
        let Some(poly) = self.polyline.take() else {
            return;
        };
        if poly.points.len() < 2 {
            return;
        }
        let mut op = PaintOp::new(
            self.active_layer_id(),
            self.color_mode(self.paint_brush.opacity),
        );
        op.polyline(
            &mut self.layers[self.active],
            &poly.points,
            self.paint_brush.size,
        );
        self.commit(op);
    }

    fn square_held(&self) -> bool {
        self.snap_lock || self.settings.square_modifier.is_held(self.modifiers)
    }

    /// Pixel corner under `p`, moved to make a square with `start` if the
    /// snap-to-square key is held.
    fn rect_end(&self, start: [i32; 2], p: [f32; 2]) -> [i32; 2] {
        let end = [p[0].round() as i32, p[1].round() as i32];
        if self.square_held() {
            canvas::square_end(start, end)
        } else {
            end
        }
    }

    fn visible_canvas_rect(&self, rect: Rect) -> IRect {
        let a = self.to_canvas(rect, rect.min);
        let b = self.to_canvas(rect, rect.max);
        IRect {
            x0: a[0].floor() as i32,
            y0: a[1].floor() as i32,
            x1: b[0].ceil() as i32,
            y1: b[1].ceil() as i32,
        }
    }

    fn canvas_area(&mut self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        self.canvas_rect = rect;
        if let Some(r) = self.center_on.take() {
            // Fit into the part of the view the panels don't cover (never
            // above 100%).
            let free = self.free_view(rect);
            let view = free.size() * self.pixels_per_point;
            let (w, h) = (r.width().max(1) as f32, r.height().max(1) as f32);
            self.zoom = ((view.x / w).min(view.y / h) * 0.9).min(1.0);
            let center = Vec2::new((r.x0 + r.x1) as f32 / 2.0, (r.y0 + r.y1) as f32 / 2.0);
            self.offset = center - (free.center() - rect.min) / self.scale();
        }
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        self.canvas_hover = response.hover_pos();
        self.handle_view_input(ui, rect, &response);
        self.handle_tool_input(ui, rect);
        self.update_preview(ui, rect);
        self.sync_textures(ui.ctx());
        self.paint_canvas(ui, rect, &response);
    }

    fn handle_view_input(&mut self, ui: &egui::Ui, rect: Rect, response: &egui::Response) {
        let (fingers, any_touch) = ui.input(|i| (i.multi_touch(), i.any_touches()));
        if let Some(fingers) = fingers {
            // Two fingers pan and zoom. The first finger's press, if still
            // held back, is forgotten; whatever it already started (e.g. a
            // brush stroke) is taken back.
            self.held_touch = None;
            if !self.view_gesture && rect.contains(fingers.start_pos) {
                self.view_gesture = true;
                self.abort_gesture();
            }
            if self.view_gesture {
                let anchor = fingers.center_pos;
                let before = self.to_canvas(rect, anchor - fingers.translation_delta);
                self.zoom = (self.zoom * fingers.zoom_delta).clamp(0.02, 64.0);
                let after = self.to_canvas(rect, anchor);
                self.offset += Vec2::new(before[0] - after[0], before[1] - after[1]);
            }
            return;
        }
        if self.view_gesture {
            // Until every finger is up, so the last one doesn't start drawing.
            self.view_gesture = any_touch;
            return;
        }
        if !response.hovered() {
            return;
        }
        let (scroll, pinch, pointer, mods) = ui.input(|i| {
            (
                i.smooth_scroll_delta,
                i.zoom_delta(),
                i.pointer.hover_pos(),
                i.modifiers,
            )
        });
        let factor = pinch * ((scroll.x + scroll.y) * 0.002).exp();
        if factor == 1.0 {
            return;
        }
        let s = &self.settings;
        if s.resize_with_wheel && s.resize_modifier.is_held(mods) {
            let f = factor.powf(s.resize_sensitivity);
            let brush = self.brush_mut();
            brush.size = (brush.size * f).clamp(MIN_SIZE, MAX_SIZE);
            return;
        }
        let anchor = pointer.unwrap_or(rect.center());
        let before = self.to_canvas(rect, anchor);
        self.zoom = (self.zoom * factor).clamp(0.02, 64.0);
        let after = self.to_canvas(rect, anchor);
        self.offset += Vec2::new(before[0] - after[0], before[1] - after[1]);
    }

    /// With a finger, a press isn't acted on at once: a second finger may be
    /// about to land for a two-finger pan or zoom, and the first one mustn't
    /// fill, add a point or start a shape meanwhile. The press (and what
    /// follows it) is held back until the finger moves, lifts, or a moment
    /// has passed; `handle_view_input` drops it if a second finger arrives.
    ///
    /// Returns the events to act on now, or `None` while holding.
    fn hold_first_touch(
        &mut self,
        ctx: &egui::Context,
        mut events: Vec<egui::Event>,
    ) -> Option<Vec<egui::Event>> {
        /// How long a still finger waits for a second one, in seconds.
        const WAIT: f64 = 0.12;
        /// How far (in points) a finger moves before it's clearly drawing.
        const MOVED: f32 = 8.0;

        let now = ctx.input(|i| i.time);
        let since = match self.held_touch.take() {
            Some((since, mut held)) => {
                held.append(&mut events);
                events = held;
                since
            }
            None => now,
        };
        let is_pointer = |e: &egui::Event| {
            matches!(
                e,
                egui::Event::PointerMoved(_) | egui::Event::PointerButton { .. }
            )
        };
        events.retain(is_pointer);
        if !self.touch || self.gesture.is_some() {
            return Some(events);
        }
        let press = events.iter().find_map(|e| match e {
            egui::Event::PointerButton {
                pos, pressed: true, ..
            } => Some(*pos),
            _ => None,
        });
        let Some(press) = press else {
            return Some(events);
        };
        let decided = events.iter().any(|e| match e {
            egui::Event::PointerButton { pressed: false, .. } => true,
            egui::Event::PointerMoved(pos) => pos.distance(press) > MOVED,
            _ => false,
        });
        let waited = now - since;
        if decided || waited >= WAIT {
            return Some(events);
        }
        self.held_touch = Some((since, events));
        ctx.request_repaint_after(Duration::from_secs_f64(WAIT - waited));
        None
    }

    fn handle_tool_input(&mut self, ui: &egui::Ui, rect: Rect) {
        // Walk the raw events rather than the end-of-frame pointer state so
        // every motion sample lands in the stroke and quick press/release
        // pairs within one frame aren't lost.
        let (events, space, modifiers) =
            ui.input(|i| (i.events.clone(), i.key_down(Key::Space), i.modifiers));
        self.modifiers = modifiers;
        if self.view_gesture {
            self.held_touch = None;
            return;
        }
        let ctx = ui.ctx();
        let Some(events) = self.hold_first_touch(ctx, events) else {
            return;
        };
        for event in events {
            match event {
                egui::Event::PointerMoved(pos) => self.pointer_moved(rect, pos),
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed: true,
                    modifiers,
                } => {
                    // A tap that closes a tool's menu does nothing else.
                    let now = ctx.input(|i| i.time);
                    let closes_menu = ctx
                        .data(|d| d.get_temp::<f64>(tool_menu_open_id()))
                        .is_some_and(|open_at| now - open_at < 0.2);
                    let on_canvas = !closes_menu
                        && rect.contains(pos)
                        && ctx.layer_id_at(pos) == Some(ui.layer_id())
                        && !(self.window_edges && titlebar::edge_at(ctx, pos).is_some());
                    if self.gesture.is_some() || !on_canvas {
                        continue;
                    }
                    // Clicking the canvas takes keyboard focus away from text
                    // fields so shortcuts like Ctrl+V reach the canvas again.
                    ctx.memory_mut(|m| m.stop_text_input());
                    let resize = self.settings.resize_with_drag
                        && self.settings.resize_modifier.is_held(modifiers);
                    let gesture = match button {
                        PointerButton::Middle => Some(Gesture::Pan { button, last: pos }),
                        PointerButton::Primary if resize => Some(Gesture::Resize {
                            anchor: pos,
                            start_size: self.brush().size,
                        }),
                        PointerButton::Primary if space => Some(Gesture::Pan { button, last: pos }),
                        PointerButton::Primary | PointerButton::Secondary => {
                            // Like MS Paint: the right button paints with color 2.
                            // Shapes built from several clicks (polyline, grid) keep
                            // the color of their first click.
                            if self.polyline.is_none()
                                && self.grid.is_none()
                                && self.ngon_start.is_none()
                            {
                                self.use_secondary = button == PointerButton::Secondary;
                            }
                            self.gesture_button = button;
                            self.begin_tool(rect, pos);
                            None
                        }
                        _ => None,
                    };
                    if gesture.is_some() {
                        self.gesture = gesture;
                    }
                }
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed: false,
                    ..
                } => {
                    if let Some((press, first)) = self.grid_press.take()
                        && self.tool == Tool::Grid
                        // A plain click that placed the corner ends here; a
                        // drag from it also sizes the cell.
                        && !(first && press.distance(pos) < 6.0)
                    {
                        self.grid_click(self.to_canvas(rect, pos));
                    }
                    let ends = match &self.gesture {
                        Some(Gesture::Pan { button: b, .. }) => *b == button,
                        Some(_) => button == self.gesture_button,
                        None => false,
                    };
                    if ends {
                        self.pointer_moved(rect, pos);
                        self.finish_gesture_at(rect, Some(pos));
                    }
                }
                _ => {}
            }
        }
    }

    fn pointer_moved(&mut self, rect: Rect, pos: Pos2) {
        let p = self.to_canvas(rect, pos);
        let scale = self.scale();
        let size = self.brush().size;
        let snap = self.square_held();
        let snap_degrees = self.settings.rotation_snap_degrees;
        let mut resized = None;
        let select_end = match &self.gesture {
            Some(Gesture::Select { start }) => Some(self.rect_end(*start, p)),
            _ => None,
        };
        match &mut self.gesture {
            Some(Gesture::Pan { last, .. }) => {
                self.offset -= (pos - *last) / scale;
                *last = pos;
            }
            Some(Gesture::Stroke { op, last, smoother }) if p != *last => {
                if let Some(layer) = self.layers.iter_mut().find(|l| l.id == op.layer_id) {
                    match smoother {
                        Some(s) => op.polyline(layer, &s.push(p), size),
                        None => op.stroke_segment(layer, *last, p, size / 2.0),
                    }
                }
                *last = p;
            }
            Some(Gesture::Select { start }) => {
                let end = select_end.unwrap_or(*start);
                self.selection = Some(canvas::rect_from_corners(*start, end));
            }
            Some(Gesture::MoveFloating { grab }) => {
                if let Some(f) = &mut self.floating {
                    f.center = [p[0] - grab[0], p[1] - grab[1]];
                }
            }
            Some(Gesture::Transform {
                handle,
                start,
                frame,
            }) => {
                let dragged = frame.drag(*handle, *start, p, snap.then_some(snap_degrees));
                if let Some(f) = &mut self.floating {
                    f.set_matrix(dragged.matrix);
                    f.center = dragged.center;
                    f.pivot = dragged.pivot;
                }
            }
            Some(Gesture::Resize { anchor, start_size }) => {
                // Doubles/halves the size every 100 px of horizontal movement.
                let dx = (pos.x - anchor.x) / 100.0 * self.settings.resize_sensitivity;
                resized = Some((*start_size * dx.exp2()).clamp(MIN_SIZE, MAX_SIZE));
            }
            _ => {}
        }
        if let Some(size) = resized {
            self.brush_mut().size = size;
        }
    }

    fn paint_mode(&self) -> PaintMode {
        match self.tool {
            Tool::Eraser => PaintMode::Erase {
                strength: self.brush().opacity,
            },
            _ => self.color_mode(self.brush().opacity),
        }
    }

    /// The color keyed out of pasted images: color 2, if enabled and not Clear.
    fn paste_transparent_color(&self) -> Option<[u8; 3]> {
        let [r, g, b, a] = self.secondary.to_array();
        (self.settings.paste_secondary_transparent && a > 0).then_some([r, g, b])
    }

    /// The color for the current click: color 2 after a right click.
    fn color(&self) -> Color32 {
        if self.use_secondary {
            self.secondary
        } else {
            self.primary
        }
    }

    /// Painting with the current color; the clear color erases instead.
    fn color_mode(&self, opacity: f32) -> PaintMode {
        if self.color() == Color32::TRANSPARENT {
            PaintMode::Erase { strength: opacity }
        } else {
            PaintMode::Paint {
                color: self.color().to_array(),
                opacity,
            }
        }
    }

    /// Color for on-screen previews; erasing shapes preview in gray.
    fn preview_color(&self) -> Color32 {
        if self.color() == Color32::TRANSPARENT {
            Color32::from_gray(128).gamma_multiply(0.6)
        } else {
            self.color().gamma_multiply(self.brush().opacity)
        }
    }

    fn begin_tool(&mut self, rect: Rect, pos: Pos2) {
        let brush = self.brush();
        let p = self.to_canvas(rect, pos);
        if let Some(handle) = self.handle_at(rect, pos) {
            if self.floating.is_some() || self.lift_selection() {
                let f = self.floating.as_mut().expect("lifted above");
                f.begin_change();
                let frame = f.frame();
                self.gesture = Some(Gesture::Transform {
                    handle,
                    start: p,
                    frame,
                });
            }
            return;
        }
        if let Some(f) = &mut self.floating {
            if f.frame().contains(p) {
                f.begin_change();
                let grab = [p[0] - f.center[0], p[1] - f.center[1]];
                self.gesture = Some(Gesture::MoveFloating { grab });
            } else {
                // Clicking elsewhere drops the floating piece in place.
                self.place_floating();
            }
            return;
        }
        if self.tool == Tool::Select
            && self
                .active_selection()
                .is_some_and(|sel| Frame::of_rect(sel).contains(p))
        {
            // Dragging the selection moves its pixels.
            self.lift_selection();
            if let Some(f) = &mut self.floating {
                f.begin_change();
                let grab = [p[0] - f.center[0], p[1] - f.center[1]];
                self.gesture = Some(Gesture::MoveFloating { grab });
            }
            return;
        }
        if self.tool == Tool::Select {
            self.selection = None;
            let start = [p[0].round() as i32, p[1].round() as i32];
            self.gesture = Some(Gesture::Select { start });
            return;
        }
        if !self.layers[self.active].visible {
            // Painting on a hidden layer would be invisible and confusing.
            return;
        }
        match self.tool {
            Tool::Brush | Tool::Eraser => {
                let mut op = PaintOp::new(self.active_layer_id(), self.paint_mode());
                op.stroke_segment(&mut self.layers[self.active], p, p, brush.size / 2.0);
                let smoother = self
                    .settings
                    .smooth_strokes
                    .then(|| canvas::StrokeSmoother::new(p));
                self.gesture = Some(Gesture::Stroke {
                    op,
                    last: p,
                    smoother,
                });
            }
            Tool::Shape => match self.shape_kind {
                ShapeKind::Line | ShapeKind::Arrow => {
                    let start = pixel_center(p);
                    self.gesture = Some(Gesture::Line { start });
                }
                ShapeKind::Polyline => self.polyline_click(rect, p),
                // Vertex 0 here, the far vertex on release after a drag or on
                // the next click.
                ShapeKind::NGon => match self.ngon_start.take() {
                    Some(v0) => self.commit_ngon(v0, self.ngon_end(v0, p)),
                    None => {
                        self.gesture = Some(Gesture::NGon {
                            start: p,
                            press: pos,
                        })
                    }
                },
                _ => {
                    let start = [p[0].round() as i32, p[1].round() as i32];
                    self.gesture = Some(Gesture::Shape { start });
                }
            },
            Tool::Grid => {
                // The first press places the corner; later steps are taken
                // on release, so each can be a click or the end of a drag.
                let first = self.grid.is_none();
                if first {
                    self.grid_click(p);
                }
                self.grid_press = Some((pos, first));
            }
            Tool::Text => {
                // A click finishes any text being typed and starts new text there.
                // The I-beam cursor points with its middle, so the first line is
                // centered vertically on the click rather than hanging below it.
                self.commit_text();
                let half_line = self.text_style().caret_height() / 2.0;
                self.text_edit = Some(TextEdit {
                    origin: [p[0].round() as i32, (p[1] - half_line).round() as i32],
                    buffer: text::Buffer::default(),
                    composing: 0,
                });
            }
            Tool::Fill => {
                let mode = self.color_mode(brush.opacity);
                let layer = &mut self.layers[self.active];
                let (x, y) = (p[0].floor() as i32, p[1].floor() as i32);
                if let Some(fill) = canvas::flood_fill(layer, x, y, self.fill_tolerance, mode) {
                    self.history.push(Action::Tiles {
                        layer_id: layer.id,
                        tiles: fill.tiles,
                        default: fill.old_default,
                    });
                }
            }
            Tool::Select => unreachable!(),
        }
    }

    /// Advances the grid tool: start the cell, fix the cell, then draw the grid.
    fn grid_click(&mut self, p: [f32; 2]) {
        let brush = self.brush();
        self.grid = match self.grid {
            None => Some(GridState::Cell {
                origin: [p[0].round() as i32, p[1].round() as i32],
            }),
            Some(GridState::Cell { origin }) => {
                let end = self.cell_end(origin, p);
                let cell = [(end[0] - origin[0]).abs(), (end[1] - origin[1]).abs()];
                if cell[0] > 0 && cell[1] > 0 {
                    Some(GridState::Grid { origin, cell })
                } else {
                    self.grid
                }
            }
            Some(GridState::Grid { origin, cell }) => {
                let end = self.rect_end(origin, p);
                let kind = self.grid_kind;
                let (top_left, cols, rows) = kind.layout(origin, cell, end);
                if cols == 0 || rows == 0 {
                    return;
                }
                let mut op = PaintOp::new(self.active_layer_id(), self.paint_mode());
                let layer = &mut self.layers[self.active];
                if kind == GridKind::Rectangle {
                    // Pixel-aligned, with square corners.
                    let tl = [top_left[0] as i32, top_left[1] as i32];
                    op.grid(layer, tl, cell, cols, rows, brush.size);
                } else {
                    for [a, b] in kind.segments(top_left, cell, cols, rows) {
                        op.stroke_segment(layer, a, b, brush.size / 2.0);
                    }
                }
                self.commit(op);
                None
            }
        };
    }

    /// Draws the rest of a smoothed stroke and commits it.
    fn finish_stroke(&mut self, mut op: PaintOp, smoother: Option<canvas::StrokeSmoother>) {
        if let Some(s) = smoother {
            let size = self.brush().size;
            if let Some(layer) = self.layers.iter_mut().find(|l| l.id == op.layer_id) {
                op.polyline(layer, &s.finish(), size);
            }
        }
        self.commit(op);
    }

    /// Drops the gesture in progress; a brush stroke is removed again.
    fn abort_gesture(&mut self) {
        self.grid_press = None;
        if let Some(f) = &mut self.floating {
            f.end_change();
        }
        if let Some(Gesture::Stroke { op, .. }) = self.gesture.take() {
            let layer_id = op.layer_id;
            if let (Some(tiles), Some(layer)) = (
                op.finish(),
                self.layers.iter_mut().find(|l| l.id == layer_id),
            ) {
                for (key, tile) in tiles {
                    layer.swap_tile(key, tile);
                }
                self.thumbs_dirty = true;
            }
        }
    }

    fn finish_gesture(&mut self) {
        // Commit without a final pointer position (e.g. undo pressed mid-stroke).
        if let Some(Gesture::Stroke { op, smoother, .. }) = self.gesture.take() {
            self.finish_stroke(op, smoother);
        }
    }

    fn finish_gesture_at(&mut self, rect: Rect, pos: Option<Pos2>) {
        let brush = self.brush();
        match self.gesture.take() {
            Some(Gesture::Stroke { op, smoother, .. }) => self.finish_stroke(op, smoother),
            Some(Gesture::Shape { start }) => {
                let Some(pos) = pos else { return };
                let r = canvas::rect_from_corners(
                    start,
                    self.shape_end(start, self.to_canvas(rect, pos)),
                );
                if r.width() <= 0 || r.height() <= 0 {
                    return;
                }
                let mut op = PaintOp::new(self.active_layer_id(), self.paint_mode());
                let layer = &mut self.layers[self.active];
                match self.shape_kind {
                    ShapeKind::Rectangle => op.rectangle(layer, r, brush.size, self.fill_shapes),
                    ShapeKind::Ellipse => op.ellipse(layer, r, brush.size, self.fill_shapes),
                    _ => {
                        let pts = canvas::triangle_points(r);
                        op.polygon(layer, &pts, brush.size, self.fill_shapes);
                    }
                }
                self.commit(op);
            }
            Some(Gesture::NGon { start, press }) => {
                let Some(pos) = pos else { return };
                if press.distance(pos) >= 5.0 {
                    self.commit_ngon(start, self.ngon_end(start, self.to_canvas(rect, pos)));
                } else {
                    // Just a click: wait for the second one.
                    self.ngon_start = Some(start);
                }
            }
            Some(Gesture::Line { start }) => {
                let Some(pos) = pos else { return };
                let end = self.line_end(start, self.to_canvas(rect, pos));
                let path = self.line_path(start, end);
                let mut op = PaintOp::new(self.active_layer_id(), self.paint_mode());
                op.polyline(&mut self.layers[self.active], &path, brush.size);
                self.commit(op);
            }
            Some(Gesture::Select { .. }) => {
                if self
                    .selection
                    .is_some_and(|s| s.width() <= 0 || s.height() <= 0)
                {
                    self.selection = None;
                }
            }
            Some(Gesture::MoveFloating { .. } | Gesture::Transform { .. }) => {
                // The drag becomes one undo step of the floating piece.
                if let Some(f) = &mut self.floating {
                    f.end_change();
                }
            }
            Some(Gesture::Resize { .. } | Gesture::Pan { .. }) | None => {}
        }
    }

    fn commit(&mut self, op: PaintOp) {
        let layer_id = op.layer_id;
        if let Some(tiles) = op.finish() {
            self.history.push(Action::Tiles {
                layer_id,
                tiles,
                default: None,
            });
        }
    }

    // ----- Rendering -----

    /// Uploads changed tiles to the GPU, drops textures of deleted layers/tiles,
    /// and refreshes layer thumbnails.
    fn sync_textures(&mut self, ctx: &egui::Context) {
        for layer in &mut self.layers {
            if std::mem::take(&mut layer.default_changed) {
                // Content is whatever differs from the default color, so every
                // tile's bounds change with it.
                self.thumbs_dirty = true;
                for (&key, tile) in &layer.tiles {
                    match canvas::tile_content_bounds(key, tile, layer.default) {
                        Some(b) => self.content_bounds.insert((layer.id, key), b),
                        None => self.content_bounds.remove(&(layer.id, key)),
                    };
                }
            }
            for key in layer.dirty.drain() {
                let tex_key = (layer.id, key);
                self.thumbs_dirty = true;
                match layer.tiles.get(&key) {
                    Some(tile) => {
                        match canvas::tile_content_bounds(key, tile, layer.default) {
                            Some(b) => self.content_bounds.insert(tex_key, b),
                            None => self.content_bounds.remove(&tex_key),
                        };
                        let image = ColorImage::from_rgba_unmultiplied(
                            [TILE as usize, TILE as usize],
                            tile.as_flattened(),
                        );
                        match self.textures.get_mut(&tex_key) {
                            Some(tex) => tex.set(image, TEXTURE_OPTIONS),
                            None => {
                                let name = format!("tile-{}-{}-{}", layer.id, key.0, key.1);
                                let tex = ctx.load_texture(name, image, TEXTURE_OPTIONS);
                                self.textures.insert(tex_key, tex);
                            }
                        }
                    }
                    None => {
                        self.textures.remove(&tex_key);
                        self.content_bounds.remove(&tex_key);
                    }
                }
            }
        }
        let layers = &self.layers;
        let exists = |id: &LayerId, key: &TileKey| {
            layers
                .iter()
                .any(|l| l.id == *id && l.tiles.contains_key(key))
        };
        self.textures.retain(|(id, key), _| exists(id, key));
        self.content_bounds.retain(|(id, key), _| exists(id, key));
        if self.thumbs.len() != layers.len()
            || layers.iter().any(|l| !self.thumbs.contains_key(&l.id))
        {
            self.thumbs_dirty = true;
        }

        // Thumbnails are cheap but not free; refresh at most a few times per
        // second while painting.
        let now = ctx.input(|i| i.time);
        if self.thumbs_dirty && (self.gesture.is_none() || now - self.thumbs_updated_at > 0.25) {
            self.update_thumbnails(ctx);
            self.thumbs_dirty = false;
            self.thumbs_updated_at = now;
        } else if self.thumbs_dirty {
            ctx.request_repaint();
        }

        let key = self.paste_transparent_color();
        if let Some(f) = &mut self.floating {
            // Follows the setting and color 2 live while the paste is floating.
            f.set_transparent(key);
            if f.chunks.is_empty() {
                f.chunks = image_chunks(ctx, &f.image);
            }
        }
    }

    fn ngon_preview(&self, v0: [f32; 2], p: [f32; 2]) -> PreviewKey {
        let pts = canvas::ngon_from_vertices(v0, self.ngon_end(v0, p), self.ngon_sides);
        self.shape_preview(ShapeSpec::Polygon(pts, self.brush().size, self.fill_shapes))
    }

    fn shape_preview(&self, shape: ShapeSpec) -> PreviewKey {
        PreviewKey::Shape {
            shape,
            color: self.color().to_array(),
            opacity: self.brush().opacity,
        }
    }

    /// Renders the shape or text being drawn into the preview layer.
    fn update_preview(&mut self, ui: &egui::Ui, rect: Rect) {
        let pointer = ui.input(|i| i.pointer.latest_pos());
        let key = match (&self.gesture, pointer, &self.text_edit) {
            (Some(Gesture::Shape { start }), Some(pos), _)
                if self.shape_kind != ShapeKind::Rectangle =>
            {
                let r = canvas::rect_from_corners(
                    *start,
                    self.shape_end(*start, self.to_canvas(rect, pos)),
                );
                let (size, filled) = (self.brush().size, self.fill_shapes);
                let shape = match self.shape_kind {
                    ShapeKind::Ellipse => ShapeSpec::Ellipse(r, size, filled),
                    _ => ShapeSpec::Polygon(self.polygon_points(r), size, filled),
                };
                Some(self.shape_preview(shape))
            }
            (Some(Gesture::Line { start }), Some(pos), _) => {
                let end = self.line_end(*start, self.to_canvas(rect, pos));
                let shape = ShapeSpec::Polyline(self.line_path(*start, end), self.brush().size);
                Some(self.shape_preview(shape))
            }
            (Some(Gesture::NGon { start, .. }), Some(pos), _) => {
                Some(self.ngon_preview(*start, self.to_canvas(rect, pos)))
            }
            (None, Some(pos), _) if self.ngon_start.is_some() => {
                let start = self.ngon_start.expect("checked above");
                Some(self.ngon_preview(start, self.to_canvas(rect, pos)))
            }
            (None, pointer, _) if self.polyline.is_some() => {
                let poly = self.polyline.as_ref().expect("checked above");
                let mut points = poly.points.clone();
                if let Some(pos) = pointer {
                    let last = *points.last().expect("polylines have a point");
                    points.push(self.line_end(last, self.to_canvas(rect, pos)));
                }
                Some(self.shape_preview(ShapeSpec::Polyline(points, self.brush().size)))
            }
            (_, _, Some(edit)) => Some(PreviewKey::Text {
                origin: edit.origin,
                text: edit.buffer.text.clone(),
                style: self.text_style(),
                color: self.color().to_array(),
                opacity: self.brush().opacity,
            }),
            _ => None,
        };
        if key == self.preview_key {
            return;
        }
        self.preview.tiles.clear();
        let [r, g, b, a] = self.preview_color().to_srgba_unmultiplied();
        let preview_mode = PaintMode::Paint {
            color: [r, g, b, 255],
            opacity: a as f32 / 255.0,
        };
        let mut op = PaintOp::new(self.preview.id, preview_mode);
        match &key {
            Some(PreviewKey::Shape { shape, .. }) => shape.draw(&mut op, &mut self.preview),
            Some(PreviewKey::Text {
                origin,
                text,
                style,
                ..
            }) => draw_text(&mut op, &mut self.preview, *origin, *style, text),
            _ => {}
        }
        self.preview_key = key;
        self.preview.dirty.clear();
        let ctx = ui.ctx();
        self.preview_textures
            .retain(|k, _| self.preview.tiles.contains_key(k));
        for (key, tile) in &self.preview.tiles {
            let image = ColorImage::from_rgba_unmultiplied(
                [TILE as usize, TILE as usize],
                tile.as_flattened(),
            );
            match self.preview_textures.get_mut(key) {
                Some(tex) => tex.set(image, TEXTURE_OPTIONS),
                None => {
                    let tex = ctx.load_texture("preview", image, TEXTURE_OPTIONS);
                    self.preview_textures.insert(*key, tex);
                }
            }
        }
    }

    fn update_thumbnails(&mut self, ctx: &egui::Context) {
        // All layers share one frame so the previews line up with each other.
        let region = self
            .content_bounds
            .values()
            .copied()
            .reduce(|a, b| a.union(&b));
        let ids: Vec<LayerId> = self.layers.iter().map(|l| l.id).collect();
        self.thumbs.retain(|id, _| ids.contains(id));
        for layer in &self.layers {
            let pixels = match region {
                Some(r) => canvas::thumbnail(layer, r, THUMB),
                None => vec![layer.default; THUMB * THUMB],
            };
            let image = ColorImage::from_rgba_unmultiplied([THUMB, THUMB], pixels.as_flattened());
            match self.thumbs.get_mut(&layer.id) {
                Some(t) => t.set(image, TextureOptions::LINEAR),
                None => {
                    let t = ctx.load_texture(
                        format!("thumb-{}", layer.id),
                        image,
                        TextureOptions::LINEAR,
                    );
                    self.thumbs.insert(layer.id, t);
                }
            }
        }
    }

    fn paint_canvas(&self, ui: &egui::Ui, rect: Rect, response: &egui::Response) {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, Color32::WHITE);

        let view = self.visible_canvas_rect(rect);
        let (tx0, ty0) = canvas::tile_key(view.x0, view.y0);
        let (tx1, ty1) = canvas::tile_key(view.x1, view.y1);
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        for (index, layer) in self.layers.iter().enumerate() {
            if layer.visible && layer.opacity > 0.0 {
                self.paint_layer_default(&painter, rect, layer, (tx0, ty0, tx1, ty1));
                let tint = Color32::from_white_alpha((layer.opacity * 255.0).round() as u8);
                for &key in layer.tiles.keys() {
                    if key.0 < tx0 || key.0 > tx1 || key.1 < ty0 || key.1 > ty1 {
                        continue;
                    }
                    let Some(tex) = self.textures.get(&(layer.id, key)) else {
                        continue;
                    };
                    let r = IRect {
                        x0: key.0 * TILE,
                        y0: key.1 * TILE,
                        x1: (key.0 + 1) * TILE,
                        y1: (key.1 + 1) * TILE,
                    };
                    painter.image(tex.id(), self.screen_rect_of(rect, r), uv, tint);
                }
            }
            // Shape previews and pasted images show where they will land:
            // right above the active layer.
            if index == self.active && layer.visible {
                let tint = Color32::from_white_alpha((layer.opacity * 255.0).round() as u8);
                for (key, tex) in &self.preview_textures {
                    let r = IRect {
                        x0: key.0 * TILE,
                        y0: key.1 * TILE,
                        x1: (key.0 + 1) * TILE,
                        y1: (key.1 + 1) * TILE,
                    };
                    painter.image(tex.id(), self.screen_rect_of(rect, r), uv, tint);
                }
            }
            if index == self.active
                && let Some(f) = &self.floating
            {
                let (fx, fy) = (f.x(), f.y());
                for (chunk, tex) in &f.chunks {
                    let r = IRect {
                        x0: fx + chunk.x0,
                        y0: fy + chunk.y0,
                        x1: fx + chunk.x1,
                        y1: fy + chunk.y1,
                    };
                    painter.image(tex.id(), self.screen_rect_of(rect, r), uv, Color32::WHITE);
                }
            }
        }

        if let Some(frame) = self.transform_frame() {
            let corners = frame.corners().map(|c| self.to_screen(rect, c));
            marching_ants_polygon(&painter, &corners);
            let selecting = matches!(self.gesture, Some(Gesture::Select { .. }));
            if !selecting {
                let handles: Vec<_> = self
                    .shown_handles(&frame)
                    .into_iter()
                    .map(|(h, at)| (h, self.to_screen(rect, at)))
                    .collect();
                paint_handles(&painter, &handles);
            }
        }

        let outline = Stroke::new(1.0, Color32::from_gray(120));
        let pointer = ui.input(|i| i.pointer.latest_pos());
        let color = self.preview_color();
        let pen = Stroke::new(self.brush().size * self.scale(), color);
        // On small screens the tool's hint sits where the size label goes,
        // while nothing is being drawn.
        let idle = self.gesture.is_none() && !ui.input(|i| i.pointer.any_down());
        if self.compact
            && idle
            && let Some(hint) = self.tool_hint()
        {
            info_label(&painter, InfoAt::Top(rect), hint.to_owned());
        }
        // Rectangle preview, and the size of whatever rectangle is being dragged.
        if let Some(pos) = pointer {
            let p = self.to_canvas(rect, pos);
            match &self.gesture {
                Some(Gesture::Shape { start }) => {
                    let r = canvas::rect_from_corners(*start, self.shape_end(*start, p));
                    if self.shape_kind == ShapeKind::Rectangle {
                        let sr = self.screen_rect_of(rect, r);
                        if self.fill_shapes {
                            painter.rect_filled(sr, 0.0, color);
                        } else {
                            painter.rect_stroke(sr, 0.0, pen, egui::StrokeKind::Middle);
                        }
                    }
                    info_label(
                        &painter,
                        self.info_at(rect, pos),
                        format!("{} × {}", r.width(), r.height()),
                    );
                }
                Some(Gesture::Line { start }) => {
                    info_label(
                        &painter,
                        self.info_at(rect, pos),
                        line_info(*start, self.line_end(*start, p)),
                    );
                }
                Some(Gesture::NGon { start, .. }) => {
                    info_label(
                        &painter,
                        self.info_at(rect, pos),
                        line_info(*start, self.ngon_end(*start, p)),
                    );
                }
                None if self.ngon_start.is_some() => {
                    let start = self.ngon_start.expect("checked above");
                    info_label(
                        &painter,
                        self.info_at(rect, pos),
                        line_info(start, self.ngon_end(start, p)),
                    );
                }
                None if self.polyline.is_some() => {
                    let poly = self.polyline.as_ref().expect("checked above");
                    let last = *poly.points.last().expect("polylines have a point");
                    info_label(
                        &painter,
                        self.info_at(rect, pos),
                        line_info(last, self.line_end(last, p)),
                    );
                }
                Some(Gesture::Select { .. }) => {
                    if let Some(sel) = self.selection {
                        info_label(
                            &painter,
                            self.info_at(rect, pos),
                            format!("{} × {}", sel.width(), sel.height()),
                        );
                    }
                }
                _ => {}
            }
        }

        // Text caret.
        if let Some(edit) = &self.text_edit {
            let style = self.text_style();
            let (line, before) = edit.buffer.caret_line();
            let x = edit.origin[0] as f32 + style.advance(before);
            let y = edit.origin[1] as f32 + line as f32 * style.line_height();
            let top = self.to_screen(rect, [x, y]);
            let bottom = self.to_screen(rect, [x, y + style.caret_height()]);
            painter.line_segment([top, bottom], Stroke::new(3.0, Color32::WHITE));
            painter.line_segment([top, bottom], Stroke::new(1.5, Color32::BLACK));
        }

        // Grid preview.
        if let (Some(grid), Some(pos)) = (self.grid, pointer) {
            let p = self.to_canvas(rect, pos);
            match grid {
                GridState::Cell { origin } => {
                    let r = canvas::rect_from_corners(origin, self.cell_end(origin, p));
                    let cell = [r.width(), r.height()];
                    let tl = [r.x0 as f32, r.y0 as f32];
                    let segments = self.grid_kind.segments(tl, cell, 1, 1);
                    self.paint_segments(&painter, rect, &segments, pen);
                    info_label(
                        &painter,
                        self.info_at(rect, pos),
                        format!("cell {} × {}", r.width(), r.height()),
                    );
                }
                GridState::Grid { origin, cell } => {
                    let end = self.rect_end(origin, p);
                    let kind = self.grid_kind;
                    let (top_left, cols, rows) = kind.layout(origin, cell, end);
                    // The area being dragged out, and the cells that fit in it.
                    marching_ants(
                        &painter,
                        self.screen_rect_of(rect, canvas::rect_from_corners(origin, end)),
                    );
                    // Huge grids would just be a solid blob on screen; cap the line count.
                    if cols.saturating_mul(rows) <= 20_000 {
                        let segments = kind.segments(top_left, cell, cols, rows);
                        self.paint_segments(&painter, rect, &segments, pen);
                    }
                    let what = kind.label().to_lowercase();
                    info_label(
                        &painter,
                        self.info_at(rect, pos),
                        format!("{cols} × {rows} {what}"),
                    );
                }
            }
        }

        // While resizing, show the brush at the spot where the drag started.
        if let Some(Gesture::Resize { anchor, .. }) = &self.gesture {
            let r = (self.brush().size / 2.0 * self.scale()).max(1.0);
            painter.circle_stroke(*anchor, r, Stroke::new(2.0, Color32::WHITE));
            painter.circle_stroke(*anchor, r, Stroke::new(1.0, Color32::BLACK));
            painter.text(
                *anchor + Vec2::new(r + 8.0, 0.0),
                Align2::LEFT_CENTER,
                format!("{:.0} px", self.brush().size),
                egui::FontId::proportional(14.0),
                Color32::BLACK,
            );
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            return;
        }

        // Cursor under the pointer.
        if let Some(pos) = response.hover_pos() {
            let p = self.to_canvas(rect, pos);
            let handle = match &self.gesture {
                Some(Gesture::Transform { handle, .. }) => Some(*handle),
                None => self.handle_at(rect, pos),
                _ => None,
            };
            if let Some(handle) = handle {
                ui.ctx().set_cursor_icon(match handle {
                    Handle::Rotate => CursorIcon::Grab,
                    Handle::SkewTop | Handle::SkewBottom => CursorIcon::ResizeHorizontal,
                    Handle::SkewLeft | Handle::SkewRight => CursorIcon::ResizeVertical,
                    Handle::Scale(0 | 2) => CursorIcon::ResizeNwSe,
                    Handle::Scale(_) => CursorIcon::ResizeNeSw,
                    Handle::Pivot => CursorIcon::Move,
                });
                return;
            }
            let over_piece = self
                .floating
                .as_ref()
                .is_some_and(|f| f.frame().contains(p))
                || (self.tool == Tool::Select
                    && self.gesture.is_none()
                    && self
                        .active_selection()
                        .is_some_and(|sel| Frame::of_rect(sel).contains(p)));
            if over_piece || matches!(self.gesture, Some(Gesture::MoveFloating { .. })) {
                ui.ctx().set_cursor_icon(CursorIcon::Move);
                return;
            }
            match self.tool {
                Tool::Brush | Tool::Eraser => {
                    painter.circle_stroke(
                        pos,
                        (self.brush().size / 2.0 * self.scale()).max(1.0),
                        outline,
                    );
                }
                Tool::Text => ui.ctx().set_cursor_icon(CursorIcon::Text),
                Tool::Shape | Tool::Fill | Tool::Select | Tool::Grid => {
                    painter.line_segment([pos - Vec2::X * 6.0, pos + Vec2::X * 6.0], outline);
                    painter.line_segment([pos - Vec2::Y * 6.0, pos + Vec2::Y * 6.0], outline);
                }
            }
        }
    }
}

impl PaintApp {
    /// Paints a layer's default color everywhere in view that has no tile;
    /// tiles carry their own pixels. Gaps are merged into one rectangle per
    /// run of missing tiles in each tile row.
    fn paint_layer_default(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        layer: &Layer,
        (tx0, ty0, tx1, ty1): (i32, i32, i32, i32),
    ) {
        if layer.default[3] == 0 {
            return;
        }
        let [r, g, b, a] = layer.default;
        let color = Color32::from_rgba_unmultiplied(r, g, b, a).gamma_multiply(layer.opacity);
        let mut rows: HashMap<i32, Vec<i32>> = HashMap::new();
        for &(tx, ty) in layer.tiles.keys() {
            if (tx0..=tx1).contains(&tx) && (ty0..=ty1).contains(&ty) {
                rows.entry(ty).or_default().push(tx);
            }
        }
        for ty in ty0..=ty1 {
            let mut present = rows.remove(&ty).unwrap_or_default();
            present.sort_unstable();
            let mut start = tx0;
            for tx in present.into_iter().chain([tx1 + 1]) {
                if tx > start {
                    let gap = IRect {
                        x0: start * TILE,
                        y0: ty * TILE,
                        x1: tx * TILE,
                        y1: (ty + 1) * TILE,
                    };
                    painter.rect_filled(self.screen_rect_of(rect, gap), 0.0, color);
                }
                start = tx + 1;
            }
        }
    }

    fn paint_segments(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        segments: &[canvas::Segment],
        pen: Stroke,
    ) {
        for [a, b] in segments {
            painter.line_segment([self.to_screen(rect, *a), self.to_screen(rect, *b)], pen);
        }
    }
}

/// Adds a vertical slider so a centered parent layout can center it (the
/// slider itself always lays out left-aligned within whatever it is given).
fn centered_slider(ui: &mut egui::Ui, slider: egui::Slider<'_>) -> egui::Response {
    let thickness = ui
        .text_style_height(&egui::TextStyle::Body)
        .max(ui.spacing().interact_size.y);
    let size = Vec2::new(thickness, ui.spacing().slider_width);
    ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Min), |ui| {
        ui.add(slider)
    })
    .inner
}

/// Renders `text` with its first line's top-left corner at `origin`.
fn draw_text(op: &mut PaintOp, layer: &mut Layer, origin: [i32; 2], style: TextStyle, text: &str) {
    let Some(mask) = text::render(style, text) else {
        return;
    };
    let (ox, oy) = (origin[0], origin[1]);
    let area = IRect {
        x0: ox + mask.x,
        y0: oy + mask.y,
        x1: ox + mask.x + mask.width as i32,
        y1: oy + mask.y + mask.height as i32,
    };
    op.apply(layer, area, |fx, fy| {
        mask.at(fx.floor() as i32 - ox, fy.floor() as i32 - oy)
    });
}

/// Draws a small text label with a background next to the pointer.
fn info_label(painter: &egui::Painter, at: InfoAt, text: String) {
    let galley = painter.layout_no_wrap(text, egui::FontId::proportional(13.0), Color32::WHITE);
    let pos = match at {
        InfoAt::Pointer(pointer) => pointer + Vec2::new(16.0, 16.0),
        InfoAt::Top(canvas) => Pos2::new(
            canvas.center().x - galley.size().x / 2.0,
            canvas.top() + 12.0,
        ),
    };
    let bg = Rect::from_min_size(pos, galley.size()).expand(4.0);
    painter.rect_filled(bg, 4.0, Color32::from_black_alpha(190));
    painter.galley(pos, galley, Color32::WHITE);
}

/// Where the size of what's being drawn is shown.
#[derive(Clone, Copy)]
enum InfoAt {
    /// Beside the mouse pointer.
    Pointer(Pos2),
    /// At the top of the canvas: a finger (and the hand behind it) would
    /// cover a label next to it.
    Top(Rect),
}

/// A square toolbar button showing an icon.
/// The width of a collapsed window with this title, as egui lays it out.
fn collapsed_window_width(ctx: &egui::Context, title: &str) -> f32 {
    let style = ctx.global_style();
    let font = egui::TextStyle::Heading.resolve(&style);
    let (text, button) = ctx.fonts_mut(|f| {
        let text = f.layout_no_wrap(title.to_owned(), font.clone(), Color32::WHITE);
        (text.size().x, f.row_height(&font))
    });
    let frame = egui::Frame::window(&style);
    button + style.spacing.item_spacing.x + text + frame.total_margin().sum().x
}

/// The item after `current` in `all`, wrapping around.
fn next_of<T: Copy + PartialEq>(all: &[T], current: T) -> T {
    let i = all.iter().position(|&x| x == current).unwrap_or(0);
    all[(i + 1) % all.len()]
}

/// A menu entry showing its shortcut; closes the menu when clicked.
fn menu_item(ui: &mut egui::Ui, enabled: bool, label: &str, shortcut: &str) -> bool {
    let clicked = ui
        .add_enabled(enabled, egui::Button::new(label).shortcut_text(shortcut))
        .clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// The Buy Me a Coffee cup logo on a small white tile (its dark outline
/// needs a light background), sized like the tool buttons.
fn coffee_button(ui: &mut egui::Ui) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    let texture = icons::png_texture(
        ui.ctx(),
        "bmc_logo",
        include_bytes!("../assets/bmc-logo.png"),
    );
    let tile = rect.shrink(3.0);
    let fill = if resp.hovered() {
        Color32::WHITE
    } else {
        Color32::from_gray(232)
    };
    ui.painter().rect_filled(tile, 4.0, fill);
    let [w, h] = texture.size().map(|v| v as f32);
    let logo = Rect::from_center_size(tile.center(), Vec2::new(w / h * 16.0, 16.0));
    let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    ui.painter().image(texture.id(), logo, uv, Color32::WHITE);
    resp.on_hover_text("Buy me a coffee")
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A toolbar-sized button showing an arrow that points along `direction`.
fn arrow_button(ui: &mut egui::Ui, direction: [i32; 2]) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    let visuals = ui.visuals();
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, 4.0, visuals.widgets.hovered.weak_bg_fill);
    }
    let stroke = Stroke::new(1.5, visuals.text_color());
    let along = Vec2::new(direction[0] as f32, direction[1] as f32);
    let across = Vec2::new(along.y, along.x);
    let tip = rect.center() + along * 7.0;
    ui.painter()
        .line_segment([rect.center() - along * 7.0, tip], stroke);
    for side in [-1.0, 1.0] {
        ui.painter()
            .line_segment([tip, tip - along * 5.0 + across * side * 5.0], stroke);
    }
    resp
}

fn icon_button(ui: &mut egui::Ui, icon: Icon, selected: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    let visuals = ui.visuals();
    let (bg, fg) = if selected {
        (visuals.selection.bg_fill, visuals.selection.stroke.color)
    } else if resp.hovered() {
        (
            visuals.widgets.hovered.weak_bg_fill,
            visuals.widgets.hovered.fg_stroke.color,
        )
    } else {
        (
            Color32::TRANSPARENT,
            visuals.widgets.inactive.fg_stroke.color,
        )
    };
    ui.painter().rect_filled(rect, 4.0, bg);
    icons::paint(ui.painter(), rect.shrink(5.0), icon, fg);
    resp
}

/// A list of kinds (shapes, grid shapes) for a tool button. It opens while
/// the pointer is over the button and stays open while the pointer is over
/// the list. Returns the kind picked.
/// Whether the window is phone-sized in either direction: too narrow for the
/// roomy toolbar, or (a phone held sideways) too short for the side panel
/// with its vertical sliders.
fn is_small_screen(ctx: &egui::Context) -> bool {
    let size = ctx.content_rect().size();
    size.x < 600.0 || size.y < 600.0
}

/// Whether `b`, as read back from the system clipboard, is the image `a`
/// that was put there. Fully transparent pixels may come back with another
/// color, and some clipboards round colors by one step.
fn same_image(a: &Image, b: &Image) -> bool {
    a.width == b.width
        && a.height == b.height
        && a.pixels
            .iter()
            .zip(&b.pixels)
            .all(|(p, q)| (p[3] == 0 && q[3] == 0) || (0..4).all(|i| p[i].abs_diff(q[i]) <= 1))
}

/// Holds the time a tool's menu was last seen open.
fn tool_menu_open_id() -> egui::Id {
    egui::Id::unique("tool_menu_open")
}

fn hover_menu<K: Copy + PartialEq>(
    ui: &mut egui::Ui,
    touch: bool,
    button: &egui::Response,
    title: &str,
    kinds: &[K],
    current: K,
    describe: fn(K) -> (Icon, &'static str),
) -> Option<K> {
    let ctx = ui.ctx().clone();
    let id = button.id.with("hover_menu");
    let rect_id = id.with("rect");
    let mut open = ctx.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let menu_rect = ctx.data(|d| d.get_temp::<Rect>(rect_id));
    let anchor = button.rect;
    let pointer = ctx.input(|i| i.pointer.hover_pos());
    let over = |r: Rect| pointer.is_some_and(|p| r.expand(4.0).contains(p));
    let outside = !over(anchor) && !(open && menu_rect.is_some_and(over));
    if open {
        // Lets the canvas know that a tap now only closes this menu: a tap
        // arrives as a move and then a press, possibly a frame apart, and the
        // move alone can close the menu before the press is seen.
        let now = ctx.input(|i| i.time);
        ctx.data_mut(|d| d.insert_temp(tool_menu_open_id(), now));
    }
    if touch {
        // Nothing hovers on a touch screen: a tap on the button opens the
        // menu, a tap elsewhere closes it.
        if button.clicked() {
            open = true;
        } else if outside && ctx.input(|i| i.pointer.any_pressed()) {
            open = false;
        }
    } else if button.hovered() {
        open = true;
    } else if outside {
        open = false;
    }

    let mut picked = None;
    if open {
        let area = egui::Area::new(id)
            .order(egui::Order::Foreground)
            .fixed_pos(anchor.left_bottom())
            .show(&ctx, |ui| {
                egui::Frame::menu(ui.style()).show(ui, |ui| {
                    ui.label(egui::RichText::new(title).small().weak());
                    for &kind in kinds {
                        let (row, resp) =
                            ui.allocate_exact_size(Vec2::new(140.0, 26.0), Sense::click());
                        let visuals = ui.visuals();
                        if kind == current || resp.hovered() {
                            let fill = if kind == current {
                                visuals.selection.bg_fill
                            } else {
                                visuals.widgets.hovered.weak_bg_fill
                            };
                            ui.painter().rect_filled(row, 4.0, fill);
                        }
                        let text_color = visuals.text_color();
                        let icon_rect =
                            Rect::from_min_size(row.min + Vec2::new(4.0, 3.0), Vec2::splat(20.0));
                        let (icon, label) = describe(kind);
                        icons::paint(ui.painter(), icon_rect, icon, text_color);
                        ui.painter().text(
                            row.left_center() + Vec2::new(30.0, 0.0),
                            Align2::LEFT_CENTER,
                            label,
                            egui::FontId::proportional(14.0),
                            text_color,
                        );
                        if resp.clicked() {
                            picked = Some(kind);
                        }
                    }
                });
            });
        ctx.data_mut(|d| d.insert_temp(rect_id, area.response.rect));
    }
    if picked.is_some() {
        open = false;
    }
    ctx.data_mut(|d| d.insert_temp(id, open));
    picked
}

fn shape_icon(kind: ShapeKind) -> Icon {
    match kind {
        ShapeKind::Rectangle => Icon::Rectangle,
        ShapeKind::Ellipse => Icon::Ellipse,
        ShapeKind::Triangle => Icon::Triangle,
        ShapeKind::NGon => Icon::NGon,
        ShapeKind::Line => Icon::Line,
        ShapeKind::Arrow => Icon::Arrow,
        ShapeKind::Polyline => Icon::Polyline,
    }
}

/// Center of the pixel under `p`, so 1 px lines land on whole pixels.
fn pixel_center(p: [f32; 2]) -> [f32; 2] {
    [p[0].floor() + 0.5, p[1].floor() + 0.5]
}

/// Length and angle of a line, for the label next to the pointer.
fn line_info(a: [f32; 2], b: [f32; 2]) -> String {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    // Angles count counter-clockwise from the right, as on paper.
    // Round first so 359.6° shows as 0°, and `+ 0.0` turns -0 into 0.
    let angle = (-dy).atan2(dx).to_degrees().round().rem_euclid(360.0) + 0.0;
    format!("{:.0} px, {angle:.0}°", dx.hypot(dy))
}

fn grid_icon(kind: GridKind) -> Icon {
    match kind {
        GridKind::Rectangle => Icon::Grid,
        GridKind::Triangle => Icon::TriangleGrid,
        GridKind::Hexagon => Icon::HexagonGrid,
    }
}

/// Fills `rect` with `color`; the clear color is shown as white with a red slash.
fn swatch(painter: &egui::Painter, rect: Rect, color: Color32) {
    if color == Color32::TRANSPARENT {
        painter.rect_filled(rect, 2.0, Color32::WHITE);
        painter.line_segment(
            [rect.left_bottom(), rect.right_top()],
            Stroke::new(2.0, Color32::from_rgb(220, 40, 40)),
        );
    } else {
        painter.rect_filled(rect, 2.0, color);
    }
}

/// Draws a closed selection outline through screen points.
fn marching_ants_polygon(painter: &egui::Painter, corners: &[Pos2]) {
    let mut pts = corners.to_vec();
    pts.push(corners[0]);
    painter.add(Shape::line(pts.clone(), Stroke::new(1.0, Color32::WHITE)));
    painter.extend(Shape::dashed_line(
        &pts,
        Stroke::new(1.0, Color32::BLACK),
        4.0,
        4.0,
    ));
}

/// Draws transform handles: a round rotate handle on a stalk, diamonds for
/// skew, squares for scale and a crosshair for the pivot.
fn paint_handles(painter: &egui::Painter, handles: &[(Handle, Pos2)]) {
    let fill = Color32::WHITE;
    let line = Stroke::new(1.0, Color32::from_gray(60));
    let top = handles
        .iter()
        .find(|(h, _)| *h == Handle::SkewTop)
        .map(|(_, p)| *p);
    for &(handle, at) in handles {
        if handle == Handle::Rotate {
            if let Some(top) = top {
                painter.line_segment([top, at], line);
            }
            painter.circle(at, 5.5, fill, line);
        } else if handle == Handle::Pivot {
            // Dark over light so it shows on any content.
            for (width, color) in [(3.0, fill), (1.0, line.color)] {
                let stroke = Stroke::new(width, color);
                painter.circle_stroke(at, 4.5, stroke);
                for d in [Vec2::X, Vec2::Y] {
                    painter.line_segment([at - d * 8.0, at - d * 2.0], stroke);
                    painter.line_segment([at + d * 2.0, at + d * 8.0], stroke);
                }
            }
        } else if let Handle::Scale(_) = handle {
            let r = Rect::from_center_size(at, Vec2::splat(8.0));
            painter.rect(r, 1.0, fill, line, egui::StrokeKind::Middle);
        } else {
            let r = 5.0;
            painter.add(Shape::convex_polygon(
                vec![
                    at + Vec2::new(0.0, -r),
                    at + Vec2::new(r, 0.0),
                    at + Vec2::new(0.0, r),
                    at + Vec2::new(-r, 0.0),
                ],
                fill,
                line,
            ));
        }
    }
}

/// Draws a selection outline visible on both light and dark content.
fn marching_ants(painter: &egui::Painter, r: Rect) {
    let pts = [
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        r.left_bottom(),
        r.left_top(),
    ];
    painter.add(Shape::line(pts.to_vec(), Stroke::new(1.0, Color32::WHITE)));
    painter.extend(Shape::dashed_line(
        &pts,
        Stroke::new(1.0, Color32::BLACK),
        4.0,
        4.0,
    ));
}

/// Draws a layer preview over a checkerboard; returns its click response.
fn layer_thumbnail(
    ui: &mut egui::Ui,
    tex: Option<egui::TextureId>,
    active: bool,
) -> egui::Response {
    let size = 44.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 0.0, Color32::from_gray(200));
    let cell = size / 6.0;
    for y in 0..6 {
        for x in 0..6 {
            if (x + y) % 2 == 0 {
                let min = rect.min + Vec2::new(x as f32, y as f32) * cell;
                p.rect_filled(
                    Rect::from_min_size(min, Vec2::splat(cell)),
                    0.0,
                    Color32::from_gray(245),
                );
            }
        }
    }
    if let Some(tex) = tex {
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        p.image(tex, rect, uv, Color32::WHITE);
    }
    let stroke = if active {
        Stroke::new(2.0, ui.visuals().selection.bg_fill)
    } else {
        Stroke::new(1.0, Color32::from_gray(90))
    };
    p.rect_stroke(rect, 0.0, stroke, egui::StrokeKind::Inside);
    resp
}

fn image_from_egui(img: &ColorImage) -> Image {
    Image {
        width: img.size[0],
        height: img.size[1],
        pixels: img
            .pixels
            .iter()
            .map(|c| c.to_srgba_unmultiplied())
            .collect(),
    }
}

/// Uploads an image as textures of at most `CHUNK`×`CHUNK` pixels.
fn image_chunks(ctx: &egui::Context, image: &Image) -> Vec<(IRect, TextureHandle)> {
    let mut chunks = Vec::new();
    for y0 in (0..image.height).step_by(CHUNK) {
        for x0 in (0..image.width).step_by(CHUNK) {
            let (w, h) = (CHUNK.min(image.width - x0), CHUNK.min(image.height - y0));
            let mut rgba = Vec::with_capacity(w * h * 4);
            for y in y0..y0 + h {
                let row = &image.pixels[y * image.width + x0..y * image.width + x0 + w];
                rgba.extend_from_slice(row.as_flattened());
            }
            let tex = ctx.load_texture(
                format!("paste-{x0}-{y0}"),
                ColorImage::from_rgba_unmultiplied([w, h], &rgba),
                TEXTURE_OPTIONS,
            );
            let r = IRect {
                x0: x0 as i32,
                y0: y0 as i32,
                x1: (x0 + w) as i32,
                y1: (y0 + h) as i32,
            };
            chunks.push((r, tex));
        }
    }
    chunks
}
