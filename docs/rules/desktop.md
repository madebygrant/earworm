# The desktop app

- **The page keeps no rule of its own.** What a list shows, what a marking
  key takes, each status's word and whether it wants a look all come from
  core: the list rules as `view` commands, the status table in `start`'s
  reply. A copy in TypeScript would hold until the next change to the Rust
  one and then quietly disagree, which is the failure wave 5 moved the rules
  into core to prevent. The reducer asks for anything it needs from core as
  an effect (`GateMarks`) rather than working it out
  (`asks_core_for_the_pick_gate's_marks_rather_than_choosing_them` in
  `reducer.test.ts`).
- **The worker starts when the page asks, not when the window opens.** `start`
  is called after the page has subscribed to `earworm://msg`; a worker
  started in `setup` sends the library before anything listens and the wall
  stays empty. `boot` runs once, since a second listener applies every
  message twice ("listens once however often it is mounted" in
  `store.test.ts`).
- **A reload replays the history; it never cancels a question.** The worker
  sent the library once, so a reloaded page that started blank would show
  no folders until something sent it again, and cancelling its open
  questions answered the first URL prompt with Esc, which quits the worker.
  The shell keeps every message, numbered, and `start` hands back all of
  them but the questions the page already answered
  (`a_replay_leaves_out_the_questions_already_answered`). Live messages that
  arrive while `start` is answering wait, and those the history held are
  dropped by number ("applies the history, then the held messages it did
  not hold" in `store.test.ts`). The cost is
  memory: a long session's yt-dlp log is kept twice.
- **A search clears `stop` when it is sent, as the terminal's does.** Nothing
  else clears it, so one Esc on a search would end every later one at once
  (`a_search_clears_the_stop_and_nothing_else_does`).
- **The reducer is tested against what the worker sends.** `msgs.json` is
  written from `protocol::test_support::every_msg`, the samples the JSON
  round trip uses, and `the_recorded_messages_are_every_message_the_worker_sends`
  fails when it is stale (`EARWORM_RECORD=1 cargo test -p earworm-gui`
  rewrites it). The reducer test then requires a handler for every recorded
  variant and no handler for one that does not exist, so a new `Msg` fails
  on both sides until the page handles it.
- **The palette is core's, sent as CSS variables.** `look.css`'s `:root`
  holds graphite, or light on a light system, so the window does not open in
  the wrong ground; `paint` overwrites it with the palette `Config::build`
  resolved, so `theme`, `[themes.*]` and `[colors]` apply as they do in the
  terminal. The variables painted are exactly the ones `:root` defines, its
  values are core's, and any other variable is a measure `body` sets
  (`--sheet`) or an alias `.look` defines, read only under `.look`, where it
  resolves
  (`the_palette_paints_exactly_the_colours_the_stylesheets_use`). Whether
  a theme is light is read off its ground, not its name.
- **`look.css` is the page's only stylesheet.** The mockups' `tokens.css`
  and `base.css` styled the same class names (`.sheet`, `.tile`, `.log`,
  `.bar`) for the old screens, so every new rule had to be shielded with
  `all: revert`, and a rule meant for one log leaked onto the other once the
  shield moved. `main.ts` imports `look.css` and the `@fontsource` faces, and
  no file under `src/` brings in styles of its own: no other `.css` import,
  `<style>` block or `@import`. The mockups are gone from the tree; they
  are in git at 792c6b8
  (`the_page_imports_look_css_and_the_fonts_and_no_other_stylesheet`).
- **The desktop's derived colours are worked out in Rust, beside the
  palette, and measured there.** `card2` (the well inside a card: the active
  pill, a stat tile, a key badge), `glass` (the bar), `accent2`, `glow` and
  `scrim` are mixed by `vars` in `main.rs`, `card2` through
  `Palette::card2`, rather than with CSS `color-mix()`, which WebKit lacks
  before 16.2: the bundle runs from macOS 11, and a Mac on 11 or 12 that
  never took a Safari update has an older one. `theme.rs`'s
  `desktop_grounds` measures every readable slot on the card wells and on
  the bar composited over each end of the gradient
  (`every_palette_is_legible_on_its_own_ground`,
  `muted_is_measured_on_the_desktops_card_wells`). `card2` sinks `surface`
  halfway to `far` rather than lifting it toward `text`, which put warm's
  `muted` at 3.7:1. Text on `scrim` (a tile's status pill and caption) is
  not measured: on a sleeve it is over a picture, and on an empty tile
  nothing checks it. A `[themes.*]` theme is measured on the terminal's
  grounds only: nothing calls `desktop_unreadable` outside its test.
- **Never a key badge on an icon.** Icons are for the mouse: a pill, a
  toolbar button or a sheet button shows an icon or a word, and does what a
  key does, by pressing it or by setting the state the key walks to (the
  kind, sort and tiles/list buttons). Key badges appear only in the bar, the
  `h` sheet, a dialog's foot hints and a tip's, each as a badge and a word. A badge on an icon
  reads as a second, different action, and the icon and the badge then
  disagree about what the button is. Nothing tests it.
- **The first screen's AcoustID key restarts the app.** The worker reads the
  config once, before it asks for the link, and is blocked on that question
  while the first screen shows, so a command carrying the key would wait
  until after the very run it is for. The shell saves it through
  `config::save_acoustid_key` and restarts; with nothing synced the first
  screen comes back, now saying the key is set. The key is letters, digits,
  `-` and `_`, the only characters that cannot close the quoted string
  `save_key` writes (`an_acoustid_key_is_saved_above_the_tables_and_nothing_else_is`).
  The restart was checked in a debug bundle.
- **One-time tips are the page's, kept in the window's storage.** A lost
  `localStorage` shows a tip again and costs nothing, so it is not worth a
  file the worker would own; `tips.ts` reads unreadable storage as nothing
  seen (`remembers a tip once it is seen, and only that tip` in
  `tips.test.ts`). The first-run tip shows only for a download this session
  that finished without an error and left tracks to fix, and pressing `v`,
  which is what it asks for, counts as reading it.
- **The last download is a sidebar item, not a screen.** A run starts by
  syncing a link and is never gone to. The reducer keeps the last download
  in `run`: it starts at the pick gate or the first track in hand, which
  opening a folder never has, and `Done` closes it with its look and failed
  counts, since its tracks are gone once another folder is opened. The item
  under Downloads opens that folder again, as Enter on it in the library
  does. While the run is still the open folder, under the queue or settings,
  it only switches the view back, since its rows are already held; a
  finished one is opened from disk and waits until nothing is working
  (`remembers the last download, and opening a folder from disk neither
  starts nor ends it`, `starts the run at the pick gate, before any track is
  in hand`).
- **Details are a drawer, opened on purpose, and show what the keys act on.**
  A right-click, ⌘I or the header's ⓘ opens `Detail` over the right edge;
  the screen never gives up a column to it. It shows the item under the
  cursor, except in the playlist picker, where Enter acts on the whole list,
  so it shows the list's order after Enter. Its buttons do what that
  screen's keys do, so a drawer showing anything else would put a button on
  one thing that acts on another. A right-click replays the row's click,
  which moves the cursor, except at the pick gate, where a click ticks a
  track, so there it sets the cursor itself: details must never change what
  downloads. `ui.details` is dropped
  wherever nothing would draw it, and Esc closes the drawer only when no box
  has the focus, or Esc on Settings went to a drawer nobody could see.
  Nothing tests it; checked in the preview.
- **`^t` and Next theme in settings save through `config::keep_theme`, and say so
  through `Kept::said`.** The same calls the terminal's `^t` makes, so a secret theme is never written and
  `--no-config` keeps the file out; why this write skips the worker is in
  `themes-and-colour.md`.
  (`a_kept_theme_is_written_unless_it_is_secret_or_the_file_is_out`).
- **A config that does not build still opens the window.** Launched from the
  Finder there is no terminal to print to, so the error is the window's
  content, painted in the first built-in. Nothing tests it.
- **The fonts are bundled.** Manrope (the page) and JetBrains Mono (key
  badges, tag sources, install lines and the log) come from `@fontsource` into the build, and
  `bundle.resources` puts both OFL licences in the app; a desktop app that
  fetched its type would draw in a fallback offline. Nothing tests it; the
  bundle was checked to carry both fonts and both licences.
- **A status's colour is core's `theme::status_slot`.** The terminal's
  `status_color` reads the same table, and the page gets the slot name with
  each status's word at start, which is also the CSS variable to paint it in.
  Colour is confidence, so a copy that drifted would put an unconfirmed tag
  in a confirmed colour. The slot is a name so CSS can read it, which means a
  misspelt one compiles (`every_status_is_painted_in_a_slot_the_palette_has`).
- **Text is typed into real inputs.** The prompts, the URL field and the
  filter box are `<input>`s, so the caret, selection and paste are the
  platform's; the terminal's caret code exists because a terminal has none.
  The keys the terminal adds on top (`^u` clears the focused box, `^s` swaps
  artist and title by label, a digit answers a choice only when that option
  is there) are the dialog's own (`answers a choice by digit only when that
  option is there`).
- **The first URL prompt is the first screen, not a dialog.** With nothing in
  the library the worker's first question is the link, so the field is the
  screen and `--check`'s tools are under it. A refused link comes back as the
  next question with the reason as its header. The page tells a refusal from
  the opening ask by having sent a link already, not by the value, since an
  empty link comes back empty. The format question asked straight after is a
  dialog (`makes the link question the whole screen only while there is
  nothing in the library`).
- **One filter, two screens, cleared by a new run.** The header's search
  narrows the library's folders and the box over a folder's tracks narrows
  tracks, through the one
  `ui.filter`, as the terminal's box does. `Restart` clears it, for the
  reason `threads-and-messages.md` gives (`clears the page's own narrowing
  when a new run starts`).
- **The header's search is the library's `/` and the search screen's query,
  and nothing else's.** It is a live input only on those two screens; on any
  other it is a button that goes to the library first, so the track list's
  filter never shows in the header as if it were a library search. Under the
  folders it lists core's `search` hits for the same query, and a track
  opened from there leaves `fromFound` empty, so Esc comes back to the
  library rather than to a search screen nobody visited. The box gives the
  keys back on blur, or `ui.typing` stayed set and every key went to it.
  Nothing tests it; checked in the preview.
- **The sidebar jumps; the header's back link steps.** The sidebar's items
  go to the top of a section (Home, a kind, Artists, Downloads, Settings)
  through `viaLibrary`, which goes through `goLibrary` rather than replaying
  Esc. `reachable()` refuses while a run is going, at the pick gate, during
  a search, and on a track list that is narrowed, under review or holding
  marks: Esc clears those first, with a word, and a click would drop them
  silently. It judges the screen under Settings and under the queue, or a
  click from Downloads during a run tore the window off the download. Artists
  presses `b`, so it waits behind `busy` as the key does. The header's
  "‹ back" link is `back.ts`, the one answer for Esc's step and the crumb's
  first word, so the two cannot disagree; settings and the queue name the
  screen they return to. Nothing tests it; checked in the preview with the
  mouse alone and with the keys alone.
- **The keys live in the ⌘K palette, never in a strip.** ⌘K, `h` or `?`
  opens `Help.svelte`, which lists this screen's keys from `bar.ts`'s `hints`
  and then `keysheet.ts`, filtered as you type; Enter runs a row by feeding
  its key back through `handleKey`, so a row does exactly what the key does.
  The movement rows (`MOVE`) are listed but never run. ⌘K and ⌘I stay shut
  while a question, the quit or empty-queue question, the discard question,
  a toast, the console or the review is up, because a row run from there
  answered the question underneath. The dock replaced the strip's counts;
  it shows the log button, hot once the log holds an ERROR, since the `l`
  hint that said so went with the strip. Its play button is off during a
  run or a question: the worker reads no commands then, and the toggle
  landed later as a surprise.
- **The settings screen draws the rows core marks `desktop`, in core's
  groups, and the keys walk them in that order.** `settingRows` is the one
  list, so Enter never changes a row the screen hides or one other than the
  one drawn under the cursor. The format and the player are picked by name,
  through `Cmd::FormatTo` and `Cmd::Player`, since walking a list of six to
  reach one is what the radio group replaces; a name not in `FORMATS` is
  refused and nothing is written
  (`a_named_format_is_written_without_the_menu_and_an_unknown_one_is_refused`,
  `switches the player with Enter` in `screens.test.ts`).
- **Everyone/Starred is core's.** `artist_rows` takes `starred`, so the
  filter is the same predicate as the query and the page decides nothing
  (`starred_only_keeps_the_starred_artists_that_match_the_query`).
- **An artist's page draws its held releases first, in the order the keys
  walk.** `release_split` answers both lists, and `releaseRows` is the two
  joined, so the cursor never jumps between sections the page draws apart
  (`an_artist_page_lists_what_is_held_first_whatever_its_kind`). The page
  finds the library's row with `artist_at`, as `*` and `o` do, so a page
  opened as "Bjork" still shows the star and counts of "Björk". A new-release
  card opens the page by name, since a starred artist need not have a track
  here. Nothing tests the page.
- **Photos are asked for the cards on screen, once each, without `busy`.**
  `askPictures` sends `Cmd::Pictures` straight to the worker: through `send`,
  every scroll marked the page busy and gated its keys for a picture. Core
  answers a name it already knows at once and never asks Deezer twice for
  one in flight. Nothing on the page tests it.
- **An album is a tracklist and nothing switches it.** `Run.svelte` draws an
  album as a masthead and a numbered list, so `w` there is ignored rather
  than flipping the shared `ui.mode` the library reads. Its Show in Finder
  and Export send what the library's `O` and `E` send for that folder, so no
  letter gains a second meaning on the track list. Nothing tests it.
- **The arrow keys measure the grid the cursor is in.** `columns` reads a
  `Wall`'s grid or, failing that, the parent of the `.cur` item, because the
  artists' cards and an artist's sleeves are grids of their own and
  ArrowDown moved one card sideways there. Nothing tests it; checked in the
  preview.
- **No `:has()` in `look.css`.** WebKit before 15.4 lacks it, and the bundle
  runs from macOS 11, as the `color-mix()` rule above explains. Nothing
  tests it.
- **The platform keeps its shortcuts and a focused control keeps its keys.**
  ⌘c is copy, not `c`, which opened the cover question; a bare Shift or Ctrl
  is no keypress, where it dismissed the quit question before the Y of
  Shift+Y; and a clicked
  button never keeps the focus, or the next space pressed it again. Checked
  through `EARWORM_DRIVE`, since the reducer tests have no DOM.
- **An effect reads only what it depends on.** `app.model` changes on every
  message, so an effect reading through it re-ran per log line: the spinner's
  interval never fired, the list snapped back to the cursor while somebody
  scrolled it, and the whole track list crossed IPC for every line of yt-dlp
  output. Take the field into its own `$derived` first. The reverse bites too:
  a dependency read inside `untrack` is never followed, so the library asked
  for no covers in a built app, where nothing else re-ran the effect once the
  folders scrolled into view. Read what the effect depends on before
  `untrack`, and untrack only the call. The covers are pinned by `asks for a
  folder's cover when it scrolls into view after the library has drawn` in
  `Library.test.ts`, which mounts the screen in jsdom with the observers
  driven by hand; the rest was checked in the running app.
- **A thumbnail is asked for once, and again after an `Idle` that left it
  unanswered.** The screens ask whenever a reply lands, so without
  `thumbsAsked` the files still on their way went out again; a batch the
  worker cut short at `stop` ends at `Idle`, which releases what it never
  answered (`asks again for a thumbnail a cut-short batch never answered,
  once the worker is idle`).
- **Debug builds print a `probe` line per change.** The page reports the
  wall, the theme and the computed accent to stderr, which is how a check
  reads the window where screen capture is not allowed. Release builds
  compile the command to nothing. Nothing tests it.
- **Debug builds record a session, and the browser replays it.** With
  `EARWORM_SESSION=<file>` the debug app writes every message, the boot data
  and the tools on the way out (before the stops, which would end the
  version probes). `pnpm dev` opened in a browser, with
  `?file=<session>&upto=<n>`, mocks IPC and replays the first `n` messages;
  `quit`, `logs`, `mode` and `tokens` set the page's own state, `tokens`
  keeping look.css's own colours for comparing with
  `docs/mockups/ideas/6-wall-and-room-icons.html` at 792c6b8. A question in the history is open only when it is
  the last message applied, since the page's answers are not in it. Covers
  load through Vite's `/@fs`, so the thumbnail cache is in `server.fs.allow`;
  a session recorded with another `XDG_CACHE_HOME` needs the preview started
  with the same one. Never in a build. Nothing tests it.
- **A check presses keys through `EARWORM_DRIVE`, never the system's
  keyboard.** Debug builds with it set run each line appended to that file
  as JavaScript in this window's page. Synthetic keystrokes go to whichever
  app has the focus, which on a machine somebody is using is not this one:
  the first exit check typed into a browser that way. Release builds compile
  it to nothing, like `probe`. Nothing tests it.
- **New releases, the picker's marks and achievements are core's too.** The
  page asks `mark_new` and `unread` as reducer effects, as it asks for the
  pick gate's marks; it keeps the picker's marks as the ordered list and
  core's `Marks` answers which rows are marked and what Enter changes, since
  matching marks on composed names is a rule; and `earned` says what is new,
  with the page deciding only when the screen is calm enough for the toast
  (`asks core which releases are new rather than marking them itself`).
- **Locked, the artist page lists and never offers a download.** `app.music`
  comes from `start` and every cheat answer; off, Enter on a release or the
  top tracks does nothing and says nothing, and no hint names a fetch, for
  the reason `discovery.md` gives (`locked, offers no download and Enter on
  a release or the top tracks sends nothing`).
- **A screen's refresh runs untracked.** `pickRefresh` reads `screens.pick`
  before it awaits and writes it after, so called from an effect that
  tracked it, the effect was its own trigger and the window spun at full
  CPU. An effect names what it depends on and calls the refresh inside
  `untrack`.
  Nothing tests it; checked in the running app.
- **A question can carry pictures and a path kind.** `Prompt::Choice.pictures`
  gives the cover menu's candidates as URLs, drawn as a grid, and
  `Prompt::Input.browse` marks a path question so the dialog offers the
  system's file dialog beside the box. The terminal ignores both
  (`every_row_maps_back_to_its_own_source`). The CSP allows `https:` images,
  since the cover hosts redirect between each other.
- **`busy` goes up before the send, not after it returns.** A quick command's
  `Idle` reached the page before the send call came back, so setting `busy`
  afterwards left it on for good and every screen gated on it went dead
  (`is not left busy when the worker finishes before the send returns`).
- **Effects that change shared state run one at a time, on the state as it
  is.** `Unread` and `MarkNew` each computed from a snapshot and wrote back
  whole, so a page read while the startup check answered wiped every other
  artist's new releases (`keeps new releases for other artists when a page is
  read while the check answers`).
- **An achievement toast dismissed by a key is recorded.** Whoever pressed the
  key saw it, as in the terminal; putting it back to wait made it reappear at
  once and swallow the next key, over and over while somebody typed.
  Nothing tests it; checked through `EARWORM_DRIVE`.
- **A found code is a centred card; the achievement it earns waits for it.**
  The card answers the Enter just typed, so it takes the next key, as the
  terminal's cheat popup does, and only the `cheat` call that turned a feature
  on returns `found`: a repeat or a miss is a flash. `calm` counts the card,
  or the "found a secret" toast would land on top of it (`shows the card and
  holds the achievement toast until it closes` in `screens.test.ts`). A theme
  is switched to before the card shows, so the card is drawn in it and its
  note says so rather than the terminal's "^t walks to it". The card's art
  rests in its final state and animates from hidden, so reduced motion still
  shows the words. Nothing tests the drawing.
- **A key that opens or closes a box is spent there.** A box takes the focus
  while the key is still being handled, so `t` typed its own t into the
  search until it prevented the default, as `/` already did
  (`t opens the search without letting the letter through` in
  `keys.test.ts`). The Enter or Esc that closes the console stops at it: by
  the time it reaches the window the console is shut, and Settings, the
  picker and the help sheet took it as their own (`Console.test.ts`).
- **The icons are generated from `crates/gui/app-icon.svg`.** `pnpm tauri
  icon app-icon.svg` in `crates/gui` writes them; only the six
  `tauri.conf.json` lists are kept, and the Android, iOS and Windows store
  sizes it also writes are not. Edit the SVG and regenerate rather than
  editing a PNG, or the sizes drift apart. Nothing tests it.
- **The bundle is ad-hoc signed, never unsigned.** Apple Silicon will not
  run a binary with no signature, and bundling rewrites the app after the
  linker signed it, so `bundle.macOS.signingIdentity` is `"-"` and the
  bundler signs the finished `.app`. There is no Developer ID, so Gatekeeper
  still blocks a downloaded copy once; `docs/install.md` says how to get past
  it. The release workflow checks `codesign -dv` says `Signature=adhoc`
  before it uploads anything, so an unsigned `.dmg` never reaches the draft.
- **The update notice points at the release page, and is asked for off the
  main thread.** An unsigned app cannot verify an update, so there is no
  updater, and the terminal's `cargo install` hint is wrong for a `.dmg`.
  `latest` runs `update::available` on a blocking thread, since a stale cache
  asks GitHub and a sync command would hold the window. The shell answers
  once a session, since a reload boots the page again
  (`the_update_news_is_given_once_a_session_and_never_when_the_check_is_off`),
  and the page waits for room in the flash queue rather than being dropped
  from a full one at a busy start (`waits for room to say a newer release is
  out rather than dropping it`).
- **The queue is the shell's, and its messages go through `publish`.** The
  page adds, removes and clears through `enqueue`, `unqueue` and
  `clear_queue`, which act on `Config.queue` and send the `Msg::Queue` that
  comes back through `publish`, the one function that numbers a message into
  the history and emits it. The worker's messages take the same path. The
  shell holds no sender of the worker's channel for this: one would keep the
  stream open after the worker died, and `GONE` would never go. Since the
  queue's messages are in the history, a reload replays them, and the
  reducer keeps the highest `rev` whatever order they arrive in (`keeps the
  newest queue whatever order its messages arrive in`). Checked in the
  running app through `EARWORM_DRIVE`: two links queued over the finish
  menu were both there after `location.reload()`.
- **A paste is links to queue, unless a box takes it.** The window's paste
  queues them, over a menu too; a box and the console keep their own
  (`a paste outside a box is queued, and a box or the console keeps its
  own`). The URL field, on the first screen and in the dialog, is the one
  box that does both. When the question carries `links`, `paste_links`
  answers it by its id with the first link and queues the rest behind it,
  in one call: the page answering after a second round trip sent the link to
  whichever question was open by then, and the link `add_behind` had taken
  out was lost. A paste of fewer than two goes in at the caret on one line,
  read after the wait so nothing typed meanwhile is lost (`several links
  pasted at the URL field go to the shell with the question's id, which
  answers it`, `one link pasted at the URL field goes in at the caret, on
  one line`). The "paste several to queue them" hint is the page's, drawn
  when `links` is set, not the worker's note. `Added::said` is the flash in
  both front ends. Checked in the running app: three links pasted on the
  library, and three pasted into the `n` dialog, each synced three folders
  with one finish menu.
- **The queue screen's link fields keep their keys, and the shell says what
  each one did.** `queueKey` runs before the general guard on a focused
  input, so without its own guard an `x` typed into a field took a link off
  the queue, and a `,` anywhere opened the settings (`a link field keeps its
  letters, and n on the queue focuses the last field`). The fields go to
  `enqueue_fields` in one call; `queue::field_problems` gives each field's
  reason from the same `links` a paste goes through, so the page keeps only
  the refused fields, with the reason, and decides nothing about what a link
  is (`each_field_says_why_it_would_queue_nothing`, `the link fields go to
  the shell together, and only those it refused stay, with why`). Checked in
  the running app: two links and a word typed into three fields synced both
  links with one finish menu, and the word's field stayed with its reason.
- **The empty-queue question is App's, not the queue screen's.** A queued
  link starting moves the page to the track list, which took the question
  away with the screen while its keys stayed live, and the next Enter
  emptied the queue (`the empty-queue question keeps its keys on whatever
  screen is up`). The queue's keys stand aside for a pick gate, and its
  cursor is clamped to the rows there are, since the worker takes links
  while the screen is up (`the queue's keys stand aside for a pick gate`,
  `x takes the last row after the queue shrank under the cursor`).
- **Graphite is the desktop's default, never the terminal's.** `desktop_theme`
  in the shell picks graphite only when the theme came from no file, flag or
  cheat, so a theme the person chose still wins and the terminal keeps warm.
  The settings' swatches set a theme by name through `theme_to`, which saves
  as `^t` does; `theme_swatches` sends each theme's ground, text and accent,
  so the page draws them without a palette of its own.
- **Home is the library with nothing narrowed.** Its Needs attention cards
  are core's `attention`, tied to each folder's path from the library that
  was asked about, and only the newest answer is kept: rows by position,
  read against a library that had since lost a folder, put one folder's
  problem on another's card and its button acted on the wrong one. Each
  card has one button for the problem it can settle: Review, Download or
  Open.
- **The pick gate counts by core's rule.** "N new to you" is the length of
  `gate_marks`, the set core ticks when the gate opens, so the header and
  the ticked count under it cannot disagree about twins, departed tracks or
  tracks another playlist holds.
- **The review walks a fixed list, belongs to one folder, and keeps what
  it shows.** `screens.review` takes the unconfirmed tracks' indices when it
  opens, so a track confirmed mid-walk keeps its place. Started from Home,
  it drops the last folder's rows and waits for that folder's Open, or it
  started on stale rows; it gives up if the Open finishes anywhere else. It
  ends when another folder takes over or the rows go, since a queued link
  draining behind it would otherwise have its tracks reviewed and written.
  Its digits count the rows on screen (`reviewOthers`), not Deezer's list,
  which includes the match the file already says. A focused button keeps
  Enter and Space, and it sits under the questions' scrim. "Use this" on the
  file's own tags keeps its cover: `choose` passes the file's picture as the
  shared sleeve, because a text search for the art could embed another
  release's (`keeping_a_guess_keeps_the_cover_it_had`, which needs Deezer to
  fail when broken).
- **Add to queue closes the link question only when the link queued.** It
  goes through `enqueue_fields`, which says why a field queued nothing; the
  text stays in the box with the reason, rather than the question closing on
  a typo. It is hidden on the first launch, where letting the question go
  quits.
- **What is on air is core's, compared composed.** The album's Pause, the
  drawer's, the playing row and the library tile's badge all read `ui.air`,
  which App fills from the shell's `on_air`, over `Playback::on` and
  `on_file`. Kurodeck reports a path decomposed while the same name on disk
  is composed, so a byte comparison in the page never marked the Shōgun
  album it was playing
  (`the_track_on_air_is_found_whatever_form_the_player_writes_its_name_in`).
- **The desktop says what you see, not what earworm does.** Its words were
  the terminal's: "every folder", "on disk", "tags read from the file",
  "sync asks for its link", "needs a look". Each described the machinery,
  so a person had to learn earworm's model before they could read a screen.
  The desktop's words still come from core, as every word does under the
  first rule: core sends a desktop label beside each terminal one (the
  status table in `start`'s reply, `kind_label`, `Sort`), so the page keeps
  no copy and the terminal keeps its own. `STATUS_WIDTH` is the terminal's
  column and does not bound a desktop label. The desktop says:

  | Today | Say instead |
  |---|---|
  | folder, for an album in the library | album |
  | folder, for a playlist | playlist |
  | folder with no kind and no link | From your files |
  | custom playlist | mix |
  | every folder (the kind filter's all) | Everything |
  | Sync, on something with a link | Check for new tracks |
  | Sync, on something with no link | Link to YouTube… |
  | Needs a look, for a tag guess (Kept, Weak, NoMatch) | Unconfirmed |
  | Failed | Download failed |
  | Gone, departed | Left the playlist |
  | missing, a track never fetched | Not downloaded |
  | missing, a file that has since gone (a mix entry, a deleted file) | File not found |
  | on disk, found, copied, in a track list | nothing: a track's state shows only when it is wrong |
  | on disk, Have, at the pick gate | Already have |
  | Add playlist | Add from YouTube |

  "Unconfirmed" never counts a failed download, which has no file to
  confirm, so a count of tracks to review and a count of failures are two
  numbers. "Folder" stays for the place on disk (Show folder, Show in
  Finder). Nothing pins the wording in a test, since a test that bans words
  would also ban them where they are right, so the wave review checks it;
  the labels' source is pinned where wave 2 adds them.
- **A chosen match is written as `T` writes its own.** `Cmd::Candidates`
  asks Deezer for a track's other matches and writes nothing; `Cmd::Choose`
  hands the one picked to `write_match`, the same path `search` takes, so
  the tags, art, row, filename and playlist follow it exactly as they follow
  a hit (`candidates_are_one_row_per_release_and_five_at_most`,
  `choosing_a_match_for_a_track_never_downloaded_is_refused`). The Needs
  attention list is core's `attention`, over the library rows' `missing`,
  `unconfirmed` and `departed`
  (`the_attention_list_holds_every_row_with_a_problem_most_first`).
