mod app;
mod ui;

// The core's modules at this crate's root, so `crate::config` and friends read as they did before the split.
use earworm_core::{
    achievements, artists, cheats, config, deps, export, icons, lookup, manifest, picker, protocol, queue, tag,
    theme, tools, update, view, worker, ytdlp,
};

use std::io::{IsTerminal, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::time::{Duration, Instant};

use anyhow::Result;
use clap::{CommandFactory, FromArgMatches};
use ratatui::crossterm::event::{self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::crossterm::{execute, terminal::SetTitle};

use app::{App, View};
use protocol::{Cmd, Prompt, Reply};
use config::{Cli, Config};

fn main() -> Result<()> {
    let matches = Cli::command().get_matches();
    let cfg = Config::build(Cli::from_arg_matches(&matches)?, &matches)?;
    // Before anything runs a tool, `--check` included, since checking where they are is its job.
    tools::configure(&cfg.tools);
    if cfg.check {
        return check(&cfg);
    }
    if cfg.list {
        list(&cfg);
        return Ok(());
    }
    /* Both ends, because the TUI needs to write frames and read keys. Piped
       or in CI, crossterm's raw mode fails with an OS error about a device
       that tells nobody which of the two is wrong or what does work here. */
    if !std::io::stdout().is_terminal() || !std::io::stdin().is_terminal() {
        anyhow::bail!("earworm needs a terminal · --list and --check work without one");
    }
    let settings = cfg.describe();
    let format = cfg.format.clone();
    let setting_rows = cfg.rows();
    // Read off before the worker takes the config. The bell is read from `setting_rows`, which the screen changes.
    let intro = cfg.intro;
    /* So does the whole of the theme. The palette is only ever read by a
       draw, and `^t` is the one setting the UI writes back by itself, which
       is why the path it writes to comes across here too. */
    let (theme, overridden) = (cfg.theme, cfg.theme_overridden);
    let icons = cfg.icons;
    let (theme_name, themes) = (cfg.theme_name.clone(), cfg.themes.clone());
    let theme_warnings = cfg.theme_warnings.clone();
    let config_file = cfg.config_file.clone();
    let unlocked = Arc::clone(&cfg.unlocked);
    let queue = Arc::clone(&cfg.queue);
    let dir = cfg.dir.clone();
    /* Read before the terminal is taken, like the config. No usable home, or a
       file that exists and cannot be read, turns the feature off for the
       session: announcements that cannot be recorded would only repeat. */
    let achieved = cfg
        .achievements
        .then(achievements::state_path)
        .flatten()
        .and_then(|path| achievements::read_at(&path).ok().map(|known| (path, known)));
    /* The update probe runs beside the worker, not through it: it answers to
       nobody on screen and the result is a one-line hint. A stale cache makes
       it a file read; a fresh one costs at most the probe timeout, which the
       intro absorbs rather than the first frame. */
    let update_rx = update_thread(cfg.update_check);
    let (tx, rx) = mpsc::channel();
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&cancel);
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = Arc::clone(&stop);
    std::thread::spawn(move || worker::run(cfg, tx, worker_cancel, worker_stop, cmd_rx));

    /* Before ratatui takes the terminal, because the query writes an escape
       to stdout and reads the answer back off stdin, and crossterm's event
       loop would eat that answer. The protocol's own handshake rather than a
       guess at `TERM`: Ghostty reports `xterm-256color` and speaks kitty
       anyway, so env-sniffing gets this exactly backwards.

       Only when the terminal can render 24-bit colour, which is not about the
       picture. Kitty carries the image id in each placeholder cell's
       foreground, and `recolour` rewrites every foreground it finds on a
       terminal that cannot do truecolor — that would quantise the id into
       some other number and address a picture nobody transmitted. */
    let picker = graphics_picker();

    let mut terminal = ratatui::init();
    paste_mode();
    let mut app = App::new(cmd_tx, settings);
    app.stop = stop;
    app.setting_rows = setting_rows;
    app.picker = picker;
    // The worker owns the config by now, so this is read across before it goes.
    app.format = format;
    app.theme = theme;
    app.icons = icons;
    app.theme_name = theme_name;
    app.themes = themes;
    app.theme_overridden = overridden;
    app.config_file = config_file;
    app.unlocked = unlocked;
    app.downloads = queue;
    let mut writer = None;
    if let Some((path, known)) = achieved {
        let (tx, handle) = achievements::writer(path);
        app.known = known;
        app.achieved_tx = Some(tx);
        app.achieving = true;
        writer = Some(handle);
    }
    /* Switched off by saying it is already over, which is what every other
       thing that ends it does. A separate flag would be a second answer to
       the same question. */
    app.intro_done = !intro;
    let result = run(&mut terminal, &mut app, rx, update_rx, &theme_warnings);

    cancel.store(true, Ordering::SeqCst);
    ytdlp::stop();
    /* And the other subprocesses: a conversion is minutes of ffmpeg writing
       into the playlist folder, and an orphan keeps going long after the
       terminal is back. */
    lookup::stop();
    // Closes the command channel, which is what ends the worker's service loop.
    app.cmds.take();
    // The same for the achievements writer, so one earned just before `q` still lands.
    app.hide_reward();
    app.achieved_tx.take();
    if let Some(handle) = writer {
        let deadline = Instant::now() + Duration::from_secs(1);
        while !handle.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    /* Exiting part-way through an in-place tag rewrite truncates the file, so
       give the worker a moment to finish one it had already started. */
    let deadline = Instant::now() + Duration::from_secs(5);
    while tag::writing() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    // Out here, where the render loop has ended: a UI thread writing on every paste is what the worker is for.
    let kept = app.downloads.save(&dir);
    let _ = execute!(std::io::stdout(), DisableBracketedPaste);
    ratatui::restore();
    if let Err(err) = kept {
        eprintln!("earworm: the queue could not be kept for next time: {err}");
    }
    /* Left as it was found, near enough: a tab still reading "earworm · Focus
       · 12/40" an hour after the run is a lie the shell would otherwise have
       to notice. Most prompts set their own on the next line anyway. */
    let _ = execute!(std::io::stdout(), SetTitle(""));
    result?;

    match &app.done {
        Some(Ok(summary)) => println!("{summary}"),
        Some(Err(err)) => {
            eprintln!("earworm: {err}");
            std::process::exit(1);
        }
        None => {}
    }
    Ok(())
}

/* The first thing to run on a new machine and the first thing to ask for in
   a bug report, so it answers both: what is installed, what earworm read, and
   what this run would do. Exits non-zero when a tool it cannot work without
   is missing, so a script can act on it. */
/* How this terminal would draw a cover, or `None` for not at all.

   The protocol's own handshake rather than a guess at `TERM`: Ghostty reports
   `xterm-256color` and speaks kitty anyway, so env-sniffing gets this exactly
   backwards. It writes an escape to stdout and reads the answer off stdin,
   so it has to run before ratatui takes the terminal — crossterm's event loop
   would eat the reply — and it must not run at all without one, or it writes
   escapes into somebody's pipe.

   Only when the terminal can render 24-bit colour, which is not about the
   picture: kitty carries the image id in each placeholder cell's foreground,
   and `recolour` rewrites every foreground it finds on a terminal that cannot
   do truecolor. That would quantise the id into some other number and address
   a picture nobody transmitted.

   Costs up to two seconds on a terminal that never answers, which lands in
   front of the first frame. Accepted: the alternative is guessing, and the
   terminals that do not answer are the ones that would have nothing to draw. */
/* Never inflate the cell size the terminal reported. The Kitty transmit
   carries no placement size, so the terminal spans the image over cells by
   its own pixel cell size: an image encoded at twice the reported size spans
   twice the cells, the placeholders cover a quarter of it, and the cover
   shows its top-left corner. Seen on Ghostty, whose `CSI 16 t` answer is
   already in real pixels. */
fn graphics_picker() -> Option<ratatui_image::picker::Picker> {
    if theme::depth() != theme::Depth::Full
        || !std::io::stdout().is_terminal()
        || !std::io::stdin().is_terminal()
    {
        return None;
    }
    ratatui_image::picker::Picker::from_query_stdio().ok()
}

/* What the `--check` row says, from the same decision the pane makes.

   The cell size is on the row because it is the number everything about a
   cover's sharpness follows from, and it is the one number nobody can see: a
   cover is encoded at exactly `cells × this`, so if the art looks like
   squares, this row is where the answer is. */
fn graphics_row(picker: Option<&ratatui_image::picker::Picker>) -> String {
    use ratatui_image::picker::ProtocolType;
    let Some(picker) = picker else {
        return if theme::depth() != theme::Depth::Full {
            "off · needs truecolor · set COLORTERM=truecolor".into()
        } else {
            "off · not a terminal".into()
        };
    };
    let font = picker.font_size();
    let cell = format!("{}x{} per cell", font.width, font.height);
    match picker.protocol_type() {
        ProtocolType::Kitty => format!("kitty · {cell} · cover art in the detail pane"),
        ProtocolType::Iterm2 => format!("iterm2 · {cell} · cover art in the detail pane"),
        ProtocolType::Sixel => format!("sixel · {cell} · cover art in the detail pane"),
        ProtocolType::Halfblocks => {
            format!("halfblocks · {cell} · no graphics protocol answered, covers will be coarse")
        }
    }
}

fn check(cfg: &Config) -> Result<()> {
    let tools = deps::probe_all();
    let config = cfg.config_file.clone();
    let dir = cfg.dir.clone();
    /* The base and, when there is one, the table painted over it: the name
       alone would call a repainted neon "neon", which is the thing somebody
       reading this row is most likely trying to confirm or rule out. */
    let theme_row = if cfg.theme_overridden {
        format!("{} + [colors]", cfg.theme_name)
    } else {
        cfg.theme_name.clone()
    };
    let graphics = graphics_row(graphics_picker().as_ref());
    // Walked once and read twice: the playlist count and the format tally.
    let shelves = if dir.is_dir() { worker::library(&dir) } else { Vec::new() };
    let (text, ready) = deps::report(&deps::Facts {
        tools: &tools,
        config: config.as_deref(),
        config_exists: config.as_deref().is_some_and(Path::is_file),
        key: cfg.acoustid_key.is_some(),
        format: &cfg.format,
        extension: config::extension(&cfg.format),
        theme: &theme_row,
        icons: cfg.icons.name(),
        theme_warnings: &cfg.theme_warnings,
        graphics: &graphics,
        dir: &dir,
        playlists: dir.is_dir().then_some(shelves.len()),
        // A second walk, because `library` drops these before it counts.
        hidden: &if dir.is_dir() { worker::hidden(&dir) } else { Vec::new() },
        convert: cfg.convert,
        off_format: dir.is_dir().then(|| {
            let counts: Vec<usize> = shelves
                .iter()
                .map(|s| app::off_format(s, &cfg.format))
                .filter(|n| *n > 0)
                .collect();
            (counts.iter().sum(), counts.len())
        }),
        apple: cfg.apple,
        /* Script-facing and bounded, so a synchronous answer is fine here:
           the one place earworm is allowed to spend the probe timeout. */
        update: cfg.update_check.then(update::available).flatten(),
    });
    print!("{text}");
    if !ready {
        std::process::exit(1);
    }
    Ok(())
}

/* Plain stdout and no TUI at all, so it can be piped or grepped. The URL is
   on the line because it is the one thing a folder cannot tell you by name. */
fn list(cfg: &Config) {
    let shelves = worker::library(&cfg.dir);
    if shelves.is_empty() {
        println!("no playlists under {}", cfg.dir.display());
        return;
    }
    let widest = shelves.iter().map(|s| s.name.chars().count()).max().unwrap_or(0);
    for shelf in shelves {
        println!("{}", list_line(&shelf, &cfg.format, widest));
    }
}

/// One `--list` row. Kept apart from the printing so it is testable as the
/// text it is, the way `deps::report` is.
fn list_line(shelf: &protocol::Shelf, format: &str, widest: usize) -> String {
    let synced = match (&shelf.url, shelf.synced) {
        (Some(_), Some(at)) => manifest::ago(at),
        (Some(_), None) => "never synced".to_string(),
        /* Nothing to sync from, which is a different answer from having a URL
           and not having got round to it: `S` asks for one rather than
           running. Three states, three words, no colour in it. */
        (None, _) => "no url".to_string(),
    };
    /* Both in one column, since a folder rarely has either and a second
       fixed field would push the URL off an eighty-column terminal. */
    let note = match (shelf.missing, app::off_format(shelf, format)) {
        (0, 0) => String::new(),
        (0, n) => format!(", {n} not {format}"),
        (n, 0) => format!(", {n} missing"),
        (m, n) => format!(", {m} missing, {n} not {format}"),
    };
    /* A dash rather than a blank, so a folder earworm did not download reads
       as an answered question in a script's output rather than as a column
       that failed to print. */
    format!(
        "{:widest$}  {:>4} tracks{:<24}  {synced:<13}  {}",
        shelf.name,
        shelf.tracks,
        note,
        shelf.url.as_deref().unwrap_or("-")
    )
}

/* Off means no thread and no answer, not a failed check; the receiver is
   what makes the result arrive without ever blocking a frame on it. */
fn update_thread(on: bool) -> Option<mpsc::Receiver<String>> {
    if !on {
        return None;
    }
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        /* Only a newer release is worth a message: nothing found ends the
           thread, and the read of the empty channel is what says so. */
        if let Some(latest) = update::available() {
            let _ = tx.send(latest);
        }
    });
    Some(rx)
}

/* One flash however many colours measure badly. The queue is three deep, so
   eight repainted slots would show four and silently drop the rest, and eight
   flashes in a row is nagging even when they all fit. One is the whole of what
   the screen has to say; `--check` is where the list belongs, and the message
   says so rather than leaving the reader to find it. */
fn theme_notice(warnings: &[String]) -> Option<String> {
    match warnings {
        [] => None,
        [one] => Some(format!("theme · {one}")),
        many => Some(format!(
            "theme · {} colours are hard to read on this one  ·  earworm --check lists them",
            many.len()
        )),
    }
}

fn run(
    terminal: &mut ratatui::DefaultTerminal,
    app: &mut App,
    rx: mpsc::Receiver<protocol::Msg>,
    update_rx: Option<mpsc::Receiver<String>>,
    theme_warnings: &[String],
) -> Result<()> {
    let mut title = String::new();
    let mut rang = false;
    /* Like the update notice: the flash is drawn in the header, and the intro
       does not draw one. Said before the loop it would spend most of its life
       behind the animation and the rest of it on a frame nobody was reading
       the header of yet. */
    let mut theme_said = theme_notice(theme_warnings).is_none();
    /* `None` is a real answer (nothing newer, or the check found nothing),
       not "not yet": without the flag a probe that found nothing is polled
       every frame for the rest of the session. */
    let mut update_taken = false;
    while !app.quit {
        loop {
            match rx.try_recv() {
                Ok(msg) => app.apply(msg),
                Err(TryRecvError::Empty) => break,
                /* The worker drops its sender on the way out, so a disconnect
                   before Done means it died. Without this the UI would keep
                   drawing a run that had already stopped. */
                Err(TryRecvError::Disconnected) => {
                    // A worker that asked to quit has already said its piece.
                    if app.done.is_none() && !app.quit {
                        app.done = Some(Err("worker stopped unexpectedly".into()));
                        app.quit = true;
                    }
                    break;
                }
            }
        }
        /* Once, on the first frame with a header to put it on. A colour that
           measures badly is the user's choice about their own screen, so this
           is a remark and not a warning that follows them around. */
        if !theme_said && !app.intro() {
            if let Some(note) = theme_notice(theme_warnings) {
                app.say(note);
            }
            theme_said = true;
        }
        /* One answer per session: after it is taken, the disconnected
           channel is not a dead worker, so the poll stops happening. */
        if !update_taken
            && let Some(update_rx) = &update_rx
        {
            match update_rx.try_recv() {
                Ok(latest) => {
                    /* The intro is the notice's only drawn surface, and
                       `intro = false` is a supported setting: without this
                       the probe runs, writes its cache and throws the answer
                       away, which is the one thing a separate `update_check`
                       key says the user did not ask for. Said once, when it
                       arrives, rather than parked on a bar it would nag from.
                       Not while the intro is up, which is about to say it. */
                    if !app.intro() {
                        app.say(format!(
                            "v{latest} is out  ·  earworm --check has the command"
                        ));
                    }
                    app.update = Some(latest);
                    update_taken = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => update_taken = true,
            }
        }
        if app.recheck {
            app.achieve();
        }
        app.start_queued();
        app.expire_flash();
        terminal.draw(|frame| ui::draw(frame, app))?;
        app.tick = app.tick.wrapping_add(1);

        /* Only on a change, or every frame writes an escape sequence nobody
           asked for. This is what the window tab says while the user is
           doing something else, which is most of a forty-minute sync. */
        let now = window_title(app);
        if now != title {
            let _ = execute!(std::io::stdout(), SetTitle(&now));
            title = now;
        }
        /* Decided once, on the frame the run settles: the elapsed time only
           means the run's length at that moment, and a menu left open for a
           minute would otherwise ring for a run that took five seconds.
           Re-armed by the next run, since a session can sync several. */
        if app.done.is_none() {
            rang = false;
        } else if !rang {
            rang = true;
            if app.notify() && worth_a_bell(app) {
                /* A bell and not OSC 9: an escape sequence a terminal does
                   not know prints its own text into the middle of the
                   screen, and a notification is not worth a torn frame. */
                let _ = write!(std::io::stdout(), "\x07");
                let _ = std::io::stdout().flush();
            }
        }

        /* The intro is the only thing on screen that moves between messages,
           so it is the only thing that needs frames faster than the idle poll. */
        let wait = if app.intro() || app.celebrating().is_some() { 33 } else { 120 };
        if event::poll(Duration::from_millis(wait))? {
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => handle_key(app, key.code, key.modifiers),
                Event::Paste(text) => handle_paste(app, &text),
                _ => {}
            }
        }
    }
    Ok(())
}

/* A forty-minute sync is exactly when the user has gone to do something
   else, which is the whole point of saying so. A run that settles at once is
   not one anybody walked away from: opening a folder from the library
   downloads nothing, and a bell there is noise in the same second as the
   keypress that caused it. */
const NOTIFY_AFTER: Duration = Duration::from_secs(30);

fn worth_a_bell(app: &App) -> bool {
    app.done.is_some()
        && app
            .run_started
            .is_some_and(|at| at.elapsed() >= NOTIFY_AFTER)
}

/// What the terminal's tab strip says. The playlist names which run it is,
/// and the count is the only thing worth switching back for.
fn window_title(app: &App) -> String {
    let mut title = String::from("earworm");
    if !app.playlist.is_empty() {
        title.push_str(&format!(" · {}", app.playlist));
    }
    let (done, total) = app.progress();
    match &app.done {
        Some(Ok(_)) => title.push_str(" · finished"),
        Some(Err(_)) => title.push_str(" · failed"),
        // Nothing to count before the list arrives, and saying 0/0 would
        // make a scan that is working look like one that is stuck.
        None if total > 0 => title.push_str(&format!(" · {done}/{total}")),
        None => {}
    }
    title
}

// Off on every way out, a panic included, or the shell is left wrapping every later paste in escape codes.
// Chained onto ratatui's hook, which restores the rest of the terminal.
fn paste_mode() {
    let _ = execute!(std::io::stdout(), EnableBracketedPaste);
    let restore = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = execute!(std::io::stdout(), DisableBracketedPaste);
        restore(info);
    }));
}

/// A box with the keys takes a paste as typed text, on one line. Anywhere else a paste is links to queue.
fn handle_paste(app: &mut App, text: &str) {
    // Unlike a key, a paste is not swallowed by the intro: it is gone if it is.
    app.intro_done = true;
    // The URL prompt answers with the first link and queues the rest behind it. Not under the console, which
    // has the keys over it, as `handle_key` decides.
    if app.console.is_none()
        && let Some((Prompt::Input { links: true, .. }, _)) = &app.prompt
        && let (found, _) = queue::links(text, &app.unlocked)
        && let [first, _, ..] = &found[..]
    {
        let first = first.clone();
        app.enqueue_behind(Some(&first), text);
        app.input_clear();
        first.chars().for_each(|c| app.input_insert(c));
        handle_prompt_key(app, KeyCode::Enter, KeyModifiers::NONE);
        return;
    }
    let typed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let keys: Option<fn(&mut App, KeyCode, KeyModifiers)> = match &app.prompt {
        _ if app.console.is_some() => Some(handle_console_key),
        Some((Prompt::Input { .. } | Prompt::Form { .. }, _)) => Some(handle_prompt_key),
        Some(_) => None,
        None if app.typing_filter => Some(handle_filter_key),
        None if app.view == View::Artists && app.artists.typing => Some(handle_artists_key),
        None if app.view == View::Pick => Some(handle_pick_list_key),
        None => None,
    };
    match keys {
        Some(keys) => typed.chars().for_each(|c| keys(app, KeyCode::Char(c), KeyModifiers::NONE)),
        None => app.enqueue(text),
    }
}

fn handle_key(app: &mut App, code: KeyCode, mods: KeyModifiers) {
    /* Swallows the key rather than also acting on it: skipping an animation
       must not double as a command the user never saw the screen for. */
    if app.intro() {
        app.intro_done = true;
        return;
    }
    /* Ahead of every screen, including the prompts and the help overlay: the
       point of walking the palettes is to see them on whatever is in front of
       you, and a theme key that works on some screens and not others reads as
       a broken key. `^t` because `t` and `T` are both taken, and because a
       bare letter here would type into the filter box. */
    if matches!(code, KeyCode::Char('t')) && mods.contains(KeyModifiers::CONTROL) {
        app.cycle_theme();
        return;
    }
    if app.console.is_some() {
        handle_console_key(app, code, mods);
        return;
    }
    /* Dismissed by any key, and the key goes no further, like the help
       overlay. `^c` is the exception: an achievement arrives unasked, so
       somebody quitting as one appears must not have to ask twice. */
    let quitting = matches!(code, KeyCode::Char('c')) && mods.contains(KeyModifiers::CONTROL);
    if app.celebrating().is_some() && !quitting {
        app.finish_reward();
        return;
    }
    /* `^z` then `^x` opens the console, ahead of the prompts so it works over
       the URL prompt that refuses a locked link. Two keys because each alone is
       a quit reflex, and any key in between disarms it. */
    let armed = app.armed.take();
    if mods.contains(KeyModifiers::CONTROL) {
        match code {
            KeyCode::Char('z') => {
                app.armed = Some(Instant::now());
                return;
            }
            KeyCode::Char('x') => {
                if armed.is_some_and(|at| at.elapsed() < app::CHORD) {
                    app.console = Some(app::Console::default());
                }
                return;
            }
            _ => {}
        }
    }
    if app.prompt.is_some() {
        handle_prompt_key(app, code, mods);
        return;
    }
    /* Ahead of every screen's keys: it is the UI's own question and the
       answer must not also reach the list behind it. */
    if app.confirm.is_some() {
        handle_confirm_key(app, code, mods);
        return;
    }
    /* The overlay swallows the next key rather than acting on it: anything
       else makes dismissing it a guess about what the key also did. */
    if app.show_help && !matches!(code, KeyCode::Char('q')) {
        app.show_help = false;
        return;
    }
    /* Before the filter box, because both screens share it and the search
       screen is the one that is unusable without it: `/` there edits the
       query the list is built from rather than narrowing a list. */
    // Its query box is always focused, so no `typing_filter` to check and no screen key shadows a letter.
    if app.view == View::Settings {
        handle_settings_key(app, code, mods);
        return;
    }
    // On every screen with a list, and never where it would be a typed comma: a query box or the picker.
    let typing = app.typing_filter || (app.view == View::Artists && app.artists.typing);
    if code == KeyCode::Char(',') && !typing && app.view != View::Pick {
        app.open_settings();
        return;
    }
    if app.view == View::Queue {
        handle_queue_key(app, code, mods);
        return;
    }
    if app.view == View::Pick {
        handle_pick_list_key(app, code, mods);
        return;
    }
    if app.view == View::Found && !app.typing_filter {
        handle_found_key(app, code, mods);
        return;
    }
    if app.view == View::Library && !app.typing_filter {
        handle_library_key(app, code, mods);
        return;
    }
    if app.view == View::Artist {
        handle_page_key(app, code, mods);
        return;
    }
    // Its own query box, so the library's `typing_filter` never applies here.
    if app.view == View::Artists {
        handle_artists_key(app, code, mods);
        return;
    }
    // Before the track keys, which are where an unhandled key would otherwise fall to.
    if app.view == View::Playlist {
        handle_playlist_key(app, code, mods);
        return;
    }
    /* The filter box takes every key while it is open, so `q` types a letter
       instead of ending the session. */
    if app.typing_filter {
        handle_filter_key(app, code, mods);
        return;
    }
    /* The pick owns the keys while it is open: the worker is blocked on the
       answer, so a key that started a command would queue work behind a
       question nothing is going to answer. */
    if app.picking.is_some() {
        handle_pick_key(app, code, mods);
        return;
    }
    match code {
        KeyCode::Char('c') if mods.contains(KeyModifiers::CONTROL) => app.quit = true,
        KeyCode::Char('h') | KeyCode::Char('?') => app.show_help = true,
        KeyCode::Char('q') => app.ask_quit(),
        KeyCode::Char('Q') => app.open_queue(),
        /* One step at a time, and the order lives on `escape_tracks`: the
           filter first, then the marks, then the library. */
        KeyCode::Esc => app.escape_tracks(),
        KeyCode::Char('/') => app.typing_filter = true,
        KeyCode::Char('f') => app.follow = !app.follow,
        /* The same narrowing the finish menu offers, for the times you go
           looking rather than being asked. */
        KeyCode::Char('v') => {
            app.review = !app.review;
            app.snap();
            if app.review && app.shown() == 0 {
                app.review = false;
                app.say("nothing here needs a look");
            }
        }
        // Next and previous of the same set, without hiding what is around
        // them: the run is the context a guess is judged in.
        KeyCode::Char('n') => app.jump_attention(true),
        KeyCode::Char('N') => app.jump_attention(false),
        /* Not `^u`, which is a page up: a bare arm ahead of the ctrl one
           takes the key from it, and undoing a tag write looks nothing like
           the scroll the user asked for. */
        KeyCode::Char('u')
            if !mods.contains(KeyModifiers::CONTROL)
                && app.can_command()
                && app.undoable.is_some() =>
        {
            app.send(Cmd::Undo);
        }
        KeyCode::Char('l') => app.show_logs = !app.show_logs,
        // Sized and scrolled only while it is open, or the keys act on a pane
        // nobody can see.
        KeyCode::Char('L') if app.show_logs => app.logs_tall = !app.logs_tall,
        KeyCode::Char('K') if app.show_logs => app.scroll_logs(true, 1),
        KeyCode::Char('J') if app.show_logs => app.scroll_logs(false, 1),
        KeyCode::Char('j') | KeyCode::Down => app.step(true),
        KeyCode::Char('k') | KeyCode::Up => app.step(false),
        KeyCode::PageDown => app.page(true),
        KeyCode::PageUp => app.page(false),
        KeyCode::Char('d') if mods.contains(KeyModifiers::CONTROL) => app.page(true),
        KeyCode::Char('u') if mods.contains(KeyModifiers::CONTROL) => app.page(false),
        KeyCode::Char('e') if app.can_command() => {
            if let Some(index) = app.selected() {
                app.send(Cmd::Edit(index));
            }
        }
        KeyCode::Char('c') if app.can_command() => {
            if let Some(index) = app.selected() {
                app.send(Cmd::Cover(index));
            }
        }
        KeyCode::Char('T') if app.can_command() => {
            if let Some(index) = app.selected() {
                app.send(Cmd::Search(index));
            }
        }
        KeyCode::Char('r') if app.can_command() => app.send(Cmd::Retry),
        /* Same key as removing a folder on the library screen: one verb,
           delete, aimed at what this screen is about. Live only with proven
           departures on the list, or it is a key that can only refuse. */
        KeyCode::Char('D') if app.can_purge() => app.send(Cmd::Purge),
        KeyCode::Char('S') if app.can_command() => app.send(Cmd::SyncOne),
        KeyCode::Char('p') if app.can_command() && app.can_play() => {
            if let Some(folder) = app.folder.clone() {
                app.send(Cmd::Play(folder));
            }
        }
        KeyCode::Char(' ') => app.toggle_mark(),
        KeyCode::Char('m') => app.mark_like_cursor(),
        // The other question a run raises: one artist's tracks, for the
        // compilation a lookup split across twenty of them.
        KeyCode::Char('M') => app.mark_like_artist(),
        KeyCode::Char('s') if app.can_command() => {
            let targets = app.targets();
            app.send(Cmd::Swap(targets));
        }
        KeyCode::Char('A') if app.can_command() => {
            let targets = app.targets();
            app.send(Cmd::Artist(targets));
        }
        KeyCode::Char('*') if app.can_command() => app.star_track_artist(),
        // The marks, or the row under the cursor, into a custom playlist.
        KeyCode::Char('P') if app.can_command() => {
            let picks = app.picks();
            app.send(Cmd::AddToPlaylist(picks, None));
        }
        KeyCode::Char('g') => app.jump(false),
        KeyCode::Char('G') => app.jump(true),
        _ => {}
    }
}

// The track picker behind `N`. Letters type, so help is F1 and quitting is ^c; Esc closes and keeps the list.
fn handle_pick_list_key(app: &mut App, code: KeyCode, mods: KeyModifiers) {
    let ctrl = mods.contains(KeyModifiers::CONTROL);
    match code {
        KeyCode::Char('c') if ctrl => app.quit = true,
        KeyCode::F(1) => app.show_help = true,
        KeyCode::F(2) => app.pick_toggle_marked_only(),
        KeyCode::Esc if app.pick_has_changes() => app.confirm = Some(app::Confirm::Discard),
        KeyCode::Esc => app.close_picker(),
        KeyCode::Enter if app.can_pick() => {
            let (add, remove) = app.pick_changes();
            if add.is_empty() && remove.is_empty() {
                app.say(if app.pick.existing { "no changes  ·  tab marks or unmarks a track" } else { "nothing to add  ·  type to find tracks, esc keeps the list empty" });
                return;
            }
            let name = std::mem::take(&mut app.pick.name);
            // A list that was already open goes back to its own screen if the change fails.
            if app.pick.existing {
                app.view = View::Playlist;
                app.send(Cmd::EditPlaylist { name, add, remove });
            } else {
                app.view = View::Library;
                app.send(Cmd::AddToPlaylist(add, Some(name)));
            }
        }
        KeyCode::Down => app.pick_move(true, 1),
        KeyCode::Up => app.pick_move(false, 1),
        KeyCode::Char('n') if ctrl => app.pick_move(true, 1),
        KeyCode::Char('p') if ctrl => app.pick_move(false, 1),
        KeyCode::PageDown => app.pick_move(true, app.viewport.max(1)),
        KeyCode::PageUp => app.pick_move(false, app.viewport.max(1)),
        KeyCode::Tab => app.pick_mark(),
        KeyCode::Char('a') if ctrl => app.pick_mark_all(),
        KeyCode::Char('u') if ctrl => app.pick_clear(),
        KeyCode::Char('w') if ctrl => app.pick_word_back(),
        KeyCode::Backspace => app.pick_backspace(),
        KeyCode::Char(c) if !ctrl && !mods.contains(KeyModifiers::ALT) => app.pick_type(c),
        _ => {}
    }
}

/* Movement and the filter box are the same keys as everywhere else. Enter is
   the only one that means something new: it opens the folder the result is in
   and puts the cursor on the track, which is the whole point of the screen. */
fn handle_found_key(app: &mut App, code: KeyCode, mods: KeyModifiers) {
    match code {
        KeyCode::Char('c') if mods.contains(KeyModifiers::CONTROL) => app.quit = true,
        KeyCode::Char('h') | KeyCode::Char('?') => app.show_help = true,
        KeyCode::Char('q') => app.quit_key(),
        /* Back to the library rather than out: the search is a step from it,
           and Esc unwinds one step everywhere else in the tool. The query is
           kept, since it is what narrowed the folder list too. */
        KeyCode::Esc => app.view = View::Library,
        KeyCode::Char('/') => app.typing_filter = true,
        KeyCode::Char('l') => app.show_logs = !app.show_logs,
        KeyCode::Char('j') | KeyCode::Down => app.found_step(true),
        KeyCode::Char('k') | KeyCode::Up => app.found_step(false),
        KeyCode::PageDown => app.page_found(true),
        KeyCode::PageUp => app.page_found(false),
        KeyCode::Char('d') if mods.contains(KeyModifiers::CONTROL) => app.page_found(true),
        KeyCode::Char('u') if mods.contains(KeyModifiers::CONTROL) => app.page_found(false),
        KeyCode::Char('g') => app.found_jump(false),
        KeyCode::Char('G') => app.found_jump(true),
        KeyCode::Tab | KeyCode::Char(' ') => app.found_mark(),
        KeyCode::Enter if app.can_find() => {
            if let Some((shelf, (name, _))) = app.found_at() {
                let (folder, name) = (shelf.path.clone(), name.clone());
                app.from_found = Some(app.filter.clone());
                app.send(Cmd::Open(folder, Some(name)));
            }
        }
        // A folder and a filename, which is all a result is: the worker finds the id.
        KeyCode::Char('P') if app.can_find() => {
            let picks = app.found_picks();
            if !picks.is_empty() {
                app.send(Cmd::AddToPlaylist(picks, None));
            }
        }
        _ => {}
    }
}

// The artists screen. Enter opens an artist's page and `o` the library narrowed to their folders.
fn handle_artists_key(app: &mut App, code: KeyCode, mods: KeyModifiers) {
    let ctrl = mods.contains(KeyModifiers::CONTROL);
    if app.artists.typing {
        match code {
            KeyCode::Esc => {
                app.artists.typing = false;
                app.artist_query(String::clear);
            }
            KeyCode::Enter => app.artists.typing = false,
            KeyCode::Char('c') if ctrl => app.quit = true,
            KeyCode::Char('u') if ctrl => app.artist_query(String::clear),
            // The same word delete the library's box takes.
            KeyCode::Char('w') if ctrl => app.artist_query(|q| {
                let cut = q.trim_end().rfind(' ').map_or(0, |i| i + 1);
                q.truncate(cut);
            }),
            KeyCode::Backspace => app.artist_query(|q| {
                q.pop();
            }),
            KeyCode::Down => app.artist_move(true, 1),
            KeyCode::Up => app.artist_move(false, 1),
            KeyCode::Char(c) if !ctrl => app.artist_query(|q| q.push(c)),
            _ => {}
        }
        return;
    }
    match code {
        KeyCode::Char('c') if ctrl => app.quit = true,
        KeyCode::Char('h') | KeyCode::Char('?') => app.show_help = true,
        KeyCode::Char('q') => app.quit_key(),
        // The query first, as on every other screen, then back to the library.
        KeyCode::Esc if !app.artists.query.is_empty() => app.artist_query(String::clear),
        KeyCode::Esc => app.view = View::Library,
        KeyCode::Char('/') => app.artists.typing = true,
        KeyCode::Char('l') => app.show_logs = !app.show_logs,
        KeyCode::Char('j') | KeyCode::Down => app.artist_move(true, 1),
        KeyCode::Char('k') | KeyCode::Up => app.artist_move(false, 1),
        KeyCode::PageDown => app.artist_move(true, app.viewport.max(1)),
        KeyCode::PageUp => app.artist_move(false, app.viewport.max(1)),
        KeyCode::Char('d') if ctrl => app.artist_move(true, app.viewport.max(1)),
        KeyCode::Char('u') if ctrl => app.artist_move(false, app.viewport.max(1)),
        KeyCode::Char('g') => app.artist_jump(false),
        KeyCode::Char('G') => app.artist_jump(true),
        KeyCode::Char('*') if app.can_artists() => {
            if let Some(name) = app.artist_selected().map(|r| r.name.clone()) {
                app.send(Cmd::Star(name));
            }
        }
        KeyCode::Enter if app.can_artists() => app.open_page(),
        KeyCode::Char('o') if app.can_artists() => app.artist_folders(),
        _ => {}
    }
}

fn handle_queue_key(app: &mut App, code: KeyCode, mods: KeyModifiers) {
    let ctrl = mods.contains(KeyModifiers::CONTROL);
    match code {
        KeyCode::Char('c') if ctrl => app.quit = true,
        KeyCode::Char('h') | KeyCode::Char('?') => app.show_help = true,
        KeyCode::Char('q') => app.ask_quit(),
        KeyCode::Esc | KeyCode::Char('Q') => app.leave_queue(),
        KeyCode::Char('l') => app.show_logs = !app.show_logs,
        KeyCode::Char('j') | KeyCode::Down => app.queue_step(true, 1),
        KeyCode::Char('k') | KeyCode::Up => app.queue_step(false, 1),
        KeyCode::Char('d') if ctrl => app.queue_step(true, app.viewport.max(1)),
        KeyCode::Char('u') if ctrl => app.queue_step(false, app.viewport.max(1)),
        KeyCode::PageDown => app.queue_step(true, app.viewport.max(1)),
        KeyCode::PageUp => app.queue_step(false, app.viewport.max(1)),
        KeyCode::Char('g') => app.queue_cursor = 0,
        KeyCode::Char('G') => app.queue_step(true, usize::MAX),
        // The custom playlist's keys for taking a row off a list, since that is what this is too.
        KeyCode::Char('x') | KeyCode::Delete => app.unqueue(),
        KeyCode::Char('X') if app.queued.is_empty() => app.say("nothing queued"),
        KeyCode::Char('X') => app.confirm = Some(app::Confirm::ClearQueue),
        _ => {}
    }
}

fn handle_settings_key(app: &mut App, code: KeyCode, mods: KeyModifiers) {
    let ctrl = mods.contains(KeyModifiers::CONTROL);
    match code {
        KeyCode::Char('c') if ctrl => app.quit = true,
        KeyCode::Char('h') | KeyCode::Char('?') => app.show_help = true,
        KeyCode::Char('q') => app.quit_key(),
        KeyCode::Esc | KeyCode::Char(',') => app.leave_settings(),
        KeyCode::Char('l') => app.show_logs = !app.show_logs,
        KeyCode::Char('j') | KeyCode::Down => app.settings_step(true, 1),
        KeyCode::Char('k') | KeyCode::Up => app.settings_step(false, 1),
        KeyCode::PageDown => app.settings_step(true, app.viewport.max(1)),
        KeyCode::PageUp => app.settings_step(false, app.viewport.max(1)),
        KeyCode::Char('g') => app.settings_cursor = 0,
        KeyCode::Char('G') => app.settings_step(true, usize::MAX),
        KeyCode::Enter | KeyCode::Char(' ') => app.change_setting(),
        _ => {}
    }
}

// One artist's discography. Enter fetches a release the library lacks, behind the YouTube Music unlock.
fn handle_page_key(app: &mut App, code: KeyCode, mods: KeyModifiers) {
    let ctrl = mods.contains(KeyModifiers::CONTROL);
    match code {
        KeyCode::Char('c') if ctrl => app.quit = true,
        KeyCode::Char('h') | KeyCode::Char('?') => app.show_help = true,
        KeyCode::Char('q') => app.quit_key(),
        // A search of ten top tracks is a minute of yt-dlp, and nothing else stops it short of quitting.
        KeyCode::Esc if app.searching => app.stop_search(),
        // Back through related artists' pages, then to the artists screen, whose cursor never moved.
        KeyCode::Esc => app.leave_page(),
        KeyCode::Char('l') => app.show_logs = !app.show_logs,
        // Not gated on `busy`: switching lists needs no worker, and a fetch it starts queues behind the last.
        KeyCode::Tab if app.prompt.is_none() => app.page_section(),
        KeyCode::Char('j') | KeyCode::Down => app.section_move(true, 1),
        KeyCode::Char('k') | KeyCode::Up => app.section_move(false, 1),
        KeyCode::PageDown => app.section_move(true, app.viewport.max(1)),
        KeyCode::PageUp => app.section_move(false, app.viewport.max(1)),
        KeyCode::Char('d') if ctrl => app.section_move(true, app.viewport.max(1)),
        KeyCode::Char('u') if ctrl => app.section_move(false, app.viewport.max(1)),
        KeyCode::Char('g') => app.section_jump(false),
        KeyCode::Char('G') => app.section_jump(true),
        KeyCode::Char('a') if app.page.section == app::Section::Releases => app.page_kinds(),
        KeyCode::Char('o') if app.can_page() => app.artist_folders(),
        KeyCode::Enter if app.can_page() => app.section_enter(),
        _ => {}
    }
}

// A custom playlist's own screen. Its rows are ids resolved to files in other folders, so none of the
// track list's keys apply: `e` would write tags into a folder this list does not own. Enter goes to the
// source, which is where those edits are made.
fn handle_playlist_key(app: &mut App, code: KeyCode, mods: KeyModifiers) {
    let name = app.custom.name.clone();
    match code {
        KeyCode::Char('c') if mods.contains(KeyModifiers::CONTROL) => app.quit = true,
        KeyCode::Char('h') | KeyCode::Char('?') => app.show_help = true,
        KeyCode::Char('q') => app.quit_key(),
        KeyCode::Esc => app.view = View::Library,
        KeyCode::Char('l') => app.show_logs = !app.show_logs,
        KeyCode::Char('j') | KeyCode::Down => app.custom_step(true),
        KeyCode::Char('k') | KeyCode::Up => app.custom_step(false),
        KeyCode::Char('g') => app.custom_jump(false),
        KeyCode::Char('G') => app.custom_jump(true),
        // Shifted so `j` and `k` keep meaning the cursor, as they do on every other screen.
        KeyCode::Char('J') | KeyCode::Char('K') if app.can_playlist() => {
            if let Some(row) = app.custom_selected() {
                let (id, up) = (row.id.clone(), code == KeyCode::Char('K'));
                app.send(Cmd::MoveEntry { name, id, up });
            }
        }
        KeyCode::Char('x') | KeyCode::Delete if app.can_playlist() => {
            if let Some(id) = app.custom_selected().map(|r| r.id.clone()) {
                app.send(Cmd::RemoveEntry { name, id });
            }
        }
        // `P` as on the track list and the search: into a custom playlist. `a` is a kind filter elsewhere.
        KeyCode::Char('P') if app.can_playlist() => app.reopen_picker(),
        KeyCode::Char('p') if app.can_playlist() && app.can_play() => app.send(Cmd::PlayPlaylist(name)),
        KeyCode::Enter if app.can_playlist() => {
            let source = app.custom_selected().map(|r| (r.path.clone(), r.file.clone()));
            match source {
                Some((Some(path), file)) => match path.parent() {
                    Some(folder) => {
                        app.from_found = None;
                        app.send(Cmd::Open(folder.to_path_buf(), Some(file)));
                    }
                    None => app.say("that track has no folder"),
                },
                Some((None, file)) => app.say(format!("{file} is not on disk  ·  x takes it off the list")),
                None => {}
            }
        }
        _ => {}
    }
}

/* `y`, `q` and Enter all mean yes, so a second `q` answers the question the
   first one raised and nobody who meant it has to read the box. Everything
   else means no: this is the guard on the one key that can still lose work,
   so an unrecognised key must not be an accidental yes. */
fn handle_confirm_key(app: &mut App, code: KeyCode, mods: KeyModifiers) {
    let yes = matches!(
        code,
        KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Char('q') | KeyCode::Enter
    ) || (matches!(code, KeyCode::Char('c')) && mods.contains(KeyModifiers::CONTROL));
    let what = app.confirm.take();
    // Not `q`: that is the quit question's yes, and here it would be a reflex emptying the queue.
    if what == Some(app::Confirm::ClearQueue) {
        match code {
            KeyCode::Char('c') if mods.contains(KeyModifiers::CONTROL) => app.quit = true,
            KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => app.clear_queue(),
            _ => {}
        }
        return;
    }
    if what == Some(app::Confirm::Discard) {
        // Esc means keep picking here, as it does on the quit question.
        if matches!(code, KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter) {
            app.close_picker();
        } else if yes {
            app.quit = true;
        }
    } else if yes {
        app.quit = true;
    }
}

/* Moving, marking and filtering are the same keys as always, so the selection
   is made with the list the user is already reading. Only Enter and Esc are
   new, and both answer the question the worker is blocked on. */
fn handle_pick_key(app: &mut App, code: KeyCode, mods: KeyModifiers) {
    match code {
        KeyCode::Char('c') if mods.contains(KeyModifiers::CONTROL) => app.quit = true,
        KeyCode::Char('q') => app.quit_key(),
        KeyCode::Char('h') | KeyCode::Char('?') => app.show_help = true,
        /* Enter on an empty selection downloads nothing, which is what Esc
           is for and not what Enter looks like. It is one `a` away from
           being an accident, so it says what both keys do and stays. */
        KeyCode::Enter if app.marked.is_empty() => {
            app.say("nothing selected  ·  a marks all  ·  esc downloads none");
        }
        KeyCode::Enter => app.confirm_pick(),
        KeyCode::Esc if !app.filter.is_empty() => app.clear_filter(),
        KeyCode::Esc => app.cancel_pick(),
        KeyCode::Char('/') => app.typing_filter = true,
        KeyCode::Char(' ') => app.toggle_mark(),
        KeyCode::Char('m') => app.mark_like_cursor(),
        KeyCode::Char('a') => app.toggle_all(),
        // "Everything except these three", which is otherwise `a` and then
        // marking the rest back by hand.
        KeyCode::Char('i') => app.invert_marks(),
        /* No `M` here: nothing has been tagged yet at the pick, so every
           track's artist is empty and the key could only ever refuse. */
        KeyCode::Char('l') => app.show_logs = !app.show_logs,
        KeyCode::Char('j') | KeyCode::Down => app.step(true),
        KeyCode::Char('k') | KeyCode::Up => app.step(false),
        KeyCode::PageDown => app.page(true),
        KeyCode::PageUp => app.page(false),
        KeyCode::Char('d') if mods.contains(KeyModifiers::CONTROL) => app.page(true),
        KeyCode::Char('u') if mods.contains(KeyModifiers::CONTROL) => app.page(false),
        KeyCode::Char('g') => app.jump(false),
        KeyCode::Char('G') => app.jump(true),
        _ => {}
    }
}

/* Narrows as you type rather than on Enter, so the list answers each letter.
   Enter only puts the keys back; the filter itself stays until Esc. */
fn handle_filter_key(app: &mut App, code: KeyCode, mods: KeyModifiers) {
    match code {
        /* The search screen is its query, so clearing it leaves a list of
           nothing with the box still open: one Esc goes back to the library
           the search was started from, which is what the empty pane says.
           Only the query goes: the kind was set on that library and is still
           what it should come back to. */
        KeyCode::Esc if app.view == View::Found => {
            app.filter.clear();
            app.typing_filter = false;
            app.view = View::Library;
            app.snap();
        }
        KeyCode::Esc => app.clear_filter(),
        // The results are the screen, so they move without leaving the box, as in the picker.
        KeyCode::Tab if app.view == View::Found => app.found_mark(),
        KeyCode::Down if app.view == View::Found => app.found_step(true),
        KeyCode::Up if app.view == View::Found => app.found_step(false),
        KeyCode::Char('n') if app.view == View::Found && mods.contains(KeyModifiers::CONTROL) => app.found_step(true),
        KeyCode::Char('p') if app.view == View::Found && mods.contains(KeyModifiers::CONTROL) => app.found_step(false),
        KeyCode::PageDown if app.view == View::Found => app.page_found(true),
        KeyCode::PageUp if app.view == View::Found => app.page_found(false),
        KeyCode::Enter => app.typing_filter = false,
        KeyCode::Char('u') if mods.contains(KeyModifiers::CONTROL) => {
            app.filter.clear();
            app.snap();
        }
        // The same word delete the prompts take, since this is the same typing.
        KeyCode::Char('w') if mods.contains(KeyModifiers::CONTROL) => {
            let kept = app.filter.trim_end();
            let cut = kept.rfind(' ').map_or(0, |i| i + 1);
            app.filter.truncate(cut);
            app.snap();
        }
        KeyCode::Char('c') if mods.contains(KeyModifiers::CONTROL) => app.quit = true,
        KeyCode::Backspace => {
            app.filter.pop();
            app.snap();
        }
        // Every other control combination would arrive as a bare letter.
        KeyCode::Char(c) if !mods.contains(KeyModifiers::CONTROL) => {
            app.filter.push(c);
            app.snap();
        }
        _ => {}
    }
}

/* The library moves a different cursor and its rows are folders, so it takes
   almost none of the track keys. Everything that acts goes through the worker,
   which owns the folders as it owns every other file. */
fn handle_library_key(app: &mut App, code: KeyCode, mods: KeyModifiers) {
    match code {
        KeyCode::Char('c') if mods.contains(KeyModifiers::CONTROL) => app.quit = true,
        KeyCode::Char('h') | KeyCode::Char('?') => app.show_help = true,
        // Asks only with links waiting, which quitting stops until the next start.
        KeyCode::Char('q') => app.ask_quit(),
        KeyCode::Char('Q') => app.open_queue(),
        // Unwinds the filter first, like it does on the track list.
        KeyCode::Esc if app.shelf_narrowed() => app.clear_filter(),
        /* The library is the screen behind everything else, so Esc has nothing
           to go back to. It says so rather than quitting: Esc means the same
           thing on every screen or it means nothing anywhere. */
        KeyCode::Esc => app.say("this is the top  ·  q quits"),
        // Twenty folders is a page and sixty is a search, and the box is the
        // one the track list already uses.
        KeyCode::Char('/') => app.typing_filter = true,
        /* The same query as the row filter, asked of the tracks instead of
           the folders. The rows say which folders hold a match and the
           preview says which tracks one folder at a time; this is the whole
           library at once, which is what fifty folders needs. */
        KeyCode::Char('t') if app.can_browse() => app.find_tracks(),
        KeyCode::Char('b') if app.can_browse() => app.open_artists(),
        /* Name is what the worker hands over; the other two answer the
           question this screen is for, which is what needs syncing. */
        KeyCode::Char('s') => {
            app.sort = app.sort.next();
            let label = app.sort.label();
            app.say(format!("sorted by {label}"));
        }
        /* A predicate beside the filter rather than a word typed into it:
           neither kind is in a folder's name, and a folder with no answer is
           a playlist, which no query can say. */
        KeyCode::Char('a') => {
            let label = app.cycle_kind();
            app.say(format!("showing {label}"));
        }
        KeyCode::Char('l') => app.show_logs = !app.show_logs,
        KeyCode::Char('j') | KeyCode::Down => app.shelf_step(true),
        KeyCode::Char('k') | KeyCode::Up => app.shelf_step(false),
        KeyCode::PageDown => app.page_shelf(true),
        KeyCode::PageUp => app.page_shelf(false),
        KeyCode::Char('d') if mods.contains(KeyModifiers::CONTROL) => app.page_shelf(true),
        KeyCode::Char('u') if mods.contains(KeyModifiers::CONTROL) => app.page_shelf(false),
        KeyCode::Char('g') => app.shelf_jump(false),
        KeyCode::Char('G') => app.shelf_jump(true),
        // A custom playlist's row carries its file as the path, so it goes by name and never as a folder.
        KeyCode::Enter if app.can_browse() => match app.custom_row() {
            Some(name) => app.send(Cmd::OpenPlaylist(name)),
            None => {
                if let Some(folder) = app.selected_shelf().map(|s| s.path.clone()) {
                    app.from_found = None;
                    app.send(Cmd::Open(folder, None));
                }
            }
        },
        /* Free here, unlike on the track list where it marks a row, and this
           is the screen that already says what cliamp is doing. */
        KeyCode::Char(' ') if app.can_browse() && app.can_toggle() => app.send(Cmd::Toggle),
        KeyCode::Char('p') if app.can_browse() && app.can_play_shelf() => match app.custom_row() {
            Some(name) => app.send(Cmd::PlayPlaylist(name)),
            None => {
                if let Some(folder) = app.selected_shelf().map(|s| s.path.clone()) {
                    app.send(Cmd::Play(folder));
                }
            }
        },
        // `O` opens outside earworm, as `o` opens inside it on the artist screens. Everything downstream of
        // earworm happens in a file manager or a player, and the alternative is retyping a path on screen.
        /* `e` edits a track on the other screen, so it edits the playlist
           here: this list's rows are folders, and the name is all there is
           on one to change. */
        KeyCode::Char('e') if app.can_browse() => match app.custom_row() {
            Some(name) => app.send(Cmd::RenamePlaylist(name)),
            None => {
                if let Some(folder) = app.selected_shelf().map(|s| s.path.clone()) {
                    app.send(Cmd::Rename(folder));
                }
            }
        },
        KeyCode::Char('O') if app.can_browse() => {
            if let Some(folder) = app.selected_shelf().map(|s| s.path.clone()) {
                app.send(Cmd::Reveal(folder));
            }
        }
        /* `D` removes the playlist, then asks whether the folder goes with
           it: forgetting keeps the audio, deleting takes everything. */
        KeyCode::Char('D') if app.can_browse() => match app.custom_row() {
            Some(name) => app.send(Cmd::DeletePlaylist(name)),
            None => {
                if let Some(folder) = app.selected_shelf().map(|s| s.path.clone()) {
                    app.send(Cmd::Remove(folder));
                }
            }
        },
        KeyCode::Char('S') if app.can_browse() => match app.custom_row() {
            Some(_) => app.say("a custom playlist is built here  ·  there is nothing upstream to sync"),
            None => {
                if let Some(folder) = app.selected_shelf().map(|s| s.path.clone()) {
                    app.send(Cmd::Sync(folder));
                }
            }
        },
        KeyCode::Char('R') if app.can_browse() => app.send(Cmd::ResyncAll),
        KeyCode::Char('n') if app.can_browse() => app.send(Cmd::Url),
        KeyCode::Char('N') if app.can_browse() => app.send(Cmd::NewPlaylist),
        KeyCode::Char('E') if app.can_browse() => match app.custom_row() {
            Some(name) => app.send(Cmd::Export(crate::export::Target::List(name))),
            None => {
                if let Some(folder) = app.selected_shelf().map(|s| s.path.clone()) {
                    app.send(Cmd::Export(crate::export::Target::Folder(folder)));
                }
            }
        },
        _ => {}
    }
}

/// Esc cancels the question rather than the run: the worker treats a cancel as
/// "leave this track alone", which is the safe answer for every prompt here.
fn handle_console_key(app: &mut App, code: KeyCode, mods: KeyModifiers) {
    let ctrl = mods.contains(KeyModifiers::CONTROL);
    let Some(console) = &mut app.console else {
        return;
    };
    match code {
        KeyCode::Esc => app.console = None,
        KeyCode::Enter => app.try_code(),
        KeyCode::Char('c') if ctrl => app.quit = true,
        KeyCode::Char('u') if ctrl => {
            console.text.clear();
            console.said = None;
        }
        KeyCode::Backspace => {
            console.text.pop();
            console.said = None;
        }
        KeyCode::Char(c) if !ctrl && console.text.chars().count() < app::CODE_MAX => {
            console.text.push(c);
            console.said = None;
        }
        _ => {}
    }
}

fn handle_prompt_key(app: &mut App, code: KeyCode, mods: KeyModifiers) {
    let Some((prompt, _)) = &app.prompt else {
        return;
    };
    /* Zero means a typing prompt, where every printable key is text rather
       than a command. A form is the same, with Tab moving between boxes. */
    let options = match prompt {
        Prompt::Choice { options, .. } => options.len(),
        Prompt::Input { .. } | Prompt::Form { .. } => 0,
    };
    let form = matches!(prompt, Prompt::Form { .. });

    let ctrl = mods.contains(KeyModifiers::CONTROL);
    let reply = match (code, options) {
        (KeyCode::Esc, _) => Some(Reply::Cancel),
        // A prefilled field is unusable without a way to clear it.
        (KeyCode::Char('u'), 0) if ctrl => {
            app.input_clear();
            None
        }
        (KeyCode::Char('w'), 0) if ctrl => {
            app.input_kill_word();
            None
        }
        /* Fixing one letter in the middle of a title is the most common edit
           in the tool, and until the caret existed it meant deleting the rest
           of the line and typing it again. */
        (KeyCode::Left, 0) => {
            app.input_move(false);
            None
        }
        (KeyCode::Right, 0) => {
            app.input_move(true);
            None
        }
        (KeyCode::Home, 0) => {
            app.input_end(false);
            None
        }
        (KeyCode::End, 0) => {
            app.input_end(true);
            None
        }
        (KeyCode::Char('a'), 0) if ctrl => {
            app.input_end(false);
            None
        }
        (KeyCode::Char('e'), 0) if ctrl => {
            app.input_end(true);
            None
        }
        (KeyCode::Delete, 0) => {
            app.input_delete();
            None
        }
        (KeyCode::Tab, 0) if form => {
            app.next_field(true);
            None
        }
        (KeyCode::BackTab, 0) if form => {
            app.next_field(false);
            None
        }
        (KeyCode::Down, 0) if form => {
            app.next_field(true);
            None
        }
        (KeyCode::Up, 0) if form => {
            app.next_field(false);
            None
        }
        (KeyCode::Char('s'), 0) if form && ctrl => {
            app.swap_fields();
            None
        }
        (KeyCode::Enter, 0) if form => Some(Reply::Fields(app.answers())),
        (KeyCode::Enter, 0) => Some(Reply::Text(app.input().to_string())),
        (KeyCode::Enter, _) => Some(Reply::Choice(app.choice)),
        (KeyCode::Down | KeyCode::Tab | KeyCode::Char('j'), n) if n > 0 => {
            app.choice = (app.choice + 1) % n;
            None
        }
        (KeyCode::Up | KeyCode::BackTab | KeyCode::Char('k'), n) if n > 0 => {
            app.choice = (app.choice + n - 1) % n;
            None
        }
        /* One key instead of a walk with j and k. Bounded by the options
           actually on screen, so a digit past the end does nothing rather
           than picking the last row, which on the finish menu is quit. */
        (KeyCode::Char(c @ '1'..='9'), n) if n > 0 && !ctrl => {
            let pick = c as usize - '1' as usize;
            (pick < n).then(|| {
                app.choice = pick;
                Reply::Choice(pick)
            })
        }
        (KeyCode::Char(c), 0) if !ctrl => {
            app.input_insert(c);
            None
        }
        (KeyCode::Backspace, 0) => {
            app.input_backspace();
            None
        }
        _ => None,
    };

    if let Some(reply) = reply {
        if let Some((_, id)) = app.prompt.take() {
            crate::protocol::answer(id, reply);
        }
        app.close_fields();
        app.choice = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Confirm;

    /* Three states, and the URL column is the one thing a folder cannot tell
       you by its name. A blank there would read as a column that failed to
       print rather than as an answer, which in something meant to be grepped
       is the difference between a row and a bug report. */
    #[test]
    fn the_listing_says_which_folders_have_no_url() {
        let synced = crate::protocol::Shelf {
            name: "Focus".into(),
            url: Some("https://youtube.com/playlist?list=PL1".into()),
            tracks: 3,
            synced: Some(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_secs()
                    - 3 * 86_400,
            ),
            ..Default::default()
        };
        let waiting = crate::protocol::Shelf {
            name: "New".into(),
            url: Some("https://youtube.com/playlist?list=PL2".into()),
            tracks: 0,
            ..Default::default()
        };
        let copied = crate::protocol::Shelf {
            name: "Copied".into(),
            tracks: 7,
            ..Default::default()
        };

        let line = list_line(&synced, "opus", 6);
        assert!(line.contains("3d ago"), "{line}");
        assert!(line.trim_end().ends_with("list=PL1"), "{line}");

        let line = list_line(&waiting, "opus", 6);
        assert!(line.contains("never synced"), "{line}");
        assert!(line.trim_end().ends_with("list=PL2"), "{line}");

        let line = list_line(&copied, "opus", 6);
        assert!(line.contains("no url"), "{line}");
        assert!(
            line.trim_end().ends_with('-'),
            "the URL column was left blank rather than answered: {line}"
        );
        // Still a real row: the tracks are what a script is counting.
        assert!(line.contains("7 tracks"), "{line}");
    }

    /* What the tab strip says while earworm is in a window nobody is
       looking at, which is most of a forty-minute sync. */
    #[test]
    fn the_window_title_carries_the_playlist_and_the_count() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        // Nothing to count yet: 0/0 would make a working scan look stuck.
        assert_eq!(window_title(&app), "earworm");

        app.playlist = "Focus".into();
        app.tracks = (1..=3)
            .map(|n| {
                crate::protocol::Track::new(n, "id".into(), "name".into(), std::path::PathBuf::new())
            })
            .collect();
        app.tracks[0].status = crate::protocol::Status::Ok;
        assert_eq!(window_title(&app), "earworm · Focus · 1/3");

        app.done = Some(Ok("12 tracks".into()));
        assert_eq!(window_title(&app), "earworm · Focus · finished");
        app.done = Some(Err("yt-dlp died".into()));
        assert_eq!(window_title(&app), "earworm · Focus · failed");
    }

    /* Eight repainted slots that all measure badly is eight flashes into a
       queue three deep: four shown, four dropped, and nothing saying any were.
       One remark and a pointer at the place that has the list is both shorter
       and complete. */
    #[test]
    fn badly_measured_colours_are_one_remark_however_many_there_are() {
        assert_eq!(theme_notice(&[]), None, "a clean palette said something");

        // One is worth naming outright: it is the whole of the news.
        let one = theme_notice(&["text on the gradient is 1.1:1, wants 4.5:1".into()]).unwrap();
        assert!(one.contains("text on the gradient"), "{one}");

        let many: Vec<String> = (0..8).map(|n| format!("slot{n} is 1.1:1")).collect();
        let note = theme_notice(&many).unwrap();
        assert!(note.contains('8'), "it did not say how many: {note}");
        // Every error a key can reach ends with the next step.
        assert!(note.contains("--check"), "nowhere to go for the list: {note}");
        assert!(!note.contains("slot0"), "it listed them after all: {note}");
    }

    fn open_console(app: &mut App) {
        handle_key(app, KeyCode::Char('z'), KeyModifiers::CONTROL);
        handle_key(app, KeyCode::Char('x'), KeyModifiers::CONTROL);
    }

    // Each key alone is somebody trying to quit, so neither may open it.
    #[test]
    fn only_ctrl_z_then_ctrl_x_opens_the_console() {
        let ctrl = |app: &mut App, c| handle_key(app, KeyCode::Char(c), KeyModifiers::CONTROL);
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.intro_done = true;

        ctrl(&mut app, 'x');
        ctrl(&mut app, 'x');
        assert!(app.console.is_none(), "^x alone opened it");
        ctrl(&mut app, 'z');
        assert!(app.console.is_none(), "^z alone opened it");

        handle_key(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
        ctrl(&mut app, 'x');
        assert!(app.console.is_none(), "a key in between did not disarm it");

        ctrl(&mut app, 'z');
        app.armed = Instant::now().checked_sub(app::CHORD * 2);
        ctrl(&mut app, 'x');
        assert!(app.console.is_none(), "a slow ^x still opened it");

        ctrl(&mut app, 'z');
        ctrl(&mut app, 'x');
        assert!(app.console.is_some());
    }

    /* The theme joins the walk only once unlocked, is switched to at once, and
       is never written to the config: a saved name would stop the next start. */
    #[test]
    fn the_secret_theme_joins_the_walk_but_never_the_config() {
        let dir = std::env::temp_dir().join(format!("earworm-secret-theme-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.toml");
        std::fs::write(&file, "theme = \"warm\"\n").unwrap();

        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.intro_done = true;
        app.config_file = Some(file.clone());
        for _ in 0..crate::theme::BUILT_INS.len() {
            handle_key(&mut app, KeyCode::Char('t'), KeyModifiers::CONTROL);
            assert_ne!(app.theme_name, "vaporwave", "reachable before the code");
        }

        open_console(&mut app);
        type_keys(&mut app, cheats::TEST_THEME_CODE);
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(app.theme_name, "vaporwave", "the unlock did not switch to it");
        assert_eq!(app.theme, crate::theme::VAPORWAVE);
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);

        // Walk all the way round and back onto it, which is the path that saves.
        for _ in 0..crate::theme::BUILT_INS.len() + 1 {
            handle_key(&mut app, KeyCode::Char('t'), KeyModifiers::CONTROL);
        }
        assert_eq!(app.theme_name, "vaporwave");
        let saved = std::fs::read_to_string(&file).unwrap();
        assert!(!saved.contains("vaporwave"), "the config now names it: {saved}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Each secret theme is its own secret: one code must not hand over the other.
    #[test]
    fn each_secret_theme_has_its_own_code() {
        let dir = std::env::temp_dir().join(format!("earworm-gameboy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.toml");
        std::fs::write(&file, "theme = \"warm\"\n").unwrap();

        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.intro_done = true;
        app.config_file = Some(file.clone());
        open_console(&mut app);
        type_keys(&mut app, cheats::TEST_GAMEBOY_CODE);
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(app.theme_name, "gameboy");
        assert_eq!(app.theme, crate::theme::GAMEBOY);
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);

        let mut seen = Vec::new();
        for _ in 0..crate::theme::BUILT_INS.len() + 1 {
            handle_key(&mut app, KeyCode::Char('t'), KeyModifiers::CONTROL);
            seen.push(app.theme_name.clone());
        }
        assert!(!seen.iter().any(|n| n == "vaporwave"), "the other secret came with it: {seen:?}");
        assert_eq!(app.theme_name, "gameboy", "the walk did not come back round to it");
        let saved = std::fs::read_to_string(&file).unwrap();
        assert!(!saved.contains("gameboy"), "the config now names it: {saved}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // The popup arrives unasked, so the key that dismisses it must not also move the list.
    #[test]
    fn the_key_that_dismisses_an_achievement_goes_no_further() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.intro_done = true;
        app.tracks = (1..=3)
            .map(|n| crate::protocol::Track::new(n, format!("id{n}"), format!("t{n}"), std::path::PathBuf::new()))
            .collect();
        app.reward = Some((
            Instant::now(),
            app::Reward::Earned(vec![achievements::Achievement::OnAir]),
        ));
        handle_key(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
        assert!(app.celebrating().is_none(), "the key did not dismiss it");
        assert_eq!(app.cursor, 0, "the dismissing key also moved the cursor");
        handle_key(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
        assert_eq!(app.cursor, 1, "the next key was swallowed too");
    }

    // Quitting as one appears must not take two presses, and a dismissal records it as read.
    #[test]
    fn ctrl_c_quits_through_an_achievement_and_any_other_key_records_it() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.intro_done = true;
        let (sender, written) = std::sync::mpsc::channel();
        app.achieved_tx = Some(sender);
        let popup = || {
            Some((Instant::now(), app::Reward::Earned(vec![achievements::Achievement::OnAir])))
        };
        app.reward = popup();
        handle_key(&mut app, KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert!(app.quit, "^c was swallowed by the popup");

        app.quit = false;
        app.reward = popup();
        handle_key(&mut app, KeyCode::Char('x'), KeyModifiers::NONE);
        assert!(app.reward.is_none() && !app.quit);
        assert_eq!(written.try_recv().unwrap(), vec!["on-air"], "a dismissal did not record it");
    }

    fn type_keys(app: &mut App, text: &str) {
        for c in text.chars() {
            handle_key(app, KeyCode::Char(c), KeyModifiers::NONE);
        }
    }

    /* The URL prompt is where a locked link is refused, so the console has to
       open over it, take the keys away from it and hand the prompt back with
       the link still typed. */
    #[test]
    fn the_code_console_opens_over_the_url_prompt_and_leaves_it_intact() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.intro_done = true;
        let (reply, answered) = crate::protocol::open_question();
        app.apply(crate::protocol::Msg::Ask { id: reply, prompt: Prompt::Input {
                header: cheats::LOCKED.into(),
                note: String::new(),
                value: "music.youtube.com/playlist?list=PL1".into(),
                escape: crate::protocol::Escape::Quit, browse: None, links: false,
            } });

        open_console(&mut app);
        type_keys(&mut app, "nope");
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        let console = app.console.as_ref().expect("a wrong code closed the console");
        assert_eq!(console.said.as_deref(), Some("nothing happens"));
        assert!(console.text.is_empty(), "the wrong code stayed in the box");

        type_keys(&mut app, &cheats::TEST_CODE.to_uppercase());
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(app.console.is_none());
        assert!(app.unlocked.has(cheats::Feature::Music));
        assert!(app.celebrating().is_some(), "nothing celebrated the find");
        let Some((Prompt::Input { header, .. }, _)) = &app.prompt else {
            panic!("the prompt went away");
        };
        assert_eq!(header, cheats::OPENED, "the prompt still says locked");

        // The key that dismisses the celebration goes no further.
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(app.celebrating().is_none());
        assert!(answered.try_recv().is_err(), "a console key reached the prompt");
        assert_eq!(app.input(), "music.youtube.com/playlist?list=PL1");

        // A repeat is said, not celebrated again.
        open_console(&mut app);
        type_keys(&mut app, cheats::TEST_CODE);
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(app.celebrating().is_none());
        let said = app.console.as_ref().and_then(|c| c.said.clone()).unwrap_or_default();
        assert!(said.starts_with("already found"), "{said}");
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert!(app.console.is_none() && app.prompt.is_some(), "Esc reached the prompt");
    }

    /* Its place ahead of every screen's handler is the only thing making it
       work on all of them, so a reorder has to fail here. */
    #[test]
    fn the_code_console_opens_on_every_screen() {
        type Screen = (&'static str, fn(&mut App));
        let screens: [Screen; 6] = [
            ("tracks", |_| {}),
            ("library", |app| app.view = View::Library),
            ("search", |app| app.view = View::Found),
            ("filter box", |app| app.typing_filter = true),
            ("help", |app| app.show_help = true),
            ("quit guard", |app| app.confirm = Some(Confirm::Quit)),
        ];
        for (screen, set_up) in screens {
            let (tx, _rx) = std::sync::mpsc::channel();
            let mut app = App::new(tx, String::new());
            app.intro_done = true;
            set_up(&mut app);
            open_console(&mut app);
            assert!(app.console.is_some(), "^z ^x was dead on {screen}");
            assert!(app.filter.is_empty(), "^z ^x typed into the filter on {screen}");
        }
    }

    /* Ahead of every screen on purpose. The point of walking the palettes is
       seeing them on whatever is in front of you, and each screen has its own
       key handler, so a theme key wired into one of them would be dead on the
       other four with nothing saying why. The help overlay and a prompt are
       the two that swallow or claim every other key. */
    #[test]
    fn the_theme_key_is_live_on_every_screen() {
        type Screen = (&'static str, fn(&mut App));
        let screens: [Screen; 6] = [
            ("tracks", |_| {}),
            ("library", |app| app.view = View::Library),
            ("search", |app| app.view = View::Found),
            ("filter box", |app| app.typing_filter = true),
            ("help", |app| app.show_help = true),
            ("quit guard", |app| app.confirm = Some(Confirm::Quit)),
        ];
        for (screen, set_up) in screens {
            let (tx, _rx) = std::sync::mpsc::channel();
            let mut app = App::new(tx, String::new());
            app.intro_done = true;
            set_up(&mut app);
            handle_key(&mut app, KeyCode::Char('t'), KeyModifiers::CONTROL);
            assert_eq!(app.theme_name, "light", "^t was dead on {screen}");
            /* And it did not also reach the screen behind it: the overlay
               swallows the next key, so a `^t` that dismissed it would be one
               press doing two things. */
            assert!(!app.quit, "^t quit on {screen}");
        }

        /* The intro is the one exception, and the existing rule: skipping an
           animation must not double as a command aimed at a screen nobody
           saw. */
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        handle_key(&mut app, KeyCode::Char('t'), KeyModifiers::CONTROL);
        assert_eq!(app.theme_name, "warm", "the intro let the key through");
        assert!(app.intro_done, "the key did not skip the intro either");
    }

    /* A bare `t` is the library's track search, so the ctrl arm must not take
       it: the two are a modifier apart and mean entirely different things. */
    #[test]
    fn a_bare_t_is_still_the_track_search() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.intro_done = true;
        app.view = View::Library;
        handle_key(&mut app, KeyCode::Char('t'), KeyModifiers::NONE);
        assert_eq!(app.theme_name, "warm", "a bare t changed the theme");
    }

    /* `o` already cycles the order, so the reveal is `O`. Both are library
       keys: a folder is what either of them acts on. */
    #[test]
    fn the_library_reveal_key_sends_the_folder_under_the_cursor() {
        let (tx, cmds) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.view = View::Library;
        app.apply(crate::protocol::Msg::Library {
            shelves: vec![crate::protocol::Shelf {
                path: std::path::PathBuf::from("/music/Focus"),
                name: "Focus".into(),
                url: Some("u".into()),
                tracks: 3,
                ..Default::default()
            }],
            show: true,
        });

        // Or the first key goes on skipping the intro instead.
        app.intro_done = true;

        handle_key(&mut app, KeyCode::Char('O'), KeyModifiers::NONE);
        assert!(matches!(
            cmds.try_recv(),
            Ok(Cmd::Reveal(path)) if path == std::path::Path::new("/music/Focus")
        ));

        // `s` is the sort, and must not also open a window.
        handle_key(&mut app, KeyCode::Char('s'), KeyModifiers::NONE);
        assert!(cmds.try_recv().is_err(), "s sent a command as well as sorting");
        assert_eq!(app.sort, crate::app::Sort::Synced);
    }

    fn custom_library() -> (App, std::sync::mpsc::Receiver<Cmd>) {
        let (tx, cmds) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.intro_done = true;
        app.apply(crate::protocol::Msg::Library {
            shelves: vec![crate::protocol::Shelf {
                path: std::path::PathBuf::from("/music/.playlists/Mix.playlist"),
                name: "Mix".into(),
                kind: Some(crate::manifest::Kind::Custom),
                tracks: 2,
                ..Default::default()
            }],
            show: true,
        });
        (app, cmds)
    }

    // The row's path is a file in the store, and a folder command would be handed it as a directory.
    #[test]
    fn a_custom_row_is_routed_by_name_and_never_sent_as_a_folder() {
        let (mut app, cmds) = custom_library();
        for (key, want) in [('e', "rename"), ('D', "delete"), ('p', "play")] {
            app.playback.player = crate::protocol::Player::Running;
            app.playback.playable = true;
            handle_key(&mut app, KeyCode::Char(key), KeyModifiers::NONE);
            let sent = cmds.try_recv().unwrap_or_else(|_| panic!("{key} sent nothing"));
            let name = match (&sent, want) {
                (Cmd::RenamePlaylist(n), "rename") | (Cmd::DeletePlaylist(n), "delete") | (Cmd::PlayPlaylist(n), "play") => n,
                _ => panic!("{key} sent the wrong command"),
            };
            assert_eq!(name, "Mix");
            app.busy = false;
        }
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(matches!(cmds.try_recv(), Ok(Cmd::OpenPlaylist(n)) if n == "Mix"));
        app.busy = false;
        handle_key(&mut app, KeyCode::Char('N'), KeyModifiers::NONE);
        assert!(matches!(cmds.try_recv(), Ok(Cmd::NewPlaylist)));
    }

    #[test]
    fn e_exports_a_custom_row_by_name_and_a_folder_by_path() {
        use crate::export::Target;
        let (mut app, cmds) = custom_library();
        handle_key(&mut app, KeyCode::Char('E'), KeyModifiers::NONE);
        assert!(matches!(cmds.try_recv(), Ok(Cmd::Export(Target::List(n))) if n == "Mix"));

        let (mut app, cmds) = custom_library();
        app.library[0].kind = None;
        app.library[0].path = std::path::PathBuf::from("/music/Focus");
        handle_key(&mut app, KeyCode::Char('E'), KeyModifiers::NONE);
        assert!(matches!(cmds.try_recv(), Ok(Cmd::Export(Target::Folder(p))) if p == std::path::Path::new("/music/Focus")));
    }

    fn open_list() -> (App, std::sync::mpsc::Receiver<Cmd>) {
        let (mut app, cmds) = custom_library();
        let row = |id: &str, here: bool| crate::protocol::PlaylistRow {
            id: id.into(),
            label: format!("Song {id}"),
            folder: "Focus".into(),
            file: format!("{id}.opus"),
            path: here.then(|| std::path::PathBuf::from(format!("/music/Focus/{id}.opus"))),
        };
        app.apply(crate::protocol::Msg::Custom { name: "Mix".into(), rows: vec![row("a", true), row("b", false), row("c", true)], show: true, focus: None });
        (app, cmds)
    }

    /* `e` here would write tags into a file in a folder this list does not own, and `s` or `r`
       would act on tracks that are not in the worker's list at all. Only the screen's own keys work. */
    #[test]
    fn the_playlist_screen_takes_its_own_keys_and_none_of_the_track_commands() {
        let (mut app, cmds) = open_list();
        assert_eq!(app.view, View::Playlist);
        for key in ['e', 's', 'r', 'c', 'T', 'S', 'A', 'u', 'm', 'a'] {
            handle_key(&mut app, KeyCode::Char(key), KeyModifiers::NONE);
            assert!(cmds.try_recv().is_err(), "{key} reached a track command from a custom playlist");
        }
        handle_key(&mut app, KeyCode::Char('J'), KeyModifiers::NONE);
        assert!(matches!(cmds.try_recv(), Ok(Cmd::MoveEntry { id, up: false, .. }) if id == "a"));
        app.busy = false;
        handle_key(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Char('x'), KeyModifiers::NONE);
        assert!(matches!(cmds.try_recv(), Ok(Cmd::RemoveEntry { id, .. }) if id == "b"), "it carries the id and not the position");
    }

    #[test]
    fn p_on_a_list_reopens_the_picker_and_esc_comes_back_to_the_list() {
        let (mut app, cmds) = open_list();
        handle_key(&mut app, KeyCode::Char('P'), KeyModifiers::NONE);
        assert_eq!(app.view, View::Pick);
        assert_eq!(app.pick.name, "Mix");
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.view, View::Playlist);
        assert!(cmds.try_recv().is_err());
        let folder = crate::protocol::Shelf {
            path: std::path::PathBuf::from("/music/Focus"),
            name: "Focus".into(),
            files: vec![("01 - Creep.opus".into(), true)],
            ..Default::default()
        };
        let mut shelves = app.library.clone();
        shelves.push(folder);
        app.apply(crate::protocol::Msg::Library { shelves, show: false });
        handle_key(&mut app, KeyCode::Char('P'), KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(matches!(cmds.try_recv(), Ok(Cmd::EditPlaylist { name, .. }) if name == "Mix"));
        assert_eq!(app.view, View::Playlist, "a failed add should leave you on the list");
    }

    fn open_list_with_folder() -> (App, std::sync::mpsc::Receiver<Cmd>) {
        let (mut app, cmds) = open_list();
        let folder = crate::protocol::Shelf {
            path: std::path::PathBuf::from("/music/Focus"),
            name: "Focus".into(),
            files: ["a.opus", "c.opus", "d.opus"].iter().map(|f| (f.to_string(), true)).collect(),
            ..Default::default()
        };
        let mut shelves = app.library.clone();
        shelves.push(folder);
        app.apply(crate::protocol::Msg::Library { shelves, show: false });
        (app, cmds)
    }

    #[test]
    fn tracks_the_list_holds_start_marked_and_unmarking_one_takes_it_off() {
        let (mut app, cmds) = open_list_with_folder();
        handle_key(&mut app, KeyCode::Char('P'), KeyModifiers::NONE);
        assert_eq!(app.pick.held.len(), 2);
        assert_eq!(app.pick.marks.len(), 2, "the list's own tracks start marked");
        // Enter with no change sends nothing.
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(cmds.try_recv().is_err());
        // Unmark `a`, mark `d`.
        handle_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Down, KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Down, KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        let folder = std::path::PathBuf::from("/music/Focus");
        assert!(matches!(
            cmds.try_recv(),
            Ok(Cmd::EditPlaylist { name, add, remove })
                if name == "Mix" && add == [(folder.clone(), "d.opus".to_string())] && remove == [(folder, "a.opus".to_string())]
        ));
    }

    #[test]
    fn enter_goes_to_the_source_folder_and_says_so_when_there_is_none() {
        let (mut app, cmds) = open_list();
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(matches!(
            cmds.try_recv(),
            Ok(Cmd::Open(folder, Some(file))) if folder == std::path::Path::new("/music/Focus") && file == "a.opus"
        ));
        app.busy = false;
        handle_key(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(cmds.try_recv().is_err(), "a missing track was opened");
        assert!(app.stage.contains("not on disk"), "{:?}", app.stage);
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.view, View::Library);
    }

    fn picker_app() -> (App, std::sync::mpsc::Receiver<Cmd>) {
        let (tx, cmds) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.intro_done = true;
        let shelf = |name: &str, files: &[&str]| crate::protocol::Shelf {
            path: std::path::PathBuf::from("/music").join(name),
            name: name.into(),
            files: files.iter().map(|f| (f.to_string(), true)).collect(),
            ..Default::default()
        };
        let library = vec![shelf("A", &["01 - Alpha.opus", "02 - Beta.opus"]), shelf("B", &["01 - Gamma.opus"])];
        app.apply(crate::protocol::Msg::Library { shelves: library, show: true });
        app.apply(crate::protocol::Msg::PickTracks("Mix".into()));
        (app, cmds)
    }

    fn type_in(app: &mut App, text: &str) {
        for c in text.chars() {
            handle_key(app, KeyCode::Char(c), KeyModifiers::NONE);
        }
    }

    #[test]
    fn marks_made_under_two_queries_go_in_the_order_they_were_marked() {
        let (mut app, cmds) = picker_app();
        // Letters type here, so `j` and `q` are part of the query and nothing quits.
        type_in(&mut app, "gamma");
        handle_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Char('u'), KeyModifiers::CONTROL);
        type_in(&mut app, "alpha");
        handle_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
        assert_eq!(app.pick.cursor, 0, "Tab moved the cursor");
        assert!(!app.quit);
        assert_eq!(app.pick.marks.len(), 2);
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        let Ok(Cmd::AddToPlaylist(picks, Some(name))) = cmds.try_recv() else {
            panic!("Enter sent no add");
        };
        assert_eq!(name, "Mix");
        assert_eq!(
            picks,
            [
                (std::path::PathBuf::from("/music/B"), "01 - Gamma.opus".to_string()),
                (std::path::PathBuf::from("/music/A"), "01 - Alpha.opus".to_string()),
            ]
        );
    }

    #[test]
    fn enter_with_nothing_marked_adds_the_row_under_the_cursor() {
        let (mut app, cmds) = picker_app();
        type_in(&mut app, "beta");
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(matches!(
            cmds.try_recv(),
            Ok(Cmd::AddToPlaylist(picks, Some(_))) if picks == [(std::path::PathBuf::from("/music/A"), "02 - Beta.opus".to_string())]
        ));
    }

    #[test]
    fn ctrl_a_marks_what_is_showing_and_a_second_press_unmarks_it() {
        let (mut app, _cmds) = picker_app();
        handle_key(&mut app, KeyCode::Char('a'), KeyModifiers::CONTROL);
        assert_eq!(app.pick.marks.len(), 3);
        handle_key(&mut app, KeyCode::Char('a'), KeyModifiers::CONTROL);
        assert_eq!(app.pick.marks.len(), 0);
    }

    #[test]
    fn esc_with_nothing_marked_closes_the_picker_at_once() {
        let (mut app, cmds) = picker_app();
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.view, View::Library);
        assert!(app.confirm.is_none());
        assert!(cmds.try_recv().is_err());
    }

    #[test]
    fn esc_with_marks_asks_first_and_only_a_yes_discards_them() {
        let (mut app, cmds) = picker_app();
        handle_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.confirm, Some(app::Confirm::Discard));
        assert_eq!(app.view, View::Pick);
        // Esc answers no, and the marks survive it.
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert!(app.confirm.is_none());
        assert_eq!((app.view, app.pick.marks.len()), (View::Pick, 1));
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Char('y'), KeyModifiers::NONE);
        assert_eq!(app.view, View::Library);
        assert!(!app.quit);
        assert!(cmds.try_recv().is_err());
    }

    #[test]
    fn leaving_an_open_list_unchanged_does_not_ask_but_a_removal_does() {
        let (mut app, _cmds) = open_list_with_folder();
        handle_key(&mut app, KeyCode::Char('P'), KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.view, View::Playlist, "its own tracks start marked, which is no change");
        handle_key(&mut app, KeyCode::Char('P'), KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.confirm, Some(app::Confirm::Discard));
    }

    #[test]
    fn f2_shows_only_the_marked_rows_and_keeps_them_across_a_query() {
        let (mut app, _cmds) = picker_app();
        handle_key(&mut app, KeyCode::Down, KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
        type_in(&mut app, "gamma");
        handle_key(&mut app, KeyCode::F(2), KeyModifiers::NONE);
        assert!(app.pick.hits.is_empty(), "the marked track does not match the query");
        handle_key(&mut app, KeyCode::Char('u'), KeyModifiers::CONTROL);
        assert_eq!(app.pick.hits.len(), 1);
        assert_eq!(app.pick.hits[0].label, "Beta");
        // Unmarking it in this view takes the row away.
        handle_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
        assert!(app.pick.hits.is_empty());
        handle_key(&mut app, KeyCode::F(2), KeyModifiers::NONE);
        assert_eq!(app.pick.hits.len(), 3);
    }

    fn search_app() -> (App, std::sync::mpsc::Receiver<Cmd>) {
        let (tx, cmds) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.intro_done = true;
        let shelf = crate::protocol::Shelf {
            path: std::path::PathBuf::from("/music/Focus"),
            name: "Focus".into(),
            files: vec![("01 - Creep.opus".into(), true), ("02 - Creek.opus".into(), true), ("03 - Creel.opus".into(), false)],
            ..Default::default()
        };
        app.apply(crate::protocol::Msg::Library { shelves: vec![shelf], show: true });
        app.filter = "cree".into();
        app.find_tracks();
        (app, cmds)
    }

    #[test]
    fn tab_marks_search_results_and_p_adds_them_in_the_order_marked() {
        let (mut app, cmds) = search_app();
        handle_key(&mut app, KeyCode::Down, KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Char('k'), KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Char('P'), KeyModifiers::NONE);
        let folder = std::path::PathBuf::from("/music/Focus");
        assert!(matches!(
            cmds.try_recv(),
            Ok(Cmd::AddToPlaylist(picks, None))
                if picks == [(folder.clone(), "02 - Creek.opus".to_string()), (folder, "01 - Creep.opus".to_string())]
        ));
        // The marks go when the add has been made, not when the key is pressed.
        assert_eq!(app.found_marks.len(), 2);
        app.apply(crate::protocol::Msg::FoundUnmark);
        assert_eq!(app.found_marks.len(), 0);
    }

    #[test]
    fn a_file_that_is_gone_is_not_marked() {
        let (mut app, _cmds) = search_app();
        app.typing_filter = false;
        app.found_jump(true);
        handle_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
        assert_eq!(app.found_marks.len(), 0);
    }

    #[test]
    fn esc_from_a_folder_opened_from_a_result_goes_back_to_the_results() {
        let (mut app, cmds) = search_app();
        app.typing_filter = false;
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(matches!(cmds.try_recv(), Ok(Cmd::Open(..))));
        let query = app.filter.clone();
        // What the worker sends on opening a folder, which clears the filter the results came from.
        app.apply(crate::protocol::Msg::Restart);
        assert!(app.filter.is_empty());
        // And what it sends when the folder is open: `open_shelf` ends in `Done`, `serve` in `Idle`.
        app.apply(crate::protocol::Msg::Done { result: Ok(String::new()), stage: "opened".into() });
        app.apply(crate::protocol::Msg::Idle);
        app.leave_tracks();
        assert_eq!(app.view, View::Found);
        assert!(!query.is_empty() && app.filter == query, "the results came back without their query");
        // Once, and a folder opened from the library goes back to the library.
        app.view = View::Tracks;
        app.leave_tracks();
        assert_eq!(app.view, View::Library);
    }

    #[test]
    fn arrows_move_through_the_search_results_without_leaving_the_box() {
        let (tx, _cmds) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.intro_done = true;
        let shelf = crate::protocol::Shelf {
            path: std::path::PathBuf::from("/music/Focus"),
            name: "Focus".into(),
            files: vec![("01 - Creep.opus".into(), true), ("02 - Creek.opus".into(), true)],
            ..Default::default()
        };
        app.apply(crate::protocol::Msg::Library { shelves: vec![shelf], show: true });
        app.filter = "cree".into();
        app.find_tracks();
        app.typing_filter = true;
        assert_eq!(app.found, Some((0, 0)));
        handle_key(&mut app, KeyCode::Down, KeyModifiers::NONE);
        assert_eq!(app.found, Some((0, 1)));
        handle_key(&mut app, KeyCode::Char('p'), KeyModifiers::CONTROL);
        assert_eq!(app.found, Some((0, 0)));
        assert!(app.typing_filter, "moving left the box");
        assert_eq!(app.filter, "cree", "an arrow typed into the query");
    }

    #[test]
    fn enter_with_no_row_to_add_keeps_the_picker_open() {
        let (mut app, cmds) = picker_app();
        type_in(&mut app, "zzzz");
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(app.view, View::Pick);
        assert!(cmds.try_recv().is_err());
    }

    #[test]
    fn the_search_adds_its_result_by_folder_and_filename() {
        let (tx, cmds) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.intro_done = true;
        let focus = crate::protocol::Shelf {
            path: std::path::PathBuf::from("/music/Focus"),
            name: "Focus".into(),
            files: vec![("01 - Creep.opus".into(), true)],
            ..Default::default()
        };
        app.apply(crate::protocol::Msg::Library { shelves: vec![focus], show: true });
        app.filter = "creep".into();
        app.find_tracks();
        handle_key(&mut app, KeyCode::Char('P'), KeyModifiers::NONE);
        assert!(matches!(
            cmds.try_recv(),
            Ok(Cmd::AddToPlaylist(picks, None)) if picks == [(std::path::PathBuf::from("/music/Focus"), "01 - Creep.opus".to_string())]
        ));
    }

    /* The library's Esc asks `shelf_narrowed()`: `narrowed()` is the track
       list's and cannot see the kind, so Esc would say "this is the top". */
    #[test]
    fn the_kind_key_narrows_the_library_and_esc_takes_it_off() {
        let (tx, cmds) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.view = View::Library;
        app.intro_done = true;

        handle_key(&mut app, KeyCode::Char('a'), KeyModifiers::NONE);
        assert!(cmds.try_recv().is_err(), "a sent a command as well as narrowing");
        assert_eq!(app.only, Some(crate::manifest::Kind::Album));

        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.only, None, "Esc left the kind on");
    }

    /* Emptying the search box goes back to the library, and the library it
       goes back to is the narrowed one it left: only the query was the
       search's to take. */
    #[test]
    fn leaving_the_search_box_keeps_the_kind_the_library_was_narrowed_to() {
        let (mut app, _cmds) = browsing(vec![shelf("Focus", &["01 Neu! - Hallogallo.opus"])]);
        app.only = Some(crate::manifest::Kind::Album);
        handle_key(&mut app, KeyCode::Char('t'), KeyModifiers::NONE);
        assert!(app.typing_filter, "an empty query should open the box");

        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.view, View::Library);
        assert_eq!(app.only, Some(crate::manifest::Kind::Album), "the search took the kind");
    }

    /* `D` removes the playlist under the cursor: the worker asks what goes
       before anything is deleted, so the key only names the folder. */
    #[test]
    fn the_library_remove_key_sends_the_folder_under_the_cursor() {
        let (tx, cmds) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.view = View::Library;
        app.apply(crate::protocol::Msg::Library {
            shelves: vec![crate::protocol::Shelf {
                path: std::path::PathBuf::from("/music/Focus"),
                name: "Focus".into(),
                url: Some("u".into()),
                tracks: 3,
                ..Default::default()
            }],
            show: true,
        });

        // Or the first key goes on skipping the intro instead.
        app.intro_done = true;

        handle_key(&mut app, KeyCode::Char('D'), KeyModifiers::NONE);
        assert!(matches!(
            cmds.try_recv(),
            Ok(Cmd::Remove(path)) if path == std::path::Path::new("/music/Focus")
        ));
    }

    /* A forty-minute sync is when someone has gone to do something else,
       which is the whole point of the bell. A folder opened from the library
       settles in the same second as the keypress, and ringing for that is
       noise. */
    #[test]
    fn only_a_run_that_took_a_while_is_worth_a_bell() {
        let settled = |ago: Option<Duration>| {
            let (tx, _rx) = std::sync::mpsc::channel();
            let mut app = App::new(tx, String::new());
            app.done = Some(Ok(String::new()));
            app.run_started = ago.map(|d| Instant::now() - d);
            worth_a_bell(&app)
        };
        assert!(settled(Some(Duration::from_secs(600))));
        assert!(!settled(Some(Duration::from_secs(2))));
        // Nothing ran at all: the library screen never sets the clock.
        assert!(!settled(None));

        let (tx, _rx) = std::sync::mpsc::channel();
        let mut going = App::new(tx, String::new());
        going.run_started = Some(Instant::now() - Duration::from_secs(600));
        assert!(!worth_a_bell(&going), "it rang for a run still going");
    }

    /* Enter with nothing marked downloads nothing, which is what Esc is for.
       It is one stray `a` away from being an accident, so it says what both
       keys do and leaves the question open. */
    #[test]
    fn enter_at_the_pick_with_nothing_marked_stays_and_says_so() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.tracks = vec![crate::protocol::Track::new(
            1,
            "id".into(),
            "name".into(),
            std::path::PathBuf::new(),
        )];
        let (reply, answers) = crate::protocol::open_question();
        app.picking = Some(reply);

        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(app.picking.is_some(), "the pick was answered by accident");
        assert!(answers.try_recv().is_err(), "it answered anyway");
        assert!(app.stage.contains("esc downloads none"), "{}", app.stage);

        // Esc is still the way to say it, and it does answer.
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert!(app.picking.is_none());
        assert!(matches!(answers.try_recv(), Ok(Reply::Picked(picked)) if picked.is_empty()));
    }

    /* Esc on the track list unwinds the filter, then the marks, then the
       library: the dots finally have a key that removes them. */
    #[test]
    fn esc_on_the_track_list_clears_marks_before_leaving() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.tracks = vec![crate::protocol::Track::new(
            1,
            "id".into(),
            "name".into(),
            std::path::PathBuf::new(),
        )];
        app.done = Some(Ok(String::new()));
        app.marked.insert(1);

        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert!(app.marked.is_empty(), "Esc left the marks on");
        assert!(app.stage.contains("unmarked 1 track"), "{}", app.stage);
    }

    /* One level of undo is only usable if the key is live exactly when the
       worker is holding something, since nothing else on screen says so. */
    #[test]
    fn undo_is_only_a_key_while_there_is_something_to_put_back() {
        let sent = |undoable: Option<&str>| {
            let (tx, cmds) = std::sync::mpsc::channel();
            let mut app = App::new(tx, String::new());
            app.tracks = vec![crate::protocol::Track::new(
                1,
                "id".into(),
                "name".into(),
                std::path::PathBuf::new(),
            )];
            app.done = Some(Ok(String::new()));
            app.undoable = undoable.map(str::to_string);
            handle_key(&mut app, KeyCode::Char('u'), KeyModifiers::NONE);
            cmds.try_iter().count()
        };
        assert_eq!(sent(Some("the edit of track 1")), 1);
        assert_eq!(sent(None), 0, "u sent a command with nothing to undo");
    }

    /* The bare `u` arm sits ahead of the ctrl one, so without a guard it took
       the key: `^u` reverted a tag write instead of paging, and only in the
       one direction, which reads as a rendering fault rather than a keymap. */
    #[test]
    fn ctrl_u_pages_even_with_an_undo_on_offer() {
        let (tx, cmds) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.intro_done = true;
        app.tracks = (1..=30)
            .map(|n| crate::protocol::Track::new(n, "id".into(), "n".into(), std::path::PathBuf::new()))
            .collect();
        app.done = Some(Ok(String::new()));
        app.undoable = Some("the edit of track 1".into());
        app.viewport = 10;
        app.cursor = 20;

        handle_key(&mut app, KeyCode::Char('u'), KeyModifiers::CONTROL);
        assert_eq!(cmds.try_iter().count(), 0, "^u undid instead of paging");
        assert_eq!(app.cursor, 10, "^u did not page up");

        // And the bare key still means undo, which is the arm being guarded.
        handle_key(&mut app, KeyCode::Char('u'), KeyModifiers::NONE);
        assert_eq!(cmds.try_iter().count(), 1, "the guard took the undo as well");
    }

    fn browsing(shelves: Vec<crate::protocol::Shelf>) -> (App, mpsc::Receiver<Cmd>) {
        let (tx, cmds) = mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.intro_done = true;
        app.apply(crate::protocol::Msg::Library {
            shelves,
            show: true,
        });
        (app, cmds)
    }

    fn shelf(name: &str, files: &[&str]) -> crate::protocol::Shelf {
        crate::protocol::Shelf {
            path: std::path::PathBuf::from("/music").join(name),
            name: name.into(),
            url: Some("u".into()),
            tracks: files.len(),
            files: files.iter().map(|f| ((*f).to_string(), true)).collect(),
            ..Default::default()
        }
    }

    // Filtered so the row under the cursor is not the first one in the library.
    #[test]
    fn the_library_sync_key_sends_the_folder_under_the_cursor() {
        let (mut app, cmds) = browsing(vec![
            shelf("Focus", &["01 A.opus"]),
            shelf("Sleep", &["01 B.opus"]),
        ]);
        handle_key(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
        for c in "sleep".chars() {
            handle_key(&mut app, KeyCode::Char(c), KeyModifiers::NONE);
        }
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);

        handle_key(&mut app, KeyCode::Char('S'), KeyModifiers::NONE);
        assert!(matches!(
            cmds.try_recv(),
            Ok(Cmd::Sync(path)) if path == std::path::Path::new("/music/Sleep")
        ));
    }

    // With no URL behind it, a sync would ask to attach one to a playlist built here.
    #[test]
    fn the_library_sync_key_refuses_a_custom_playlist() {
        let (mut app, cmds) = custom_library();
        handle_key(&mut app, KeyCode::Char('S'), KeyModifiers::NONE);
        assert!(cmds.try_recv().is_err(), "S sent a command for a custom playlist");
    }

    /* `/` on the library put the band up and then sent every letter to the
       library keys, so typing "no" cycled the sort and `e` opened a rename:
       the box could be opened and never filled. The screens' own keys have to
       yield to it, exactly as the track list's already did. */
    #[test]
    fn the_filter_box_takes_the_keys_on_the_library_too() {
        let (mut app, cmds) = browsing(vec![shelf("Focus", &["01 A.opus"])]);
        handle_key(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
        assert!(app.typing_filter);

        for c in "nes,".chars() {
            handle_key(&mut app, KeyCode::Char(c), KeyModifiers::NONE);
        }
        assert_eq!(app.filter, "nes,", "the letters went to the library keys");
        assert_eq!(app.view, View::Library, "a typed comma opened the settings");
        // `s` is the sort key and `e` is rename, and neither may have fired.
        assert_eq!(app.sort, crate::app::Sort::Name);
        assert!(cmds.try_recv().is_err(), "typing sent a command");

        // Enter keeps the query and hands the keys back to the screen.
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(!app.typing_filter);
        handle_key(&mut app, KeyCode::Char('s'), KeyModifiers::NONE);
        assert_eq!(app.sort, crate::app::Sort::Synced, "the keys did not come back");
    }

    /* The whole point of the screen: it names the folder, and Enter opens it
       at the track rather than at the top of a forty-row playlist. */
    #[test]
    fn enter_on_a_search_result_opens_its_folder_at_that_track() {
        let (mut app, cmds) = browsing(vec![
            shelf("Focus", &["01 Eno - Ascent.opus"]),
            shelf("Sleep", &["01 Neu! - Weissensee.opus"]),
        ]);
        app.filter = "weissensee".into();
        handle_key(&mut app, KeyCode::Char('t'), KeyModifiers::NONE);
        assert_eq!(app.view, View::Found);

        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        match cmds.try_recv() {
            Ok(Cmd::Open(folder, Some(name))) => {
                assert_eq!(folder, std::path::Path::new("/music/Sleep"));
                // The filename, since only the worker can turn it into an
                // index: `open_shelf` numbers from the name and renumbers
                // around departures.
                assert_eq!(name, "01 Neu! - Weissensee.opus");
            }
            _ => panic!("no command, or one that did not open the folder at the track"),
        }
    }

    /* Esc unwinds one step everywhere else, and the search is a step from the
       library. Ending the session from here would be the behaviour that Esc
       was taken off the track list for. */
    #[test]
    fn escape_leaves_the_search_for_the_library_and_never_the_session() {
        let (mut app, _cmds) = browsing(vec![shelf("Focus", &["01 Neu! - Hallogallo.opus"])]);
        app.filter = "neu".into();
        handle_key(&mut app, KeyCode::Char('t'), KeyModifiers::NONE);

        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.view, View::Library);
        assert!(!app.quit);
        assert_eq!(app.filter, "neu", "Esc took the query the folder list uses too");

        /* From inside the box it is one Esc, not two: the screen is its
           query, so clearing it would leave a list of nothing on screen. */
        handle_key(&mut app, KeyCode::Char('t'), KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.view, View::Library);
        assert!(app.filter.is_empty());
        assert!(!app.quit);
    }

    /* The guard on the one key that can still lose work, so an unrecognised
       key must not be an accidental yes. */
    #[test]
    fn only_a_deliberate_key_confirms_the_quit() {
        let asked = || {
            let (tx, _rx) = std::sync::mpsc::channel();
            let mut app = App::new(tx, String::new());
            app.confirm = Some(Confirm::Quit);
            app
        };

        for code in [
            KeyCode::Char('y'),
            KeyCode::Char('q'),
            KeyCode::Enter,
        ] {
            let mut app = asked();
            handle_confirm_key(&mut app, code, KeyModifiers::NONE);
            assert!(app.quit, "{code:?} was supposed to mean yes");
            assert_eq!(app.confirm, None, "{code:?} left the question open");
        }

        for code in [
            KeyCode::Esc,
            KeyCode::Char('n'),
            KeyCode::Char('j'),
            KeyCode::Char(' '),
            KeyCode::Backspace,
        ] {
            let mut app = asked();
            handle_confirm_key(&mut app, code, KeyModifiers::NONE);
            assert!(!app.quit, "{code:?} quit a run that was still going");
            assert_eq!(app.confirm, None, "{code:?} left the question open");
        }

        // ^c has always been the way out of anything and stays one press.
        let mut app = asked();
        handle_confirm_key(&mut app, KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert!(app.quit);
    }

    /* A digit past the end used to be worth guarding: on the finish menu
       the last row is quit. */
    #[test]
    fn a_digit_picks_only_an_option_that_is_there() {
        let asked = |options: usize| {
            let (tx, _rx) = std::sync::mpsc::channel();
            let mut app = App::new(tx, String::new());
            let (reply, answers) = crate::protocol::open_question();
            app.prompt = Some((
                Prompt::Choice {
                    header: "finished".into(),
                    note: String::new(),
                    options: (0..options).map(|n| format!("option {n}")).collect(),
                    escape: crate::protocol::Escape::Keep, pictures: Vec::new(),
                },
                reply,
            ));
            (app, answers)
        };

        let (mut app, answers) = asked(4);
        handle_prompt_key(&mut app, KeyCode::Char('3'), KeyModifiers::NONE);
        assert!(matches!(answers.try_recv(), Ok(Reply::Choice(2))));

        // Past the end: nothing answered, and the menu is still open.
        let (mut app, answers) = asked(4);
        handle_prompt_key(&mut app, KeyCode::Char('7'), KeyModifiers::NONE);
        assert!(answers.try_recv().is_err(), "a digit past the end answered");
        assert!(app.prompt.is_some(), "the menu closed on a key it ignored");

        // A digit is text in a box, not a command.
        let (mut app, answers) = asked(0);
        app.prompt = Some((
            Prompt::Input {
                note: String::new(),
                header: "Title".into(),
                value: String::new(),
                escape: crate::protocol::Escape::Skip, browse: None, links: false,
            },
            crate::protocol::open_question().0,
        ));
        drop(answers);
        handle_prompt_key(&mut app, KeyCode::Char('3'), KeyModifiers::NONE);
        assert_eq!(app.input(), "3", "a digit was eaten as a command");
    }

    /* The question owns the keys while it is up, or the answer also reaches
       the list behind it. */
    #[test]
    fn the_question_takes_the_key_from_the_screen_behind_it() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.intro_done = true;
        app.tracks = vec![crate::protocol::Track::new(
            1,
            "id".into(),
            "name".into(),
            std::path::PathBuf::from("/tmp/x.opus"),
        )];
        app.confirm = Some(Confirm::Quit);

        handle_key(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
        assert!(app.marked.is_empty(), "the answer also marked a track");
        assert_eq!(app.confirm, None);
    }

    fn artist(name: &str, tracks: usize, starred: bool) -> crate::protocol::ArtistRow {
        crate::protocol::ArtistRow { name: name.into(), tracks, albums: 1, starred, folders: Vec::new() }
    }

    // On the artists screen with these rows, the worker's `Cmd::Artists` taken and the keys live again.
    fn on_artists(shelves: Vec<crate::protocol::Shelf>, rows: Vec<crate::protocol::ArtistRow>) -> (App, mpsc::Receiver<Cmd>) {
        let (mut app, cmds) = browsing(shelves);
        handle_key(&mut app, KeyCode::Char('b'), KeyModifiers::NONE);
        assert!(matches!(cmds.try_recv(), Ok(Cmd::Artists)));
        app.apply(crate::protocol::Msg::Artists { rows, focus: None });
        app.apply(crate::protocol::Msg::Idle);
        (app, cmds)
    }

    // One shared box made `snap` move the library's cursor to whatever folder matched an artist query.
    #[test]
    fn an_artist_query_leaves_the_librarys_filter_and_cursor_alone() {
        let (mut app, _cmds) = on_artists(
            vec![shelf("Can Live", &["01 A.opus"]), shelf("Focus", &["01 B.opus"]), shelf("Sleep", &["01 C.opus"])],
            vec![artist("Can", 3, false)],
        );
        app.view = View::Library;
        app.shelf = 2;
        handle_key(&mut app, KeyCode::Char('b'), KeyModifiers::NONE);
        app.apply(crate::protocol::Msg::Idle);
        handle_key(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
        type_keys(&mut app, "can");
        assert!(app.filter.is_empty(), "the artist query went into the library's box");
        assert_eq!(app.shelf, 2, "the library cursor moved to a folder matching the artist query");
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.view, View::Library);
        assert_eq!(app.shelf, 2);
    }

    // AC/DC's files say `AC-DC`, and "Can" is inside "Scandal": only the folders the tags were read in will do.
    #[test]
    fn o_on_an_artist_narrows_the_library_to_the_folders_their_tags_are_in() {
        let mut acdc = artist("AC/DC", 1, false);
        acdc.folders = vec!["/music/Rock".into()];
        let (mut app, _cmds) = on_artists(
            vec![shelf("Rock", &["01 - AC-DC - Back in Black.opus"]), shelf("Scandal Hits", &["01 - Scandal - X.opus"])],
            vec![artist("Can", 1, false), acdc],
        );
        handle_key(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Char('o'), KeyModifiers::NONE);
        assert_eq!(app.view, View::Library);
        assert_eq!(app.shelf_rows(), vec![0]);
        assert_eq!(app.selected_shelf().map(|s| s.name.as_str()), Some("Rock"));
        // Esc unwinds it with the other narrowings.
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert!(app.by_artist.is_none());
        assert_eq!(app.shelf_rows().len(), 2);
    }

    // A screen of nothing behind a narrowed library is a dead end, so the key says why and stays.
    #[test]
    fn o_on_an_artist_with_no_folder_left_stays_and_says_so() {
        let (mut app, _cmds) = on_artists(vec![shelf("Focus", &["01 - Can - A.opus"])], vec![artist("Ghost", 0, true)]);
        handle_key(&mut app, KeyCode::Char('o'), KeyModifiers::NONE);
        assert_eq!(app.view, View::Artists);
        assert!(app.by_artist.is_none());
        assert!(app.stage.contains("no folder"), "{}", app.stage);
    }

    // Filtered so the row under the cursor is not the first one, which a lookup by position would get wrong.
    #[test]
    fn star_sends_the_artist_the_query_left_under_the_cursor() {
        let (mut app, cmds) = on_artists(vec![], vec![artist("Can", 3, false), artist("Neu!", 1, false)]);
        handle_key(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
        type_keys(&mut app, "neu");
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Char('*'), KeyModifiers::NONE);
        assert!(matches!(cmds.try_recv(), Ok(Cmd::Star(name)) if name == "Neu!"));
    }

    // The rows were merged on `artists::key`, so the query has to be too.
    #[test]
    fn an_artist_query_without_accents_finds_the_merged_row() {
        let (mut app, _cmds) = on_artists(vec![], vec![artist("Can", 3, false), artist("Björk", 2, false)]);
        handle_key(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
        type_keys(&mut app, "bjork");
        assert_eq!(app.artist_selected().map(|r| r.name.as_str()), Some("Björk"));
    }

    // Starring moves the row to the top, and the cursor goes with the artist, not the position.
    #[test]
    fn the_cursor_follows_a_starred_artist_to_its_new_row() {
        let (mut app, _cmds) = on_artists(vec![], vec![artist("Can", 3, false), artist("Neu!", 1, false)]);
        handle_key(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
        app.apply(crate::protocol::Msg::Artists { rows: vec![artist("Neu!", 1, true), artist("Can", 3, false)], focus: Some("Neu!".into()) });
        assert_eq!(app.artist_selected().map(|r| r.name.as_str()), Some("Neu!"));
        // A refresh with no focus keeps the artist too.
        app.apply(crate::protocol::Msg::Artists { rows: vec![artist("Can", 3, true), artist("Neu!", 1, true)], focus: None });
        assert_eq!(app.artist_selected().map(|r| r.name.as_str()), Some("Neu!"));
    }

    // A rebuild can drop the row the cursor was on. `apply` snaps after every message, which is what keeps it.
    #[test]
    fn rows_that_shrink_under_the_cursor_leave_it_on_a_row() {
        let (mut app, _cmds) = on_artists(vec![], vec![artist("Can", 3, false), artist("Neu!", 1, false), artist("Ghost", 0, true)]);
        app.artist_jump(true);
        app.apply(crate::protocol::Msg::Artists { rows: vec![artist("Can", 3, false)], focus: None });
        assert_eq!(app.artist_selected().map(|r| r.name.as_str()), Some("Can"));
    }

    #[test]
    fn esc_unwinds_the_artist_query_then_goes_back_to_the_library() {
        let (mut app, _cmds) = on_artists(vec![], vec![artist("Can", 3, false)]);
        app.only = Some(crate::manifest::Kind::Album);
        handle_key(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
        type_keys(&mut app, "x");
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.view, View::Artists);
        assert!(app.artists.query.is_empty() && !app.artists.typing);
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.view, View::Library);
        assert_eq!(app.only, Some(crate::manifest::Kind::Album), "leaving the artists screen dropped the library's kind");
    }

    #[test]
    fn star_on_a_track_sends_its_lead_artist() {
        let (tx, cmds) = mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.intro_done = true;
        let mut track = crate::protocol::Track::new(1, "a".into(), "01 - A.opus".into(), "/music/F/01 - A.opus".into());
        track.artist = "Can feat. Damo Suzuki".into();
        app.tracks = vec![track];
        app.done = Some(Ok(String::new()));
        handle_key(&mut app, KeyCode::Char('*'), KeyModifiers::NONE);
        assert!(matches!(cmds.try_recv(), Ok(Cmd::Star(name)) if name == "Can"));
    }

    #[test]
    fn the_artists_screen_takes_none_of_the_other_screens_keys() {
        let (app, _cmds) = on_artists(vec![shelf("Focus", &["01 A.opus"])], vec![artist("Can", 3, false)]);
        assert!(app.can_artists());
        assert!(!app.can_browse() && !app.can_command() && !app.can_find() && !app.can_playlist() && !app.can_pick());
    }

    fn album(title: &str, kind: &str, have: usize, of: Option<usize>) -> crate::protocol::AlbumRow {
        crate::protocol::AlbumRow { id: 1, title: title.into(), year: Some(1971), kind: kind.into(), have, of, new: false, cover: String::new() }
    }

    #[test]
    fn enter_opens_the_page_and_esc_comes_back_to_the_same_artist() {
        let (mut app, cmds) = on_artists(vec![], vec![artist("Can", 3, false), artist("Neu!", 1, false)]);
        handle_key(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(app.view, View::Artist);
        assert!(matches!(cmds.try_recv(), Ok(Cmd::Discography(name)) if name == "Neu!"));
        app.apply(crate::protocol::Msg::Idle);
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.view, View::Artists);
        assert_eq!(app.artist_selected().map(|r| r.name.as_str()), Some("Neu!"));
    }

    // Leaving one page and opening another before Deezer answers must not show the first one's releases.
    #[test]
    fn an_answer_for_a_page_already_left_is_dropped() {
        let (mut app, _cmds) = on_artists(vec![], vec![artist("Can", 3, false), artist("Neu!", 1, false)]);
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        app.apply(crate::protocol::Msg::Idle);
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        app.apply(crate::protocol::Msg::Discography { name: "Can".into(), found: None, rows: Ok(vec![album("Tago Mago", "album", 7, Some(7))]) });
        assert!(!app.page.loaded && app.page.rows.is_empty());
    }

    #[test]
    fn a_shows_singles_and_back_and_the_cursor_stays_on_a_row_that_shows() {
        let (mut app, _cmds) = on_artists(vec![], vec![artist("Can", 3, false)]);
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        app.apply(crate::protocol::Msg::Discography {
            name: "Can".into(),
            found: Some(("Can".into(), 57000)),
            rows: Ok(vec![album("Spoon", "single", 0, None), album("Tago Mago", "album", 7, Some(7)), album("Moonshake", "single", 0, None)]),
        });
        app.apply(crate::protocol::Msg::Idle);
        assert_eq!(app.page_rows(), vec![1]);
        assert_eq!(app.page.cursor, 1, "the page opened on a hidden single");
        handle_key(&mut app, KeyCode::Char('a'), KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Char('G'), KeyModifiers::NONE);
        assert_eq!(app.page.cursor, 2);
        handle_key(&mut app, KeyCode::Char('a'), KeyModifiers::NONE);
        assert_eq!(app.page.cursor, 1);
    }

    #[test]
    fn o_on_the_page_narrows_the_library_to_the_artists_folders() {
        let mut can = artist("Can", 1, false);
        can.folders = vec!["/music/Kraut".into()];
        let (mut app, _cmds) = on_artists(vec![shelf("Kraut", &["01 A.opus"]), shelf("Jazz", &["01 B.opus"])], vec![can]);
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        app.apply(crate::protocol::Msg::Idle);
        handle_key(&mut app, KeyCode::Char('o'), KeyModifiers::NONE);
        assert_eq!(app.view, View::Library);
        assert_eq!(app.shelf_rows(), vec![0]);
    }

    // Counts arrive one by one after the page, and one for a page already left must not land on this one.
    #[test]
    fn a_count_fills_its_release_on_the_open_page_only() {
        let (mut app, _cmds) = on_artists(vec![], vec![artist("Can", 3, false)]);
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        let mut tago = album("Tago Mago", "album", 7, None);
        tago.id = 42;
        app.apply(crate::protocol::Msg::Discography { name: "Can".into(), found: None, rows: Ok(vec![tago]) });
        app.apply(crate::protocol::Msg::Counted { name: "Neu!".into(), id: 42, of: 9 });
        assert_eq!(app.page.rows[0].of, None);
        app.apply(crate::protocol::Msg::Counted { name: "Can".into(), id: 42, of: 7 });
        assert_eq!(app.page.rows[0].of, Some(7));
    }

    fn on_page(rows: Vec<crate::protocol::AlbumRow>) -> (App, mpsc::Receiver<Cmd>) {
        let (mut app, cmds) = on_artists(vec![], vec![artist("Can", 3, false)]);
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(matches!(cmds.try_recv(), Ok(Cmd::Discography(_))));
        app.apply(crate::protocol::Msg::Discography { name: "Can".into(), found: None, rows: Ok(rows) });
        app.apply(crate::protocol::Msg::Idle);
        (app, cmds)
    }

    #[test]
    fn enter_on_a_missing_album_asks_the_worker_only_once_unlocked() {
        let (mut app, cmds) = on_page(vec![album("Future Days", "album", 0, None)]);
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(cmds.try_recv().is_err(), "a locked get reached the worker");
        // Locked, nothing says fetching exists.
        assert!(!app.stage.contains(crate::cheats::LOCKED) && !app.stage.contains("YouTube"), "{}", app.stage);
        app.unlocked.grant(crate::cheats::Feature::Music);
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(matches!(cmds.try_recv(), Ok(Cmd::GetAlbum { artist, title }) if artist == "Can" && title == "Future Days"));
    }

    #[test]
    fn enter_on_a_whole_album_fetches_nothing_and_a_partial_one_does() {
        let (mut app, cmds) = on_page(vec![album("Tago Mago", "album", 7, Some(7)), album("Ege Bamyasi", "album", 2, Some(7))]);
        app.unlocked.grant(crate::cheats::Feature::Music);
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(cmds.try_recv().is_err(), "a whole album was fetched again");
        assert!(app.stage.contains("already here"), "{}", app.stage);
        handle_key(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(matches!(cmds.try_recv(), Ok(Cmd::GetAlbum { title, .. }) if title == "Ege Bamyasi"));
    }

    // Sent just before `Pick`, so the gate is never open with the owned tracks still marked.
    #[test]
    fn the_pick_gate_opens_with_owned_tracks_unmarked() {
        let (tx, _cmds) = mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.tracks = (1..=3).map(|i| crate::protocol::Track::new(i, format!("v{i}"), format!("T{i}"), format!("/m/{i}.opus").into())).collect();
        let (reply, _rx) = crate::protocol::open_question();
        app.apply(crate::protocol::Msg::PickHeld(vec![2]));
        app.apply(crate::protocol::Msg::Pick { id: reply });
        let mut marked: Vec<usize> = app.marked.iter().copied().collect();
        marked.sort_unstable();
        assert_eq!(marked, [1, 3]);
    }

    // A count that failed or has not landed is not proof of a whole album: 2 tracks may be 2 of 12.
    #[test]
    fn a_held_release_with_no_count_can_still_be_fetched() {
        let (mut app, cmds) = on_page(vec![album("Ege Bamyasi", "album", 2, None)]);
        app.unlocked.grant(crate::cheats::Feature::Music);
        assert!(app.can_get());
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(matches!(cmds.try_recv(), Ok(Cmd::GetAlbum { title, .. }) if title == "Ege Bamyasi"));
        assert!(!app.can_get(), "offered while the worker is busy with the last one");
    }

    // Asked for once, the first time the tab is opened: going round again costs nothing.
    #[test]
    fn tab_asks_for_top_tracks_and_related_once_each() {
        let (mut app, cmds) = on_page(vec![album("Tago Mago", "album", 7, Some(7))]);
        handle_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
        assert!(matches!(cmds.try_recv(), Ok(Cmd::Top(name)) if name == "Can"));
        app.apply(crate::protocol::Msg::Top { name: "Can".into(), rows: Ok(vec![]) });
        app.apply(crate::protocol::Msg::Idle);
        handle_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
        assert!(matches!(cmds.try_recv(), Ok(Cmd::Related(name)) if name == "Can"));
        app.apply(crate::protocol::Msg::Related { name: "Can".into(), rows: Ok(vec![]) });
        app.apply(crate::protocol::Msg::Idle);
        handle_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
        assert_eq!(app.page.section, app::Section::Top);
        assert!(cmds.try_recv().is_err(), "a list already here was asked for again");
    }

    // Esc from a related artist's page goes back to the page it was opened from, then to the artists.
    #[test]
    fn a_related_artists_page_goes_back_to_the_one_before() {
        let (mut app, cmds) = on_page(vec![]);
        handle_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
        app.apply(crate::protocol::Msg::Idle);
        handle_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
        let related = vec![crate::protocol::RelatedRow { name: "Neu!".into(), fans: 1, tracks: 0, picture: String::new() }];
        app.apply(crate::protocol::Msg::Related { name: "Can".into(), rows: Ok(related) });
        app.apply(crate::protocol::Msg::Idle);
        let _ = cmds.try_iter().count();
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(matches!(cmds.try_recv(), Ok(Cmd::Discography(name)) if name == "Neu!"));
        assert_eq!(app.page.name, "Neu!");
        app.apply(crate::protocol::Msg::Idle);
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert!(matches!(cmds.try_recv(), Ok(Cmd::Discography(name)) if name == "Can"));
        assert_eq!((app.view, app.page.name.as_str()), (View::Artist, "Can"));
        app.apply(crate::protocol::Msg::Idle);
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.view, View::Artists);
    }

    #[test]
    fn enter_on_top_tracks_sends_only_the_missing_and_only_once_unlocked() {
        let (mut app, cmds) = on_page(vec![]);
        handle_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
        let row = |title: &str, have| crate::protocol::TopRow { title: title.into(), album: String::new(), have };
        app.apply(crate::protocol::Msg::Top { name: "Can".into(), rows: Ok(vec![row("Mushroom", true), row("Spoon", false), row("Vitamin C", false)]) });
        app.apply(crate::protocol::Msg::Idle);
        let _ = cmds.try_iter().count();
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(cmds.try_recv().is_err(), "a locked get reached the worker");
        assert!(!app.stage.contains(crate::cheats::LOCKED) && !app.stage.contains("YouTube"), "{}", app.stage);
        app.unlocked.grant(crate::cheats::Feature::Music);
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(matches!(cmds.try_recv(), Ok(Cmd::GetTop { titles, .. }) if titles == ["Spoon", "Vitamin C"]));
    }

    // The first Esc stops a search and stays on the page; once the worker is idle, Esc leaves as it always did.
    #[test]
    fn esc_during_a_search_stops_it_and_then_leaves() {
        use std::sync::atomic::Ordering;
        let (mut app, _cmds) = on_page(vec![]);
        app.apply(crate::protocol::Msg::Discography { name: "Can".into(), found: None, rows: Ok(vec![album("Tago Mago", "album", 0, Some(7))]) });
        app.apply(crate::protocol::Msg::Idle);
        app.unlocked.grant(crate::cheats::Feature::Music);
        app.stop.store(true, Ordering::SeqCst);
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(app.searching && !app.stop.load(Ordering::SeqCst), "a stop left from before ended this search at once");
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert!(app.stop.load(Ordering::SeqCst));
        assert_eq!(app.view, View::Artist, "Esc left the page instead of stopping the search");
        app.apply(crate::protocol::Msg::Idle);
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.view, View::Artists);
    }

    fn with_settings(app: &mut App) {
        let rows = vec![
            crate::config::Row { key: "cover".into(), value: crate::config::Value::Switch(true), source: crate::config::Source::Default, what: String::new(), when: crate::config::When::NextRun, label: String::new(), group: crate::config::Group::App, desktop: true },
            crate::config::Row { key: "pick".into(), value: crate::config::Value::Switch(false), source: crate::config::Source::Flag, what: String::new(), when: crate::config::When::NextRun, label: String::new(), group: crate::config::Group::App, desktop: true },
            crate::config::Row { key: "dir".into(), value: crate::config::Value::Fixed("/music".into()), source: crate::config::Source::File, what: String::new(), when: crate::config::When::NextStart, label: String::new(), group: crate::config::Group::App, desktop: true },
        ];
        app.apply(crate::protocol::Msg::Settings { text: String::new(), format: "m4a".into(), rows, brief: Vec::new() });
    }

    // `,` opens the settings from a list and Esc goes back to that list, not to the library.
    #[test]
    fn settings_open_from_any_list_and_esc_returns_to_it() {
        let (mut app, _cmds) = on_artists(vec![], vec![artist("Can", 3, true)]);
        handle_key(&mut app, KeyCode::Char(','), KeyModifiers::NONE);
        assert_eq!(app.view, View::Settings);
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.view, View::Artists);
        // Typed into the artists query, it is a comma.
        handle_key(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Char(','), KeyModifiers::NONE);
        assert_eq!((app.view, app.artists.query.as_str()), (View::Artists, ","));
    }

    // Enter flips a switch through the worker. One a flag set, or a fixed one, says why and sends nothing.
    #[test]
    fn enter_changes_a_setting_unless_a_flag_or_the_file_holds_it() {
        let (mut app, cmds) = on_artists(vec![], vec![]);
        with_settings(&mut app);
        assert!(!app.notify(), "no notify row is no bell");
        handle_key(&mut app, KeyCode::Char(','), KeyModifiers::NONE);
        let _ = cmds.try_iter().count();
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(matches!(cmds.try_recv(), Ok(Cmd::Switch(k, false)) if k == "cover"));
        app.apply(crate::protocol::Msg::Idle);
        handle_key(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(cmds.try_recv().is_err(), "changed a setting the command line turned off");
        assert!(app.stage.contains("--no-pick"), "{}", app.stage);
        // A fresh screen, since a flash on screen queues the next one.
        let (mut fixed, sent) = on_artists(vec![], vec![]);
        with_settings(&mut fixed);
        handle_key(&mut fixed, KeyCode::Char(','), KeyModifiers::NONE);
        handle_key(&mut fixed, KeyCode::Char('G'), KeyModifiers::NONE);
        let _ = sent.try_iter().count();
        handle_key(&mut fixed, KeyCode::Enter, KeyModifiers::NONE);
        assert!(sent.try_recv().is_err());
        assert!(fixed.stage.contains("config file"), "{}", fixed.stage);
        // The worker owns the config, so nothing is sent while it is busy.
        app.busy = true;
        app.settings_cursor = 0;
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(cmds.try_recv().is_err(), "sent a change into a running worker");
        // Nor during the first run, which no `send` started, so `busy` is clear through it.
        app.busy = false;
        app.done = None;
        app.tracks = vec![crate::protocol::Track::new(1, "v".into(), "Spoon".into(), "/m/Spoon.opus".into())];
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(cmds.try_recv().is_err(), "sent a change into the first run");
    }

    // `G` from a middle row overflowed adding `usize::MAX`, which a cursor at the top never shows.
    #[test]
    fn the_settings_cursor_reaches_both_ends_from_anywhere() {
        let (mut app, _cmds) = on_artists(vec![], vec![]);
        with_settings(&mut app);
        handle_key(&mut app, KeyCode::Char(','), KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Char('G'), KeyModifiers::NONE);
        assert_eq!(app.settings_cursor, 2);
        handle_key(&mut app, KeyCode::Char('g'), KeyModifiers::NONE);
        assert_eq!(app.settings_cursor, 0);
    }

    // Icons change when the worker says they were saved, so a failed save leaves screen and file agreeing.
    // The bell is read off the same rows.
    #[test]
    fn icons_and_the_bell_follow_the_rows_the_worker_sends() {
        use crate::config::{Row, Source, Value, When};
        let (mut app, cmds) = on_artists(vec![], vec![]);
        let rows = |icons, bell| vec![
            Row { key: "icons".into(), value: Value::Icons(icons), source: Source::Default, what: String::new(), when: When::Now, label: String::new(), group: crate::config::Group::App, desktop: true },
            Row { key: "notify".into(), value: Value::Switch(bell), source: Source::Default, what: String::new(), when: When::Now, label: String::new(), group: crate::config::Group::App, desktop: true },
        ];
        app.apply(crate::protocol::Msg::Settings { text: String::new(), format: "m4a".into(), rows: rows(crate::icons::Icons::Text, true), brief: Vec::new() });
        assert!(app.notify());
        assert_eq!(app.icons, crate::icons::Icons::Text);
        handle_key(&mut app, KeyCode::Char(','), KeyModifiers::NONE);
        let _ = cmds.try_iter().count();
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(matches!(cmds.try_recv(), Ok(Cmd::Icons(crate::icons::Icons::Symbols))));
        assert_eq!(app.icons, crate::icons::Icons::Text, "drew icons the worker had not saved");
        app.apply(crate::protocol::Msg::Settings { text: String::new(), format: "m4a".into(), rows: rows(crate::icons::Icons::Symbols, false), brief: Vec::new() });
        assert_eq!(app.icons, crate::icons::Icons::Symbols);
        assert!(!app.notify());
    }

    // `p` follows the worker's answer for the chosen player; `space` is cliamp's alone, so the system's player
    // leaves it out.
    #[test]
    fn p_follows_the_chosen_player_and_space_only_cliamp() {
        use crate::config::{Row, Source, Value, When};
        use crate::protocol::{Msg, Playback, Player};
        use earworm_core::player::Choice;
        let (mut app, cmds) = on_artists(vec![], vec![]);
        app.apply(Msg::Player(Playback { player: Player::Stopped, playable: true, ..Playback::default() }));
        assert!(app.can_play() && !app.can_toggle());
        app.apply(Msg::Player(Playback { player: Player::Running, playable: true, pausable: true, ..Playback::default() }));
        assert!(app.can_play() && app.can_toggle());
        let rows = vec![Row { key: "player".into(), value: Value::Player(Choice::System), source: Source::Default, what: String::new(), when: When::Now, label: String::new(), group: crate::config::Group::App, desktop: true }];
        app.apply(Msg::Settings { text: String::new(), format: "m4a".into(), rows, brief: Vec::new() });
        assert_eq!(app.player_choice(), Choice::System);
        handle_key(&mut app, KeyCode::Char(','), KeyModifiers::NONE);
        let _ = cmds.try_iter().count();
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        // Kurodeck is offered on macOS only, so what follows the system player depends on where this runs.
        let after = if cfg!(target_os = "macos") { Choice::Kurodeck } else { Choice::Cliamp };
        assert!(matches!(cmds.try_recv(), Ok(Cmd::Player(c)) if c == after));
        assert_eq!(after.next(), Choice::Cliamp);
    }

    // Dropped while the last list was still coming, Tab read as a dead key.
    #[test]
    fn tab_switches_lists_while_the_worker_is_busy() {
        let (mut app, cmds) = on_page(vec![]);
        handle_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
        assert!(app.busy);
        handle_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
        assert_eq!(app.page.section, app::Section::Related);
        // Round again before either answer lands: each is asked for once, not once per Tab.
        for _ in 0..3 {
            handle_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
        }
        let asked: Vec<Cmd> = cmds.try_iter().collect();
        assert!(matches!(asked.as_slice(), [Cmd::Top(_), Cmd::Related(_)]), "asked {} times", asked.len());
    }

    // Read on the artist's page, they are marked there and leave the library's count.
    #[test]
    fn a_new_release_is_marked_on_its_page_and_then_no_longer_counted() {
        let (mut app, _cmds) = on_artists(vec![], vec![artist("Can", 3, true)]);
        app.apply(crate::protocol::Msg::NewReleases(vec![("Can".into(), 42, "Live 1975".into()), ("Neu!".into(), 7, "Neu! 4".into())]));
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        let mut live = album("Live 1975", "album", 0, None);
        live.id = 42;
        app.apply(crate::protocol::Msg::Discography { name: "Can".into(), found: None, rows: Ok(vec![live, album("Tago Mago", "album", 7, Some(7))]) });
        assert!(app.page.rows[0].new && !app.page.rows[1].new);
        assert_eq!(app.new_releases.len(), 1, "Can's stayed counted after its page was read");
        assert_eq!(app.new_releases[0].0, "Neu!");
    }

    // The failure says "tab again tries again", so it has to.
    #[test]
    fn tab_asks_again_for_a_list_that_failed() {
        let (mut app, cmds) = on_page(vec![]);
        handle_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
        app.apply(crate::protocol::Msg::Top { name: "Can".into(), rows: Err("Deezer did not send the top tracks".into()) });
        app.apply(crate::protocol::Msg::Idle);
        let _ = cmds.try_iter().count();
        for _ in 0..3 {
            handle_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
        }
        let asked: Vec<Cmd> = cmds.try_iter().collect();
        assert!(asked.iter().any(|c| matches!(c, Cmd::Top(_))), "a failed list was never asked for again");
    }

    // A page read before a slow check finishes recorded those releases seen; the check must not undo it.
    #[test]
    fn a_late_check_does_not_bring_back_a_page_already_read() {
        let (mut app, _cmds) = on_artists(vec![], vec![artist("Can", 3, true)]);
        handle_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        app.apply(crate::protocol::Msg::Discography { name: "Can".into(), found: None, rows: Ok(vec![]) });
        app.apply(crate::protocol::Msg::NewReleases(vec![("Can".into(), 42, "Live 1975".into()), ("Neu!".into(), 7, "Neu! 4".into())]));
        let left: Vec<&str> = app.new_releases.iter().map(|(a, ..)| a.as_str()).collect();
        assert_eq!(left, ["Neu!"]);
    }

    const LA: &str = "https://www.youtube.com/playlist?list=PLa";
    const LB: &str = "https://www.youtube.com/playlist?list=PLb";
    const LC: &str = "https://youtu.be/ccccccccccc";

    fn url_prompt(app: &mut App, links: bool) -> std::sync::mpsc::Receiver<Reply> {
        let (reply, answered) = crate::protocol::open_question();
        app.apply(crate::protocol::Msg::Ask { id: reply, prompt: Prompt::Input {
                header: "YouTube playlist URL".into(),
                note: String::new(),
                value: String::new(),
                escape: crate::protocol::Escape::Keep, browse: None, links,
            } });
        answered
    }

    // The worker is blocked on this prompt, so the first link answers it and the rest wait behind it.
    #[test]
    fn a_paste_of_links_at_the_url_prompt_answers_with_the_first_and_queues_the_rest() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.intro_done = true;
        let answered = url_prompt(&mut app, true);
        handle_paste(&mut app, &format!("{LA}\n{LB}\nnot://a link\n{LC}\n"));
        assert!(matches!(answered.try_recv(), Ok(Reply::Text(link)) if link == LA), "the prompt was not answered with the first");
        assert!(app.prompt.is_none());
        assert_eq!(app.downloads.links(), [LB, LC]);
        assert_eq!(app.queued, [LB, LC], "the screen's copy did not follow");
        assert!(app.logs.iter().any(|l| l.starts_with("not://a")), "the refused one was not logged");
    }

    // A rename is a text prompt too, and a folder named after a pasted link is the bug the flag exists for.
    #[test]
    fn a_paste_into_any_other_prompt_is_typed_on_one_line() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.intro_done = true;
        let answered = url_prompt(&mut app, false);
        handle_paste(&mut app, &format!("{LA}\n{LB}\n"));
        assert!(answered.try_recv().is_err(), "a paste answered a prompt that does not take links");
        assert_eq!(app.input(), format!("{LA} {LB}"));
        assert!(app.downloads.is_empty());

        // One link at the URL prompt is a link typed, for Enter to send.
        let mut app = App::new(std::sync::mpsc::channel().0, String::new());
        app.intro_done = true;
        let answered = url_prompt(&mut app, true);
        handle_paste(&mut app, LA);
        assert!(answered.try_recv().is_err());
        assert_eq!(app.input(), LA);
    }

    #[test]
    fn a_paste_into_the_filter_box_is_typed_and_anywhere_else_is_queued() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.intro_done = true;
        app.view = View::Library;
        app.typing_filter = true;
        handle_paste(&mut app, "night drive");
        assert_eq!(app.filter, "night drive");
        assert!(app.downloads.is_empty());

        app.typing_filter = false;
        handle_paste(&mut app, &format!("- {LA}\n- {LB}\n"));
        assert_eq!(app.queued, [LA, LB]);
        assert!(app.stage.starts_with("queued 2"), "{}", app.stage);
        // A fresh one, since a second flash waits behind the first.
        let mut app = App::new(std::sync::mpsc::channel().0, String::new());
        app.intro_done = true;
        handle_paste(&mut app, "just some words");
        assert_eq!(app.stage, "no links in that paste");
    }

    #[test]
    fn the_queue_screen_removes_by_link_and_asks_before_emptying() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.intro_done = true;
        app.view = View::Library;
        app.enqueue(&format!("{LA} {LB} {LC}"));
        handle_key(&mut app, KeyCode::Char('Q'), KeyModifiers::NONE);
        assert_eq!(app.view, View::Queue);

        handle_key(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Char('x'), KeyModifiers::NONE);
        assert_eq!(app.downloads.links(), [LA, LC], "x took the wrong link");

        handle_key(&mut app, KeyCode::Char('X'), KeyModifiers::NONE);
        assert_eq!(app.confirm, Some(Confirm::ClearQueue));
        handle_key(&mut app, KeyCode::Char('q'), KeyModifiers::NONE);
        assert_eq!(app.downloads.links().len(), 2, "q emptied the queue");
        assert!(!app.quit, "q on the question quit the tool");
        handle_key(&mut app, KeyCode::Char('X'), KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Char('y'), KeyModifiers::NONE);
        assert!(app.downloads.is_empty() && app.queued.is_empty());

        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.view, View::Library);
    }

    // The worker took the head after the screen drew it: x on that row must not take the next link instead.
    #[test]
    fn removing_a_link_the_worker_already_took_leaves_the_rest() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.intro_done = true;
        // Through the handle, so no earlier flash is showing for the one asserted below to wait behind.
        let (_, said) = app.downloads.add(&format!("{LA} {LB}"), &app.unlocked);
        app.apply(said.unwrap());
        app.open_queue();
        app.downloads.pop();
        handle_key(&mut app, KeyCode::Char('x'), KeyModifiers::NONE);
        assert_eq!(app.downloads.links(), [LB]);
        assert_eq!(app.stage, "already started");
    }

    // Quitting drops the queue, so the library's q asks while links wait, and only then.
    #[test]
    fn quitting_with_links_waiting_asks_first() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.intro_done = true;
        app.view = View::Library;
        app.enqueue(LA);
        handle_key(&mut app, KeyCode::Char('q'), KeyModifiers::NONE);
        assert_eq!(app.confirm, Some(Confirm::Quit));
        assert!(!app.quit);
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        app.clear_queue();
        handle_key(&mut app, KeyCode::Char('q'), KeyModifiers::NONE);
        assert!(app.quit);
    }

    // The console has the keys over the URL prompt, so a paste of links is its text, not the prompt's answer.
    #[test]
    fn a_paste_with_the_console_open_goes_to_the_console() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.intro_done = true;
        let answered = url_prompt(&mut app, true);
        app.console = Some(app::Console::default());
        handle_paste(&mut app, &format!("{LA}\n{LB}"));
        assert!(answered.try_recv().is_err(), "the hidden prompt was answered");
        assert!(app.downloads.is_empty());
        assert!(!app.console.as_ref().unwrap().text.is_empty(), "the console got nothing");
    }

    // The prompt runs the first link, so the same playlist later in the paste, or already waiting, is not queued.
    #[test]
    fn the_prompts_own_link_is_not_queued_behind_it() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.intro_done = true;
        app.enqueue(LA);
        let answered = url_prompt(&mut app, true);
        handle_paste(&mut app, &format!("{LA}\nwww.youtube.com/playlist?list=PLa&si=x\n{LB}"));
        assert!(matches!(answered.try_recv(), Ok(Reply::Text(link)) if link == LA));
        assert_eq!(app.downloads.links(), [LB]);
    }

    // A scan between two queued links has no tracks yet, and Esc there must not leave the run for the library.
    #[test]
    fn a_run_is_going_from_its_restart_until_it_is_done() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(tx, String::new());
        app.intro_done = true;
        app.apply(protocol::Msg::Library { shelves: vec![protocol::Shelf { name: "A".into(), ..Default::default() }], show: false });
        app.apply(protocol::Msg::Restart);
        assert!(app.working(), "a scan with no tracks yet read as idle");
        handle_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.view, View::Tracks, "Esc left a run that is still going");
        app.apply(protocol::Msg::Done { result: Ok("done".into()), stage: "finished".into() });
        assert!(!app.working());
    }

    #[test]
    fn q_asks_on_every_screen_while_links_wait_and_ctrl_c_still_quits() {
        let (tx, _rx) = std::sync::mpsc::channel();
        for view in [View::Settings, View::Artists, View::Artist, View::Playlist, View::Found] {
            let mut app = App::new(tx.clone(), String::new());
            app.intro_done = true;
            app.view = view;
            app.enqueue(LA);
            handle_key(&mut app, KeyCode::Char('q'), KeyModifiers::NONE);
            assert!(!app.quit && app.confirm == Some(Confirm::Quit), "{view:?} quit without asking");
        }
        let mut app = App::new(tx, String::new());
        app.intro_done = true;
        app.enqueue(LA);
        app.open_queue();
        handle_key(&mut app, KeyCode::Char('X'), KeyModifiers::NONE);
        handle_key(&mut app, KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert!(app.quit, "^c on the queue question did not quit");
    }
}
