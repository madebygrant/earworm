# The desktop app

The desktop app is earworm in a window. It runs the same downloads, lookups
and tag writes as the terminal app, reads the same config and library, and
takes the same keys. Anything you do in one shows up in the other, because
both work on the files in your music folder.

[Installing](install.md#the-desktop-app) covers the download and the
one-time step macOS asks for on first launch.

## First launch

![The first-launch screen: a large field for a playlist link, a line saying
where the folder will go, and the tools and settings earworm found](images/desktop/first-launch.jpg)

With nothing in the library yet, the first screen is the link field. Paste a
playlist, a single video or a file of links and press Enter. Under the field
are the tools earworm found, with their versions, and anything missing with
the line that installs it, then the settings that matter before a first run:
whether there is an AcoustID key, the format and the folder. A Mac app
started from Finder doesn't get your shell's PATH, so earworm also looks in
Homebrew's folders and `~/.local/bin` itself, and `[tools]` in the config
names any tool kept somewhere else.

Without an AcoustID key, lookups fall back to Deezer and Apple and confirm
fewer tracks. The AcoustID row says where to get a free key, at
acoustid.org/new-application, and has a field under it: paste the key and
press Enter, and earworm saves it to the config and restarts with it, still
on this screen.

## The window

The window has four parts:

- **The sidebar** on the left: Add from YouTube, then your music (Home,
  Albums, Playlists, Mixes and Artists, with counts), then Downloads, the last
  download under it, and Needs attention with how many folders want you.
  Settings sits at the bottom. Under 760px wide it shrinks to icons.
- **The header:** where you are, with a "‹" link back one step, the way Esc
  goes, and one search. The search narrows your music as you type, and a
  YouTube link pasted into it is queued. The ⓘ button opens the details.
- **The middle:** the screen itself.
- **The dock** along the bottom: a download's progress, or the counts, a Log
  button once the log holds an error, and play and pause when cliamp is
  playing, or Kurodeck when it is the player.

The details open in a drawer over the right edge: right-click a tile or a
row, press ⌘I or click ⓘ, and Esc closes it. It shows that item in full,
with buttons for what you can do to it.

## Home

![Home: a Needs attention card for an album with a track not downloaded,
over the library's wall of sleeves](images/desktop/library.jpg)

Home leads with what needs you: one card for each album or playlist with
unconfirmed tracks, tracks not downloaded or tracks that left the playlist,
each with the one button that settles it (Review, Download or Open). New
releases from artists you star come next. Under them is your library, an
album as its sleeve and a playlist as a mosaic of four of its tracks', with
the title and artist under each. A tile carries a badge only when it has
something to say: missing tracks, or that it is a playlist. Sort orders it by
name, by last sync or by most missing (`s`), and the two icons switch tiles
and a table (`w`).

Albums, Playlists and Mixes in the sidebar narrow the library to that kind
(`a` walks them). One click opens an album or playlist; a right-click shows
its details, which lead with Open, then Play, Sync, Show in Finder and
Export, with Rename and Remove under them.

The search in the header (`/`) narrows the folders as you type and lists
the tracks it finds under them; All tracks, or `t`, opens every match. The
keys are the terminal's, listed on the [keys](keys.md#library) page.

## Adding from YouTube

Add from YouTube (`n`) asks for a link. Download fetches it now, and Add to
queue lines it up behind whatever is running.

![The pick gate: a ten-video playlist, eight new and two already in the
library, with eight ticked and a Download 8 button](images/desktop/pick.jpg)

A new playlist stops at the pick gate first. It says what the link holds,
how much of it is new to you, how much is already in your library, and where
it will be saved; tracks you already have start unticked. Space unticks a
track, `a` and `i` tick all or invert, and Download (Enter) fetches the
ticked ones. Take none (Esc) downloads nothing, and still tags whatever is
already in the folder.

## A download

![A download halfway through: counts of fetched, confirmed, unconfirmed and
failed tracks over the track table, the run's settings and a gauge beside
it, and the dock saying the log has errors](images/desktop/run.jpg)

While it runs, four tiles count the tracks fetched, confirmed, unconfirmed
and failed, over a table of every track. Each track's status word changes as
it goes, from Waiting to Downloaded, Tagging and Confirmed, and the cursor follows the track being worked on until you move it.
Beside the table are the run's settings and how much of it is fetched. `l`
opens the yt-dlp log, and the dock says when it holds an error.

![The tag form: artist and title fields for a track nothing could
confirm](images/desktop/prompt.jpg)

A track that no lookup confirms gets a form, as in the terminal. Tab moves
between the fields, `^s` swaps artist and title, Enter saves, and Esc skips
the track.

## An album

![An album: its sleeve, title, artist and year over its buttons, a banner
saying two tracks weren't confirmed with a Review button, and a tracklist
that marks only those two](images/desktop/album.jpg)

An album opens as a record: its sleeve, title, artist and year over Play,
Check for new tracks (or Link to YouTube… for a folder with no link), Show in
Finder and Export. Each problem gets one banner with the button that settles
it: tracks that weren't confirmed get Review, and failed downloads get
Retry. The tracklist names a track's state only when something is wrong
with it.

A playlist opens as a wall of sleeves, each showing the art in its file. A
track no lookup could place keeps YouTube's thumbnail. All and Unconfirmed
(`v`) narrow the list, and Next unconfirmed (`n`) jumps to the next one. `w`
switches between tiles and a table:

![The same folder as a table: track number, sleeve, title and artist,
confidence, status, where the tags came from and the length](images/desktop/list.jpg)

## Reviewing

![The review: what YouTube called a track beside what earworm made of it,
with Use this, Type it myself and Skip, and two other matches from Deezer
below](images/desktop/review.jpg)

Review walks the unconfirmed tracks one at a time. On the left is what
YouTube called the video, and on the right what earworm made of it, with
why it isn't sure. Use this (Return) confirms it as it stands, cover
included. Type it myself (`e`) opens the tag form, and Skip (→) moves on.
Under it, Deezer's other matches are numbered: a click or the digit uses
one. Done or Esc stops.

## Artists

Artists in the sidebar, or `b`, opens the artists in your library as photo
cards, with new releases from the ones you star on cards above them. The star
on each card stars that artist (`*`), Everyone and Starred choose who is
shown, and the filter box (`/`) narrows them by name.

![An artist's page: their photo and name, the discography as sleeves
labelled with how much of each you hold, and their top tracks
beside it](images/desktop/artist.jpg)

Enter or a double-click opens an artist's page: their photo, Star and Show
in library (`o`), then their discography as one grid. Each sleeve says
whether you have it, how much of it (5 of 22), or that it is new. Albums and
EPs or Everything (`a`) chooses what is shown. Beside it are their top
tracks, with Get the missing, and the artists they sound like.

## Settings

![Settings in four tabs, Downloads open: the audio format, converting
existing tracks, choosing tracks before downloading, the library folder and
extra yt-dlp arguments](images/desktop/settings.jpg)

Settings in the sidebar, or `,`, opens the settings in four tabs: General,
Downloads, Tagging and Appearance. Each says what it does beside its switch
or choice, and one set on the command line says so and stays as the flag set
it. A click, or Enter or space, changes a setting and writes it to the
config, so the terminal app picks it up too. The format and the player are
picked by name, and the theme by its swatch; `^t` walks the same five themes
as the terminal, plus any of your own. A new install opens in graphite.

## Several links

Paste several links anywhere in the window, outside a text box, and earworm
queues them and downloads them one after another, as in the
[terminal](workflow.md#several-links-at-once). The link field on the first
screen and in the `n` dialog takes several too: the first is the answer and
the rest are queued behind it. The queue screen (`Q`, or Downloads in the sidebar)
has link fields at the top for typing links one at a time: Enter or Another
link gives you a new field, and Queue (or ⌘Enter) queues them all. A field
whose link was refused stays, with the reason under it, and a paste of
several lines into a field becomes a field each. Below them is what is
waiting, with a button on each row to take it off and a Clear button for the
lot. `q`
asks first while links are waiting, and whatever is still queued when you
close the app is offered back at the next start.

## Keys and the mouse

Every key in [keys](keys.md) works here. Two are the desktop app's own: `w`
switches tiles and a table, and `*` on an artist's page stars them. ⌘K, `h`
or `?` opens a palette of this screen's keys: type to find one, and Enter
runs it. The mouse is another way to do the same things: one click opens an
album or playlist and moves the cursor anywhere else, a right-click shows
the details, and the sidebar, toolbar and drawer buttons do what a key does.
On a Mac the other ⌘ shortcuts are left alone, so ⌘c copies and ⌘v pastes.
On Linux `^c` quits, as it does in the terminal.

## Updates

The app can't update itself: it isn't signed, so it has no way to prove an
update came from the same place. Once a day it checks GitHub for a newer
release and, if there is one, says so once each time the app starts and
names the releases page.
`update_check = false` turns the check off.
