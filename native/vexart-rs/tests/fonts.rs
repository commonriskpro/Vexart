//! Font registry and text cache clearing.

use vexart_rs::fonts::{clear_font_registry, clear_text_cache, get_font, register_font, unregister_font, FontDescriptor};
use vexart_rs::{boxed, text, App, AppConfig};

#[test]
fn test_registry_defaults_and_unregister() {
    let scope = vexart_rs::reactive::Scope::new(|| {});
    let _scope = scope.enter();
    clear_font_registry();
    assert_eq!(get_font(0), FontDescriptor::new("sans-serif", 14.0));
    assert_eq!(get_font(7), get_font(0), "an unknown id falls back to the default font");
    register_font(7, FontDescriptor { family: "monospace".into(), size: 20.0, weight: Some(700), italic: true });
    assert_eq!(get_font(7).size, 20.0);
    assert!(unregister_font(7));
    assert!(!unregister_font(7), "already gone");
    assert!(!unregister_font(0), "the default font cannot be unregistered");
    clear_font_registry();
}

#[test]
fn test_font_id_styles_text_and_clearing_the_cache_remeasures() {
    let mut app = App::new(AppConfig { width: 400, height: 200, gpu: vexart_core::Gpu::Lazy, ..AppConfig::default() }, || {
        // The registry belongs to the app: register inside its view, before anything is measured.
        register_font(3, FontDescriptor { family: "sans-serif".into(), size: 30.0, weight: None, italic: false });
        boxed().column().width(400.0).height(200.0).children((text("hello").font_id(3), text("hello").font_id(0)))
    })
    .expect("app");
    app.update();
    let ids: Vec<_> = app.tree().children(app.tree().children(app.frame_root()).next().unwrap()).collect();
    let big = app.tree().rect(ids[0]).unwrap();
    let small = app.tree().rect(ids[1]).unwrap();
    assert!(big[3] > small[3], "30 px text is taller than 14 px text: {big:?} vs {small:?}");
    app.in_root(clear_text_cache);
    app.update();
    assert_eq!(app.tree().rect(ids[0]).unwrap(), big, "measuring again gives the same size");
}
