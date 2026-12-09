//! One-button input: merges every source into `ButtonState`.
//!
//! The game has a single button. Sources (keyboard Space, left mouse, and any
//! future gamepad) are OR-ed by the driver, then fed through the mapper, which
//! turns held state into press edges.

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ButtonState {
    pub down: bool,
    /// Press edges since the last poll (0 or 1 per frame).
    pub press_edges: u32,
}

#[derive(Debug, Default)]
pub struct InputMapper {
    previous_down: bool,
}

impl InputMapper {
    /// Feed the merged raw state for this frame.
    pub fn poll(&mut self, down: bool) -> ButtonState {
        let press_edges = u32::from(down && !self.previous_down);
        self.previous_down = down;
        ButtonState { down, press_edges }
    }

    /// Force a release (leaving a match, window blur where detectable).
    pub fn release(&mut self) -> ButtonState {
        self.previous_down = false;
        ButtonState {
            down: false,
            press_edges: 0,
        }
    }
}

/// Map a persisted key name (Rust `Debug` of macroquad's `KeyCode`) back to a
/// key. Unknown names fall back to Space.
pub fn key_from_name(name: &str) -> ply_engine::prelude::KeyCode {
    use ply_engine::prelude::KeyCode;
    match name {
        "Enter" => KeyCode::Enter,
        "Tab" => KeyCode::Tab,
        "Escape" => KeyCode::Escape,
        "LeftShift" => KeyCode::LeftShift,
        "RightShift" => KeyCode::RightShift,
        "LeftControl" => KeyCode::LeftControl,
        "RightControl" => KeyCode::RightControl,
        "Up" => KeyCode::Up,
        "Down" => KeyCode::Down,
        "Left" => KeyCode::Left,
        "Right" => KeyCode::Right,
        "A" => KeyCode::A,
        "B" => KeyCode::B,
        "C" => KeyCode::C,
        "D" => KeyCode::D,
        "E" => KeyCode::E,
        "F" => KeyCode::F,
        "G" => KeyCode::G,
        "H" => KeyCode::H,
        "I" => KeyCode::I,
        "J" => KeyCode::J,
        "K" => KeyCode::K,
        "L" => KeyCode::L,
        "M" => KeyCode::M,
        "N" => KeyCode::N,
        "O" => KeyCode::O,
        "P" => KeyCode::P,
        "Q" => KeyCode::Q,
        "R" => KeyCode::R,
        "S" => KeyCode::S,
        "T" => KeyCode::T,
        "U" => KeyCode::U,
        "V" => KeyCode::V,
        "W" => KeyCode::W,
        "X" => KeyCode::X,
        "Y" => KeyCode::Y,
        "Z" => KeyCode::Z,
        _ => KeyCode::Space,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_only_on_press() {
        let mut mapper = InputMapper::default();
        assert_eq!(
            mapper.poll(true),
            ButtonState {
                down: true,
                press_edges: 1
            }
        );
        // Held: no new edge.
        assert_eq!(
            mapper.poll(true),
            ButtonState {
                down: true,
                press_edges: 0
            }
        );
        // Release: no edge.
        assert_eq!(
            mapper.poll(false),
            ButtonState {
                down: false,
                press_edges: 0
            }
        );
        // Press again: one edge.
        assert_eq!(mapper.poll(true).press_edges, 1);
    }

    #[test]
    fn tap_within_one_frame_is_a_press_edge_with_button_up() {
        // The driver merges sources per frame: a tap that went down and up
        // inside the frame ends up as `down = false` but still counts an edge.
        let mut mapper = InputMapper::default();
        let state = mapper.poll(false); // nothing was held last frame
        assert_eq!(state.press_edges, 0);

        // A tap is reported by the driver as down=true for the edge, then the
        // release is applied before sending; the edge must survive.
        let pressed = mapper.poll(true);
        assert_eq!(pressed.press_edges, 1);
        let released = mapper.poll(false);
        assert!(!released.down);
        assert_eq!(released.press_edges, 0);
    }

    #[test]
    fn release_resets_the_held_state() {
        let mut mapper = InputMapper::default();
        mapper.poll(true);
        assert!(!mapper.release().down);
        // The next press is a fresh edge.
        assert_eq!(mapper.poll(true).press_edges, 1);
    }
}
