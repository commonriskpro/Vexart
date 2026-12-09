//! Headless components: behaviour, keyboard and pointer interaction and accessibility-style
//! state, with no styling. Each component builds a bare `El` (focus, handlers, structure) and asks
//! the caller for the visuals through a *render closure* that receives a context of signals
//! (checked, hovered, focused, selected index, ...) and returns the `El` to decorate. The closure
//! runs once; everything that changes is a signal the visual props read, so state changes touch
//! only the nodes that depend on them.
//!
//! State is a [`Model`]: *uncontrolled* (`Model::local(initial)`), *two-way bound* to a signal
//! (`Model::bound(sig)` or `sig.into()`) or *controlled* (`Model::controlled(get, on_change)`:
//! the owner decides; the component only requests changes).

pub mod code;
pub mod collections;
pub mod diff;
pub mod display;
pub mod editor;
pub mod form;
pub mod inputs;
pub mod markdown;
pub mod nav;
pub mod overlays;

use crate::events::EventKind;
use crate::reactive::{batch, create_signal, Signal};
use crate::ui::El;
use std::rc::Rc;

/// A boolean that may be fixed, a signal or a closure.
pub type Flag = Rc<dyn Fn() -> bool>;

/// Conversion into a [`Flag`] from a bool, a signal, a closure or a ready flag.
pub trait IntoFlag {
    /// Convert `self` into a [`Flag`].
    fn into_flag(self) -> Flag;
}
impl IntoFlag for bool {
    fn into_flag(self) -> Flag {
        Rc::new(move || self)
    }
}
impl IntoFlag for Signal<bool> {
    fn into_flag(self) -> Flag {
        Rc::new(move || self.get())
    }
}
impl IntoFlag for Flag {
    fn into_flag(self) -> Flag {
        self
    }
}
impl<F: Fn() -> bool + 'static> IntoFlag for F {
    fn into_flag(self) -> Flag {
        Rc::new(self)
    }
}

/// A [`Flag`] that is always `false`.
pub fn no() -> Flag {
    Rc::new(|| false)
}

/// Component state: a value the component reads and requests changes of.
pub struct Model<T: Clone + 'static> {
    get: Rc<dyn Fn() -> T>,
    set: Rc<dyn Fn(T)>,
}

impl<T: Clone + 'static> Clone for Model<T> {
    fn clone(&self) -> Self {
        Model { get: self.get.clone(), set: self.set.clone() }
    }
}

impl<T: Clone + 'static> Model<T> {
    /// Uncontrolled: the component owns the state, starting at `initial`.
    pub fn local(initial: T) -> Model<T> {
        Model::bound(create_signal(initial))
    }

    /// Two-way bound to `sig`: reads track it, changes write it.
    pub fn bound(sig: Signal<T>) -> Model<T> {
        Model { get: Rc::new(move || sig.get_clone()), set: Rc::new(move |v| sig.set(v)) }
    }

    /// Controlled: the owner supplies the value and handles change requests.
    pub fn controlled(get: impl Fn() -> T + 'static, on_change: impl Fn(T) + 'static) -> Model<T> {
        Model { get: Rc::new(get), set: Rc::new(on_change) }
    }

    /// Also run `f` after every change request (any kind of model).
    pub fn on_change(self, f: impl Fn(&T) + 'static) -> Model<T> {
        let set = self.set;
        Model {
            get: self.get,
            set: Rc::new(move |v| {
                f(&v);
                set(v);
            }),
        }
    }

    /// The value (tracked inside effects).
    pub fn get(&self) -> T {
        (self.get)()
    }

    /// Request a change of the value (written, or handed to the owner for a controlled model).
    pub fn set(&self, v: T) {
        (self.set)(v)
    }

    /// A closure reading the value, for reactive props.
    pub fn reader(&self) -> impl Fn() -> T + 'static {
        let get = self.get.clone();
        move || get()
    }
}

impl<T: Clone + 'static> From<Signal<T>> for Model<T> {
    fn from(s: Signal<T>) -> Self {
        Model::bound(s)
    }
}

impl From<bool> for Model<bool> {
    fn from(v: bool) -> Self {
        Model::local(v)
    }
}
impl From<f32> for Model<f32> {
    fn from(v: f32) -> Self {
        Model::local(v)
    }
}
impl From<&str> for Model<String> {
    fn from(v: &str) -> Self {
        Model::local(v.to_owned())
    }
}
impl From<String> for Model<String> {
    fn from(v: String) -> Self {
        Model::local(v)
    }
}
impl From<usize> for Model<usize> {
    fn from(v: usize) -> Self {
        Model::local(v)
    }
}

/// Pointer and focus state of one element, as signals.
#[derive(Clone, Copy)]
pub struct Ix {
    /// `true` while the pointer is over the element.
    pub hover: Signal<bool>,
    /// `true` while a mouse button is held down on the element.
    pub press: Signal<bool>,
    /// `true` while the element has keyboard focus.
    pub focus: Signal<bool>,
}

impl Ix {
    /// All three signals start `false`.
    pub fn new() -> Ix {
        Ix { hover: create_signal(false), press: create_signal(false), focus: create_signal(false) }
    }

    /// Wire the signals to `el` (enter/leave, mouse down/up, focus/blur). The press / key /
    /// press-class handlers stay free for the component.
    pub fn attach(self, el: El) -> El {
        el.on_enter(move |_| self.hover.set(true))
            .on_leave(move |_| {
                batch(|| {
                    self.hover.set(false);
                    self.press.set(false);
                })
            })
            .on_mouse_down(move |_| self.press.set(true))
            .on_mouse_up(move |_| self.press.set(false))
            .on_focus(move |_| self.focus.set(true))
            .on_blur(move |_| self.focus.set(false))
    }
}

impl Default for Ix {
    fn default() -> Self {
        Ix::new()
    }
}

/// `true` for Space or Enter (the activation keys).
pub fn is_activate(kind: &EventKind) -> bool {
    use crate::events::Key;
    matches!(kind, EventKind::Key(k) if matches!(k.key, Key::Enter | Key::Char(' ')) && !k.mods.ctrl && !k.mods.alt && !k.mods.meta)
}
