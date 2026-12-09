# The app template

`vexart new <name>` scaffolds a project from this directory: `Cargo.toml.tmpl` and `main.rs.tmpl` are
embedded in the `vexart` binary (`native/vexart-cli`), and `{{name}}` and `{{vexart_rs}}` are
substituted when it writes them. The `.tmpl` names keep Cargo from treating this directory as part
of the workspace. The template is a sketch of the API shape; `examples/app.rs` is the compiled,
tested reference.

```sh
cargo run --release -p vexart-cli -- new my-app    # from a checkout of the repository
cd my-app && vexart dev                             # rebuild and restart on every save
```

To copy it by hand instead: copy the directory out of the repository, rename `Cargo.toml.tmpl` to
`Cargo.toml`, `main.rs.tmpl` to `src/main.rs`, and replace the two placeholders.

## Hot reload

`subsecond` (Dioxus hot-patching) was not evaluated: it needs a patchable host loop and a linker
setup that is out of scope for this crate. `vexart dev` rebuilds and restarts the process; the
headless `--script` mode of the examples iterates on layout without a terminal.
