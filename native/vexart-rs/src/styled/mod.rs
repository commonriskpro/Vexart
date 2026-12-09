//! Styled components: the Void design system on top of `headless`, with colours from the
//! reactive [`Theme`](crate::theme::Theme). Every component is a small builder (`button("Save")
//! .variant(Variant::Outline)`) that converts into an [`El`](crate::El) (`.into()`, or directly as a child).

pub mod collections;
pub mod display;
pub mod docs;
pub mod inputs;
pub mod overlays;

/// Implement `IntoChildren` (and `From<_> for El`) for styled builders with a `build(self) -> El`.
macro_rules! builders {
    ($($t:ty),* $(,)?) => {$(
        impl From<$t> for crate::ui::El {
            fn from(b: $t) -> crate::ui::El {
                b.build()
            }
        }
        impl crate::ui::IntoChildren for $t {
            fn push_into(self, out: &mut Vec<crate::ui::El>) {
                out.push(self.build());
            }
        }
    )*};
}
pub(crate) use builders;

pub use collections::*;
pub use display::*;
pub use docs::*;
pub use inputs::*;
pub use overlays::*;
