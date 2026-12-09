//! Display components: progress bar (code, markdown and diff views live in `code`, `markdown`
//! and `diff` next to it).

use crate::ui::El;
use std::rc::Rc;

/// Context handed to the `progress_bar` render closure.
pub struct ProgressCtx {
    /// 0.0..=1.0.
    pub ratio: Rc<dyn Fn() -> f32>,
    /// The current value, in `0.0..=max`.
    pub value: Rc<dyn Fn() -> f32>,
    /// The value that counts as 100%.
    pub max: f32,
}

/// A progress bar of `value` out of `max` (the ratio is clamped to 0..=1).
pub fn progress_bar(value: impl Fn() -> f32 + 'static, max: f32, render: impl FnOnce(ProgressCtx) -> El) -> El {
    let value = Rc::new(value);
    let v = value.clone();
    render(ProgressCtx { ratio: Rc::new(move || (v() / max).clamp(0.0, 1.0)), value, max })
}
