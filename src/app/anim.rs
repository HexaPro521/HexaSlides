//! Motion of the interface itself. All of it is short, asks for new frames only while something
//! moves, and never delays what a click does.
use eframe::egui::{self, Color32, Id, Vec2};

/// For what happens under the pointer, in seconds.
pub const QUICK: f32 = 0.12;
/// For what travels.
pub const CALM: f32 = 0.2;

/// Turns the motion on or off.
pub fn set(ctx: &egui::Context, on: bool) {
    ctx.all_styles_mut(|s| {
        s.animation_time = if on { QUICK } else { 0.0 };
        s.scroll_animation = if on { Default::default() } else { egui::style::ScrollAnimation::none() };
    });
}
pub fn is_on(ctx: &egui::Context) -> bool {
    ctx.global_style().animation_time > 0.0
}

/// Whether the system asks programs to keep still.
pub fn unwanted() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
        let mut on = 1i32;
        let ok = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut on).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
        ok.is_ok() && on == 0
    }
    #[cfg(target_arch = "wasm32")]
    return crate::web::less_motion();
    #[cfg(not(any(windows, target_arch = "wasm32")))]
    false
}

/// How far something that began at `start` is, from 0 to 1: fast at first, then slowing down.
pub fn since(ctx: &egui::Context, start: f64, time: f32) -> f32 {
    let f = (ctx.input(|i| i.time) - start) as f32 / time;
    if f >= 1.0 || !is_on(ctx) {
        return 1.0;
    }
    ctx.request_repaint();
    egui::emath::easing::cubic_out(f.max(0.0))
}

/// How far the change to `key` is, from 0 to 1. The first key counts as having always been there.
pub fn changed(ctx: &egui::Context, id: Id, key: impl std::hash::Hash + std::fmt::Debug, time: f32) -> f32 {
    let (key, now) = (Id::unique(key), ctx.input(|i| i.time));
    let start = ctx.data_mut(|d| {
        let s = d.get_temp_mut_or_insert_with(id, || (key, f64::NEG_INFINITY));
        if s.0 != key {
            *s = (key, now);
        }
        s.1
    });
    since(ctx, start, time)
}

/// A place that is reached gradually.
#[derive(Clone, Copy)]
pub struct Glide {
    from: Vec2,
    to: Vec2,
    start: f64,
}
impl Glide {
    pub fn at(to: Vec2) -> Self {
        Self { from: to, to, start: f64::NEG_INFINITY }
    }
    /// Where it is now, on the way to `to`.
    pub fn go(&mut self, ctx: &egui::Context, to: Vec2) -> Vec2 {
        if (to - self.to).length() > 0.5 {
            *self = Self { from: self.now(ctx), to, start: ctx.input(|i| i.time) };
        }
        self.to = to;
        self.now(ctx)
    }
    fn now(&self, ctx: &egui::Context) -> Vec2 {
        self.from + (self.to - self.from) * since(ctx, self.start, CALM)
    }
}

/// The colour between two others.
pub fn mix(a: Color32, b: Color32, f: f32) -> Color32 {
    a.lerp_to_gamma(b, f)
}
