# Playing through cliamp


- **`cliamp playlist import` refuses a name it already holds,** exit 1, without
  replacing or duplicating. So a refresh is delete-then-import, and the delete
  failing is the ordinary first-time case rather than an error worth reporting.
- **A custom list's cliamp key is the stem of its own file.** `playlists::key`
  is built from `file_for`, not the raw name: a list called `../Focus` used to
  hand cliamp the name of the folder Focus, and `p` replaced that folder's
  playlist. It also makes the colon rule below hold for lists
  (`a_lists_cliamp_key_stays_inside_the_store_whatever_it_is_called`).
- **The stored name is `earworm - <folder> (<tag>)`, never the bare folder
  name.** That delete is unconditional, so a bare name would destroy a
  same-named playlist the user built in cliamp by hand, and cliamp's store is
  flat, so two `--dir` roots holding a `Focus` would otherwise share one entry.
  An ASCII colon is rejected by cliamp as an invalid playlist name, which is
  why the separator is a dash.
- **`tag` is FNV-1a written out, not `DefaultHasher`,** whose output is
  explicitly not stable between Rust releases. A changed hash orphans every
  playlist already in cliamp under the old name, so the value is pinned in a
  test against an independent implementation.
- **Two timeouts, not one.** `load` and `--version` reach the socket and answer
  at once or never; importing reads the tags off every file and is genuinely
  slow, and killing it part-way would leave cliamp's store torn.
- **`player::installed()` is cached and `player::running()` must not be.** What
  is installed cannot change within a session; whether cliamp is up changes from
  another window while earworm watches, including while the finish menu sits
  open, which is why that menu re-probes on every pass.
- **The finish row and the `p` key answer the same question.** Both require
  `running`, not merely installed. They drifted apart once because `finish`
  runs before `serve` and so cannot read `App.player`, and the result was the
  same action hidden on one screen and offered on the next.
- **`space` is library-only.** On the track list it marks a row, and that is
  what `targets()` and every bulk command read, so the transport key had to go
  where `space` was still free. That is also the screen showing what cliamp is
  doing.
- **The stub tests set their own timeouts.** macOS charges for the first exec
  of a newly written executable, which is what every stub is, and borrowing
  cliamp's 2s `IPC` bound made them fail about one run in three. Those tests
  check argv and control flow, never latency.
- **cliamp names the track, never the playlist.** `status --json` carries
  `track.path` and no playlist name at all, so the library row is matched by
  the folder that path sits in. A radio stream's path is a URL, which is why
  only a leading slash counts as a folder.
- **`status --json` is parsed, not exit-code checked.** A stopped cliamp prints
  its "not running" line instead of JSON, so a failed parse is the same answer
  and one probe covers both whether it is up and what it is playing.
- **`serve` polls cliamp between commands rather than on a thread of its own.**
  `recv_timeout` is what makes that free, and `serve` idling is exactly when
  `p` is live: during a run the keys are dead, so a fresher answer would be one
  nobody could act on. `Watch` is what keeps that to one `Msg::Player` per
  change rather than one every three seconds for the life of the session.
- **A key that can only fail is worse than no key.** `p` is drawn and handled
  only while `can_play()`, and the status bar carries `♪ cliamp off` so its
  disappearance has a reason on screen rather than looking like a bug.
- **`cliamp load` needs a running instance** and exits 1 with "cliamp is not
  running" otherwise. That is not a failure: the import has already happened,
  so `player::load` reports where the tracks landed instead. earworm never
  launches cliamp, because cliamp is a TUI and starting one would mean handing
  over the terminal earworm owns.
- **The `.m3u8` is the input, never the folder.** It is earworm's own answer
  about what the playlist holds and in what order, departures already left out;
  `playlist create` over the directory would lose the order and sweep up
  `cover.jpg`.
- **`finish`'s menu rows carry their answers.** The cliamp row is only there
  when cliamp is, so a bare index would mean a different thing depending on
  what is installed.

## Kurodeck

- **Kurodeck gets the `.m3u8`, never the folder,** for the same reason cliamp
  does. Played as a folder, Kurodeck sorts by path and plays every audio file
  in it, departed tracks included, and a custom list would have no folder to
  give. That is why Kurodeck's `music play` takes a playlist file as well as a
  folder.
- **The path handed over is absolute.** Kurodeck reads a bare name as a folder
  under its own music root and only takes a full path from its CLI, so a
  relative one would play the wrong thing or nothing
  (`kurodeck_is_handed_the_playlists_full_path`).
- **Opus and Vorbis are refused before Kurodeck is asked.** It plays neither,
  and would show "NO AUDIO" on its bar while the CLI reported success, the same
  trap as Music
  (`kurodecks_refusal_comes_back_in_its_own_words_and_opus_never_reaches_it`).
- **`kurodeck music now` is the poll, never `status`, and it is not cached.**
  `status` asks Accessibility about every window Kurodeck tracks, on its main
  thread, and the probe runs every poll. `music now` reads only the player's
  own state, and exits 1 when the app is closed, which is the one case `p` has
  to be withdrawn for. An older Kurodeck refuses `music now` in its own words
  ("music takes …") while running, which counts as up with its state unknown,
  so `p` stays and nothing offers to pause it. No second call: a `ping` after
  every failure doubled the spawns while Kurodeck was closed, and the wait
  while it hung (`kurodecks_answer_gives_the_transport_the_folder_and_the_title`).
  A menu bar app quits as easily as cliamp stops, so caching it would leave `p`
  offered and failing.
- **`Playback.pausable` is the one answer to "can space pause it".** The
  terminal's `space`, the desktop's `space`, the dock's button and the bar's
  glyph all read it, so a Kurodeck with nothing loaded is never offered a
  pause that does nothing.
- **Kurodeck's toggle is `music pause` or `music resume`, never `music
  toggle`,** which opens Kurodeck's folder picker when nothing is loaded. The
  state is asked first to choose between them
  (`toggling_kurodeck_pauses_what_plays_and_resumes_what_does_not`). Its
  timeout is passed in, like every stub-tested call here.
- **A playlist with nothing on disk is refused here.** Kurodeck answers the CLI
  before it reads the list, so an empty one would come back as playing while
  its bar said NO AUDIO. The count it reports is the tracks earworm found.
- **`♪ Kurodeck off` waits for the first poll and hides while working.** Before
  the first `Msg::Player`, `playback` is the default, which says nothing plays;
  during a run or a command the worker does not poll, so the answer is stale.
  `polled` on both front ends is what tells the first case apart
  (`kurodeck_off_is_said_only_once_polled_and_idle`, and the bar's test in
  `bar.test.ts`).
- **Kurodeck is in `Choice::ALL` on macOS only.** It is a macOS app, so
  elsewhere the settings would offer a player that can never be ready.
- **The CLI is looked for inside `Kurodeck.app` when no PATH has it.** A
  desktop front end starts with launchd's PATH, which `~/bin`, where Kurodeck's
  `make install` links the CLI, is never on.
- **The timeout outlasts Kurodeck's own.** Its CLI gives up on a busy app after
  5s with a reason worth showing; a shorter bound here would replace that
  reason with "did not answer".
