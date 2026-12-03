use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt as _, AnyElement, Context, IntoElement, SharedString, Styled,
    Transformation, px, radians,
};

use crate::ui::icons::{Icon, icon};
use crate::ui::theme;

const FOLD_DURATION: Duration = Duration::from_millis(180);

pub fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

#[derive(Clone, Copy)]
pub struct Fold {
    pub id: usize,
    pub from: f32,
    pub to: f32,
    started: Instant,
    pub duration: Duration,
}

pub fn rerender_after<V: 'static>(fold: Fold, cx: &mut Context<V>) {
    let wait = fold.duration + Duration::from_millis(16);
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(wait).await;
        this.update(cx, |_, cx| cx.notify()).ok();
    })
    .detach();
    cx.notify();
}

impl Fold {
    pub fn toggle(prev: Option<Self>, was_open: bool) -> Self {
        let rest = if was_open { 1.0 } else { 0.0 };
        let (from, open) = prev.map_or((rest, was_open), |f| (f.progress(), f.open()));
        let to = if open { 0.0 } else { 1.0 };
        Self {
            id: prev.map_or(0, |f| f.id + 1),
            from,
            to,
            started: Instant::now(),
            duration: FOLD_DURATION
                .mul_f32((to - from).abs())
                .max(Duration::from_millis(1)),
        }
    }

    pub fn open(&self) -> bool {
        self.to > 0.5
    }

    pub fn running(&self) -> bool {
        self.started.elapsed() < self.duration
    }

    pub fn progress(&self) -> f32 {
        let t = (self.started.elapsed().as_secs_f32() / self.duration.as_secs_f32()).min(1.0);
        self.from + (self.to - self.from) * ease_out_cubic(t)
    }
}

pub fn fold_chevron(size: f32, key: String, fold: Option<Fold>, open: bool) -> AnyElement {
    let chevron = move |progress: f32| {
        icon(Icon::ChevronRight, px(size))
            .text_color(theme::text_muted())
            .with_transformation(Transformation::rotate(radians(
                progress * std::f32::consts::FRAC_PI_2,
            )))
    };
    match fold.filter(|f| f.running()) {
        Some(f) => chevron(f.from)
            .with_animation(
                (SharedString::from(key), f.id),
                Animation::new(f.duration).with_easing(ease_out_cubic),
                move |_, t| chevron(f.from + (f.to - f.from) * t),
            )
            .into_any_element(),
        None => chevron(if open { 1.0 } else { 0.0 }).into_any_element(),
    }
}
