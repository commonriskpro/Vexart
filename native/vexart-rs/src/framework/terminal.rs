//! Terminal identification and capability inference, mirroring the TypeScript engine
//! (`packages/engine/src/terminal/{detect,caps,tmux}.ts`). Pure functions over an environment
//! lookup, so every branch is testable without touching the process environment.

/// The terminal emulator, as the TypeScript `detect` orders the checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalKind {
    /// Ghostty.
    Ghostty,
    /// Kitty.
    Kitty,
    /// WezTerm.
    WezTerm,
    /// iTerm2.
    ITerm2,
    /// Alacritty.
    Alacritty,
    /// foot.
    Foot,
    /// Contour.
    Contour,
    /// The Herdr multiplexer (embedded Ghostty VT).
    Herdr,
    /// Some xterm-compatible terminal.
    Xterm,
    /// Nothing recognised.
    Unknown,
}

/// An environment lookup (`std::env::var` for the real process).
pub type Env<'a> = &'a dyn Fn(&str) -> Option<String>;

/// The process environment.
pub fn process_env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn has(env: Env, k: &str) -> bool {
    env(k).is_some()
}

/// Which terminal emulator is running (same order as the TypeScript `detect`).
pub fn detect(env: Env) -> TerminalKind {
    use TerminalKind::*;
    let term = env("TERM").unwrap_or_default();
    if env("HERDR_ENV").as_deref() == Some("1") {
        return Herdr;
    }
    if has(env, "GHOSTTY_RESOURCES_DIR") {
        return Ghostty;
    }
    if has(env, "KITTY_PID") || has(env, "KITTY_WINDOW_ID") || term == "xterm-kitty" {
        return Kitty;
    }
    if has(env, "WEZTERM_EXECUTABLE") || has(env, "WEZTERM_PANE") {
        return WezTerm;
    }
    if has(env, "ITERM_SESSION_ID") || env("LC_TERMINAL").is_some_and(|v| v.to_lowercase().contains("iterm")) {
        return ITerm2;
    }
    if has(env, "ALACRITTY_LOG") || has(env, "ALACRITTY_WINDOW_ID") {
        return Alacritty;
    }
    if term.starts_with("foot") {
        return Foot;
    }
    if env("TERMINAL_NAME").as_deref() == Some("contour") {
        return Contour;
    }
    match env("TERM_PROGRAM").map(|v| v.to_lowercase()).as_deref() {
        Some("ghostty") => return Ghostty,
        Some("wezterm") => return WezTerm,
        Some("iterm.app") => return ITerm2,
        _ => {}
    }
    if term.contains("xterm") || term.contains("256color") {
        return Xterm;
    }
    Unknown
}

/// Inside a tmux pane: `TMUX` set and a `screen`/`tmux` TERM (a terminal started from a pane
/// inherits `TMUX` but restores its own TERM).
pub fn in_tmux(env: Env) -> bool {
    has(env, "TMUX") && env("TERM").is_some_and(|t| t.starts_with("screen") || t.starts_with("tmux"))
}

/// The terminal behind tmux, from the variables the outer emulator exports and tmux inherits.
pub fn parent_terminal(env: Env) -> TerminalKind {
    use TerminalKind::*;
    if !in_tmux(env) {
        return detect(env);
    }
    let prog = env("TERM_PROGRAM").map(|v| v.to_lowercase()).unwrap_or_default();
    if env("HERDR_ENV").as_deref() == Some("1") {
        Herdr
    } else if has(env, "GHOSTTY_RESOURCES_DIR") || prog == "ghostty" {
        Ghostty
    } else if has(env, "KITTY_PID") || has(env, "KITTY_WINDOW_ID") || env("TERM").as_deref() == Some("xterm-kitty") || prog == "kitty" {
        Kitty
    } else if has(env, "WEZTERM_EXECUTABLE") || has(env, "WEZTERM_PANE") || prog == "wezterm" {
        WezTerm
    } else if has(env, "ITERM_SESSION_ID") || env("LC_TERMINAL").is_some_and(|v| v.to_lowercase().contains("iterm")) || prog == "iterm.app" {
        ITerm2
    } else if has(env, "ALACRITTY_LOG") || has(env, "ALACRITTY_WINDOW_ID") || prog == "alacritty" {
        Alacritty
    } else if env("TERMINAL_NAME").as_deref() == Some("contour") {
        Contour
    } else {
        Unknown
    }
}

/// An SSH session (shared memory cannot reach a remote terminal).
pub fn is_remote(env: Env) -> bool {
    has(env, "SSH_CONNECTION") || has(env, "SSH_CLIENT") || has(env, "SSH_TTY")
}

/// How Kitty graphics bytes reach the terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transmission {
    /// Base64 inside the escape stream (works everywhere, also over SSH).
    Direct,
    /// POSIX shared memory the terminal maps (local terminals only).
    Shm,
}

/// What the terminal can do, inferred from the environment (no I/O).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caps {
    /// The emulator (inside tmux, the pane's own identity).
    pub kind: TerminalKind,
    /// Kitty graphics protocol.
    pub kitty_graphics: bool,
    /// Kitty Unicode placeholders (pixel images inside tmux).
    pub kitty_placeholder: bool,
    /// Kitty keyboard protocol.
    pub kitty_keyboard: bool,
    /// Sixel graphics (reported only; this frontend renders through Kitty graphics).
    pub sixel: bool,
    /// 24-bit colour.
    pub truecolor: bool,
    /// SGR-Pixel mouse (mode 1016): pixel-precision pointer coordinates.
    pub mouse_pixel: bool,
    /// Running inside tmux.
    pub tmux: bool,
    /// The terminal behind tmux.
    pub parent: Option<TerminalKind>,
    /// Best transmission mode (`Shm` for local graphics-capable terminals, else `Direct`).
    pub transmission: Transmission,
}

/// Infer the capabilities (the TypeScript `inferCaps`).
pub fn infer_caps(env: Env) -> Caps {
    use TerminalKind::*;
    let kind = detect(env);
    let tmux = in_tmux(env);
    let parent = tmux.then(|| parent_terminal(env));
    let effective = if tmux { parent.unwrap_or(Unknown) } else { kind };
    let mut c = Caps {
        kind,
        kitty_graphics: false,
        kitty_placeholder: false,
        kitty_keyboard: false,
        sixel: false,
        truecolor: matches!(env("COLORTERM").as_deref(), Some("truecolor" | "24bit")),
        mouse_pixel: false,
        tmux,
        parent,
        transmission: Transmission::Direct,
    };
    match effective {
        Ghostty | Kitty | Herdr => {
            c.truecolor = true;
            c.kitty_graphics = !tmux;
            // The placeholder path needs tmux's DCS passthrough; `allow-passthrough` is a tmux
            // option the TypeScript engine checks with a live `tmux show-options`.
            c.kitty_placeholder = tmux;
            c.kitty_keyboard = !tmux;
            c.mouse_pixel = true;
        }
        WezTerm => {
            c.truecolor = true;
            c.kitty_graphics = !tmux;
            c.kitty_keyboard = !tmux;
            c.sixel = true;
            c.mouse_pixel = true;
        }
        Foot | Contour => {
            c.truecolor = true;
            c.kitty_graphics = !tmux;
            c.kitty_keyboard = !tmux;
            c.sixel = true;
            c.mouse_pixel = true;
        }
        ITerm2 => {
            c.truecolor = true;
            c.sixel = true;
        }
        Alacritty => c.truecolor = true,
        Xterm | Unknown => {}
    }
    if (c.kitty_graphics || c.kitty_placeholder) && !is_remote(env) {
        c.transmission = Transmission::Shm;
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
    }

    #[test]
    fn detect_orders_like_the_ts_engine() {
        assert_eq!(detect(&env(&[("GHOSTTY_RESOURCES_DIR", "/x"), ("TERM", "xterm-kitty")])), TerminalKind::Ghostty);
        assert_eq!(detect(&env(&[("TERM", "xterm-kitty")])), TerminalKind::Kitty);
        assert_eq!(detect(&env(&[("HERDR_ENV", "1"), ("KITTY_PID", "3")])), TerminalKind::Herdr);
        assert_eq!(detect(&env(&[("TERM", "foot-extra")])), TerminalKind::Foot);
        assert_eq!(detect(&env(&[("LC_TERMINAL", "iTerm2")])), TerminalKind::ITerm2);
        assert_eq!(detect(&env(&[("TERM", "xterm-256color")])), TerminalKind::Xterm);
        assert_eq!(detect(&env(&[])), TerminalKind::Unknown);
    }

    #[test]
    fn caps_choose_shm_locally_and_direct_over_ssh() {
        let local = infer_caps(&env(&[("TERM_PROGRAM", "ghostty")]));
        assert!(local.kitty_graphics && local.transmission == Transmission::Shm && local.mouse_pixel);
        let remote = infer_caps(&env(&[("TERM_PROGRAM", "ghostty"), ("SSH_CONNECTION", "1 2 3 4")]));
        assert!(remote.kitty_graphics && remote.transmission == Transmission::Direct);
        let plain = infer_caps(&env(&[("TERM", "xterm-256color")]));
        assert!(!plain.kitty_graphics && plain.transmission == Transmission::Direct);
    }

    #[test]
    fn tmux_uses_the_parent_and_placeholders_not_plain_graphics() {
        let c = infer_caps(&env(&[("TMUX", "/tmp/t,1,0"), ("TERM", "tmux-256color"), ("GHOSTTY_RESOURCES_DIR", "/x")]));
        assert!(c.tmux && !c.kitty_graphics && c.kitty_placeholder && !c.kitty_keyboard);
        assert_eq!(c.parent, Some(TerminalKind::Ghostty));
        // TMUX inherited but TERM restored by a terminal started from a pane: not tmux.
        assert!(!in_tmux(&env(&[("TMUX", "x"), ("TERM", "xterm-256color")])));
    }
}
