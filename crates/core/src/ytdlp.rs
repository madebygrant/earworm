use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::Sender;

use anyhow::{Result, bail};

use crate::protocol::{Msg, Status, Track};
use crate::config::Config;
use crate::manifest;

static CHILD: AtomicU32 = AtomicU32::new(0);

/// Quitting the UI must take the download with it; an orphaned yt-dlp would
/// keep writing into the same folder after the terminal is restored.
pub fn stop() {
    let pid = CHILD.swap(0, Ordering::SeqCst);
    if pid != 0 {
        let _ = Command::new("kill").arg(pid.to_string()).status();
    }
}

const TITLE_CLEANUP: &str = " *[\\(\\[][^)\\]]*(?i:official|lyric|audio|video|visualiser|visualizer|hd|4k|remaster)[^)\\]]*[\\)\\]]";

fn output_template(cfg: &Config, ext: &str) -> String {
    format!(
        "{}/{}/%(playlist_index|01)02d - %(title)s.{ext}",
        cfg.dir.display(),
        folder_field(cfg)
    )
}

/* The playlist's own title, unless this run belongs to a folder somebody has
   named: then the name is a literal, and `%` in it has to be escaped or
   yt-dlp reads it as the start of a field. A single video has no playlist, so
   it falls back to the video's own title, where yt-dlp's own answer was a
   folder called `NA`. */
fn folder_field(cfg: &Config) -> String {
    match &cfg.folder {
        Some(name) => name.replace('%', "%%"),
        None => "%(playlist,title)s".to_string(),
    }
}

/// The scan predicts the filenames the download will write, so both have to
/// agree about the format: the download names it and the scan needs the
/// extension it lands on.
fn scan_template(cfg: &Config) -> String {
    output_template(cfg, crate::config::extension(&cfg.format))
}

pub struct Listing {
    pub tracks: Vec<Track>,
    /// yt-dlp exited cleanly, so the listing is the whole playlist. A
    /// truncated one looks exactly like a playlist that lost tracks, which is
    /// why nothing may act on an absence unless this is true.
    pub complete: bool,
    /// The playlist's own id. On `Listing` and not on `Track` because it
    /// describes the playlist rather than the song, and every entry repeats
    /// it. `None` for a single video, which has no playlist to name.
    pub playlist_id: Option<String>,
    /// The chapters a single video can be cut into: two or more that are
    /// worth a track. Empty for a playlist, and for a video with fewer.
    pub chapters: Vec<Chapter>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Chapter {
    pub title: String,
    pub start: f64,
    pub end: f64,
}

// Shorter than this and an untitled chapter is yt-dlp filling a gap, not a track.
const MIN_UNTITLED: f64 = 10.0;

/* What yt-dlp prints for `%(chapters)j`: `NA` or `null` for a video with none,
   otherwise a JSON array. yt-dlp invents `<Untitled Chapter N>` for any gap
   before or between chapters, and a gap of a second or two at the start of an
   album upload would become a track of its own, numbered ahead of the real
   ones. Fewer than two left is a video with a table of contents, not an
   album: the clip measured for this had three chapters in nineteen seconds. */
fn usable_chapters(printed: &str) -> Vec<Chapter> {
    let Ok(serde_json::Value::Array(all)) = serde_json::from_str::<serde_json::Value>(printed) else {
        return Vec::new();
    };
    let chapters: Vec<Chapter> = all
        .iter()
        .filter_map(|c| {
            let title = c.get("title")?.as_str()?.trim().to_string();
            let (start, end) = (c.get("start_time")?.as_f64()?, c.get("end_time")?.as_f64()?);
            let untitled = title.starts_with("<Untitled Chapter");
            (end > start && !(untitled && end - start < MIN_UNTITLED)).then(|| Chapter {
                // The brackets are yt-dlp's placeholder's, not part of a title somebody wrote: `<3` stays.
                title: if untitled { title.trim_matches(['<', '>']).to_string() } else { title },
                start,
                end,
            })
        })
        .collect();
    if chapters.len() < 2 {
        return Vec::new();
    }
    // An empty title would make `01 - .opus` and a blank row.
    chapters
        .into_iter()
        .enumerate()
        .map(|(i, mut chapter)| {
            if chapter.title.is_empty() {
                chapter.title = format!("Chapter {}", i + 1);
            }
            chapter
        })
        .collect()
}

/// A YouTube Music album found for a release: the playlist to sync, and what the confirm shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlbumHit {
    pub url: String,
    pub title: String,
    pub tracks: usize,
    /// The channel of its first track, which for an Art Track album is the artist.
    pub by: String,
}

// Each call is one page fetch, measured at 4 to 20 seconds for a whole lookup (docs/history.md). Short
// enough that four of them on a dead connection are two minutes, not four.
const ALBUM_LOOKUP: std::time::Duration = std::time::Duration::from_secs(30);
const ALBUM_CANDIDATES: &str = "3";

pub fn find_album(artist: &str, title: &str, cancel: &std::sync::atomic::AtomicBool) -> Result<Option<AlbumHit>, String> {
    find_album_with(&crate::tools::bin("yt-dlp"), artist, title, cancel)
}

/// Searches YouTube Music's albums for the release: the first by the same artist whose title is the same
/// record. `Err` is a search that failed, with yt-dlp's own words; `Ok(None)` is one that found nothing.
// The search lists browse ids with no title, so each candidate costs a resolve. The first was right in ten
// of ten measured; the rest are for a title another act also used.
pub(crate) fn find_album_with(bin: &str, artist: &str, title: &str, cancel: &std::sync::atomic::AtomicBool) -> Result<Option<AlbumHit>, String> {
    let query = crate::lookup::encode(&format!("{artist} {title}"));
    let search = format!("https://{}/search?q={query}#albums", crate::worker::MUSIC_HOST);
    let found = flat(bin, &["--playlist-end", ALBUM_CANDIDATES, "--print", "%(id)s", &search])?;
    for id in found.lines().filter(|id| id.starts_with("MPREb_")) {
        if cancel.load(Ordering::SeqCst) {
            return Ok(None);
        }
        let browse = format!("https://{}/browse/{id}", crate::worker::MUSIC_HOST);
        let line = flat(bin, &["--playlist-end", "1", "--print", "%(playlist_id)s\t%(playlist_title)s\t%(playlist_count)s\t%(channel)s", &browse])?;
        if let Some(hit) = line.lines().next().and_then(|l| album_line(l, artist, title)) {
            return Ok(Some(hit));
        }
    }
    Ok(None)
}

pub fn find_song(artist: &str, title: &str) -> Result<Option<String>, String> {
    find_song_with(&crate::tools::bin("yt-dlp"), artist, title)
}

/// The video id of the artist's song by that title on YouTube Music.
// The songs search gives titles and no artist, so each title match is read once more for its channel:
// a cover by somebody else ranks beside the song. About three seconds a read; the first is usually right.
pub(crate) fn find_song_with(bin: &str, artist: &str, title: &str) -> Result<Option<String>, String> {
    let query = crate::lookup::encode(&format!("{artist} {title}"));
    let search = format!("https://{}/search?q={query}#songs", crate::worker::MUSIC_HOST);
    let found = flat(bin, &["--playlist-end", ALBUM_CANDIDATES, "--print", "%(id)s\t%(title)s", &search])?;
    for id in song_ids(&found, title) {
        let watch = format!("https://{}/watch?v={id}", crate::worker::MUSIC_HOST);
        let by = read(bin, &["--skip-download", "--no-warnings", "--print", "%(channel)s", &watch])?;
        if same_artist(by.trim(), artist) {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

// Results whose title is the song asked for, in the search's order.
fn song_ids(found: &str, want: &str) -> Vec<String> {
    found
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .filter(|(id, title)| !id.is_empty() && same_title(title, want, crate::discover::song_key))
        .map(|(id, _)| id.to_string())
        .collect()
}

// A whole credited name, not containment: "Candlemass" is not Can's channel. "Can - Topic" is.
fn same_artist(by: &str, artist: &str) -> bool {
    crate::lookup::credits(by.strip_suffix(" - Topic").unwrap_or(by), artist)
}

fn flat(bin: &str, args: &[&str]) -> Result<String, String> {
    // stderr is read only once the child exits, so a burst of warnings filling the pipe would stall it until
    // the timeout. Errors still print.
    let mut all = vec!["--flat-playlist", "--no-warnings"];
    all.extend_from_slice(args);
    read(bin, &all)
}

fn read(bin: &str, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new(bin);
    crate::tools::environ(&mut cmd);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let out = crate::lookup::run_bounded(&mut cmd, ALBUM_LOOKUP).ok_or("yt-dlp did not answer in time")?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr);
        return Err(said.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("yt-dlp failed").trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

// `OLAK5uy_…<TAB>Album - Title<TAB>12<TAB>Channel`. The URL keeps the Music host, so `settle` refuses it while
// locked. A channel that names nobody (`NA`) is not held against it: the title still has to match.
fn album_line(line: &str, artist: &str, want: &str) -> Option<AlbumHit> {
    let mut parts = line.split('\t');
    let (id, shown, count) = (parts.next()?, parts.next()?, parts.next()?);
    let by = parts.next().unwrap_or("NA").trim();
    if !id.starts_with("OLAK5uy_") {
        return None;
    }
    if by != "NA" && !by.is_empty() && !same_artist(by, artist) {
        return None;
    }
    let title = RELEASE_PREFIXES.iter().find_map(|p| shown.strip_prefix(p)).unwrap_or(shown);
    same_title(title, want, crate::discover::album_key).then(|| AlbumHit {
        url: format!("https://{}/playlist?list={id}", crate::worker::MUSIC_HOST),
        title: title.to_string(),
        tracks: count.trim().parse().unwrap_or(0),
        by: by.to_string(),
    })
}

// How YouTube Music titles a release's playlist, and so what yt-dlp names its folder.
pub(crate) const RELEASE_PREFIXES: [&str; 3] = ["Album - ", "EP - ", "Single - "];

pub fn album_folder(url: &str) -> Option<String> {
    album_folder_with(&crate::tools::bin("yt-dlp"), url)
}

/// `Artist - Title` for an album whose playlist yt-dlp calls `Album - Title`, read off its first entry.
pub(crate) fn album_folder_with(bin: &str, url: &str) -> Option<String> {
    let line = flat(bin, &["--playlist-end", "1", "--print", "%(playlist_title)s\t%(channel)s", url]).ok()?;
    album_folder_line(line.lines().next()?)
}

// The channel is the artist's `- Topic` one. `None` when it names nobody, which leaves yt-dlp's own name.
fn album_folder_line(line: &str) -> Option<String> {
    let (shown, by) = line.split_once('\t')?;
    let title = RELEASE_PREFIXES.iter().find_map(|p| shown.strip_prefix(p))?;
    let by = by.trim();
    let by = by.strip_suffix(" - Topic").unwrap_or(by);
    if by.is_empty() || by == "NA" {
        return None;
    }
    crate::import::folder_name(&format!("{by} - {title}"))
}

// YouTube Music can show a title in two scripts where Deezer has one ("樂-STAR ROCK-STAR" for "ROCK-STAR").
// Extra words count only when they are the other script, so "Can Delay" is still not "Can".
fn same_title(shown: &str, want: &str, key: fn(&str) -> String) -> bool {
    let target = key(want);
    if key(shown) == target {
        return true;
    }
    let latin = !non_latin(want);
    let words: Vec<&str> = shown.split(|c: char| c.is_whitespace() || c == '/').filter(|w| !w.is_empty()).collect();
    (1..words.len()).any(|cut| {
        let (head, tail) = (words[..cut].join(" "), words[cut..].join(" "));
        (key(&head) == target && translation(&tail, latin)) || (key(&tail) == target && translation(&head, latin))
    })
}

// "Live" and the like in either script, since `album_key` only knows the English words.
const OTHER_NATIVE: [&str; 8] = ["라이브", "ライブ", "現場", "现场", "인스트", "インスト", "어쿠스틱", "アコースティック"];

fn translation(extra: &str, want_latin: bool) -> bool {
    let lower = extra.to_lowercase();
    let english = lower.split(|c: char| !c.is_alphanumeric()).any(|w| crate::discover::OTHER.contains(&w));
    if english || OTHER_NATIVE.iter().any(|w| lower.contains(w)) {
        return false;
    }
    if want_latin { non_latin(extra) } else { extra.chars().any(char::is_alphabetic) && !non_latin(extra) }
}

// Past Latin Extended-B, less Latin Extended Additional, so "Björk" and Vietnamese stay Latin.
fn non_latin(text: &str) -> bool {
    text.chars().any(|c| c.is_alphabetic() && c > '\u{024F}' && !('\u{1E00}'..='\u{1EFF}').contains(&c))
}

/// Resolves ids, titles and destination paths from the playlist listing alone.
/// One request instead of one per video, which is a second rather than half a
/// minute; the paths match what the real download computes.
pub fn scan(cfg: &Config) -> Result<Listing> {
    scan_with(&crate::tools::bin("yt-dlp"), cfg)
}

/// Takes the binary so a test can hand it a stub and read back the arguments
/// this actually ran with. Visible to the crate for the one test that has to
/// span a scan and the tag pass either side of it, which no single module
/// can reach. The predicted filename is the whole point of the
/// scan, and a test of the helper that builds the template passes whatever
/// the call site chooses to do with it.
pub(crate) fn scan_with(bin: &str, cfg: &Config) -> Result<Listing> {
    let out = crate::tools::environ(&mut Command::new(bin))
        .args([
            "--skip-download",
            "--quiet",
            "--no-warnings",
            "--flat-playlist",
        ])
        // Same rewrite the download applies, or the scanned paths miss every
        // title that carries an "(Official Video)" suffix.
        .args(["--replace-in-metadata", "track,title", TITLE_CLEANUP, ""])
        .arg("--output")
        .arg(scan_template(cfg))
        .arg("--print")
        /* Duration is here for one caller: the pass that attaches a URL to a
           folder earworm did not download and has to work out which file on
           disk is which video. It breaks a tie between two tracks whose
           titles match and is never enough on its own, since every other song
           is three minutes. The playlist id is here for another: its prefix is
           what says whether this is an album. The filename stays last, because
           it is the one field that could hold a tab and `splitn` lets the last
           one keep it. The chapters are JSON, which holds neither tab nor
           newline, and are only read for a single video. */
        .arg("%(id)s\t%(playlist_index)s\t%(title)s\t%(duration)s\t%(playlist_id)s\t%(chapters)j\t%(filename)s")
        .args(&cfg.extra)
        .arg(&cfg.url)
        .output()
        .map_err(|e| anyhow::anyhow!(crate::deps::launch_error(bin, &e)))?;

    let mut tracks = Vec::new();
    let mut playlist_id: Option<String> = None;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut printed_chapters = "";
    for line in stdout.lines() {
        let parts: Vec<&str> = line.splitn(7, '\t').collect();
        if parts.len() != 7 {
            continue;
        }
        let index: usize = parts[1].parse().unwrap_or(tracks.len() + 1);
        // Every entry repeats it, so the first one that is not yt-dlp's "NA"
        // is the answer for the whole listing.
        if playlist_id.is_none() && parts[4] != "NA" && !parts[4].is_empty() {
            playlist_id = Some(parts[4].to_string());
        }
        printed_chapters = parts[5];
        let mut track = Track::new(
            index,
            parts[0].to_string(),
            parts[2].to_string(),
            PathBuf::from(parts[6]),
        );
        // yt-dlp prints "NA" for a video whose duration it does not know,
        // and 0 is what the rest of the tool already means by "no duration".
        track.duration = parts[3].parse().unwrap_or(0);
        // is_file, not exists: a directory sitting on the destination path
        // would otherwise count as a track that had already downloaded.
        if track.path.as_ref().is_some_and(|p| p.is_file()) {
            track.status = Status::Have;
        }
        tracks.push(track);
    }
    /* Renaming moves a track off the path this scan predicts, so the manifest
       is what says "already downloaded" once the filename no longer matches.
       It also survives a title changing on YouTube. */
    if let Some(folder) = tracks
        .first()
        .and_then(|t| t.path.as_deref())
        .and_then(Path::parent)
        .map(Path::to_path_buf)
    {
        let known = manifest::read(&folder);
        for track in &mut tracks {
            /* Nothing here needs to exclude the ids earworm invents for a
               folder it did not download: this is a lookup by video id, and
               `manifest::local_id` puts a `~` in front, which no video id
               carries. A `~` entry is therefore unreachable from here, and
               the reconciling pass is what places those files instead, by
               name and tag. The other two readers of ids do need a guard,
               because they walk the manifest rather than index into it. */
            if let Some(file) = known.get(&track.id) {
                track.path = Some(file.clone());
                track.status = Status::Have;
            }
        }
    }

    /* A non-zero exit only matters when nothing came back: one unavailable
       video in an otherwise readable playlist still fails the process. */
    if tracks.is_empty() {
        // A private playlist, a dead network and a typo'd URL are otherwise
        // indistinguishable to whoever has to read the message.
        let stderr = String::from_utf8_lossy(&out.stderr);
        let detail = stderr
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("no detail from yt-dlp");
        bail!(
            "could not read the playlist: {}  ·  check the link is public",
            detail.trim()
        );
    }
    // A playlist entry never carries them in a flat listing, but one video is the only case that is an album.
    let chapters = if tracks.len() == 1 && playlist_id.is_none() {
        usable_chapters(printed_chapters)
    } else {
        Vec::new()
    };
    Ok(Listing {
        tracks,
        complete: out.status.success(),
        playlist_id,
        chapters,
    })
}

/// Re-running over finished tracks makes yt-dlp remux them, and its metadata
/// step cannot copy the cover-art stream --embed-thumbnail added, which kills
/// the whole run. Naming those ids up front makes yt-dlp skip them instead.
///
/// Keyed on the file being there rather than on a status, because a retry runs
/// this again once the earlier tracks have moved on to `ok` or `manual`.
///
/// `Skipped` is the one status that also belongs here: it is how the run says
/// it was never asked for this track, and the archive is what makes yt-dlp
/// honour that without narrowing the listing the way `--playlist-items` would.
///
/// `refetch` names the track indices a conversion wants downloaded again
/// because their format cannot be converted without stacking a second lossy
/// generation. Their files are on disk, so without this they would be exactly
/// the tracks yt-dlp skipped. A parameter rather than a `Status`, because
/// `counts()` is hand-kept and a variant missing from it does not fail to
/// compile.
pub(crate) fn write_archive(
    tracks: &[Track],
    path: &Path,
    refetch: &HashSet<usize>,
) -> Result<usize> {
    let mut file = std::fs::File::create(path)?;
    let mut count = 0;
    for track in tracks {
        if refetch.contains(&track.index) {
            continue;
        }
        /* The archive is read by yt-dlp, which knows nothing about ids
           earworm invented for files it never downloaded. Harmless there
           either way, but a file written for another tool gets only what
           that tool understands. */
        if manifest::is_local(&track.id) {
            continue;
        }
        if track.status == Status::Skipped || track.path.as_deref().is_some_and(Path::is_file) {
            writeln!(file, "youtube {}", track.id)?;
            count += 1;
        }
    }
    Ok(count)
}

/// Owns the run's scratch directory: removing the root takes the archive and
/// the discarded per-track thumbnails with it.
pub struct Download {
    pub scratch: PathBuf,
    pub archive: PathBuf,
    pub thumbs: Option<PathBuf>,
}

impl Drop for Download {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.scratch);
    }
}

pub fn run(
    cfg: &Config,
    tracks: &mut [Track],
    tx: &Sender<Msg>,
    refetch: &HashSet<usize>,
) -> Result<()> {
    run_with(&crate::tools::bin("yt-dlp"), cfg, tracks, tx, refetch)
}

const NATIVE_M4A: &str = "bestaudio[ext=m4a]/bestaudio";

/// Takes the binary for the same reason `scan_with` does: a test that
/// asserted on a helper building these arguments would leave the call site
/// free to pass anything, which is how the scan's format came to be right in
/// the helper and hardcoded at the call.
fn run_with(
    bin: &str,
    cfg: &Config,
    tracks: &mut [Track],
    tx: &Sender<Msg>,
    refetch: &HashSet<usize>,
) -> Result<()> {
    /* A retry downloads a second time in the same process, and the guard
       removes this whole directory on the way out, so the runs cannot share
       a name. */
    static RUN: AtomicU32 = AtomicU32::new(0);
    let scratch = std::env::temp_dir().join(format!(
        "earworm-{}-{}",
        std::process::id(),
        RUN.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&scratch)?;
    let guard = Download {
        archive: scratch.join("archive"),
        thumbs: cfg.cover.then(|| scratch.join("thumbs")),
        scratch,
    };
    write_archive(&*tracks, &guard.archive, refetch)?;
    if let Some(dir) = &guard.thumbs {
        std::fs::create_dir_all(dir)?;
    }

    let mut cmd = Command::new(bin);
    crate::tools::environ(&mut cmd);
    // Named outright as well as on PATH, since converting the audio is the step that needs it.
    let ffmpeg = crate::tools::bin("ffmpeg");
    if Path::new(&ffmpeg).is_absolute() {
        cmd.arg("--ffmpeg-location").arg(&ffmpeg);
    }
    cmd.args([
        "--yes-playlist",
        "--extract-audio",
        "--embed-metadata",
        "--quiet",
        "--newline",
        "--progress",
        "--progress-delta",
        "0.5",
    ]);
    cmd.args(["--audio-format", &cfg.format]);
    // YouTube's own AAC stream is copied into an m4a, where the Opus that `bestaudio` picks is re-encoded.
    // Falls back to that Opus when a video has none. Before `cfg.extra`, so a `-f` of the user's still wins.
    if cfg.format == "m4a" {
        cmd.args(["-f", NATIVE_M4A]);
    }
    cmd.arg("--progress-template")
        .arg("download:@P\t%(info.playlist_index|1)s\t%(progress._percent_str)s");
    cmd.arg("--print")
        .arg("after_move:@D\t%(playlist_index|1)s\t%(filepath)s");

    // Also rewrites the filename, since title feeds the output template.
    cmd.args(["--replace-in-metadata", "track,title", TITLE_CLEANUP, ""]);

    /* Separator predicts field order: dashes run artist-first, pipes and
    bullets put the artist last. The classes are mutually exclusive, so only
    one rule can match a title. Overwrites YouTube's own tags. */
    if cfg.parse {
        cmd.args([
            "--parse-metadata",
            "title:^(?P<artist>.+?) [-–—] (?P<track>.+)$",
        ]);
        cmd.args([
            "--parse-metadata",
            "title:^(?!.* [-–—] )(?P<track>.+) [|•] (?P<artist>[^|•]+)$",
        ]);
    }

    /* --write-thumbnail has no playlist-only mode, so per-track images go to a
    temp dir and are dropped; only pl_thumbnail is kept. */
    if let Some(dir) = &guard.thumbs {
        /* Here rather than in the unconditional block above, or --no-cover
           embeds YouTube's thumbnail in every track while its own help
           promises nothing is embedded. It is the fallback that carries a
           track the lookup could not place, so it stays on by default. */
        cmd.arg("--embed-thumbnail");
        cmd.args(["--write-thumbnail", "--convert-thumbnails", "jpg"]);
        cmd.arg("--output")
            .arg(format!("thumbnail:{}/%(id)s.%(ext)s", dir.display()));
        cmd.arg("--output").arg(format!(
            "pl_thumbnail:{}/{}/cover.%(ext)s",
            cfg.dir.display(),
            folder_field(cfg)
        ));
    }

    cmd.arg("--download-archive").arg(&guard.archive);
    cmd.arg("--output").arg(output_template(cfg, "%(ext)s"));
    cmd.args(&cfg.extra);
    cmd.arg(&cfg.url);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| anyhow::anyhow!(crate::deps::launch_error(bin, &e)))?;
    CHILD.store(child.id(), Ordering::SeqCst);

    let errors = child.stderr.take().unwrap();
    let err_tx = tx.clone();
    let pump = std::thread::spawn(move || {
        for line in BufReader::new(errors).lines().map_while(Result::ok) {
            let _ = err_tx.send(Msg::Log(line));
        }
    });

    let stdout = child.stdout.take().unwrap();
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        let parts: Vec<&str> = line.splitn(3, '\t').collect();
        match parts.as_slice() {
            ["@P", index, percent] => {
                if let Ok(index) = index.parse() {
                    let percent = percent
                        .trim()
                        .trim_end_matches('%')
                        .parse::<f64>()
                        .unwrap_or(0.0);
                    let _ = tx.send(Msg::Progress {
                        index,
                        percent: percent as u16,
                    });
                }
            }
            ["@D", index, path] => {
                if let Ok(index) = index.parse::<usize>() {
                    let path = PathBuf::from(*path);
                    if let Some(track) = tracks.iter_mut().find(|t| t.index == index) {
                        track.path = Some(path.clone());
                        track.status = Status::Downloaded;
                    }
                    let _ = tx.send(Msg::Update {
                        index,
                        status: Status::Downloaded,
                        source: None,
                        note: None,
                        name: None,
                    });
                    let _ = tx.send(Msg::Path { index, path });
                }
            }
            _ => {
                if !line.trim().is_empty() {
                    let _ = tx.send(Msg::Log(line));
                }
            }
        }
    }

    let status = child.wait()?;
    CHILD.store(0, Ordering::SeqCst);
    let _ = pump.join();
    if !status.success() {
        bail!("yt-dlp exited with {status}  ·  l has its output");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /* Without this the folder is named from the playlist's title on every
       download, so a renamed folder is synced back under the old name and
       the whole playlist arrives beside the renamed copy. */
    #[test]
    fn a_named_folder_is_what_the_download_writes_into() {
        let mut cfg = crate::worker::tests::config(true);
        cfg.dir = PathBuf::from("/music");

        let upstream = output_template(&cfg, "opus");
        assert!(upstream.contains("/%(playlist,title)s/"), "{upstream}");

        cfg.folder = Some("Morning".into());
        let pinned = output_template(&cfg, "opus");
        assert!(pinned.starts_with("/music/Morning/"), "{pinned}");
        assert!(!pinned.contains("%(playlist,title)"), "{pinned}");
        // The rest of the name is still yt-dlp's to fill in.
        assert!(pinned.contains("%(playlist_index|01)02d - %(title)s.opus"), "{pinned}");

        /* A literal name goes into a template, where `%` opens a field: a
           playlist called "100% Hits" would otherwise take the folder
           somewhere nobody asked for. */
        cfg.folder = Some("100% Hits".into());
        assert!(output_template(&cfg, "opus").contains("/100%% Hits/"));
    }

    /* A predicted filename that misses the extension makes every track look
       absent, so the run downloads a folder it already has. Driven through a
       stub rather than against `scan_template`: asserting on the helper left
       the call site free to pass anything, which is exactly the regression
       this is here to catch. */
    #[test]
    fn the_scan_predicts_filenames_in_the_chosen_format() {
        let output_for = |format: &str| {
            let dir = std::env::temp_dir()
                .join(format!("earworm-scan-{format}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let bin = dir.join("yt-dlp");
            let log = dir.join("log");
            // One argument per line: a template carries spaces, so a
            // space-joined line could not be split back into arguments.
            std::fs::write(
                &bin,
                format!(
                    "#!/bin/sh\nfor a in \"$@\"; do echo \"$a\" >> \"{}\"; done\n\
                     printf 'id1\t1\tTitle\t213\tPL1\tNA\t{}
'\n",
                    log.display(),
                    dir.join("music").join("track").display()
                ),
            )
            .unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
            }

            let mut cfg = crate::worker::tests::config(true);
            cfg.dir = dir.join("music");
            cfg.format = format.into();
            scan_with(&bin.display().to_string(), &cfg).unwrap();

            let args: Vec<String> = std::fs::read_to_string(&log)
                .unwrap()
                .lines()
                .map(str::to_string)
                .collect();
            let at = args
                .iter()
                .position(|a| a == "--output")
                .expect("the scan named no output template");
            let template = args[at + 1].clone();
            let _ = std::fs::remove_dir_all(&dir);
            template
        };

        for (format, ext) in [("vorbis", ".ogg"), ("opus", ".opus"), ("mp3", ".mp3")] {
            let template = output_for(format);
            assert!(template.ends_with(ext), "{format} scanned for {template}");
        }
    }

    /* `--no-cover` promises "nothing fetched, nothing embedded in the
       tracks", and `--embed-thumbnail` sat in the unconditional block, so
       every track still carried YouTube's thumbnail. For an Art Track that is
       2048 square and bigger than the audio it is attached to. */
    #[test]
    fn no_cover_embeds_no_thumbnail() {
        let args_for = |cover: bool| {
            let dir = std::env::temp_dir()
                .join(format!("earworm-thumb-{cover}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let bin = dir.join("yt-dlp");
            let log = dir.join("log");
            std::fs::write(
                &bin,
                format!(
                    "#!/bin/sh\nfor a in \"$@\"; do echo \"$a\" >> \"{}\"; done\nexit 0\n",
                    log.display()
                ),
            )
            .unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            let mut cfg = crate::worker::tests::config(true);
            cfg.dir = dir.join("music");
            cfg.cover = cover;
            let mut tracks = vec![Track::new(1, "id".into(), "n".into(), dir.join("a.opus"))];
            let (tx, _rx) = std::sync::mpsc::channel();
            run_with(&bin.display().to_string(), &cfg, &mut tracks, &tx, &HashSet::new()).unwrap();
            let args = std::fs::read_to_string(&log).unwrap_or_default();
            let _ = std::fs::remove_dir_all(&dir);
            args
        };

        let on = args_for(true);
        assert!(!on.contains(NATIVE_M4A), "an opus download asked for the AAC stream: {on}");
        assert!(on.contains("--embed-thumbnail"), "the default lost its art: {on}");
        assert!(on.contains("--write-thumbnail"), "{on}");

        let off = args_for(false);
        assert!(
            !off.contains("--embed-thumbnail"),
            "--no-cover embedded a thumbnail anyway: {off}"
        );
        assert!(!off.contains("--write-thumbnail"), "{off}");
        // The rest of the download is untouched by the flag.
        assert!(off.contains("--extract-audio"), "{off}");
    }

    // Measured: `-f bestaudio` on YouTube is Opus and an m4a of it is re-encoded; itag 140 is AAC and copies.
    #[test]
    fn an_m4a_download_asks_for_youtubes_own_aac_and_falls_back_to_the_best() {
        let dir = std::env::temp_dir().join(format!("earworm-m4a-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (bin, log) = (dir.join("yt-dlp"), dir.join("log"));
        std::fs::write(&bin, format!("#!/bin/sh\nfor a in \"$@\"; do echo \"$a\" >> \"{}\"; done\nexit 0\n", log.display())).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut cfg = crate::worker::tests::config(true);
        cfg.dir = dir.join("music");
        cfg.format = "m4a".into();
        cfg.extra = vec!["-f".into(), "140".into()];
        let mut tracks = vec![Track::new(1, "id".into(), "n".into(), dir.join("a.m4a"))];
        let (tx, _rx) = std::sync::mpsc::channel();
        run_with(&bin.display().to_string(), &cfg, &mut tracks, &tx, &HashSet::new()).unwrap();
        let args: Vec<String> = std::fs::read_to_string(&log).unwrap().lines().map(String::from).collect();
        let ours = args.iter().position(|a| a == NATIVE_M4A).expect("no format selector for m4a");
        assert_eq!(args[ours - 1], "-f");
        let theirs = args.iter().rposition(|a| a == "140").unwrap();
        assert!(theirs > ours, "the user's own -f came first and lost: {args:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // yt-dlp runs ffmpeg itself to convert the audio, so it has to find the copy earworm found: under Finder
    // the PATH it inherits has no Homebrew. It gets the folders earworm searched, and ffmpeg by name.
    #[cfg(unix)]
    #[test]
    fn yt_dlp_is_told_where_ffmpeg_is() {
        let dir = std::env::temp_dir().join(format!("earworm-ffloc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (bin, log, path_seen) = (dir.join("yt-dlp"), dir.join("log"), dir.join("path"));
        std::fs::write(
            &bin,
            format!(
                "#!/bin/sh\necho \"$PATH\" > \"{}\"\nfor a in \"$@\"; do echo \"$a\" >> \"{}\"; done\nexit 0\n",
                path_seen.display(),
                log.display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut cfg = crate::worker::tests::config(true);
        cfg.dir = dir.join("music");
        let mut tracks = vec![Track::new(1, "id".into(), "n".into(), dir.join("a.opus"))];
        let (tx, _rx) = std::sync::mpsc::channel();
        run_with(&bin.display().to_string(), &cfg, &mut tracks, &tx, &HashSet::new()).unwrap();

        let seen: Vec<std::path::PathBuf> = std::env::split_paths(&std::fs::read_to_string(&path_seen).unwrap().trim().to_string()).collect();
        for dir in ["/opt/homebrew/bin", "/usr/local/bin"] {
            assert!(seen.contains(&std::path::PathBuf::from(dir)), "{dir} missing from yt-dlp's PATH: {seen:?}");
        }
        let args: Vec<String> = std::fs::read_to_string(&log).unwrap().lines().map(String::from).collect();
        let ffmpeg = crate::tools::bin("ffmpeg");
        if std::path::Path::new(&ffmpeg).is_absolute() {
            let at = args.iter().position(|a| a == "--ffmpeg-location").expect("ffmpeg's location went unsaid");
            assert_eq!(args[at + 1], ffmpeg);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /* A single video has no `playlist_index`, which yt-dlp prints as `NA`: the
       `@D` line then failed to parse and was dropped, so the track never
       reached `Downloaded`, and the folder and file were both named `NA`. The
       stub answers the way yt-dlp does: only a template with a default for
       the field gets a number back. */
    #[test]
    fn a_single_video_gets_an_index_and_a_folder_from_its_own_title() {
        let dir = std::env::temp_dir().join(format!("earworm-single-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (bin, log, file) = (dir.join("yt-dlp"), dir.join("log"), dir.join("Me at the zoo.opus"));
        std::fs::write(
            &bin,
            format!(
                "#!/bin/sh\nidx=NA\nfor a in \"$@\"; do echo \"$a\" >> \"{}\"; \
                 case \"$a\" in *'@D'*'playlist_index|1'*) idx=1;; esac; done\n\
                 printf '@D\\t%s\\t%s\\n' \"$idx\" \"{}\"\nexit 0\n",
                log.display(),
                file.display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut cfg = crate::worker::tests::config(true);
        cfg.dir = dir.join("music");
        let mut tracks = vec![Track::new(1, "vid".into(), "Me at the zoo".into(), dir.join("predicted.opus"))];
        let (tx, _rx) = std::sync::mpsc::channel();
        run_with(&bin.display().to_string(), &cfg, &mut tracks, &tx, &HashSet::new()).unwrap();

        assert_eq!(tracks[0].status, Status::Downloaded, "the @D line was dropped");
        assert_eq!(tracks[0].path.as_deref(), Some(file.as_path()));
        let args = std::fs::read_to_string(&log).unwrap();
        assert!(args.contains("/%(playlist,title)s/%(playlist_index|01)02d - %(title)s."), "{args}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /* The archive is what keeps yt-dlp off a track the run was not asked for,
       and it has to work without a file behind it: that is the whole
       difference from an already-downloaded one. Narrowing the listing with
       --playlist-items would silence departure detection instead. */
    #[test]
    fn the_archive_names_skipped_tracks_as_well_as_downloaded_ones() {
        let dir = std::env::temp_dir().join(format!("earworm-archive-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let here = dir.join("01 - A.opus");
        std::fs::write(&here, "audio").unwrap();

        let mut tracks = vec![
            Track::new(1, "have".into(), "01 - A.opus".into(), here),
            Track::new(2, "want".into(), "02 - B.opus".into(), dir.join("02 - B.opus")),
            Track::new(3, "skip".into(), "03 - C.opus".into(), dir.join("03 - C.opus")),
        ];
        tracks[2].status = Status::Skipped;

        let path = dir.join("archive");
        assert_eq!(write_archive(&tracks, &path, &HashSet::new()).unwrap(), 2);
        let body = std::fs::read_to_string(&path).unwrap();
        assert!(body.contains("youtube have"), "{body:?}");
        assert!(body.contains("youtube skip"), "{body:?}");
        assert!(!body.contains("youtube want"), "the run would not fetch it: {body:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /* The refetch set is the whole mechanism behind converting an mp3: its
       file is on disk, so without being left out of the archive it is exactly
       the track yt-dlp skips, and nothing is ever downloaded again. Read back
       off the file the download was handed, not off the helper that built it. */
    #[test]
    fn a_refetched_track_is_left_out_of_the_archive() {
        let dir = std::env::temp_dir().join(format!("earworm-refetch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (one, two) = (dir.join("01 - A.mp3"), dir.join("02 - B.opus"));
        std::fs::write(&one, "audio").unwrap();
        std::fs::write(&two, "audio").unwrap();

        let tracks = vec![
            Track::new(1, "stale".into(), "01 - A.mp3".into(), one),
            Track::new(2, "fine".into(), "02 - B.opus".into(), two),
        ];
        let path = dir.join("archive");
        let refetch = HashSet::from([1usize]);
        assert_eq!(write_archive(&tracks, &path, &refetch).unwrap(), 1);
        let body = std::fs::read_to_string(&path).unwrap();
        assert!(
            !body.contains("youtube stale"),
            "the track being converted would have been skipped: {body:?}"
        );
        assert!(body.contains("youtube fine"), "{body:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // The listing measured for this: a leading gap yt-dlp filled with a chapter of its own.
    const ALBUM_CHAPTERS: &str = r#"[{"start_time": 0, "end_time": 1, "title": "<Untitled Chapter 1>"}, {"start_time": 1, "title": "ABD", "end_time": 117}, {"start_time": 117, "title": "SUN KISS", "end_time": 296}, {"start_time": 296, "title": "Echo", "end_time": 435}]"#;

    #[test]
    fn a_gap_before_the_first_chapter_is_not_a_track() {
        let chapters = usable_chapters(ALBUM_CHAPTERS);
        let titles: Vec<&str> = chapters.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["ABD", "SUN KISS", "Echo"]);
        assert_eq!((chapters[0].start, chapters[0].end), (1.0, 117.0));
        // A long untitled stretch is audio somebody put there: kept, and named without the brackets.
        let long = r#"[{"start_time": 0, "end_time": 90, "title": "<Untitled Chapter 1>"}, {"start_time": 90, "end_time": 200, "title": "Song"}]"#;
        assert_eq!(usable_chapters(long)[0].title, "Untitled Chapter 1");
    }

    // Only yt-dlp's placeholder loses its brackets, and a chapter with no name gets one.
    #[test]
    fn a_real_title_keeps_its_brackets_and_an_empty_one_is_named() {
        let titles = r#"[{"start_time": 0, "end_time": 60, "title": "<3"}, {"start_time": 60, "end_time": 120, "title": ""}, {"start_time": 120, "end_time": 180, "title": "  "}]"#;
        let got: Vec<String> = usable_chapters(titles).into_iter().map(|c| c.title).collect();
        assert_eq!(got, ["<3", "Chapter 2", "Chapter 3"]);
    }

    // A table of contents is not an album, and neither is a video that has none.
    #[test]
    fn fewer_than_two_chapters_is_no_chapters() {
        assert!(usable_chapters("NA").is_empty());
        assert!(usable_chapters("null").is_empty());
        assert!(usable_chapters("[]").is_empty());
        assert!(usable_chapters("not json").is_empty());
        let one = r#"[{"start_time": 0, "end_time": 300, "title": "Everything"}]"#;
        assert!(usable_chapters(one).is_empty());
        // One real chapter beside a one-second gap is still one.
        let gap = r#"[{"start_time": 0, "end_time": 1, "title": "<Untitled Chapter 1>"}, {"start_time": 1, "end_time": 300, "title": "Song"}]"#;
        assert!(usable_chapters(gap).is_empty());
    }

    /* The chapters ride in the scan's own print, so reading them is a matter
       of the stub printing the field where yt-dlp does. Only one video is an
       album: a playlist entry never has them in a flat listing, and a listing
       that names a playlist is not a single video whatever its entries say. */
    #[test]
    fn the_scan_reads_chapters_for_a_single_video_only() {
        let dir = std::env::temp_dir().join(format!("earworm-scanchap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let scan = |lines: &str| {
            let bin = dir.join("yt-dlp");
            std::fs::write(
                &bin,
                format!("#!/bin/sh\nCH='{ALBUM_CHAPTERS}'\n{lines}\n"),
            )
            .unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            let mut cfg = crate::worker::tests::config(true);
            cfg.dir = dir.join("music");
            scan_with(&bin.display().to_string(), &cfg).unwrap()
        };

        let video = scan("printf 'vid\\tNA\\tAlbum\\t435\\tNA\\t%s\\t/x/Album/01 - Album.opus\\n' \"$CH\"");
        assert_eq!(video.tracks.len(), 1);
        assert_eq!(video.chapters.len(), 3);

        let entry = "printf 'vid\\t1\\tAlbum\\t435\\tPL1\\t%s\\t/x/Album/01 - Album.opus\\n' \"$CH\"";
        assert!(scan(entry).chapters.is_empty(), "a playlist entry was read as an album");

        let two = "printf 'a\\tNA\\tA\\t9\\tNA\\t%s\\t/x/A/01 - A.opus\\nb\\tNA\\tB\\t9\\tNA\\t%s\\t/x/B/01 - B.opus\\n' \"$CH\" \"$CH\"";
        assert!(scan(two).chapters.is_empty(), "two videos were read as one album");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_album_line_matches_the_release_and_keeps_the_music_host() {
        let hit = album_line("OLAK5uy_abc\tAlbum - Sundowning (Deluxe)\t12\tSleep Token", "Sleep Token", "Sundowning").unwrap();
        assert_eq!(hit.url, "https://music.youtube.com/playlist?list=OLAK5uy_abc");
        assert_eq!((hit.title.as_str(), hit.tracks, hit.by.as_str()), ("Sundowning (Deluxe)", 12, "Sleep Token"));
        assert_eq!(album_line("OLAK5uy_abc\tAlbum - Sundowning (Instrumental)\t12\tSleep Token", "Sleep Token", "Sundowning"), None);
        assert_eq!(album_line("PLnotanalbum\tSundowning\t12\tSleep Token", "Sleep Token", "Sundowning"), None);
    }

    // "Greatest Hits" is everybody's album; only the artist's own will do.
    #[test]
    fn an_album_by_another_artist_is_not_the_one_asked_for() {
        assert_eq!(album_line("OLAK5uy_q\tAlbum - Greatest Hits\t17\tQueen", "Foo Fighters", "Greatest Hits"), None);
        assert!(album_line("OLAK5uy_f\tAlbum - Greatest Hits\t16\tFoo Fighters", "Foo Fighters", "Greatest Hits").is_some());
        assert!(album_line("OLAK5uy_n\tAlbum - Greatest Hits\t16\tNA", "Foo Fighters", "Greatest Hits").is_some());
    }

    // The line yt-dlp 2026.08.19 printed for Can's Tago Mago.
    #[test]
    fn a_topic_channel_is_its_artist() {
        let line = "OLAK5uy_m\tAlbum - Tago Mago (40th Anniversary Edition)\t10\tCan - Topic";
        assert_eq!(album_line(line, "Can", "Tago Mago").map(|h| h.by), Some("Can - Topic".to_string()));
        assert_eq!(album_line("OLAK5uy_c\tAlbum - Tago Mago\t7\tCandlemass - Topic", "Can", "Tago Mago"), None);
        assert!(same_artist("Can - Topic", "Can"));
    }

    // The line yt-dlp printed for CAN's album URL on both hosts.
    #[test]
    fn an_album_folder_is_its_artist_and_title() {
        assert_eq!(album_folder_line("Album - Tago Mago (40th Anniversary Edition)\tCAN - Topic").as_deref(), Some("CAN - Tago Mago (40th Anniversary Edition)"));
        assert_eq!(album_folder_line("EP - A/B\tSleep Token").as_deref(), Some("Sleep Token - A-B"));
        assert_eq!(album_folder_line("Album - Tago Mago\tNA"), None, "no artist keeps yt-dlp's name");
        assert_eq!(album_folder_line("Night drive\tSomebody"), None, "a playlist is not an album");
    }

    // The line yt-dlp printed for Stray Kids' ROCK-STAR, which Deezer titles in Latin only.
    #[test]
    fn a_title_shown_in_two_scripts_is_the_record_and_extra_latin_words_are_not() {
        let line = "OLAK5uy_n\tAlbum - 樂-STAR ROCK-STAR\t8\tStray Kids";
        assert_eq!(album_line(line, "Stray Kids", "ROCK-STAR").map(|h| h.title), Some("樂-STAR ROCK-STAR".to_string()));
        let album = |shown, want| same_title(shown, want, crate::discover::album_key);
        assert!(album("ROCK-STAR (樂-STAR)", "ROCK-STAR"));
        assert!(album("ROCK-STAR/樂-STAR", "ROCK-STAR"));
        assert!(album("樂-STAR ROCK-STAR", "樂-STAR"), "Deezer's native title with YouTube's Latin one beside it");
        assert!(!album("樂-STAR ROCK-STAR", "5-STAR"));
        assert!(!album("Can Delay", "Can"));
        assert!(!album("Björk Live", "Björk"));
        assert!(!album("Chúng Ta Của Hiện Tại", "Chúng Ta"), "Vietnamese is Latin");
        assert!(!album("ROCK-STAR (라이브)", "ROCK-STAR"), "a live record in Korean is not the studio album");
        assert!(!album("樂-STAR Live", "樂-STAR"));
    }

    // The title yt-dlp printed for Stray Kids' LALALALA, which Deezer titles in Latin only.
    #[test]
    fn a_song_titled_in_two_scripts_is_the_song() {
        assert_eq!(song_ids("HNcmCKTWd6w\t락 (樂) LALALALA\nVG4lpTHuytc\tMANIAC\n", "LALALALA"), ["HNcmCKTWd6w"]);
    }

    // The search lists browse ids, each resolved in turn until one is the record asked for.
    #[test]
    fn the_album_search_resolves_candidates_until_one_is_the_record() {
        let dir = std::env::temp_dir().join(format!("earworm-findalbum-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("yt-dlp");
        std::fs::write(
            &bin,
            "#!/bin/sh\nfor a in \"$@\"; do last=\"$a\"; done\ncase \"$last\" in\n\
             *search*) printf 'MPREb_one\\nMPREb_two\\n' ;;\n\
             *MPREb_one) printf 'OLAK5uy_one\\tAlbum - Sundowning (Instrumental)\\t12\\tSleep Token\\n' ;;\n\
             *MPREb_two) printf 'OLAK5uy_two\\tAlbum - Sundowning\\t12\\tSleep Token\\n' ;;\n\
             *MPREb_bad) echo 'ERROR: [youtube:tab] blocked' >&2; exit 1 ;;\n\
             esac\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let bin = bin.display().to_string();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let hit = find_album_with(&bin, "Sleep Token", "Sundowning", &cancel).unwrap();
        assert_eq!(hit.map(|h| h.url), Some("https://music.youtube.com/playlist?list=OLAK5uy_two".to_string()));
        // A failure is not a search that found nothing, and yt-dlp's last line says why.
        std::fs::write(&bin, "#!/bin/sh\necho 'ERROR: [youtube:tab] blocked' >&2\nexit 1\n").unwrap();
        assert_eq!(find_album_with(&bin, "Sleep Token", "Sundowning", &cancel), Err("ERROR: [youtube:tab] blocked".into()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // The search ranks live cuts beside the song, and a remaster suffix is still the song.
    #[test]
    fn song_results_are_the_ones_with_the_same_title() {
        let found = "aaa\tYellow (Live)\nbbb\tYellow\nccc\tYellow (Remastered)\n";
        assert_eq!(song_ids(found, "Yellow"), ["bbb", "ccc"]);
        assert!(song_ids(found, "Clocks").is_empty());
    }

    // A cover of the same title ranks above the song; reading the channel is what passes it over.
    #[test]
    fn a_song_by_somebody_else_is_passed_over() {
        let dir = std::env::temp_dir().join(format!("earworm-findsong-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("yt-dlp");
        std::fs::write(
            &bin,
            "#!/bin/sh\nfor a in \"$@\"; do last=\"$a\"; done\ncase \"$last\" in\n\
             *search*) printf 'cover\\tSpoon\\nreal\\tSpoon\\n' ;;\n\
             *v=cover) echo 'Karaoke Kings' ;;\n\
             *v=real) echo 'Can' ;;\n\
             esac\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert_eq!(find_song_with(&bin.display().to_string(), "Can", "Spoon"), Ok(Some("real".into())));
        assert_eq!(find_song_with(&bin.display().to_string(), "Neu!", "Spoon"), Ok(None));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
