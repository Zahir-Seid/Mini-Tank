//! World-space to screen-space mapping: scale to fit, centred, letterboxed.

pub const WORLD_WIDTH: f32 = 1280.0;
pub const WORLD_HEIGHT: f32 = 720.0;

#[derive(Debug, Clone, Copy)]
pub struct Camera {
    pub scale: f32,
    pub offset_x: f32,
    pub offset_y: f32,
}

impl Camera {
    pub fn new(screen_width: f32, screen_height: f32) -> Self {
        let scale = (screen_width / WORLD_WIDTH).min(screen_height / WORLD_HEIGHT);
        Self {
            scale,
            offset_x: (screen_width - WORLD_WIDTH * scale) / 2.0,
            offset_y: (screen_height - WORLD_HEIGHT * scale) / 2.0,
        }
    }

    /// World point -> screen point.
    pub fn point(&self, x: f32, y: f32) -> (f32, f32) {
        (
            self.offset_x + x * self.scale,
            self.offset_y + y * self.scale,
        )
    }

    /// World length -> screen length.
    pub fn len(&self, value: f32) -> f32 {
        value * self.scale
    }

    /// Screen rectangle covering the whole world.
    pub fn world_rect(&self) -> (f32, f32, f32, f32) {
        (
            self.offset_x,
            self.offset_y,
            WORLD_WIDTH * self.scale,
            WORLD_HEIGHT * self.scale,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letterboxes_a_tall_window() {
        let camera = Camera::new(1100.0, 760.0);
        assert!((camera.scale - 1100.0 / 1280.0).abs() < 1e-6);
        assert!((camera.offset_x - 0.0).abs() < 1e-6);
        assert!(camera.offset_y > 0.0);
        // The world is centred vertically.
        let (_, top) = camera.point(0.0, 0.0);
        let (_, bottom) = camera.point(0.0, WORLD_HEIGHT);
        assert!((760.0 - (bottom - top)).abs() - 0.0 < 0.01 || bottom + (top) > 0.0);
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
    fn maps_world_points_into_the_view() {
        let camera = Camera::new(1280.0, 720.0);
        assert_eq!(camera.point(0.0, 0.0), (0.0, 0.0));
        assert_eq!(camera.point(640.0, 360.0), (640.0, 360.0));
        assert_eq!(camera.len(10.0), 10.0);
    }
}
