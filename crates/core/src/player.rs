use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{Result, bail};

use serde_json::Value;

use crate::protocol::{Playback, Player};
use crate::lookup;

// cliamp as `tools::bin` finds it. `installed` keeps its first answer, so a front end configures tools before
// it asks.
fn bin() -> String {
    crate::tools::bin("cliamp")
}

/// `load` and `--version` reach the running instance over a socket, so they
/// answer at once or never.
const IPC: Duration = Duration::from_secs(2);
/// Importing reads the tags off every file, which for a long playlist is
/// genuinely slow, and killing it part-way would leave cliamp's store torn.
const STORE: Duration = Duration::from_secs(30);
/// The opener hands off to a desktop process and returns; on a machine with
/// no session behind it, `xdg-open` is the one that sits there instead.
const OPEN: Duration = Duration::from_secs(5);
/// Kurodeck's CLI gives up on a busy app after 5s and says so; this outlasts it so its own reason comes back.
const KURODECK: Duration = Duration::from_secs(6);

/// What plays a playlist: the `player` setting. Another player is one more variant here, with its arms below.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Choice {
    #[default]
    Cliamp,
    /// Whatever the system opens an `.m3u8` with, such as Music on macOS.
    System,
    /// The Kurodeck menu bar app on macOS, through its `kurodeck music play` CLI.
    Kurodeck,
}

impl Choice {
    /// Kurodeck is a macOS app, so elsewhere it is neither offered nor read from a config.
    #[cfg(target_os = "macos")]
    pub const ALL: &[Choice] = &[Choice::Cliamp, Choice::System, Choice::Kurodeck];
    #[cfg(not(target_os = "macos"))]
    pub const ALL: &[Choice] = &[Choice::Cliamp, Choice::System];

    /// As the config file spells it.
    pub fn name(self) -> &'static str {
        match self {
            Choice::Cliamp => "cliamp",
            Choice::System => "system",
            Choice::Kurodeck => "kurodeck",
        }
    }

    pub fn parse(name: &str) -> Option<Choice> {
        Choice::ALL.iter().copied().find(|c| c.name() == name)
    }

    /// As a front end says it, in "play it in …".
    pub fn label(self) -> &'static str {
        match self {
            Choice::Cliamp => "cliamp",
            Choice::System => "your default player",
            Choice::Kurodeck => "Kurodeck",
        }
    }

    /// Whether a playlist handed over now would play.
    // cliamp has to be running, since earworm never starts a TUI of its own. The system's opener starts its
    // app, so it only has to exist.
    pub fn ready(self) -> bool {
        match self {
            Choice::Cliamp => running(),
            Choice::System => can_open(),
            Choice::Kurodeck => kurodeck_running(),
        }
    }

    pub fn next(self) -> Choice {
        let at = Choice::ALL.iter().position(|c| *c == self).unwrap_or(0);
        Choice::ALL[(at + 1) % Choice::ALL.len()]
    }
}

/// Whether `choice` would take a playlist, given what the poll found cliamp doing. Asks no process for cliamp.
pub fn playable(choice: Choice, now: &Playback) -> bool {
    match choice {
        Choice::Cliamp => now.player.ready(),
        Choice::System => can_open(),
        // `now` came from `probe_for`, which already asked Kurodeck.
        Choice::Kurodeck => now.player.ready(),
    }
}

/// Plays a folder's playlist in the chosen player.
pub fn play(choice: Choice, folder: &Path) -> Result<String> {
    match choice {
        Choice::Cliamp => load(folder),
        Choice::System | Choice::Kurodeck => {
            let Some(playlist) = playlist_of(folder) else {
                bail!("no .m3u8 in this folder  ·  sync it without --no-m3u8, or add one yourself");
            };
            match choice {
                Choice::Kurodeck => hand_to_kurodeck(&kurodeck_bin(), &playlist),
                _ => open_in_system(&playlist),
            }
        }
    }
}

/// Plays a playlist file that is not one folder's, as `load_list` does for cliamp.
pub fn play_list(choice: Choice, m3u8: &Path, key: &Path) -> Result<String> {
    match choice {
        Choice::Cliamp => load_list(m3u8, key),
        Choice::System => open_in_system(m3u8),
        Choice::Kurodeck => hand_to_kurodeck(&kurodeck_bin(), m3u8),
    }
}

// Where `make install` links the CLI is not on a GUI app's PATH, so the app's own binary is the fallback.
fn kurodeck_bin() -> String {
    let home = std::env::var_os("HOME").map(|h| Path::new(&h).join("Applications"));
    kurodeck_in(crate::tools::bin("kurodeck"), &[Some(PathBuf::from("/Applications")), home].into_iter().flatten().collect::<Vec<_>>())
}

/// `found` when `tools::bin` found it, else the first `Kurodeck.app` in `apps` that has its binary.
fn kurodeck_in(found: String, apps: &[PathBuf]) -> String {
    if found.contains('/') {
        return found;
    }
    apps.iter()
        .map(|dir| dir.join("Kurodeck.app/Contents/MacOS/Kurodeck"))
        .find(|p| p.is_file())
        .map_or(found, |p| p.display().to_string())
}

/// Whether Kurodeck is up to take a playlist. Not cached, like `running`: it is a menu bar app that quits.
fn kurodeck_running() -> bool {
    cfg!(target_os = "macos") && kurodeck_answers(&kurodeck_bin(), IPC)
}

// `ping` rather than `status`, which asks Accessibility about every window Kurodeck tracks and runs every poll.
// It exits 1 with "Kurodeck isn't running" when the app is closed.
fn kurodeck_answers(bin: &str, limit: Duration) -> bool {
    call(bin, limit, &["ping"]).is_some_and(|(ok, _)| ok)
}

/// The tracks a playlist names that are on disk, relative entries read from the playlist's folder.
fn on_disk(playlist: &Path, text: &str) -> Vec<PathBuf> {
    let base = playlist.parent().unwrap_or(Path::new(""));
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| base.join(l))
        .filter(|p| p.is_file())
        .collect()
}

// The `.m3u8` and not the folder, as for cliamp: it holds the order and leaves departures out.
fn hand_to_kurodeck(bin: &str, playlist: &Path) -> Result<String> {
    let text = std::fs::read_to_string(playlist).unwrap_or_default();
    if let Some(ext) = unplayable_on_mac(&text) {
        bail!("Kurodeck cannot play .{ext} files  ·  choose cliamp in the settings, or a format like m4a");
    }
    // Kurodeck answers before it reads the list, so an empty one would be reported as playing.
    let tracks = on_disk(playlist, &text).len();
    if tracks == 0 {
        bail!("none of this playlist's tracks are on disk  ·  sync it again");
    }
    // A full path, which Kurodeck takes from the CLI wherever it is; a bare name would be read under its root.
    let full = playlist.canonicalize().unwrap_or_else(|_| playlist.to_path_buf());
    let Some(file) = full.to_str() else {
        bail!("playlist path is not valid UTF-8  ·  rename the folder and sync again");
    };
    let name = full.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    match call(bin, KURODECK, &["music", "play", file]) {
        None => bail!("Kurodeck did not answer  ·  check it is still running"),
        // The worker puts the player's name in front of every error, so the CLI's own `kurodeck: ` would repeat it.
        Some((false, why)) => bail!("{}", why.trim_start_matches("kurodeck: ")),
        Some((true, _)) => Ok(format!("playing \"{name}\" in Kurodeck  ·  {tracks} {}", if tracks == 1 { "track" } else { "tracks" })),
    }
}

fn open_in_system(playlist: &Path) -> Result<String> {
    let Some(bin) = opener() else {
        bail!("nothing on this system opens playlists  ·  choose cliamp in the settings");
    };
    if cfg!(target_os = "macos")
        && let Some(ext) = unplayable_on_mac(&std::fs::read_to_string(playlist).unwrap_or_default())
    {
        bail!("Music cannot play .{ext} files  ·  choose cliamp in the settings, or a format like m4a");
    }
    open_with(bin, playlist, "your default player")
}

// Music, which opens an `.m3u8` on macOS, plays neither, and would open with nothing in it while this said it
// had worked.
fn unplayable_on_mac(m3u8: &str) -> Option<&'static str> {
    m3u8.lines().filter(|l| !l.starts_with('#')).find_map(|line| {
        let ext = Path::new(line.trim()).extension()?.to_str()?.to_ascii_lowercase();
        ["opus", "ogg"].into_iter().find(|e| *e == ext)
    })
}

/// The `.m3u8` earworm writes beside a folder's tracks.
pub fn playlist_file(folder: &Path) -> PathBuf {
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    folder.join(format!("{name}.m3u8"))
}

/// The playlist file to hand a player, or `None` when there is no one answer.
/* earworm names its own after the folder, so that is checked first and wins
   even in a folder holding several: it is the one file earworm knows the
   contents of. A folder somebody copied in brought its own playlist under its
   own name, and refusing to play it because the name is not the one earworm
   would have chosen would hide a file that is sitting right there. Several,
   with none of them ours, is no answer rather than a guess, since picking one
   plays the folder from a file the user did not choose.

   `library` and `p` both read this, so the row that offers the key and the
   command behind it cannot disagree about whether a folder can be played. */
pub fn playlist_of(folder: &Path) -> Option<PathBuf> {
    let ours = playlist_file(folder);
    if ours.is_file() {
        return Some(ours);
    }
    let mut found = std::fs::read_dir(folder)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("m3u8"))
        });
    let one = found.next()?;
    found.next().is_none().then_some(one)
}

/// FNV-1a, written out rather than taken from `DefaultHasher`, whose output is
/// explicitly not stable between releases: a changed hash would orphan every
/// playlist already sitting in cliamp under the old name.
fn tag(path: &Path) -> String {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in path.as_os_str().as_encoded_bytes() {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    format!("{:04x}", hash & 0xffff)
}

// Prefixed because importing deletes whatever already holds the name, and a bare name would reach a playlist
// built by hand. Suffixed because two `--dir` roots can both hold a `Focus`. An ASCII colon is the one
// character cliamp rejects, and a custom playlist's own name can hold one, so it becomes a dash here.
fn stored(folder: &Path) -> String {
    let name = folder.file_name().unwrap_or_default().to_string_lossy().replace(':', "-");
    // Resolved so a symlinked and a direct route to one folder agree.
    let real = folder.canonicalize().unwrap_or_else(|_| folder.to_path_buf());
    format!("earworm - {name} ({})", tag(&real))
}

fn call(bin: &str, limit: Duration, args: &[&str]) -> Option<(bool, String)> {
    let out = lookup::run_bounded(
        crate::tools::environ(&mut Command::new(bin))
            .args(args)
            // Or the child takes keystrokes out from under the event loop.
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
        limit,
    )?;
    // Failures go to stderr, and they are the half worth repeating.
    let text = if out.status.success() {
        String::from_utf8_lossy(&out.stdout)
    } else {
        String::from_utf8_lossy(&out.stderr)
    };
    Some((out.status.success(), text.trim().to_string()))
}

/// Whether `cliamp` can be found, which decides if the key and the finish-menu
/// row are offered. Resolved once: `finish` asks on every pass of its loop and
/// the answer cannot change within a session.
pub fn installed() -> bool {
    static FOUND: OnceLock<bool> = OnceLock::new();
    *FOUND.get_or_init(|| call(&bin(), IPC, &["--version"]).is_some_and(|(ok, _)| ok))
}

/// What cliamp is doing. About 11ms, so cheap enough for the poll behind it.
pub fn probe() -> Playback {
    if !installed() {
        return Playback::default();
    }
    read_status(&call(&bin(), IPC, &["status", "--json"]).map_or_else(String::new, |(_, s)| s))
}

/// What the chosen player is doing. Only Kurodeck can be asked besides cliamp.
pub fn probe_for(choice: Choice) -> Playback {
    match choice {
        Choice::Kurodeck if cfg!(target_os = "macos") => kurodeck_probe(&kurodeck_bin(), IPC),
        _ => probe(),
    }
}

fn kurodeck_probe(bin: &str, limit: Duration) -> Playback {
    read_kurodeck(call(bin, limit, &["music", "now"]).as_ref().map(|(ok, text)| (*ok, text.as_str())))
}

/// `music now` prints `playing`, `paused` or `stopped`, then the track's path and title when there is one.
// A Kurodeck from before `music now` refuses it in its own words while running: up, with its state unknown,
// so nothing offers to pause it. A closed one, or one that never answered, is off.
fn read_kurodeck(reply: Option<(bool, &str)>) -> Playback {
    let off = Playback { player: Player::Stopped, from: Choice::Kurodeck, ..Playback::default() };
    let now = match reply {
        Some((true, now)) => now,
        Some((false, why)) if why.contains("music takes") => return Playback { player: Player::Running, ..off },
        _ => return off,
    };
    let mut lines = now.lines();
    let state = lines.next().unwrap_or_default();
    let path = lines.next();
    let track = lines.next().map(str::to_string).filter(|t| !t.trim().is_empty());
    Playback {
        player: Player::Running,
        pausable: track.is_some(),
        folder: folder_of(path),
        file: file_of(path),
        track,
        playing: state == "playing",
        playable: false,
        from: Choice::Kurodeck,
    }
}

/* Kept apart from the process so the shape cliamp actually emits can be
   tested as text: `probe` reaches a socket, and a test of it would be a test
   of whether this machine happens to have cliamp up. */
fn read_status(text: &str) -> Playback {
    /* Parsed rather than exit-code checked: a stopped cliamp prints its "not
       running" line instead of JSON, so failing to parse is the same answer
       and one probe covers both questions. */
    let Ok(state) = serde_json::from_str::<Value>(text) else {
        return Playback {
            player: Player::Stopped,
            ..Playback::default()
        };
    };
    Playback {
        player: Player::Running,
        folder: folder_of(state.pointer("/track/path").and_then(Value::as_str)),
        file: file_of(state.pointer("/track/path").and_then(Value::as_str)),
        /* cliamp's own title, which is the tags it read rather than the
           filename: for a track earworm wrote, that is the corrected name. */
        track: state
            .pointer("/track/title")
            .and_then(Value::as_str)
            .map(str::to_string)
            .filter(|t| !t.trim().is_empty()),
        playing: state.get("state").and_then(Value::as_str) == Some("playing"),
        // `serve` sets it from the `player` setting, which a probe of cliamp cannot know.
        playable: false,
        from: Choice::Cliamp,
        pausable: true,
    }
}

/* cliamp names the track and never the playlist, so the folder is what says
   which library row is on air. A radio stream's path is a URL and belongs to
   no folder, which the leading slash is enough to tell apart. */
fn folder_of(path: Option<&str>) -> Option<PathBuf> {
    let path = path.filter(|p| p.starts_with('/'))?;
    Path::new(path).parent().map(Path::to_path_buf)
}

// Under the same rule as the folder: a stream's URL is not a file in the library.
fn file_of(path: Option<&str>) -> Option<PathBuf> {
    path.filter(|p| p.starts_with('/')).map(PathBuf::from)
}

/// Play/pause, which cliamp applies to whatever it has loaded. Nothing is
/// reported back: `serve` re-probes the moment it finishes with a command, so
/// the indicator is the answer.
/* The platform's own opener, which is the only thing that knows what the
   user's file manager is. Not on the UI thread: it is a subprocess like every
   other, and `xdg-open` on a machine with no desktop session can sit there. */
pub fn reveal(folder: &Path) -> Result<String> {
    let Some(bin) = opener() else {
        bail!("no file manager to open this with  ·  the path is in the header");
    };
    reveal_with(bin, folder)
}

// `xdg-open` comes with xdg-utils, which a minimal Linux can lack, and Play offered there would only fail.
// `bin` hands the bare name back when nothing has it; macOS always has `open`.
fn can_open() -> bool {
    opener().is_some_and(|name| cfg!(target_os = "macos") || crate::tools::bin(name).contains('/'))
}

/// The platform's opener, or `None` where there is not one to name.
fn opener() -> Option<&'static str> {
    if cfg!(target_os = "macos") {
        Some("open")
    } else if cfg!(target_os = "linux") {
        Some("xdg-open")
    } else {
        None
    }
}

/* Takes the binary, like the cliamp calls do: a test that ran the real one
   would open a window on the machine running the suite. */
fn reveal_with(bin: &str, folder: &Path) -> Result<String> {
    open_with(bin, folder, "the file manager")
}

fn open_with(bin: &str, folder: &Path, app: &str) -> Result<String> {
    let name = folder
        .file_name()
        .map_or_else(|| folder.display().to_string(), |n| n.to_string_lossy().into());
    match lookup::run_bounded(
        crate::tools::environ(&mut Command::new(bin))
            .arg(folder)
            .stdout(Stdio::null())
            .stderr(Stdio::piped()),
        OPEN,
    ) {
        None => bail!("{bin} did not answer  ·  the path is in the header"),
        Some(out) if !out.status.success() => {
            let said = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let detail = if said.is_empty() { format!("{bin} refused it") } else { said };
            bail!("{detail}");
        }
        Some(_) => Ok(format!("opened {name} in {app}")),
    }
}

/// Plays or pauses the chosen player. The system's player can't be reached, so that choice still means cliamp.
pub fn toggle(choice: Choice) -> Result<()> {
    match choice {
        Choice::Kurodeck => toggle_kurodeck(&kurodeck_bin(), IPC),
        _ => toggle_with(&bin(), IPC),
    }
}

// `pause` and `resume` rather than `toggle`, which opens Kurodeck's folder picker when nothing is loaded.
fn toggle_kurodeck(bin: &str, limit: Duration) -> Result<()> {
    let verb = if kurodeck_probe(bin, limit).playing { "pause" } else { "resume" };
    match call(bin, limit.max(KURODECK), &["music", verb]) {
        None => bail!("Kurodeck did not answer  ·  check it is still running"),
        Some((false, why)) => bail!("{}", why.trim_start_matches("kurodeck: ")),
        Some((true, _)) => Ok(()),
    }
}

fn toggle_with(bin: &str, limit: Duration) -> Result<()> {
    match call(bin, limit, &["toggle"]) {
        None => bail!("cliamp did not answer  ·  check it is still running"),
        Some((false, why)) => bail!("{why}"),
        Some((true, _)) => Ok(()),
    }
}

/// Whether a playlist can be handed over right now, for callers with no reason
/// to hold the rest of the snapshot.
pub fn running() -> bool {
    probe().player.ready()
}

/* The stored name carries both the folder's name and a hash of its path, so
   a rename leaves the old entry in cliamp's store for good: nothing else will
   ever name it again. Best effort, like the delete inside `load_with`: cliamp
   not being there is the ordinary case, not a failure worth reporting. */
pub fn forget(folder: &Path) {
    if !installed() {
        return;
    }
    let _ = call(&bin(), STORE, &["playlist", "delete", &stored(folder)]);
}

pub fn load(folder: &Path) -> Result<String> {
    load_with(&bin(), STORE, IPC, folder)
}

/* `import` refuses a name it already holds rather than replacing it, so a
   second sync of the same playlist would fail on an unchanged copy. Deleting
   first is what makes this a refresh, and the delete failing is the ordinary
   first-time case rather than an error. */
fn load_with(bin: &str, store: Duration, ipc: Duration, folder: &Path) -> Result<String> {
    let Some(playlist) = playlist_of(folder) else {
        /* Two folders reach this now, so the message names both roads out:
           one earworm synced with `--no-m3u8`, and one somebody copied in
           that brought no playlist file and has not been synced. */
        bail!("no .m3u8 in this folder  ·  sync it without --no-m3u8, or add one yourself");
    };
    play_with(bin, store, ipc, &playlist, &stored(folder))
}

/// Hands cliamp a playlist file that is not one folder's, under the name `key` gives it.
// A custom playlist lives beside the others in one store, so `playlist_of` has no single answer for it.
// `key` is any path whose last component is the list's name, which is what `stored` reads.
pub fn load_list(m3u8: &Path, key: &Path) -> Result<String> {
    play_with(&bin(), STORE, IPC, m3u8, &stored(key))
}

/// The counterpart of `forget` for a custom playlist, after it is renamed or deleted.
pub fn forget_list(key: &Path) {
    if installed() {
        let _ = call(&bin(), STORE, &["playlist", "delete", &stored(key)]);
    }
}

fn play_with(bin: &str, store: Duration, ipc: Duration, playlist: &Path, name: &str) -> Result<String> {
    let Some(file) = playlist.to_str() else {
        bail!("playlist path is not valid UTF-8  ·  rename the folder and sync again");
    };
    let name = name.to_string();

    let _ = call(bin, store, &["playlist", "delete", &name]);
    let imported = match call(bin, store, &["playlist", "import", "--name", &name, file]) {
        None => bail!("cliamp did not answer  ·  check it is still running"),
        Some((false, why)) => bail!("{why}"),
        // cliamp counted the tracks it took, which is better than a guess.
        Some((true, said)) => said,
    };

    /* Not running is the ordinary case rather than a failure: the tracks are
       imported either way, so say where they landed. The stored name and not
       the folder's, since that is what to look for in cliamp. */
    match call(bin, ipc, &["load", &name]) {
        Some((true, _)) => Ok(format!("playing \"{name}\" in cliamp")),
        _ if imported.is_empty() => Ok(format!("imported \"{name}\"; start cliamp to play it")),
        _ => Ok(format!("{imported} start cliamp to play it")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /* The stubs are executables written moments before they run, and macOS
       charges for the first exec of a new one. That has nothing to do with how
       long cliamp takes to answer, so these must not borrow its bounds. */
    const SLACK: Duration = Duration::from_secs(60);

    /// A stand-in `cliamp` that logs its argv and exits by the rules given as
    /// `case` lines, so the call sequence can be asserted without cliamp.
    /* The payload cliamp actually emits, kept verbatim: the folder says which
       library row is on air and the title is the only thing that says which
       song, which is the question anyone has of a player. */
    #[test]
    fn music_is_not_handed_a_playlist_of_opus_or_vorbis() {
        assert_eq!(unplayable_on_mac("#EXTM3U\n#EXTINF:1,a\n01 - a.m4a\n02 - b.opus\n"), Some("opus"));
        assert_eq!(unplayable_on_mac("01 - a.OGG\n"), Some("ogg"));
        assert_eq!(unplayable_on_mac("#EXTM3U\n01 - a.m4a\n02 - b.mp3\n"), None);
    }

    #[test]
    fn a_status_payload_gives_up_the_folder_the_title_and_the_transport() {
        let json = r#"{
          "ok": true,
          "state": "paused",
          "track": {
            "title": "Vogel im Käfig - Attack on Titan Jazz",
            "path": "/Users/me/Music/Attack on Titan/05 - Jazz - Vogel im Käfig.opus",
            "duration_secs": 457,
            "index": 4
          },
          "position": 54.781,
          "total": 16
        }"#;
        let now = read_status(json);
        assert_eq!(now.player, Player::Running);
        assert!(!now.playing, "paused was read as playing");
        assert_eq!(now.folder.as_deref(), Some(Path::new("/Users/me/Music/Attack on Titan")));
        assert_eq!(now.file.as_deref().and_then(Path::parent), now.folder.as_deref(), "the file is the folder's");
        assert_eq!(now.track.as_deref(), Some("Vogel im Käfig - Attack on Titan Jazz"));

        let playing = read_status(&json.replace("\"paused\"", "\"playing\""));
        assert!(playing.playing);

        /* A stopped cliamp prints its own line instead of JSON, and that is
           the same answer as a failed parse. */
        let stopped = read_status("cliamp is not running\n");
        assert_eq!(stopped.player, Player::Stopped);
        assert_eq!(stopped.track, None);

        // A stream has a URL for a path and no folder behind it.
        let stream = read_status(r#"{"state":"playing","track":{"title":"BBC 6","path":"https://stream"}}"#);
        assert_eq!((stream.folder, stream.file), (None, None));
        assert_eq!(stream.track.as_deref(), Some("BBC 6"));

        // Nothing loaded at all, which is not the same as nothing playing.
        let idle = read_status(r#"{"state":"stopped"}"#);
        assert_eq!(idle.player, Player::Running);
        assert_eq!(idle.track, None);
    }

    #[test]
    fn kurodecks_answer_gives_the_transport_the_folder_and_the_title() {
        let now = read_kurodeck(Some((true, "paused\n/Users/me/Music/Focus/01 Calm.m4a\nCalm")));
        assert_eq!(now.player, Player::Running);
        assert!(!now.playing && now.pausable);
        assert_eq!(now.folder.as_deref(), Some(Path::new("/Users/me/Music/Focus")));
        assert_eq!(now.file.as_deref(), Some(Path::new("/Users/me/Music/Focus/01 Calm.m4a")));
        assert_eq!(now.track.as_deref(), Some("Calm"));
        assert_eq!(now.from, Choice::Kurodeck);
        assert!(read_kurodeck(Some((true, "playing\n/a/b.m4a\nB"))).playing);

        // Nothing loaded: up, with nothing to pause.
        let idle = read_kurodeck(Some((true, "stopped")));
        assert_eq!((idle.player, idle.track, idle.pausable), (Player::Running, None, false));
        // An older Kurodeck refuses `music now` in its own words: up, so `p` stays, but its state is unknown.
        let old = read_kurodeck(Some((false, "kurodeck: music takes nothing (pick a folder), tracks, toggle")));
        assert_eq!((old.player, old.pausable), (Player::Running, false));
        // Closed, or never answered.
        assert_eq!(read_kurodeck(Some((false, "kurodeck: Kurodeck isn't running"))).player, Player::Stopped);
        assert_eq!(read_kurodeck(None).player, Player::Stopped);
    }

    #[test]
    fn toggling_kurodeck_pauses_what_plays_and_resumes_what_does_not() {
        let (playing, log) = stub("kuro-playing", r#"[ "$2" = now ] && printf 'playing\n/m/a.m4a\nA\n'; exit 0"#);
        toggle_kurodeck(&playing.display().to_string(), SLACK).unwrap();
        assert_eq!(calls(&log), vec!["music|now|", "music|pause|"]);

        let (paused, log) = stub("kuro-paused", r#"[ "$2" = now ] && printf 'paused\n/m/a.m4a\nA\n'; exit 0"#);
        toggle_kurodeck(&paused.display().to_string(), SLACK).unwrap();
        assert_eq!(calls(&log), vec!["music|now|", "music|resume|"]);
        for bin in [playing, paused] {
            let _ = std::fs::remove_dir_all(bin.parent().unwrap());
        }
    }

    /* Driven through a stub, because running the real opener would put a
       window on the screen of whoever is running the suite. What matters is
       that the folder is what gets handed over, and that a refusal comes
       back as the opener's own reason rather than as silence. */
    #[test]
    fn revealing_a_folder_hands_it_to_the_platforms_opener() {
        let (bin, log) = stub("reveal", "exit 0");
        let folder = bin.parent().unwrap().join("Focus");
        std::fs::create_dir_all(&folder).unwrap();

        let said = reveal_with(&bin.display().to_string(), &folder).unwrap();
        // Pipe-delimited by the stub, since a path can carry spaces.
        assert_eq!(calls(&log), vec![format!("{}|", folder.display())]);
        // Named by the folder, since the whole path is already on screen.
        assert!(said.contains("opened Focus in the file manager"), "{said}");

        let (angry, _) = stub("revealfail", "echo 'no application knows this' >&2; exit 1");
        let err = reveal_with(&angry.display().to_string(), &folder)
            .unwrap_err()
            .to_string();
        assert!(err.contains("no application knows this"), "{err}");

        /* Every platform earworm runs on has one; the message only exists so
           a third never silently does nothing. */
        assert_eq!(opener().is_some(), cfg!(any(target_os = "macos", target_os = "linux")));
        let _ = std::fs::remove_dir_all(bin.parent().unwrap());
    }

    /* Nothing on this path can be fixed by reading it twice: both messages
       have to name what to do about them. */
    #[test]
    fn the_handoff_errors_say_what_to_do_about_them() {
        let dir = std::env::temp_dir().join(format!("earworm-nom3u8-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Focus")).unwrap();
        let err = load_with("cliamp", IPC, IPC, &dir.join("Focus"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("sync it without --no-m3u8"), "{err}");
        // The other road out, for a folder earworm did not download.
        assert!(err.contains("add one yourself"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn stub(tag: &str, body: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("earworm-player-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("cliamp");
        let log = dir.join("log");
        let mut file = std::fs::File::create(&bin).unwrap();
        // Pipe-delimited: the playlist name has spaces in it, so a
        // space-joined line cannot be split back into arguments.
        let log_line = format!("printf '%s|' \"$@\" >> \"{0}\"; echo >> \"{0}\"", log.display());
        write!(file, "#!/bin/sh\n{log_line}\n{body}\n").unwrap();
        drop(file);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        (bin, log)
    }

    /// A folder shaped the way earworm leaves one: tracks plus `<name>.m3u8`.
    fn folder(under: &Path) -> PathBuf {
        let at = under.join("Focus");
        std::fs::create_dir_all(&at).unwrap();
        std::fs::write(at.join("Focus.m3u8"), "#EXTM3U\n01 - A.opus\n").unwrap();
        at
    }

    fn calls(log: &Path) -> Vec<String> {
        std::fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    // Kurodeck reads a bare name under its own music root, so the path it gets has to be a full one.
    #[test]
    fn kurodeck_is_handed_the_playlists_full_path() {
        let (bin, log) = stub("kurodeck", "exit 0");
        let dir = bin.parent().unwrap().to_path_buf();
        let at = folder(&dir);
        std::fs::write(at.join("Focus.m3u8"), "#EXTM3U\n01 - A.m4a\n").unwrap();
        std::fs::write(at.join("01 - A.m4a"), b"").unwrap();
        let said = hand_to_kurodeck(&bin.to_string_lossy(), &at.join("Focus.m3u8")).unwrap();
        let full = at.join("Focus.m3u8").canonicalize().unwrap();
        assert_eq!(calls(&log), vec![format!("music|play|{}|", full.display())]);
        assert_eq!(said, "playing \"Focus\" in Kurodeck  ·  1 track");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn kurodecks_refusal_comes_back_in_its_own_words_and_opus_never_reaches_it() {
        let (bin, log) = stub("kurodeck-no", "echo \"kurodeck: Kurodeck isn't running\" >&2; exit 1");
        let dir = bin.parent().unwrap().to_path_buf();
        let at = folder(&dir);
        let opus = hand_to_kurodeck(&bin.to_string_lossy(), &at.join("Focus.m3u8")).unwrap_err().to_string();
        assert!(opus.contains("cannot play .opus"), "{opus}");
        assert!(calls(&log).is_empty(), "an opus playlist was handed over anyway");

        std::fs::write(at.join("Focus.m3u8"), "#EXTM3U\n01 - A.m4a\n").unwrap();
        let gone = hand_to_kurodeck(&bin.to_string_lossy(), &at.join("Focus.m3u8")).unwrap_err().to_string();
        assert!(gone.contains("none of this playlist's tracks are on disk"), "{gone}");
        assert!(calls(&log).is_empty(), "a playlist with nothing on disk was handed over");

        std::fs::write(at.join("01 - A.m4a"), b"").unwrap();
        let err = hand_to_kurodeck(&bin.to_string_lossy(), &at.join("Focus.m3u8")).unwrap_err().to_string();
        assert_eq!(err, "Kurodeck isn't running");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn kurodeck_is_up_when_ping_succeeds() {
        let (up, log) = stub("kurodeck-up", "exit 0");
        assert!(kurodeck_answers(&up.to_string_lossy(), SLACK));
        assert_eq!(calls(&log), vec!["ping|".to_string()]);
        let (down, _) = stub("kurodeck-down", "echo \"kurodeck: Kurodeck isn't running\" >&2; exit 1");
        assert!(!kurodeck_answers(&down.to_string_lossy(), SLACK));
        for bin in [up, down] {
            let _ = std::fs::remove_dir_all(bin.parent().unwrap());
        }
    }

    // A desktop front end starts without `~/bin` on its PATH, so the app's own binary is what it finds.
    #[test]
    fn kurodeck_falls_back_to_the_binary_inside_the_app() {
        let dir = std::env::temp_dir().join(format!("earworm-kurodeck-apps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (empty, apps) = (dir.join("empty"), dir.join("apps"));
        let inside = apps.join("Kurodeck.app/Contents/MacOS");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(&empty).unwrap();
        std::fs::write(inside.join("Kurodeck"), b"").unwrap();

        assert_eq!(kurodeck_in("/opt/bin/kurodeck".into(), &[apps.clone()]), "/opt/bin/kurodeck", "a found CLI was passed over");
        assert_eq!(kurodeck_in("kurodeck".into(), &[empty.clone(), apps]), inside.join("Kurodeck").display().to_string());
        assert_eq!(kurodeck_in("kurodeck".into(), &[empty]), "kurodeck");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /* The delete has to come first and its failure has to be ignored: import
       refuses a name it already holds, and on a first run there is nothing to
       delete. Both halves look like mistakes on their own, which is exactly
       why they need pinning down. */
    #[test]
    fn refreshes_by_deleting_before_importing() {
        let (bin, log) = stub(
            "refresh",
            r#"case "$1 $2" in
  "playlist delete") echo 'no such playlist' >&2; exit 1 ;;
  "playlist import") echo 'Imported 24 tracks.'; exit 0 ;;
esac
exit 0"#,
        );
        let dir = bin.parent().unwrap().to_path_buf();
        let said = load_with(&bin.to_string_lossy(), SLACK, SLACK, &folder(&dir)).unwrap();

        let calls = calls(&log);
        assert_eq!(calls.len(), 3, "{calls:?}");
        let name = stored(&folder(&dir));
        assert_eq!(calls[0], format!("playlist|delete|{name}|"), "{calls:?}");
        assert!(calls[1].starts_with(&format!("playlist|import|--name|{name}|")), "{calls:?}");
        assert_eq!(calls[2], format!("load|{name}|"), "{calls:?}");
        assert!(said.contains("playing"), "{said}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /* The name is namespaced so the unconditional delete can only ever reach
       earworm's own copy: a bare folder name would destroy a playlist of the
       same name that the user built in cliamp by hand. */
    #[test]
    fn never_touches_a_playlist_under_the_bare_folder_name() {
        let (bin, log) = stub("namespace", "exit 0");
        let dir = bin.parent().unwrap().to_path_buf();
        load_with(&bin.to_string_lossy(), SLACK, SLACK, &folder(&dir)).unwrap();

        for call in calls(&log) {
            for field in call.split('|') {
                assert_ne!(field, "Focus", "cliamp was pointed at the bare name: {call}");
            }
            assert!(call.contains("earworm - Focus ("), "{call}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /* cliamp not running is not a failure: the import already happened, so the
       tracks are there and saying nothing worked would be wrong. */
    #[test]
    fn a_stopped_cliamp_still_reports_where_the_tracks_went() {
        let (bin, _log) = stub(
            "stopped",
            r#"case "$1" in
  load) echo 'cliamp is not running' >&2; exit 1 ;;
esac
exit 0"#,
        );
        let dir = bin.parent().unwrap().to_path_buf();
        let said = load_with(&bin.to_string_lossy(), SLACK, SLACK, &folder(&dir)).unwrap();
        assert!(said.contains("start cliamp"), "{said}");
        assert!(said.contains("earworm - Focus ("), "{said}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A refused import is a real failure, unlike a refused delete or load.
    #[test]
    fn a_failed_import_is_reported_with_what_cliamp_said() {
        let (bin, _log) = stub(
            "badimport",
            r#"case "$1 $2" in
  "playlist import") echo 'invalid playlist name' >&2; exit 1 ;;
esac
exit 0"#,
        );
        let dir = bin.parent().unwrap().to_path_buf();
        let err = load_with(&bin.to_string_lossy(), SLACK, SLACK, &folder(&dir)).unwrap_err();
        assert!(err.to_string().contains("invalid playlist name"), "{err}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /* Two `--dir` roots can both hold a `Focus`, and cliamp's store is flat, so
       without the path in the name the second folder played would silently
       replace the first rather than sitting beside it. */
    #[test]
    fn two_folders_of_the_same_name_get_different_playlists() {
        let root = std::env::temp_dir().join(format!("earworm-collide-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (a, b) = (root.join("one"), root.join("two"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();

        let (first, second) = (stored(&folder(&a)), stored(&folder(&b)));
        assert!(first.starts_with("earworm - Focus ("), "{first}");
        assert_ne!(first, second, "both folders claim one playlist");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_playlist_name_with_a_colon_is_stored_without_one() {
        let name = stored(Path::new("/music/.earworm-playlists/Road trip: 2026.m3u8"));
        assert!(!name.contains(':'), "cliamp rejects this: {name}");
        assert!(name.starts_with("earworm - Road trip- 2026"), "{name}");
    }

    /* Pinned against an independent FNV-1a, because the name has to survive
       between releases: a changed hash orphans every playlist already sitting
       in cliamp under the old one, and nothing would say why. */
    #[test]
    fn the_path_tag_is_the_same_hash_it_has_always_been() {
        assert_eq!(tag(Path::new("/music/Focus")), "7fe2");
        assert_eq!(tag(Path::new("")), "9dc5");
    }

    /// cliamp counted the tracks it actually took, which beats a guess.
    #[test]
    fn reports_what_cliamp_said_it_imported() {
        let (bin, _log) = stub(
            "counted",
            r#"case "$1 $2" in
  "playlist import") echo 'Imported 24 tracks into "X".'; exit 0 ;;
esac
case "$1" in
  load) exit 1 ;;
esac
exit 0"#,
        );
        let dir = bin.parent().unwrap().to_path_buf();
        let said = load_with(&bin.to_string_lossy(), SLACK, SLACK, &folder(&dir)).unwrap();
        assert!(said.starts_with("Imported 24 tracks"), "{said}");
        assert!(said.contains("start cliamp"), "{said}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /* One call and no arguments, because cliamp owns what "resume" means for
       whatever it has loaded. Getting this wrong is silent: the key would
       appear to do nothing rather than report anything. */
    #[test]
    fn toggling_asks_cliamp_once_and_says_nothing_on_success() {
        let (bin, log) = stub("toggle", "exit 0");
        let dir = bin.parent().unwrap().to_path_buf();
        toggle_with(&bin.to_string_lossy(), SLACK).unwrap();
        assert_eq!(calls(&log), ["toggle|"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A refused toggle carries cliamp's own words, not a guess at the cause.
    #[test]
    fn a_refused_toggle_is_reported() {
        let (bin, _log) = stub("badtoggle", "echo 'cliamp is not running' >&2; exit 1");
        let dir = bin.parent().unwrap().to_path_buf();
        let err = toggle_with(&bin.to_string_lossy(), SLACK).unwrap_err();
        assert!(err.to_string().contains("not running"), "{err}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /* cliamp reports whatever it has loaded, and that is as often a radio
       stream as a file. A URL has no folder, and treating one as a path would
       mark whichever library row happened to sit at its last segment. */
    #[test]
    fn only_a_local_track_belongs_to_a_folder() {
        assert_eq!(
            folder_of(Some("/music/Focus/01 - A.opus")),
            Some(PathBuf::from("/music/Focus"))
        );
        assert_eq!(folder_of(Some("https://radio.cliamp.stream/lofi/stream")), None);
        assert_eq!(folder_of(Some("relative/01 - A.opus")), None);
        assert_eq!(folder_of(Some("")), None);
        assert_eq!(folder_of(None), None);
    }

    /* The .m3u8 is the whole input, so its absence has to stop this before any
       subprocess runs: a folder synced under `--no-m3u8` arrives here. */
    #[test]
    fn refuses_a_folder_with_no_playlist_file() {
        let err = load(Path::new("/nonexistent/Nope")).unwrap_err();
        assert!(err.to_string().contains("no .m3u8"), "{err}");
    }
}
