//! Slint input events to Servo input events.

mod key_event_util;
mod pointer_event_util;

use servo::{InputEvent, WebViewPoint};

pub fn pointer_event(event: &slint::language::PointerEvent, point: WebViewPoint) -> InputEvent {
    pointer_event_util::convert_slint_pointer_event_to_servo_input_event(event, point)
}

pub fn key_event(event: &slint::language::KeyEvent, pressed: bool) -> InputEvent {
    key_event_util::convert_slint_key_event_to_servo_input_event(event, pressed)
}
