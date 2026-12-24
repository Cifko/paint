//! A floating piece – a pasted image or a lifted selection – that can be
//! moved, rotated, scaled, skewed and mirrored before it's placed onto a layer.

use eframe::egui::TextureHandle;

use crate::canvas::{self, IDENTITY, IRect, Image, LayerId, Matrix, Rgba, TileKey};

/// Tiles as they were before an edit, for undo.
pub type TileUndo = Vec<(TileKey, Option<Vec<Rgba>>)>;

/// Transform handles drawn around a floating piece or selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    Rotate,
    SkewTop,
    SkewBottom,
    SkewLeft,
    SkewRight,
    /// A corner, by index into [`Frame::corners`]: scales with the opposite
    /// corner fixed.
    Scale(usize),
    /// The point that stays in place while the piece is rotated, scaled,
    /// skewed or mirrored.
    Pivot,
}

/// Local directions of the corners, in [`Frame::corners`] order.
const CORNER_SIGNS: [[f32; 2]; 4] = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];

/// Screen distance of the rotate handle beyond the top edge.
const ROTATE_HANDLE_OFFSET: f32 = 28.0;

pub struct Floating {
    /// The pixels as pasted or lifted.
    source: Image,
    /// `source` with the transparent color keyed out.
    keyed: Image,
    /// The color made transparent, if any.
    pub transparent: Option<[u8; 3]>,
    /// Pasted images can key out a color; lifted selections keep theirs.
    pub keyable: bool,
    /// Rotation, scale, skew and mirroring applied around the center.
    pub matrix: Matrix,
    /// What will be placed: `keyed` transformed by `matrix`.
    pub image: Image,
    /// Canvas position of the center.
    pub center: [f32; 2],
    /// The pivot of all transforms, relative to the center of the
    /// untransformed piece, so it moves, scales and turns along with it.
    pub pivot: [f32; 2],
    /// GPU textures for `image`, split so no texture exceeds GPU limits.
    pub chunks: Vec<(IRect, TextureHandle)>,
    /// For a lifted selection: its layer and the pixels from before lifting,
    /// so cancelling can put them back and placing can be undone in one step.
    pub lifted: Option<(LayerId, TileUndo)>,
    /// Where the piece was before each change made to it since it started
    /// floating, for undoing them one by one; and the changes undone, for
    /// redoing them.
    undo: Vec<Pose>,
    redo: Vec<Pose>,
    /// Where the piece was when the change in progress began.
    changing: Option<Pose>,
}

/// How a floating piece is transformed and where it is.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    matrix: Matrix,
    center: [f32; 2],
    pivot: [f32; 2],
}

impl Floating {
    fn new(source: Image, x: i32, y: i32) -> Self {
        let center = [
            x as f32 + source.width as f32 / 2.0,
            y as f32 + source.height as f32 / 2.0,
        ];
        Self {
            keyed: source.clone(),
            image: source.clone(),
            source,
            transparent: None,
            keyable: false,
            matrix: IDENTITY,
            center,
            pivot: [0.0, 0.0],
            chunks: Vec::new(),
            lifted: None,
            undo: Vec::new(),
            redo: Vec::new(),
            changing: None,
        }
    }

    pub fn pasted(image: Image, x: i32, y: i32, transparent: Option<[u8; 3]>) -> Self {
        let mut f = Self::new(image, x, y);
        f.keyable = true;
        f.set_transparent(transparent);
        f
    }

    /// An image from a file: shown as it is, without keying out a color.
    pub fn opened(image: Image, x: i32, y: i32) -> Self {
        Self::new(image, x, y)
    }

    pub fn lifted(image: Image, x: i32, y: i32, layer: LayerId, undo: TileUndo) -> Self {
        let mut f = Self::new(image, x, y);
        f.lifted = Some((layer, undo));
        f
    }

    pub fn set_transparent(&mut self, key: Option<[u8; 3]>) {
        if !self.keyable || key == self.transparent {
            return;
        }
        self.transparent = key;
        self.keyed = match key {
            Some(key) => canvas::color_to_transparent(&self.source, key),
            None => self.source.clone(),
        };
        self.rebuild();
    }

    fn pose(&self) -> Pose {
        Pose {
            matrix: self.matrix,
            center: self.center,
            pivot: self.pivot,
        }
    }

    fn set_pose(&mut self, pose: Pose) {
        self.set_matrix(pose.matrix);
        self.center = pose.center;
        self.pivot = pose.pivot;
    }

    /// Call before moving or transforming the piece (e.g. when a drag starts)…
    pub fn begin_change(&mut self) {
        // Closes a change still open (a run of nudges) as its own step.
        self.end_change();
        self.changing = Some(self.pose());
    }

    /// Moves the piece by whole pixels. A run of nudges is one undo step,
    /// closed by the next other change.
    pub fn nudge(&mut self, dx: i32, dy: i32) {
        if self.changing.is_none() {
            self.changing = Some(self.pose());
        }
        self.center[0] += dx as f32;
        self.center[1] += dy as f32;
    }

    /// Turns the piece around its pivot by a small angle (clockwise when
    /// positive). Part of the same undo step as a run of nudges.
    pub fn nudge_rotation(&mut self, degrees: f32) {
        if self.changing.is_none() {
            self.changing = Some(self.pose());
        }
        let fixed = self.frame().pivot_point();
        self.set_matrix(canvas::mat_mul(
            canvas::rotation(degrees.to_radians()),
            self.matrix,
        ));
        let v = canvas::mat_apply(self.matrix, self.pivot);
        self.center = [fixed[0] - v[0], fixed[1] - v[1]];
    }

    /// …and when that's done: the change becomes one undo step.
    pub fn end_change(&mut self) {
        if let Some(before) = self.changing.take()
            && before != self.pose()
        {
            self.undo.push(before);
            self.redo.clear();
        }
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Takes back the last change made to the piece. Returns whether there
    /// was one.
    pub fn undo(&mut self) -> bool {
        self.end_change();
        let Some(before) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.pose());
        self.set_pose(before);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(after) = self.redo.pop() else {
            return false;
        };
        self.undo.push(self.pose());
        self.set_pose(after);
        true
    }

    pub fn set_matrix(&mut self, m: Matrix) {
        if m == self.matrix || canvas::mat_inverse(m).is_none() {
            return;
        }
        self.matrix = m;
        self.rebuild();
    }

    fn rebuild(&mut self) {
        self.image = canvas::transform_image(&self.keyed, self.matrix);
        self.chunks.clear();
    }

    /// Top-left pixel of `image`.
    pub fn x(&self) -> i32 {
        (self.center[0] - self.image.width as f32 / 2.0).round() as i32
    }

    pub fn y(&self) -> i32 {
        (self.center[1] - self.image.height as f32 / 2.0).round() as i32
    }

    /// Bounding box of what will be placed.
    pub fn rect(&self) -> IRect {
        IRect {
            x0: self.x(),
            y0: self.y(),
            x1: self.x() + self.image.width as i32,
            y1: self.y() + self.image.height as i32,
        }
    }

    pub fn frame(&self) -> Frame {
        Frame {
            center: self.center,
            matrix: self.matrix,
            size: [self.source.width as f32, self.source.height as f32],
            pivot: self.pivot,
        }
    }
}

/// The (possibly rotated or skewed) box that transform handles sit on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub center: [f32; 2],
    pub matrix: Matrix,
    /// Untransformed width and height.
    pub size: [f32; 2],
    /// The pivot of all transforms, relative to the untransformed center.
    pub pivot: [f32; 2],
}

impl Frame {
    /// The frame of an untransformed selection.
    pub fn of_rect(r: IRect) -> Self {
        Self {
            center: [(r.x0 + r.x1) as f32 / 2.0, (r.y0 + r.y1) as f32 / 2.0],
            matrix: IDENTITY,
            size: [r.width() as f32, r.height() as f32],
            pivot: [0.0, 0.0],
        }
    }

    /// Canvas position of a point given relative to the untransformed center.
    fn point(&self, local: [f32; 2]) -> [f32; 2] {
        let v = canvas::mat_apply(self.matrix, local);
        [self.center[0] + v[0], self.center[1] + v[1]]
    }

    /// Corners, clockwise from the top-left.
    pub fn corners(&self) -> [[f32; 2]; 4] {
        let [w, h] = [self.size[0] / 2.0, self.size[1] / 2.0];
        CORNER_SIGNS.map(|[sx, sy]| self.point([sx * w, sy * h]))
    }

    pub fn contains(&self, p: [f32; 2]) -> bool {
        let Some(inv) = canvas::mat_inverse(self.matrix) else {
            return false;
        };
        let l = canvas::mat_apply(inv, [p[0] - self.center[0], p[1] - self.center[1]]);
        l[0].abs() <= self.size[0] / 2.0 && l[1].abs() <= self.size[1] / 2.0
    }

    /// Where each handle is, in canvas coordinates. `scale` is screen points
    /// per canvas pixel, so the rotate handle keeps its distance on screen.
    pub fn handles(&self, scale: f32) -> [(Handle, [f32; 2]); 10] {
        let [w, h] = [self.size[0] / 2.0, self.size[1] / 2.0];
        let top = self.point([0.0, -h]);
        let (dx, dy) = (top[0] - self.center[0], top[1] - self.center[1]);
        let len = dx.hypot(dy);
        let dir = if len > 1e-3 {
            [dx / len, dy / len]
        } else {
            [0.0, -1.0]
        };
        let off = ROTATE_HANDLE_OFFSET / scale;
        let corners = self.corners();
        [
            (
                Handle::Rotate,
                [top[0] + dir[0] * off, top[1] + dir[1] * off],
            ),
            (Handle::SkewTop, top),
            (Handle::SkewBottom, self.point([0.0, h])),
            (Handle::SkewLeft, self.point([-w, 0.0])),
            (Handle::SkewRight, self.point([w, 0.0])),
            (Handle::Scale(0), corners[0]),
            (Handle::Scale(1), corners[1]),
            (Handle::Scale(2), corners[2]),
            (Handle::Scale(3), corners[3]),
            (Handle::Pivot, self.pivot_point()),
        ]
    }

    /// Canvas position of the pivot.
    pub fn pivot_point(&self) -> [f32; 2] {
        self.point(self.pivot)
    }

    /// The frame after dragging `handle` from `start` to `now` (canvas
    /// points), starting from this one. Rotating, scaling and skewing all
    /// happen around the pivot. With `snap` (an angle in degrees), rotation
    /// moves in steps of that angle,
    /// scaling keeps the proportions and the pivot snaps to the center,
    /// corners and edge middles.
    pub fn drag(&self, handle: Handle, start: [f32; 2], now: [f32; 2], snap: Option<f32>) -> Frame {
        if handle == Handle::Pivot {
            return Frame {
                pivot: self.pivot_at(now, snap.is_some()),
                ..*self
            };
        }
        // Every transform keeps the pivot where it is on the canvas.
        let fixed = self.pivot_point();
        let matrix = self.drag_matrix(handle, start, now, snap);
        let v = canvas::mat_apply(matrix, self.pivot);
        Frame {
            matrix,
            center: [fixed[0] - v[0], fixed[1] - v[1]],
            ..*self
        }
    }

    /// The pivot (in the box's own coordinates) for canvas point `p`.
    fn pivot_at(&self, p: [f32; 2], snap: bool) -> [f32; 2] {
        let Some(inv) = canvas::mat_inverse(self.matrix) else {
            return self.pivot;
        };
        let local = canvas::mat_apply(inv, [p[0] - self.center[0], p[1] - self.center[1]]);
        if !snap {
            return local;
        }
        let [w, h] = [self.size[0] / 2.0, self.size[1] / 2.0];
        let mut anchors = Vec::with_capacity(9);
        for y in [-h, 0.0, h] {
            for x in [-w, 0.0, w] {
                anchors.push([x, y]);
            }
        }
        let dist = |a: &[f32; 2]| (a[0] - local[0]).hypot(a[1] - local[1]);
        anchors
            .into_iter()
            .min_by(|a, b| dist(a).total_cmp(&dist(b)))
            .unwrap_or(local)
    }

    /// Scales around the pivot so corner `corner` follows `now`. An axis on
    /// which the corner is level with the pivot can't be scaled by it.
    fn scale_corner(&self, corner: usize, now: [f32; 2], keep_aspect: bool) -> Matrix {
        let m0 = self.matrix;
        let Some(inv) = canvas::mat_inverse(m0) else {
            return m0;
        };
        let [sx, sy] = CORNER_SIGNS[corner];
        let [w, h] = [self.size[0].max(1.0) / 2.0, self.size[1].max(1.0) / 2.0];
        let fixed = self.pivot_point();
        // The corner relative to the pivot, in the box's own axes: where it
        // is dragged to, and where it is on the unscaled box.
        let d = canvas::mat_apply(inv, [now[0] - fixed[0], now[1] - fixed[1]]);
        let span = [sx * w - self.pivot[0], sy * h - self.pivot[1]];
        let factor = |d: f32, span: f32| if span.abs() < 0.5 { 1.0 } else { d / span };
        let (mut kx, mut ky) = (factor(d[0], span[0]), factor(d[1], span[1]));
        let diagonal = span[0] * span[0] + span[1] * span[1];
        if keep_aspect && diagonal >= 0.25 {
            // Project onto the pivot-to-corner line: one factor for both axes.
            let k = (d[0] * span[0] + d[1] * span[1]) / diagonal;
            (kx, ky) = (k, k);
        }
        // Keep at least a pixel; dragging past the pivot mirrors.
        let at_least = |k: f32, side: f32| {
            let min = 1.0 / side;
            if k.abs() < min { min.copysign(k) } else { k }
        };
        let (kx, ky) = (at_least(kx, 2.0 * w), at_least(ky, 2.0 * h));
        canvas::mat_mul(m0, [kx, 0.0, 0.0, ky])
    }

    fn drag_matrix(
        &self,
        handle: Handle,
        start: [f32; 2],
        now: [f32; 2],
        snap: Option<f32>,
    ) -> Matrix {
        let m0 = self.matrix;
        let (dx, dy) = (now[0] - start[0], now[1] - start[1]);
        let [w, h] = [self.size[0].max(1.0) / 2.0, self.size[1].max(1.0) / 2.0];
        // The shear that slides an edge `along` when it is `distance` from
        // the pivot. An edge through the pivot can't slide.
        let shear = |along: f32, distance: f32| {
            if distance.abs() < 0.5 {
                0.0
            } else {
                along / distance
            }
        };
        match handle {
            Handle::Rotate => {
                let c = self.pivot_point();
                let a0 = (start[1] - c[1]).atan2(start[0] - c[0]);
                let a1 = (now[1] - c[1]).atan2(now[0] - c[0]);
                let mut delta = a1 - a0;
                if let Some(degrees) = snap {
                    let step = degrees.max(0.1).to_radians();
                    delta = (delta / step).round() * step;
                }
                canvas::mat_mul(canvas::rotation(delta), m0)
            }
            Handle::SkewTop | Handle::SkewBottom => {
                // Slide the edge along the box's own horizontal axis.
                let a = canvas::mat_apply(m0, [1.0, 0.0]);
                let along = (dx * a[0] + dy * a[1]) / (a[0] * a[0] + a[1] * a[1]).max(1e-6);
                let edge = if handle == Handle::SkewTop { -h } else { h };
                canvas::mat_mul(m0, [1.0, shear(along, edge - self.pivot[1]), 0.0, 1.0])
            }
            Handle::SkewLeft | Handle::SkewRight => {
                let b = canvas::mat_apply(m0, [0.0, 1.0]);
                let along = (dx * b[0] + dy * b[1]) / (b[0] * b[0] + b[1] * b[1]).max(1e-6);
                let edge = if handle == Handle::SkewLeft { -w } else { w };
                canvas::mat_mul(m0, [1.0, 0.0, shear(along, edge - self.pivot[0]), 1.0])
            }
            Handle::Scale(corner) => self.scale_corner(corner, now, snap.is_some()),
            Handle::Pivot => unreachable!("handled in drag"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> Frame {
        Frame::of_rect(IRect {
            x0: 0,
            y0: 0,
            x1: 100,
            y1: 50,
        })
    }

    #[test]
    fn rotate_handle_turns_around_center() {
        let f = frame();
        let start = f.handles(1.0)[0].1;
        // Drag the handle (above the center) to the right of the center: 90°.
        let m = f.drag(Handle::Rotate, start, [150.0, 25.0], None).matrix;
        let r = canvas::rotation(std::f32::consts::FRAC_PI_2);
        assert!(m.iter().zip(r).all(|(a, b)| (a - b).abs() < 1e-4), "{m:?}");
        // Snapping rounds a ~5° turn to the nearest 15° step: none.
        let m = f
            .drag(Handle::Rotate, [50.0, -100.0], [60.0, -100.0], Some(15.0))
            .matrix;
        assert!(
            m.iter().zip(IDENTITY).all(|(a, b)| (a - b).abs() < 1e-4),
            "{m:?}"
        );
    }

    #[test]
    fn rotation_snaps_to_the_given_step() {
        let f = frame();
        // A ~39° turn (from straight up) snaps to 45° with a 45° step, and
        // to 40° with a 10° step.
        let (start, now) = ([50.0, -75.0], [130.0, -75.0]);
        for (step, expected) in [(45.0, 45f32), (10.0, 40.0)] {
            let m = f.drag(Handle::Rotate, start, now, Some(step)).matrix;
            let r = canvas::rotation(expected.to_radians());
            assert!(
                m.iter().zip(r).all(|(a, b)| (a - b).abs() < 1e-4),
                "{step}: {m:?}"
            );
        }
    }

    #[test]
    fn skew_handles_follow_the_pointer() {
        let f = frame();
        let top = f.handles(1.0)[1].1;
        let m = f
            .drag(Handle::SkewTop, top, [top[0] + 20.0, top[1]], None)
            .matrix;
        let moved = Frame { matrix: m, ..f };
        let new_top = moved.handles(1.0)[1].1;
        assert!((new_top[0] - (top[0] + 20.0)).abs() < 1e-3, "{new_top:?}");
        // The bottom edge mirrors it, so the center stays put.
        let bottom = moved.handles(1.0)[2].1;
        assert!((bottom[0] - 30.0).abs() < 1e-3, "{bottom:?}");
        let right = f.handles(1.0)[4].1;
        let m = f
            .drag(Handle::SkewRight, right, [right[0], right[1] + 10.0], None)
            .matrix;
        let moved = Frame { matrix: m, ..f };
        assert!((moved.handles(1.0)[4].1[1] - (right[1] + 10.0)).abs() < 1e-3);
    }

    #[test]
    fn corners_scale_around_the_pivot() {
        let near =
            |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3;
        // With the pivot in the center, the opposite corner mirrors the
        // dragged one: (100, 50) to (150, 75) pushes (0, 0) to (-50, -25).
        let c = frame()
            .drag(Handle::Scale(2), [100.0, 50.0], [150.0, 75.0], None)
            .corners();
        assert!(
            near(c[2], [150.0, 75.0]) && near(c[0], [-50.0, -25.0]),
            "{c:?}"
        );
        // With the pivot on the top-left corner, that corner stays.
        let f = Frame {
            pivot: [-50.0, -25.0],
            ..frame()
        };
        let scaled = f.drag(Handle::Scale(2), [100.0, 50.0], [200.0, 75.0], None);
        let c = scaled.corners();
        assert!(near(c[0], [0.0, 0.0]) && near(c[2], [200.0, 75.0]), "{c:?}");
        assert!(near(scaled.pivot_point(), [0.0, 0.0]));
        // Keeping the aspect ratio scales both axes by the same factor.
        let m = f
            .drag(Handle::Scale(2), [100.0, 50.0], [200.0, 60.0], Some(15.0))
            .matrix;
        assert!(
            (m[0] - m[3]).abs() < 1e-4 && m[1] == 0.0 && m[2] == 0.0,
            "{m:?}"
        );
        // A corner level with the pivot can't scale that axis: dragging the
        // top-right corner only changes the width.
        let c = f
            .drag(Handle::Scale(1), [100.0, 0.0], [150.0, 30.0], None)
            .corners();
        assert!(
            near(c[1], [150.0, 0.0]) && near(c[2], [150.0, 50.0]),
            "{c:?}"
        );
    }

    #[test]
    fn skew_keeps_the_pivot_in_place() {
        // Pivot on the middle of the bottom edge: sliding the top edge by 20
        // leaves the bottom edge where it is.
        let f = Frame {
            pivot: [0.0, 25.0],
            ..frame()
        };
        let top = f.handles(1.0)[1].1;
        let skewed = f.drag(Handle::SkewTop, top, [top[0] + 20.0, top[1]], None);
        let c = skewed.corners();
        assert!(
            (c[0][0] - 20.0).abs() < 1e-3 && (c[1][0] - 120.0).abs() < 1e-3,
            "{c:?}"
        );
        assert!(
            c[3][0].abs() < 1e-3 && (c[2][0] - 100.0).abs() < 1e-3,
            "{c:?}"
        );
        // The edge through the pivot can't slide.
        let bottom = f.handles(1.0)[2].1;
        let same = f.drag(
            Handle::SkewBottom,
            bottom,
            [bottom[0] + 20.0, bottom[1]],
            None,
        );
        assert_eq!(same.matrix, f.matrix);
    }

    #[test]
    fn rotation_turns_around_the_pivot() {
        let f = frame();
        // Shift snaps the pivot to the nearest anchor: here the top-left corner.
        let f = f.drag(Handle::Pivot, [50.0, 25.0], [8.0, 5.0], Some(15.0));
        assert_eq!(f.pivot, [-50.0, -25.0]);
        assert_eq!(f.pivot_point(), [0.0, 0.0]);
        // A quarter turn: the handle goes from above the pivot to its right.
        let turned = f.drag(Handle::Rotate, [0.0, -50.0], [50.0, 0.0], None);
        let p = turned.pivot_point();
        assert!(
            p[0].abs() < 1e-3 && p[1].abs() < 1e-3,
            "the pivot stays: {p:?}"
        );
        // The center, right and below the pivot, swings to its left and below.
        let c = turned.center;
        assert!(
            (c[0] + 25.0).abs() < 1e-3 && (c[1] - 50.0).abs() < 1e-3,
            "{c:?}"
        );
        // Without snapping the pivot goes exactly where it's dropped, also
        // outside the box.
        let free = frame().drag(Handle::Pivot, [50.0, 25.0], [130.0, -10.0], None);
        assert_eq!(free.pivot_point(), [130.0, -10.0]);
    }

    #[test]
    fn changes_to_a_floating_piece_undo_one_by_one() {
        let image = Image {
            width: 4,
            height: 2,
            pixels: vec![[255, 0, 0, 255]; 8],
        };
        let mut f = Floating::pasted(image, 10, 20, None);
        let start = (f.matrix, f.center);
        assert!(!f.undo(), "nothing done to it yet");

        // Move it, then turn it a quarter.
        f.begin_change();
        f.center = [50.0, 60.0];
        f.end_change();
        f.begin_change();
        f.set_matrix(canvas::rotation(std::f32::consts::FRAC_PI_2));
        f.end_change();
        // A drag that ends where it began is not a step.
        f.begin_change();
        f.end_change();
        assert_eq!((f.image.width, f.image.height), (2, 4));

        assert!(f.undo());
        assert_eq!((f.matrix, f.center), (IDENTITY, [50.0, 60.0]));
        assert_eq!((f.image.width, f.image.height), (4, 2), "the pixels follow");
        assert!(f.can_redo());
        assert!(f.redo());
        assert_eq!(f.image.width, 2);
        assert!(f.undo() && f.undo());
        assert_eq!((f.matrix, f.center), start);
        assert!(!f.undo(), "back at the start");

        // A new change drops what could be redone.
        f.begin_change();
        f.center = [0.0, 0.0];
        f.end_change();
        assert!(!f.can_redo());
    }

    #[test]
    fn a_run_of_nudges_is_one_undo_step() {
        let image = Image {
            width: 4,
            height: 2,
            pixels: vec![[255, 0, 0, 255]; 8],
        };
        let mut f = Floating::pasted(image, 10, 20, None);
        let (x, y) = (f.x(), f.y());
        f.nudge(1, 0);
        f.nudge(1, 0);
        f.nudge(0, -10);
        assert_eq!((f.x(), f.y()), (x + 2, y - 10));
        // Small turns join the same step, and keep the pivot (here the
        // center) in place.
        let center = f.center;
        f.nudge_rotation(1.0);
        f.nudge_rotation(1.0);
        f.nudge_rotation(-2.0);
        assert_eq!(f.center, center);
        assert!(
            f.matrix
                .iter()
                .zip(IDENTITY)
                .all(|(a, b)| (a - b).abs() < 1e-5)
        );
        // A drag after the nudges is a step of its own.
        f.begin_change();
        f.center[0] += 100.0;
        f.end_change();
        assert!(f.undo());
        assert_eq!((f.x(), f.y()), (x + 2, y - 10));
        assert!(f.undo());
        assert_eq!((f.x(), f.y()), (x, y));
        assert!(!f.undo());
    }

    #[test]
    fn contains_follows_the_transform() {
        let f = Frame {
            matrix: canvas::rotation(std::f32::consts::FRAC_PI_2),
            ..frame()
        };
        // Rotated a quarter turn the 100x50 box is 50 wide, 100 tall.
        assert!(f.contains([50.0, -20.0]));
        assert!(!f.contains([90.0, 25.0]));
    }
}
