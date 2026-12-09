use super::math::Vec2;

/// Overlap between a shape and a circle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Contact {
    /// Unit normal pointing from the shape toward the circle center.
    pub normal: Vec2,
    /// How far the circle must move along `normal` to stop overlapping.
    pub penetration: f32,
}

impl Contact {
    /// Remove the velocity component pushing into the shape (sliding).
    pub fn slide_velocity(self, velocity: &mut Vec2) {
        let into = velocity.dot(self.normal);
        if into < 0.0 {
            *velocity -= self.normal * into;
        }
    }
}

/// Circle vs circle. Normal points from `b` toward `a`.
pub fn circle_circle(a: Vec2, ra: f32, b: Vec2, rb: f32) -> Option<Contact> {
    let delta = a - b;
    let dist = delta.length();
    let sum = ra + rb;
    if dist >= sum {
        return None;
    }
    if dist <= f32::EPSILON {
        return Some(Contact {
            normal: Vec2::new(1.0, 0.0),
            penetration: sum,
        });
    }
    Some(Contact {
        normal: delta * (1.0 / dist),
        penetration: sum - dist,
    })
}

/// Circle vs axis-aligned box. Normal points from the box toward the circle.
pub fn circle_aabb(center: Vec2, radius: f32, box_center: Vec2, half: Vec2) -> Option<Contact> {
    let closest = Vec2::new(
        center.x.clamp(box_center.x - half.x, box_center.x + half.x),
        center.y.clamp(box_center.y - half.y, box_center.y + half.y),
    );
    let delta = center - closest;
    let dist_sq = delta.length_sq();

    if dist_sq > radius * radius {
        return None;
    }

    if dist_sq > f32::EPSILON {
        let dist = dist_sq.sqrt();
        return Some(Contact {
            normal: delta * (1.0 / dist),
            penetration: radius - dist,
        });
    }

    // Center is inside the box: push out through the nearest face.
    let dx = half.x - (center.x - box_center.x).abs();
    let dy = half.y - (center.y - box_center.y).abs();
    if dx < dy {
        let sign = if center.x < box_center.x { -1.0 } else { 1.0 };
        Some(Contact {
            normal: Vec2::new(sign, 0.0),
            penetration: dx + radius,
        })
    } else {
        let sign = if center.y < box_center.y { -1.0 } else { 1.0 };
        Some(Contact {
            normal: Vec2::new(0.0, sign),
            penetration: dy + radius,
        })
    }
}

/// First intersection `t in [0, 1]` of segment `a -> b` with a circle.
pub fn segment_circle(a: Vec2, b: Vec2, center: Vec2, radius: f32) -> Option<f32> {
    let d = b - a;
    let f = a - center;
    let aa = d.dot(d);
    if aa <= f32::EPSILON {
        return if f.length_sq() <= radius * radius {
            Some(0.0)
        } else {
            None
        };
    }
    let bb = 2.0 * f.dot(d);
    let cc = f.dot(f) - radius * radius;
    if cc <= 0.0 {
        return Some(0.0);
    }
    let disc = bb * bb - 4.0 * aa * cc;
    if disc < 0.0 {
        return None;
    }
    let t = (-bb - disc.sqrt()) / (2.0 * aa);
    if (0.0..=1.0).contains(&t) {
        Some(t)
    } else {
        None
    }
}

/// First intersection `t in [0, 1]` of segment `a -> b` with an AABB.
pub fn segment_aabb(a: Vec2, b: Vec2, center: Vec2, half: Vec2) -> Option<f32> {
    let d = b - a;
    let min = center - half;
    let max = center + half;
    let mut t_min: f32 = 0.0;
    let mut t_max: f32 = 1.0;

    for (origin, dir, lo, hi) in [(a.x, d.x, min.x, max.x), (a.y, d.y, min.y, max.y)] {
        if dir.abs() < f32::EPSILON {
            if origin < lo || origin > hi {
                return None;
            }
        } else {
            let mut t1 = (lo - origin) / dir;
            let mut t2 = (hi - origin) / dir;
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
            }
            t_min = t_min.max(t1);
            t_max = t_max.min(t2);
            if t_min > t_max {
                return None;
            }
        }
    }

    if t_min <= 1.0 && t_max >= 0.0 {
        Some(t_min.max(0.0))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn circle_circle_overlap_and_separation() {
        let c = circle_circle(Vec2::new(0.0, 0.0), 2.0, Vec2::new(3.0, 0.0), 2.0).unwrap();
        assert!((c.penetration - 1.0).abs() < 1e-5);
        assert!((c.normal.x + 1.0).abs() < 1e-5);
        assert!(circle_circle(Vec2::new(0.0, 0.0), 1.0, Vec2::new(5.0, 0.0), 1.0).is_none());
    }

    #[test]
    fn circle_box_face() {
        let c = circle_aabb(
            Vec2::new(0.0, 3.0),
            2.0,
            Vec2::new(0.0, 0.0),
            Vec2::new(4.0, 2.0),
        )
        .unwrap();
        assert!((c.normal.y - 1.0).abs() < 1e-5);
        assert!((c.penetration - 1.0).abs() < 1e-5);
    }

    #[test]
    fn segment_hits_box_and_circle() {
        let t = segment_aabb(
            Vec2::new(-10.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(0.0, 0.0),
            Vec2::new(2.0, 2.0),
        )
        .unwrap();
        assert!(t > 0.3 && t < 0.5);

        let t = segment_circle(
            Vec2::new(-10.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(0.0, 0.0),
            2.0,
        )
        .unwrap();
        assert!(t > 0.3 && t < 0.5);
    }

    #[test]
    fn segment_misses() {
        assert!(
            segment_aabb(
                Vec2::new(-10.0, 10.0),
                Vec2::new(10.0, 10.0),
                Vec2::new(0.0, 0.0),
                Vec2::new(2.0, 2.0)
            )
            .is_none()
        );
        assert!(
            segment_circle(
                Vec2::new(-10.0, 10.0),
                Vec2::new(10.0, 10.0),
                Vec2::new(0.0, 0.0),
                2.0
            )
            .is_none()
        );
    }
}
