use vexart_core::*;
fn fp(label: &str) {
    let (rss, foot) = vexart_rs::sys::memory();
    eprintln!("{label:<34} rss {:>6.1} MB  footprint {:>6.1} MB", rss as f64 / 1048576.0, foot as f64 / 1048576.0);
}
fn main() {
    if std::env::args().any(|a| a == "--sizes") {
        use std::mem::size_of;
        eprintln!("vexart_rs::tree::Node      {}", size_of::<vexart_rs::tree::Node>());
        eprintln!("vexart_rs::style::Style    {}", size_of::<vexart_rs::style::Style>());
        eprintln!("vexart_rs::style::TextStyle {}", size_of::<vexart_rs::style::TextStyle>());
        eprintln!("vexart_rs::tree::Ext       {}", size_of::<vexart_rs::tree::Ext>());
        eprintln!("taffy::Style               {}", size_of::<taffy::Style>());
        eprintln!("taffy::Layout              {}", size_of::<taffy::Layout>());
        eprintln!("taffy::Cache               {}", size_of::<taffy::Cache>());
        return;
    }
    fp("process start");
    let mut core = Context::new(ContextConfig { transport: TransportMode::Direct, output: Output::Discard, ..ContextConfig::default() }).unwrap();
    fp("Context::new (device, eager)");
    std::thread::sleep(std::time::Duration::from_millis(1500));
    fp("  +1.5s (warm-up thread settled)");
    let t = core.create_target(1920, 1080).unwrap();
    fp("create_target 1920x1080");
    let _ = core.measure_text("hello", &["sans-serif"], 14.0, 400, false);
    fp("first measure_text (fontdb scan)");
    let mut cmds = CommandBuffer::new();
    cmds.push_shape_rect(&ShapeRect { rect: Rect::from_pixels(10.0, 10.0, 100.0, 100.0, 1920.0, 1080.0), size: Size { w: 100.0, h: 100.0 }, radii: Radii::Uniform(8.0), fill: Color::rgba(255, 0, 0, 255), stroke: Color::TRANSPARENT, stroke_width: 0.0, emulated_clip: false }).unwrap();
    core.begin_layer(t, LoadMode::Clear(Color::rgba(0, 0, 0, 255))).unwrap();
    core.submit(t, &cmds).unwrap();
    core.end_layer(t).unwrap();
    fp("first shape submit (pipelines)");
    let run = TextRun { x: 10.0, y: 10.0, font_size: 14.0, line_height: 17.0, max_width: 300.0, color: Color::rgba(255, 255, 255, 255), weight: 400, italic: false, families: "sans-serif", text: "Hello world, atlas test 0123456789" };
    core.begin_layer(t, LoadMode::Load).unwrap();
    core.render_text_batch(t, &[run]).unwrap();
    core.end_layer(t).unwrap();
    fp("first text batch (atlas, glyph pipe)");
    core.emit_frame(t, 1).unwrap();
    fp("first emit_frame direct (readback)");
    for _ in 0..30 { core.emit_frame(t, 1).unwrap(); }
    fp("30 more direct emits");
    core.set_transport_mode(TransportMode::Shm);
    for _ in 0..5 { let (h, _) = core.emit_frame_shm_owned(t, 1).unwrap(); core.shm_release(h, true).unwrap(); }
    fp("5 shm emits");
    if let Some(secs) = std::env::var("MEMPROBE_HOLD").ok().and_then(|v| v.parse::<u64>().ok()) {
        eprintln!("holding {secs}s (pid {}) for vmmap/footprint", std::process::id());
        std::thread::sleep(std::time::Duration::from_secs(secs));
    }
    eprintln!("peak rss {:.1} MB", vexart_rs::sys::peak_rss() as f64 / 1048576.0);
}
