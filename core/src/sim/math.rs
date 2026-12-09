use serde::{Deserialize, Serialize};

/// 2D vector in screen coordinates (x right, y down).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub const ZERO: Vec2 = Vec2 { x: 0.0, y: 0.0 };

    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn dot(self, other: Self) -> f32 {
        self.x * other.x + self.y * other.y
    }

    pub fn length_sq(self) -> f32 {
        self.dot(self)
    }

    pub fn length(self) -> f32 {
        self.length_sq().sqrt()
    }

    pub fn normalized(self) -> Self {
        let len = self.length();
        if len > f32::EPSILON {
            self * (1.0 / len)
        } else {
            Self::ZERO
        }
    }

    /// Rotate by `deg` degrees clockwise on screen (positive = clockwise).
    pub fn rotated_deg(self, deg: f32) -> Self {
        let rad = deg.to_radians();
        let (sin, cos) = rad.sin_cos();
        Self {
            x: self.x * cos - self.y * sin,
            y: self.x * sin + self.y * cos,
        }
    }

    pub fn distance(self, other: Self) -> f32 {
        (self - other).length()
    }
}

impl std::ops::Add for Vec2 {
    type Output = Vec2;
    fn add(self, rhs: Vec2) -> Vec2 {
        Vec2::new(self.x + rhs.x, self.y + rhs.y)
    }
}

impl std::ops::Sub for Vec2 {
    type Output = Vec2;
    fn sub(self, rhs: Vec2) -> Vec2 {
        Vec2::new(self.x - rhs.x, self.y - rhs.y)
    }
}

impl std::ops::Neg for Vec2 {
    type Output = Vec2;
    fn neg(self) -> Vec2 {
        Vec2::new(-self.x, -self.y)
    }
}

impl std::ops::Mul<f32> for Vec2 {
    type Output = Vec2;
    fn mul(self, rhs: f32) -> Vec2 {
        Vec2::new(self.x * rhs, self.y * rhs)
    }
}

impl std::ops::AddAssign for Vec2 {
    fn add_assign(&mut self, rhs: Vec2) {
        self.x += rhs.x;
        self.y += rhs.y;
    }
}

impl std::ops::SubAssign for Vec2 {
    fn sub_assign(&mut self, rhs: Vec2) {
        self.x -= rhs.x;
        self.y -= rhs.y;
    }
}

impl std::ops::MulAssign<f32> for Vec2 {
    fn mul_assign(&mut self, rhs: f32) {
        self.x *= rhs;
        self.y *= rhs;
    }
}

/// Tank forward direction for a rotation in degrees.
/// Rotation 0 means the tank faces DOWN (+y): `(-sin r, cos r)`.
pub fn forward(rotation_deg: f32) -> Vec2 {
    let rad = rotation_deg.to_radians();
    let (sin, cos) = rad.sin_cos();
    Vec2::new(-sin, cos)
}

/// Wrap an angle into `[0, 360)`.
pub fn wrap_deg(deg: f32) -> f32 {
    deg.rem_euclid(360.0)
}

/// Shortest signed difference from `from` to `to`, in `(-180, 180]`.
pub fn angle_diff_deg(from: f32, to: f32) -> f32 {
    (to - from + 540.0).rem_euclid(360.0) - 180.0
}

/// Angle in degrees of a vector, using screen coordinates.
pub fn angle_deg(v: Vec2) -> f32 {
    v.y.atan2(v.x).to_degrees()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forward_at_zero_points_down() {
        let f = forward(0.0);
        assert!((f.x - 0.0).abs() < 1e-5);
        assert!((f.y - 1.0).abs() < 1e-5);
    }

    #[test]
    fn forward_at_90_points_left() {
        let f = forward(90.0);
        assert!((f.x + 1.0).abs() < 1e-5);
        assert!(f.y.abs() < 1e-5);
    }

    #[test]
    fn angle_diff_wraps() {
        assert!((angle_diff_deg(350.0, 10.0) - 20.0).abs() < 1e-4);
        assert!((angle_diff_deg(10.0, 350.0) + 20.0).abs() < 1e-4);
    }
}
