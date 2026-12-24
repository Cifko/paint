<p align="center">
  <img src="assets/icons/128.png" width="96" alt="Paint icon">
</p>

<h1 align="center">Paint</h1>

<p align="center">
  A simple paint tool, not a Photoshop: fast to load, easy to use.<br>
  Written in Rust with <a href="https://github.com/emilk/egui">egui/eframe</a>, for Windows, Linux and macOS.
</p>

| Windows | Ubuntu |
| --- | --- |
| ![Paint on Windows](docs/screenshots/windows.png) | ![Paint on Ubuntu](docs/screenshots/ubuntu.png) |

## Features

- **Infinite canvas.** Paint anywhere, pan and zoom freely. 100% zoom is pixel for
  pixel with the screen, also on displays with OS scaling (e.g. 150% on Windows), so a
  pasted screenshot comes out exactly its real size.
- **Tools.** Brush, Eraser, Flood fill, Shapes (rectangle, ellipse, triangle, regular
  n-gon, line, arrow and polyline; outlined or filled), Grid (rectangles, triangles or
  hexagons), rectangle Select and Text.
- **Smooth strokes.** Brush and eraser strokes curve through the mouse positions, so
  fast strokes stay round even with a 125 Hz mouse (can be turned off in Settings).
- **Two colors, like MS Paint.** The left mouse button paints with color 1, the right
  one with color 2. The last palette swatch, **Clear**, makes Fill, Brush, shapes and
  Text erase instead.
- **Layers** with previews: add, delete, reorder, hide, rename and set their opacity.
  **File → Open as new layer** and **Edit → Paste to new layer** put an image on a layer
  of its own.
- **Transform** the selection or a pasted image right on the canvas: move, rotate,
  scale, skew, mirror and turn by 90°.
- **Copy and paste** with the system clipboard, e.g. a partial screenshot from the
  Snipping Tool. Color 2 (white by default) can be made transparent when pasting.
  What you copy or cut in Paint is pasted back in the same place (handy for moving it
  to another layer); images from elsewhere appear under the pointer.
- **Smart fill.** Filling around a shape changes the background color all the way to
  infinity, while enclosed areas keep their look.
- **Open and save** PNG, JPEG and BMP, or drag a file onto the window.
- **Undo and redo** for everything, including layer changes.
- **Compact window.** The toolbar, with its File / Edit / View menus, is also the
  title bar, like in VS Code.
- **Built-in help.** **File → Help & About** explains the gestures or shortcuts for the
  device you're on.
- **Configurable.** Every shortcut can be rebound, and the starting size, opacity,
  font, colors and more can be changed in Settings.

<table>
  <tr>
    <td align="center" width="50%">
      <img src="docs/screenshots/transform.png" alt="Rotating a selection with its handles"><br>
      <sub>Rotate, scale and skew with handles on the canvas</sub>
    </td>
    <td align="center" width="50%">
      <img src="docs/screenshots/color-picker.png" alt="The color picker in HSV mode"><br>
      <sub>Color picker with RGB, HSV or hex values</sub><br><br>
      <img src="docs/screenshots/shapes-menu.png" alt="The shapes menu"><br>
      <sub>Hover a tool to pick its kind</sub>
    </td>
  </tr>
</table>

## Getting started

**In the browser:** open <https://cifko.github.io/paint/>. Nothing to install, and
nothing is uploaded: Paint runs entirely in the page. A few things work differently
there:
- **Open** uses the browser's file picker (or drop a file on the page), and **Save**
  downloads the image after asking for its name.
- **New** is `Alt+N` and **back to 100%** is `Alt+0`, because browsers keep `Ctrl+N` and
  `Ctrl+1` for themselves.
- Pasting images with `Ctrl+V` works everywhere; **Edit → Paste** needs the browser's
  permission to read the clipboard.
- The window buttons and the title bar belong to the browser.

**On a phone or tablet:** the same page works with touch.
- One finger draws; two fingers pan and zoom.
- **Snap** in the toolbar stands in for holding `Shift`: squares and circles, angle steps,
  keeping proportions.
- Tap the shape or grid tool to open its menu of kinds.
- The Layers panel starts collapsed on a small screen; tap its title to open it.
- On a small screen the tool's options (size, opacity, …) are a row in the top bar
  instead of a panel over the canvas, and sizes are shown at the top of the canvas
  rather than under your finger.
- Long-press a palette color to make it color 2. To paint with color 2, swap the two
  colors with the ⇄ button next to them.
- The grid can be dragged out: drag once for the size of a cell, then drag again for
  the size of the whole grid.

**On your computer:** ready-made builds for Windows, Linux and macOS are on the
[Releases](https://github.com/cifko/paint/releases) page. The macOS app isn't signed,
so macOS may refuse to open it at first: right-click it and choose **Open**, or run
`xattr -dr com.apple.quarantine Paint.app`.

To build it yourself, you need Rust 1.95 or newer ([rustup](https://rustup.rs)):

```sh
cargo run --release
# or open an image right away
cargo run --release -- picture.png
```

On Linux you may need the usual windowing libraries, e.g. on Debian/Ubuntu:

```sh
sudo apt install libxkbcommon-x11-0 libx11-6 libxcursor1 libxrandr2 libxi6 libwayland-client0
```

## Controls

These are the default shortcuts. Each one can be changed in **Settings → Keyboard
shortcuts**: click it and press the new keys. On macOS, `Ctrl` is `Cmd` and `Alt` is
`Option`.

| Action | Input |
| --- | --- |
| Paint / use the tool | Left mouse button (color 1), right mouse button (color 2) |
| Brush / Eraser / Fill | `B` / `E` / `G` |
| Shape / Grid / Select / Text | `S` / `H` / `M` / `T` |
| Next shape or grid kind | Press `S` / `H` again |
| Rectangle / Ellipse / N-gon / Line / Arrow / Polyline | `R` / `C` / `N` / `L` / `A` / `P` |
| Square, circle, regular shape; lines in 45° steps | Hold `Shift` while drawing |
| Change the brush size | Hold `Alt` and drag left/right or scroll |
| Swap color 1 and 2 | `X` |
| Pan | Middle mouse drag, or `Space` + left drag |
| Zoom | Mouse wheel or pinch, around the cursor |
| Fit everything into the window (up to 100%) / back to 100% | `Ctrl+0` / `Ctrl+1` |
| Select everything that's painted | `Ctrl+A` |
| Copy (active layer) / copy all visible layers | `Ctrl+C` / `Ctrl+Shift+C` |
| Cut / delete the selection | `Ctrl+X` / `Delete` |
| Paste an image from the clipboard | `Ctrl+V` |
| Move a selection or pasted piece by 1 px / turn it by 1° | Arrow keys / `Shift` + arrow keys |
| Place / cancel a pasted or moved piece | `Enter` or click outside it / `Esc` |
| Undo / redo | `Ctrl+Z` / `Ctrl+Shift+Z` or `Ctrl+Y` |
| New / open / save / save as | `Ctrl+N` / `Ctrl+O` / `Ctrl+S` / `Ctrl+Shift+S` |

### Using the tools

**Colors.** Left-click a palette swatch to set color 1, right-click it to set color 2.
Double-click a swatch to change that palette color; your palette is saved with the
settings, and each color (or the whole palette, in Settings) can be reset.
Click either color in the toolbar to open the picker, which shows RGB, HSV or hex
values.

**Shapes.** Hover the shape button and pick a kind from its menu, or press `S` to
step through them. Drag from corner to corner for a rectangle, ellipse or triangle,
or from end to end for a line or an arrow (the arrow points where you let go). The side panel switches between outlined and filled.
- **N-gon:** set the number of sides (3–20) in the side panel. Click where the first
  vertex goes, then click where the vertex halfway around goes (vertex n/2, rounded
  down). The polygon turns with the mouse, and `Shift` snaps the turn to 15° steps
  (the step can be changed in Settings).
- **Polyline:** click to add points. Double-click or press `Enter` to finish, or click
  the first point to close the shape. `Ctrl+Z` removes the last point.

**Grid.** Pick rectangles, triangles or hexagons from the grid button's menu. Click
where the grid starts, size one cell and click, then size the whole grid and click
again (or drag for each of the two sizes). As many whole cells as fit are drawn: a 3×7 cell in a 10×20 area gives 3×2
cells. The count is shown while you move.

**Text.** Click where the text starts and type, like in a text editor. There's no
box: `Enter` starts a new line, and the arrow keys, Home and End move the caret.
`Esc`, a click elsewhere or another tool places the text. The size slider sets the
font size, and the font is chosen in the side panel.

**Selection and pasted images.** Drag inside the selection to move its pixels. Pasted
images float above the active layer until they're placed. Around either one:
- the crosshair in the middle is the pivot: the point that stays in place while the
  piece is rotated, scaled, skewed or mirrored. Drag it anywhere, also outside the
  piece (`Shift` snaps it to the center, a corner or the middle of an edge);
- the round handle on top rotates it (`Shift` snaps to 15° steps; the step can be
  changed in **Settings → Drawing & pasting**);
- the corner squares scale it (`Shift` keeps the proportions). To keep one corner in
  place, put the pivot on it;
- the edge diamonds skew it;
- the bar below mirrors it or turns it by 90°;
- the arrow keys move it one pixel at a time, and `Shift` + arrow turns it by 1° around
  the pivot (on a touch screen the bar has arrow buttons for moving).

While a piece is still floating, **Undo** and **Redo** step through what you did to it
(move, rotate, scale, skew, mirror); once nothing is left, Undo takes back the paste or
lift itself. The same goes for a grid or n-gon in progress: Undo goes back one step.

**Fill.** Filling an enclosed area paints it. Filling the open area around shapes
changes the layer's background everywhere, out to infinity, while enclosed areas stay
as they are: draw a circle, fill outside it with red, and the inside stays white.
Filling with Clear erases instead.

**Saving.** Saving flattens the visible layers and crops to what's drawn. PNG keeps
transparency; JPEG and BMP get a white background.

### Window

The toolbar is the title bar: drag its empty space to move the window, and
double-click it to maximize. On Windows and Linux it has its own minimize, maximize
and close buttons, and the window edges resize it. To use the system title bar
instead, turn it on in **Settings → Window**. On macOS the window keeps its own
buttons, drawn over the toolbar's left end.

### App icon

- **Windows:** the icon is built into `paint.exe`.
- **Linux:** docks and taskbars take the icon from a desktop entry, so Paint installs
  one on startup: `~/.local/share/applications/paint.desktop`, plus icons under
  `~/.local/share/icons/hicolor/`. It points at the program you ran and is updated if
  that moves. This also adds Paint to the app launcher and to "Open with" for images.
- **macOS:** the Dock shows the icon while Paint runs. For a `Paint.app` you can put in
  Applications, run `scripts/bundle-macos.sh` on a Mac. CI also builds it, as the
  `Paint-macos` artifact of each macOS run.

## Development

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt
```

| File | Contents |
| --- | --- |
| `src/main.rs` | Window setup |
| `src/app.rs` | The UI: toolbar, side panels, canvas input and drawing |
| `src/canvas.rs` | Tiled infinite layers, shape drawing, flood fill, copy and paste |
| `src/floating.rs` | Pasted and lifted pieces, and their transform handles |
| `src/history.rs` | Undo and redo |
| `src/file.rs` | Opening and saving images |
| `src/color_picker.rs` | The color picker |
| `src/text.rs` | Fonts, text layout and editing |
| `src/shortcuts.rs` | Rebindable keyboard shortcuts |
| `src/settings.rs` | Settings, saved between runs |
| `src/platform.rs` | What differs between desktop and browser: files and the clipboard |
| `src/help.rs` | The Help & About window, adapted to the device |
| `src/titlebar.rs` | The toolbar as the title bar: moving, resizing, window buttons |
| `src/desktop.rs` | The Linux desktop entry and icons |

The Windows screenshot above is taken by the `Screenshots` workflow: it opens
`docs/screenshots/demo.png` in a release build on a Windows runner and attaches the
capture to the run as the `windows-screenshot` artifact, to download and commit as
`docs/screenshots/windows.png`.

### Browser version

The browser version is the same code compiled to WebAssembly; `src/platform.rs` holds
what differs (files and the clipboard). To try it locally, install
[Trunk](https://trunkrs.dev) and the wasm target, then run `trunk serve`:

```sh
rustup target add wasm32-unknown-unknown
cargo install --locked trunk
trunk serve            # http://localhost:8080
```

The **Web** workflow builds it and publishes it with GitHub Pages on every push to
`main`. Pages has to be turned on once: repository **Settings → Pages → Source:
GitHub Actions**.

### Releasing

Run the **Release** workflow from the Actions tab (**Run workflow**). Enter the version
(e.g. `0.2.0`) or leave it empty to use the one in `Cargo.toml`. It builds Windows,
Linux and macOS (Apple Silicon and Intel) packages and creates the `v<version>`
release with them attached and notes generated from the commits. It's a draft unless
you untick **draft**, so you can check it and publish it from the Releases page.

<p align="center">
  <a href="https://www.buymeacoffee.com/cifko"><img src="https://cdn.buymeacoffee.com/buttons/v2/default-yellow.png" alt="Buy Me A Coffee" height="40"></a>
</p>
