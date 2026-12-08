//! Builder-style authoring: `boxed().row().gap(8.0).bg(rgba(0x262626ff)).children((text("hi"), ...))`.
//! No proc macro. A builder is a plain description (`El`); `Tree::mount` turns it into nodes
//! and creates the effects of its reactive props.

use crate::reactive::{bind, IntoReactive, Reactive};
use crate::style::*;
use crate::tree::{Change, NodeId, Tree};
use vexart_core::Color;

type Binder = Box<dyn FnOnce(NodeId)>;

pub struct El {
    text: Option<String>,
    style: Style,
    tstyle: TextStyle,
    binds: Vec<Binder>,
    children: Vec<El>,
}

pub fn boxed() -> El {
    El { text: None, style: Style::default(), tstyle: TextStyle::default(), binds: Vec::new(), children: Vec::new() }
}

/// A text node. `content` may be a `&str`, a `String` or a closure/signal returning `String`.
pub fn text(content: impl IntoReactive<String>) -> El {
    let mut el = boxed();
    match content.into_reactive() {
        Reactive::Static(s) => el.text = Some(s),
        Reactive::Dyn(f) => {
            el.text = Some(String::new());
            el.binds.push(Box::new(move |id| bind(id, f, Change::Text)));
        }
    }
    el
}

pub trait IntoChildren {
    fn push_into(self, out: &mut Vec<El>);
}

impl IntoChildren for El {
    fn push_into(self, out: &mut Vec<El>) {
        out.push(self);
    }
}

impl IntoChildren for Vec<El> {
    fn push_into(self, out: &mut Vec<El>) {
        out.extend(self);
    }
}

macro_rules! tuple_children {
    ($($name:ident),+) => {
        impl<$($name: IntoChildren),+> IntoChildren for ($($name,)+) {
            #[allow(non_snake_case)]
            fn push_into(self, out: &mut Vec<El>) {
                let ($($name,)+) = self;
                $($name.push_into(out);)+
            }
        }
    };
}
tuple_children!(A);
tuple_children!(A, B);
tuple_children!(A, B, C);
tuple_children!(A, B, C, D);
tuple_children!(A, B, C, D, E);
tuple_children!(A, B, C, D, E, F);
tuple_children!(A, B, C, D, E, F, G);
tuple_children!(A, B, C, D, E, F, G, H);

impl El {
    /// Set a prop: stored directly when static, bound through an effect when reactive.
    fn prop<T: 'static>(
        mut self,
        value: impl IntoReactive<T>,
        set: fn(&mut Self, T),
        wrap: fn(T) -> Change,
    ) -> Self {
        match value.into_reactive() {
            Reactive::Static(v) => set(&mut self, v),
            Reactive::Dyn(f) => self.binds.push(Box::new(move |id| bind(id, f, wrap))),
        }
        self
    }

    pub fn row(mut self) -> Self {
        self.style.dir = Dir::Row;
        self
    }

    pub fn column(mut self) -> Self {
        self.style.dir = Dir::Column;
        self
    }

    pub fn gap(self, v: impl IntoReactive<f32>) -> Self {
        self.prop(v, |e, v| e.style.gap = v, Change::Gap)
    }

    /// Uniform padding.
    pub fn padding(self, v: impl IntoReactive<f32>) -> Self {
        self.prop(v, |e, v| e.style.padding = [v; 4], |v| Change::Padding([v; 4]))
    }

    pub fn width(self, v: impl IntoReactive<Dim>) -> Self {
        self.prop(v, |e, v| e.style.width = v, Change::Width)
    }

    pub fn height(self, v: impl IntoReactive<Dim>) -> Self {
        self.prop(v, |e, v| e.style.height = v, Change::Height)
    }

    pub fn grow(mut self, v: f32) -> Self {
        self.style.grow = v;
        self
    }

    pub fn align(mut self, v: Align) -> Self {
        self.style.align = v;
        self
    }

    pub fn justify(mut self, v: Justify) -> Self {
        self.style.justify = v;
        self
    }

    pub fn bg(self, v: impl IntoReactive<Color>) -> Self {
        self.prop(v, |e, v| e.style.bg = v, Change::Bg)
    }

    pub fn radius(self, v: impl IntoReactive<f32>) -> Self {
        self.prop(v, |e, v| e.style.radius = [v; 4], |v| Change::Radius([v; 4]))
    }

    /// Per-corner radii: top-left, top-right, bottom-right, bottom-left.
    pub fn radii(mut self, v: [f32; 4]) -> Self {
        self.style.radius = v;
        self
    }

    pub fn border(self, v: impl IntoReactive<Border>) -> Self {
        self.prop(v, |e, v| e.style.border = v, Change::Border)
    }

    pub fn gradient(self, v: impl IntoReactive<Option<LinearGradient>>) -> Self {
        self.prop(v, |e, v| e.style.gradient = v, Change::Gradient)
    }

    pub fn shadow(self, v: impl IntoReactive<Option<BoxShadow>>) -> Self {
        self.prop(v, |e, v| e.style.shadow = v, Change::Shadow)
    }

    // text props
    pub fn color(self, v: impl IntoReactive<Color>) -> Self {
        self.prop(v, |e, v| e.tstyle.color = v, Change::TextColor)
    }

    pub fn size(self, v: impl IntoReactive<f32>) -> Self {
        self.prop(v, |e, v| e.tstyle.size = v, Change::TextSize)
    }

    pub fn weight(self, v: impl IntoReactive<u16>) -> Self {
        self.prop(v, |e, v| e.tstyle.weight = v, Change::TextWeight)
    }

    pub fn child(mut self, c: El) -> Self {
        self.children.push(c);
        self
    }

    pub fn children(mut self, c: impl IntoChildren) -> Self {
        c.push_into(&mut self.children);
        self
    }
}

impl From<f32> for Dim {
    fn from(v: f32) -> Self {
        Dim::Px(v)
    }
}

impl Tree {
    /// Instantiate `el` (and its subtree) as nodes, create the effects of its reactive props
    /// and return its id. Must run inside the reactive root (`App::new` does).
    pub fn mount(&mut self, el: El) -> NodeId {
        let id = match el.text {
            Some(content) => self.create_text(content, el.tstyle),
            None => self.create_box(el.style),
        };
        for child in el.children {
            let c = self.mount(child);
            self.append(id, c);
        }
        for bind in el.binds {
            bind(id);
        }
        id
    }
}
