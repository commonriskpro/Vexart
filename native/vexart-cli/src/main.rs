//! The `vexart` command-line tool.
//!
//! Arguments are parsed by hand: three subcommands with a handful of flags each do not justify an
//! argument-parsing framework (and its compile time) in a tool whose whole point is a quick start.

mod dev;
mod doctor;
mod inspect;
mod job;
mod mcp;
mod new;
mod watch;

const HELP: &str = "\
vexart: tooling for Vexart apps

Usage: vexart <command> [options]

Commands:
  new <name>     create a new app from the template (alias: create)
  dev [-- args]  run the app in the current project; rebuild and restart it when sources change
  inspect <cmd>  inspect and drive a running app (tree, find, click, key, type, screenshot, stats)
  mcp            serve the inspect operations as an MCP server on stdio
  doctor         report the terminal's graphics, mouse and shared-memory support and the GPU

Options:
  -h, --help     show this help, or help for a command (`vexart dev --help`)
  -V, --version  show the version

Exit status: 0 on success; 1 when the work could not be done (a failed request, a missing GPU, the
app's own failure); 2 when the command line is wrong (unknown command or option, missing argument).
`vexart dev` ends with the app's exit code on a normal quit.

There is no `build` command: Cargo is the build tool. Build an app for release with
`cargo build --release`.
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(run(&args));
}

fn wants_help(args: &[String]) -> bool {
    // Only before a `--`: after it the arguments belong to the app.
    args.iter().take_while(|a| *a != "--").any(|a| a == "-h" || a == "--help")
}

fn run(args: &[String]) -> i32 {
    let Some((command, rest)) = args.split_first() else {
        print!("{HELP}");
        return 0;
    };
    let help = |text: &str| {
        print!("{text}");
        0
    };
    match command.as_str() {
        "-h" | "--help" | "help" => help(HELP),
        "-V" | "--version" | "version" => {
            println!("vexart {}", env!("CARGO_PKG_VERSION"));
            0
        }
        "new" | "create" if wants_help(rest) => help(new::USAGE),
        "new" | "create" => new::run(rest),
        "dev" if wants_help(rest) => help(dev::USAGE),
        "dev" => dev::run(rest),
        "inspect" if wants_help(rest) => help(inspect::USAGE),
        "inspect" => inspect::run(rest),
        "mcp" if wants_help(rest) => help(mcp::USAGE),
        "mcp" => mcp::run(rest),
        "doctor" if wants_help(rest) => help(doctor::USAGE),
        "doctor" => doctor::run(rest),
        "build" => {
            eprintln!("vexart: there is no `build` command; use `cargo build --release`.");
            2
        }
        other => {
            eprintln!("vexart: unknown command `{other}`\n\n{HELP}");
            2
        }
    }
}
