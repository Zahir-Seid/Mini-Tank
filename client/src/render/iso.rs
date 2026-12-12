//! Isometric projection: the top-down world plane (x right, y down) becomes a
//! screen-space diamond.
//!
//! World +x goes right-down, world +y goes left-down, and depth (`x + y`)
//! grows toward the viewer at the bottom of the screen.

/// Vertical lift per world unit of height, relative to the iso scale.
pub const HEIGHT_LIFT: f32 = 0.72;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Iso {
    pub scale: f32,
    pub offset_x: f32,
    pub offset_y: f32,
}

impl Iso {
    /// Fit a `world_w` x `world_h` arena into the screen with a margin.
    pub fn fit(
        screen_w: f32,
        screen_h: f32,
        world_w: f32,
        world_h: f32,
        margin: f32,
    ) -> Self {
        // Projected span of the whole rectangle: width (w + h) * k,
        // height (w + h) * k / 2.
        let span = (world_w + world_h).max(1.0);
        let available_w = (screen_w - margin * 2.0).max(1.0);
        let available_h = (screen_h - margin * 2.0).max(1.0);
        let scale = (available_w / span).min(available_h / (span * 0.5));

        let projected_w = span * scale;
        let projected_h = span * 0.5 * scale;

        Self {
            scale,
            // The leftmost projected point is world (0, world_h).
            offset_x: (screen_w - projected_w) / 2.0 + world_h * scale,
            offset_y: (screen_h - projected_h) / 2.0,
        }
    }

    /// World point -> screen point.
    pub fn point(&self, x: f32, y: f32) -> (f32, f32) {
        (
            self.offset_x + (x - y) * self.scale,
            self.offset_y + (x + y) * 0.5 * self.scale,
        )
    }

    /// Screen point -> world point (the inverse of [`point`]).
    pub fn screen_to_world(&self, sx: f32, sy: f32) -> (f32, f32) {
        let across = (sx - self.offset_x) / self.scale;
        let along = 2.0 * (sy - self.offset_y) / self.scale;
        ((across + along) * 0.5, (along - across) * 0.5)
    }

    /// World-space rectangle covered by the window, as
    /// `(min_x, min_y, max_x, max_y)`. Used to extend the floor past the arena
    /// so no empty background is visible beside the isometric diamond.
    pub fn visible_world_rect(&self, screen_w: f32, screen_h: f32) -> (f32, f32, f32, f32) {
        let mut min_x = f32::MAX;
        let mut min_y = f32::MAX;
        let mut max_x = f32::MIN;
        let mut max_y = f32::MIN;
        for (sx, sy) in [
            (0.0, 0.0),
            (screen_w, 0.0),
            (screen_w, screen_h),
            (0.0, screen_h),
        ] {
            let (x, y) = self.screen_to_world(sx, sy);
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
        (min_x, min_y, max_x, max_y)
    }

    /// World direction -> screen direction (no translation).
    pub fn dir(&self, dx: f32, dy: f32) -> (f32, f32) {
        ((dx - dy) * self.scale, (dx + dy) * 0.5 * self.scale)
    }

    /// World length -> screen length (approximate for diagonals).
    pub fn len(&self, value: f32) -> f32 {
        value * self.scale
    }

    /// Screen offset for a height above the floor.
    pub fn lift(&self, height: f32) -> f32 {
        height * self.scale * HEIGHT_LIFT
    }

    /// Painter's-algorithm depth: larger is closer to the viewer.
    pub fn depth(&self, x: f32, y: f32) -> f32 {
        x + y
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn iso() -> Iso {
        Iso::fit(1280.0, 720.0, 1280.0, 720.0, 28.0)
    }

    #[test]
    fn projected_corners_stay_on_screen() {
        let iso = iso();
        let corners = [
            iso.point(0.0, 0.0),
            iso.point(1280.0, 0.0),
            iso.point(1280.0, 720.0),
            iso.point(0.0, 720.0),
        ];
        for (x, y) in corners {
            assert!((0.0..=1280.0).contains(&x), "x {x}");
            assert!((0.0..=720.0).contains(&y), "y {y}");
        }
    }

    #[test]
    fn world_centre_is_screen_centre() {
        let iso = iso();
        let (x, y) = iso.point(640.0, 360.0);
        assert!((x - 640.0).abs() < 1e-3);
        assert!((y - 360.0).abs() < 1e-3);
    }

    #[test]
    fn axes_go_right_down_and_left_down() {
        let iso = iso();
        let origin = iso.point(400.0, 400.0);
        let plus_x = iso.point(500.0, 400.0);
        let plus_y = iso.point(400.0, 500.0);

        assert!(plus_x.0 > origin.0 && plus_x.1 > origin.1);
        assert!(plus_y.0 < origin.0 && plus_y.1 > origin.1);
    }

    #[test]
    fn depth_grows_towards_the_viewer() {
        let iso = iso();
        assert!(iso.depth(700.0, 500.0) > iso.depth(100.0, 100.0));
    }

    #[test]
    fn height_lifts_upward_only() {
        let iso = iso();
        assert!(iso.lift(0.0).abs() < f32::EPSILON);
        assert!(iso.lift(30.0) > 0.0);
    }

    #[test]
    fn screen_to_world_inverts_point() {
        let iso = iso();
        for (x, y) in [(0.0, 0.0), (400.0, 250.0), (1280.0, 720.0)] {
            let (sx, sy) = iso.point(x, y);
            let (rx, ry) = iso.screen_to_world(sx, sy);
            assert!((rx - x).abs() < 1e-3 && (ry - y).abs() < 1e-3);
        }
    }

    #[test]
    fn visible_world_rect_covers_every_screen_corner() {
        // Ultrawide: the diamond is height-bound and leaves big side gaps.
        let (sw, sh) = (3440.0, 1440.0);
        let iso = Iso::fit(sw, sh, 1280.0, 720.0, 28.0);
        let (min_x, min_y, max_x, max_y) = iso.visible_world_rect(sw, sh);
        for (sx, sy) in [(0.0, 0.0), (sw, 0.0), (sw, sh), (0.0, sh)] {
            let (x, y) = iso.screen_to_world(sx, sy);
            assert!(x >= min_x && x <= max_x, "x {x} outside {min_x}..{max_x}");
            assert!(y >= min_y && y <= max_y, "y {y} outside {min_y}..{max_y}");
        }
        // The arena is inside the visible rect.
        assert!(min_x < 0.0 && min_y < 0.0 && max_x > 1280.0 && max_y > 720.0);
    }
}
