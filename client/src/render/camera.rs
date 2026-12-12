//! Arena camera: fits the isometric projection of the 1280x720 world into the
//! window and exposes world -> screen helpers.

use super::iso::Iso;

pub const WORLD_WIDTH: f32 = 1280.0;
pub const WORLD_HEIGHT: f32 = 720.0;

#[derive(Debug, Clone, Copy)]
pub struct Camera {
    iso: Iso,
}

impl Camera {
    pub fn new(screen_width: f32, screen_height: f32) -> Self {
        Self {
            iso: Iso::fit(
                screen_width,
                screen_height,
                WORLD_WIDTH,
                WORLD_HEIGHT,
                28.0,
            ),
        }
    }

    /// Screen-space shake on top of the fitted projection.
    pub fn with_shake(self, dx: f32, dy: f32) -> Self {
        let mut iso = self.iso;
        iso.offset_x += dx;
        iso.offset_y += dy;
        Self { iso }
    }

    /// World point -> screen point.
    pub fn point(&self, x: f32, y: f32) -> (f32, f32) {
        self.iso.point(x, y)
    }

    /// World direction -> screen direction.
    pub fn dir(&self, dx: f32, dy: f32) -> (f32, f32) {
        self.iso.dir(dx, dy)
    }

    /// World length -> screen length.
    pub fn len(&self, value: f32) -> f32 {
        self.iso.len(value)
    }

    /// Screen offset for a height above the floor.
    pub fn lift(&self, height: f32) -> f32 {
        self.iso.lift(height)
    }

    /// World-space rectangle covered by the window, `(min_x, min_y, max_x, max_y)`.
    pub fn visible_world_rect(&self, screen_w: f32, screen_h: f32) -> (f32, f32, f32, f32) {
        self.iso.visible_world_rect(screen_w, screen_h)
    }

    /// Painter's-algorithm depth.
    pub fn depth(&self, x: f32, y: f32) -> f32 {
        self.iso.depth(x, y)
    }

    pub fn scale(&self) -> f32 {
        self.iso.scale
    }

    /// Four arena corners in screen space, clockwise from world (0,0).
    pub fn arena_corners(&self) -> [(f32, f32); 4] {
        [
            self.point(0.0, 0.0),
            self.point(WORLD_WIDTH, 0.0),
            self.point(WORLD_WIDTH, WORLD_HEIGHT),
            self.point(0.0, WORLD_HEIGHT),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arena_fits_the_window() {
        let camera = Camera::new(1280.0, 720.0);
        for (x, y) in camera.arena_corners() {
            assert!((0.0..=1280.0).contains(&x), "x {x}");
            assert!((0.0..=720.0).contains(&y), "y {y}");
        }
    }

    #[test]
    fn world_centre_is_window_centre() {
        let camera = Camera::new(1280.0, 720.0);
        let (x, y) = camera.point(WORLD_WIDTH / 2.0, WORLD_HEIGHT / 2.0);
        assert!((x - 640.0).abs() < 1e-3, "x {x}");
        assert!((y - 360.0).abs() < 1e-3, "y {y}");
    }

    #[test]
    fn orientation_is_y_down_clockwise_positive() {
        use minitank_core::sim::math::forward;

        // rotation 0 faces down (positive y is down on screen).
        let down = forward(0.0);
        assert!(down.x.abs() < 1e-6 && (down.y - 1.0).abs() < 1e-6);

        // +90 degrees is clockwise on screen: down turns toward the left.
        let quarter = forward(90.0);
        assert!(quarter.x < -0.9 && quarter.y.abs() < 1e-6, "{quarter:?}");
    }

    #[test]
    fn world_x_goes_right_down_and_world_y_left_down() {
        let camera = Camera::new(1280.0, 720.0);
        let origin = camera.point(400.0, 400.0);
        let plus_x = camera.point(500.0, 400.0);
        let plus_y = camera.point(400.0, 500.0);

        assert!(plus_x.0 > origin.0 && plus_x.1 > origin.1);
        assert!(plus_y.0 < origin.0 && plus_y.1 > origin.1);
    }

    #[test]
    fn depth_increases_towards_the_bottom_of_the_screen() {
        let camera = Camera::new(1280.0, 720.0);
        assert!(camera.depth(700.0, 500.0) > camera.depth(100.0, 100.0));
    }

    #[test]
    fn shake_moves_every_point_by_the_same_offset() {
        let camera = Camera::new(1280.0, 720.0);
        let shaken = camera.with_shake(5.0, -3.0);
        let a = camera.point(300.0, 200.0);
        let b = shaken.point(300.0, 200.0);
        assert!((b.0 - a.0 - 5.0).abs() < 1e-6);
        assert!((b.1 - a.1 + 3.0).abs() < 1e-6);
    }
}
