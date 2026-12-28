use gilrs::{Axis, Event, EventType, Gilrs};
use glam::Vec2;

use crate::input::{Input, Pad, Side};

/// Manettes branchées, confondues en une seule.
#[derive(Debug, Default)]
pub(crate) struct Pads {
    gilrs: Option<Gilrs>,
    sticks: [Vec2; 2],
}

impl Pads {
    pub fn open() -> Self {
        let gilrs =
            Gilrs::new().inspect_err(|error| log::warn!("manettes indisponibles : {error}")).ok();
        Self { gilrs, ..Self::default() }
    }

    pub fn poll(&mut self, input: &mut Input) {
        while let Some(Event { event, .. }) = self.gilrs.as_mut().and_then(Gilrs::next_event) {
            self.handle(event, input);
        }
    }

    fn handle(&mut self, event: EventType, input: &mut Input) {
        match event {
            EventType::ButtonPressed(button, _) => {
                if let Some(pad) = name(button) {
                    input.press(pad);
                }
            }
            EventType::ButtonReleased(button, _) => {
                if let Some(pad) = name(button) {
                    input.release(pad);
                }
            }
            EventType::ButtonChanged(button, value, _) => match name(button) {
                Some(Pad::LeftTrigger) => input.pull(Side::Left, value),
                Some(Pad::RightTrigger) => input.pull(Side::Right, value),
                _ => {}
            },
            EventType::AxisChanged(axis, value, _) => {
                let (side, place) = match axis {
                    Axis::LeftStickX => (Side::Left, &mut self.sticks[0].x),
                    Axis::LeftStickY => (Side::Left, &mut self.sticks[0].y),
                    Axis::RightStickX => (Side::Right, &mut self.sticks[1].x),
                    Axis::RightStickY => (Side::Right, &mut self.sticks[1].y),
                    _ => return,
                };
                *place = value;
                input.tilt(side, self.sticks[side as usize]);
            }
            EventType::Disconnected => {
                self.sticks = Default::default();
                input.release_pad();
            }
            _ => {}
        }
    }
}

fn name(button: gilrs::Button) -> Option<Pad> {
    use gilrs::Button;
    Some(match button {
        Button::South => Pad::South,
        Button::East => Pad::East,
        Button::North => Pad::North,
        Button::West => Pad::West,
        Button::LeftTrigger => Pad::LeftBumper,
        Button::RightTrigger => Pad::RightBumper,
        Button::LeftTrigger2 => Pad::LeftTrigger,
        Button::RightTrigger2 => Pad::RightTrigger,
        Button::LeftThumb => Pad::LeftStick,
        Button::RightThumb => Pad::RightStick,
        Button::Select => Pad::Select,
        Button::Start => Pad::Start,
        Button::DPadUp => Pad::Up,
        Button::DPadDown => Pad::Down,
        Button::DPadLeft => Pad::Left,
        Button::DPadRight => Pad::Right,
        Button::Mode | Button::C | Button::Z | Button::Unknown => return None,
    })
}

#[cfg(test)]
mod tests {
    use gilrs::{Button, EventType};
    use glam::Vec2;

    use super::Pads;
    use crate::input::{Input, Pad, Side};

    #[test]
    fn debrancher_une_manette_relache_tout() {
        let (mut pads, mut input) = (Pads::default(), Input::default());
        assert_eq!(super::name(Button::South), Some(Pad::South));
        input.press(Pad::South);
        input.tilt(Side::Left, Vec2::X);
        assert!(input.held(Pad::South) && input.direction().x > 0.9);
        pads.handle(EventType::Disconnected, &mut input);
        assert!(!input.held(Pad::South) && input.released(Pad::South));
        assert_eq!(input.direction(), Vec2::ZERO);
    }
}
