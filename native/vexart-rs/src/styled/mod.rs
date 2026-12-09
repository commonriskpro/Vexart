//! Styled components: the Void design system on top of `headless`, with colours from the
//! reactive [`Theme`](crate::theme::Theme). Every component is a small builder (`button("Save")
//! .variant(Variant::Outline)`) that converts into an [`El`] (`.into()`, or directly as a child).

pub mod display;
pub mod inputs;
pub mod overlays;

use crate::theme::{theme, Theme};
use crate::ui::El;

/// A reactive value derived from the current theme: `bg(rx(|t| t.card))`.
pub fn rx<T>(f: impl Fn(&Theme) -> T + 'static) -> impl Fn() -> T + 'static {
    let s = theme();
    move || f(&s.get())
}

/// Implement `IntoChildren` (and `From<_> for El`) for styled builders with a `build(self) -> El`.
macro_rules! builders {
    ($($t:ty),* $(,)?) => {$(
        impl From<$t> for El {
            fn from(b: $t) -> El {
                b.build()
            }
        }
        impl crate::ui::IntoChildren for $t {
            fn push_into(self, out: &mut Vec<El>) {
                out.push(self.build());
            }
        }
    )*};
}
pub(crate) use builders;

pub use display::*;
pub use inputs::*;
pub use overlays::*;
