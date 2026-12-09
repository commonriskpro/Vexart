# Starting a vexart-rs app

There is no `vexart new` command: Cargo is the project tool. Scaffold by copying this directory:

1. `cp -r native/vexart-rs/examples/template_app ../my-app && cd ../my-app`
2. `mv Cargo.toml.tmpl Cargo.toml && mkdir src && mv main.rs.tmpl src/main.rs`
3. Fix the `path` of the `vexart-rs` dependency, then `cargo run --release`.

The `.tmpl` names keep Cargo from treating this directory as part of the workspace. The
template is a sketch of the API shape; `examples/app.rs` is the compiled, tested reference.

## Hot reload

`subsecond` (Dioxus hot-patching) was not evaluated: it needs a patchable host loop and a
linker setup that is out of scope for this crate. Use `cargo watch -x 'run --release'` or
the headless `--script` mode of the examples to iterate on layout without a terminal.
