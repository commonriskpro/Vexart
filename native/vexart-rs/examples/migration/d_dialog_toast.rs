//! (d) A dialog opened from a button, and a toast fired from a button.
//!
//! TypeScript before (`@vexart/styled` Dialog parts + `createToaster`):
//!
//! ```ts
//! import { createSignal } from "solid-js"
//! import { createToaster } from "@vexart/headless"
//! import { Button, Dialog, DialogDescription, DialogFooter, DialogTitle, Toaster } from "@vexart/styled"
//!
//! function Page() {
//!   const [open, setOpen] = createSignal(false)
//!   const toaster = createToaster()
//!   return (
//!     <box direction="column" gap={8}>
//!       <Button onPress={() => setOpen(true)}>Open dialog</Button>
//!       <Button variant="secondary" onPress={() => toaster.toast("Saved")}>Fire toast</Button>
//!       <Dialog open={open()} onOpenChange={setOpen}>
//!         <DialogTitle>Delete project</DialogTitle>
//!         <DialogDescription>This cannot be undone.</DialogDescription>
//!         <DialogFooter>
//!           <Button onPress={() => setOpen(false)}>Close</Button>
//!         </DialogFooter>
//!       </Dialog>
//!       <Toaster toaster={toaster} />
//!     </box>
//!   )
//! }
//! ```
//!
//! Idiom differences:
//!
//! * There is no compound `<Dialog><DialogTitle/>...` tree: `dialog(open, || content)` takes a
//!   closure that builds the content each time the dialog opens, and `dialog_title`,
//!   `dialog_description` and `dialog_footer` are plain functions returning elements.
//! * `open` is a `Signal<bool>` (converted into the dialog's `Model<bool>`); closing is
//!   `open.set(false)`. Escape and a backdrop click close it too, without extra code.
//! * The dialog and the toast stack render in the overlay layer, so where in the tree you put
//!   them does not affect layout.
//! * The toaster is created in the view and `toaster.view()` is mounted once. `VoidToaster` is
//!   `Clone` (not `Copy`): clone it into each closure that fires toasts.

use vexart_rs::framework::{mount, AppOptions};
use vexart_rs::headless::overlays::ToastVariant;
use vexart_rs::reactive::create_signal;
use vexart_rs::styled::{button, Variant, dialog, dialog_description, dialog_footer, dialog_title, toaster};
use vexart_rs::{boxed, El};

/// The view: two buttons, the dialog and the toast stack.
pub fn view() -> El {
    let open = create_signal(false);
    let toasts = toaster();
    let fire = toasts.clone();
    boxed().column().gap(8.0).padding(16.0).children((
        button("Open dialog").on_press(move || open.set(true)),
        button("Fire toast").variant(Variant::Secondary).on_press(move || {
            fire.push("Saved", ToastVariant::Success, Some("Your changes are stored"));
        }),
        // The content closure runs on every open; `open` is `Copy` so it moves in freely.
        dialog(open, move || {
            boxed().column().gap(8.0).children((
                dialog_title("Delete project"),
                dialog_description("This cannot be undone."),
                dialog_footer(button("Close").on_press(move || open.set(false))),
            ))
        })
        .build(),
        toasts.view(),
    ))
}

/// Run it in a terminal.
#[allow(dead_code)]
pub fn run() {
    mount(AppOptions::new("dialog"), |_| view()).expect("mount");
}
