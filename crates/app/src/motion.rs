//! What moves by itself: the wheel, the pages and the side pane.

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    Animation, AnimationExt, App, Context, Div, IntoElement, PlatformInput, Point, ScrollDelta, ScrollEvent,
    SharedString, Styled, Window, canvas, div, point, prelude::*, px,
};

use crate::hub::Hub;

pub const PANE_WIDTH: f32 = 340.0;
const OPEN: Duration = Duration::from_millis(250);
const CLOSE: Duration = Duration::from_millis(167);
const FADE: Duration = Duration::from_millis(150);
/// How far a page rises while it appears.
const RISE: f32 = 24.0;
/// In this time a scroll covers two thirds of what is left.
const GLIDE: f32 = 0.06;

/// Turns each notch of the wheel into a short glide, for everything in the window.
#[derive(Clone, Default)]
pub struct Wheel(Rc<RefCell<Glide>>);

#[derive(Default)]
struct Glide {
    left: Point<f32>,
    event: ScrollEvent,
    /// The last step, while it moves.
    last: Option<Instant>,
}

impl Wheel {
    /// Goes in the root of the window, before the rest.
    pub fn layer(&self) -> impl IntoElement {
        let wheel = self.clone();
        let paint = move |_, _, window: &mut Window, _: &mut App| {
            window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                // Touchpads are already smooth, and with Ctrl it zooms.
                if !phase.capture() || event.delta.precise() || event.modifiers.control || cx.reduce_motion() {
                    return;
                }
                cx.stop_propagation();
                wheel.push(event, window);
            });
        };
        canvas(|_, _, _| {}, paint).absolute().size_0()
    }

    fn push(&self, event: &ScrollEvent, window: &Window) {
        let mut glide = self.0.borrow_mut();
        let delta = event.delta.pixel_delta(window.line_height());
        let delta = point(f32::from(delta.x), f32::from(delta.y));
        // Turning back must not wait for the rest.
        let add = |left: f32, new: f32| if left * new < 0.0 { new } else { left + new };
        glide.left = point(add(glide.left.x, delta.x), add(glide.left.y, delta.y));
        glide.event = event.clone();
        if glide.last.is_none() {
            glide.last = Some(Instant::now());
            drop(glide);
            self.clone().step_later(window);
        }
    }

    fn step_later(self, window: &Window) {
        window.on_next_frame(move |window, cx| {
            let Some(event) = self.step() else { return };
            window.dispatch_event(PlatformInput::Scroll(event), cx);
            self.step_later(window);
        });
    }

    fn step(&self) -> Option<ScrollEvent> {
        let mut glide = self.0.borrow_mut();
        let elapsed = glide.last.replace(Instant::now())?.elapsed().as_secs_f32();
        let step = point(part(glide.left.x, elapsed), part(glide.left.y, elapsed));
        if step == Point::default() {
            glide.last = None;
            return None;
        }
        glide.left = point(glide.left.x - step.x, glide.left.y - step.y);
        Some(ScrollEvent { delta: ScrollDelta::Pixels(point(px(step.x), px(step.y))), ..glide.event.clone() })
    }
}

/// What to scroll now of the distance that is left. The last pixel goes all at once.
fn part(left: f32, elapsed: f32) -> f32 {
    if left.abs() < 1.0 { left } else { left * (1.0 - (-elapsed / GLIDE).exp()).max(0.02) }
}

pub fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

/// Something between hidden, 0, and shown, 1. It turns back from where it is.
#[derive(Default)]
pub struct Fade {
    from: f32,
    target: f32,
    since: Option<Instant>,
}

impl Fade {
    pub fn value(&self, now: Instant) -> f32 {
        let t = self.since.map_or(1.0, |s| now.duration_since(s).as_secs_f32() / FADE.as_secs_f32());
        // Exactly the target, or whoever waits for it would never stop.
        if t < 1.0 { self.from + (self.target - self.from) * ease_out(t) } else { self.target }
    }

    /// Goes towards `target`, at once if it must stay `still`.
    pub fn aim(&mut self, target: f32, still: bool, now: Instant) {
        if still {
            *self = Self { from: target, target, since: None };
        } else if self.target != target {
            *self = Self { from: self.value(now), target, since: Some(now) };
        }
    }
}

/// A page that comes in whenever `id` changes.
pub fn enter(id: impl Into<SharedString>, page: impl IntoElement) -> impl IntoElement {
    let content = div().relative().size_full().child(page);
    content.with_animation(id.into(), Animation::new(OPEN).with_easing(ease_out), |page, t| {
        page.opacity(t).top(px(RISE * (1.0 - t)))
    })
}

/// Something that fades in whenever `id` changes.
pub fn appear(id: impl Into<SharedString>, content: Div) -> impl IntoElement {
    content.with_animation(id.into(), Animation::new(OPEN).with_easing(ease_out), |content, t| content.opacity(t))
}

/// The side pane, while it opens, stays or closes.
#[derive(Default)]
pub struct Pane {
    since: Option<Instant>,
    closing: Option<gpui::Task<()>>,
}

impl Pane {
    /// Its present width. `is_there` says whether it has something to show.
    pub fn width(&mut self, is_there: bool, window: &Window, cx: &App) -> f32 {
        if !is_there {
            *self = Self::default();
            return 0.0;
        }
        let since = *self.since.get_or_insert_with(Instant::now);
        let time = if self.closing.is_some() { CLOSE } else { OPEN };
        let t = if cx.reduce_motion() { 1.0 } else { since.elapsed().as_secs_f32() / time.as_secs_f32() };
        if t < 1.0 {
            window.request_animation_frame();
        }
        let shown = ease_out(t.min(1.0));
        PANE_WIDTH * if self.closing.is_some() { 1.0 - shown } else { shown }
    }

    /// Something else is being shown: it stays.
    pub fn keep(&mut self) {
        if self.closing.take().is_some() {
            self.since = Some(Instant::now());
        }
    }
}

impl Hub {
    pub fn close_pane(&mut self, cx: &mut Context<Self>) {
        self.pane.since = Some(Instant::now());
        self.pane.closing = Some(cx.spawn(async move |hub, cx| {
            cx.background_executor().timer(CLOSE).await;
            let _ = hub.update(cx, |hub, cx| hub.leave_pane(cx));
        }));
        cx.notify();
    }
}

/// Keeps `content` as wide as ever, whatever `width` shows of it.
pub fn clip(width: f32, content: impl IntoElement) -> Div {
    let content = div().w(px(PANE_WIDTH)).h_full().child(content);
    div().flex_none().h_full().w(px(width)).overflow_hidden().opacity(width / PANE_WIDTH).child(content)
}

/// Whether macOS has been asked for fewer animations.
#[cfg(target_os = "macos")]
pub fn is_reduced() -> bool {
    objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

/// Whether Windows has been asked for fewer animations.
#[cfg(windows)]
pub fn is_reduced() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };
    let mut animated = windows::core::BOOL(1);
    let target = (&raw mut animated).cast();
    // SAFETY: this parameter writes one BOOL.
    let read = unsafe {
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(target), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0))
    };
    read.is_ok() && !animated.as_bool()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fade_turns_back_without_a_jump() {
        let start = Instant::now();
        let mut fade = Fade::default();
        fade.aim(1.0, false, start);
        assert_eq!(fade.value(start), 0.0);
        let half = start + FADE / 3;
        let shown = fade.value(half);
        assert!(shown > 0.0 && shown < 1.0, "{shown}");
        fade.aim(0.0, false, half);
        assert_eq!(fade.value(half), shown);
        assert_eq!(fade.value(half + FADE), 0.0);
        for ms in 1..150 {
            let (mut fade, turn) = (Fade::default(), start + Duration::from_millis(ms));
            fade.aim(1.0, false, start);
            fade.aim(0.0, false, turn);
            fade.aim(1.0, false, turn + Duration::from_millis(ms / 2));
            assert_eq!(fade.value(turn + 2 * FADE), 1.0);
        }
        fade.aim(1.0, true, half);
        assert_eq!(fade.value(half), 1.0);
    }

    #[test]
    fn a_glide_covers_the_whole_distance_and_ends() {
        for frame in [0.004, 0.016, 0.2] {
            let (mut left, mut steps) = (-120.0, 0);
            while left != 0.0 {
                let step = part(left, frame);
                assert!(step < 0.0 && step >= left);
                left -= step;
                steps += 1;
            }
            assert!(steps as f32 * frame < 0.6 + frame, "{steps} steps of {frame}");
        }
    }
}
