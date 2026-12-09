<img src="assets/icon.png" width="128" height="128" alt="The Ship Inspector icon: a magnifying glass over a ship on a map">

# Ship Inspector

A native desktop inspector for a running Urbit ship. It covers what the `%dbug`
dashboard covers, laid out like Finder: a sidebar of places, columns you drill
through, and an inspector pane for the selected item. Requests are bounded, so
opening a large piece of state does not stall the ship. A panel under the
columns shows what [docs.urbit.org](https://docs.urbit.org) says about the part
of the system you have selected, and an assistant panel answers questions about
it with a language model of your choosing.

![Columns, inspector and documentation on a peer's Ames state](screenshots/peer.png)

Written in Rust with [egui](https://github.com/emilk/egui). It talks to the
ship over Eyre only; nothing needs installing on the ship.

## Running

```bash
cargo run --release -- --url http://localhost:8080 --code <+code>
```

`$SHIP_URL` and `$SHIP_CODE` work in place of the flags. Without a code the
window opens on a connect sheet. `--help` lists the rest, including `--theme`,
`--select 'Apps|groups|State'` to open at a location, and `--insecure` for a
certificate that cannot be verified.

Developed on Linux and run on Apple silicon. The Windows build has not been
run.

## Releases

Pushing a tag like `v0.1.0`, the version in `Cargo.toml` with a `v` before it,
runs `.github/workflows/release.yml`. It builds for Linux x86_64 and for Apple
silicon and publishes a GitHub release holding both, with their checksums:

- `ship-inspector-0.1.0-linux-x86_64.tar.gz` holds the binary. It needs glibc
  2.35 or newer.
- `ship-inspector-0.1.0-macos-arm64.zip` holds `Ship Inspector.app`, signed
  with Tlon's Developer ID certificate and notarized.

Running the workflow by hand from the Actions tab builds the same two files and
leaves them on the run, without publishing anything.

The macOS job reads five repository secrets, named as the tlon-apps desktop
build names them: `APPLE_CERTIFICATE_BASE64`, `APPLE_CERTIFICATE_PASSWORD`,
`APPLE_ID`, `APPLE_ID_PASSWORD` and `APPLE_TEAM_ID`. It stops before building
if one is missing.

## What it shows

| `%dbug` dashboard | Here |
| --- | --- |
| Apps: list, running or not | **Apps**, with each agent's desk |
| App state, custom query | **Apps › app › State**; select the app for the query editor |
| App subscriptions, in and out | **Apps › app › Subscriptions** |
| Verb event log | **Apps › app › Events** |
| Spider threads, kill thread | **Threads**; *Kill Thread* in the inspector |
| Ames peers and per-peer detail | **Peers** and **Chums**; a ship opens its full state |
| Behn timers | **Timers** |
| Clay commits | **Desks › desk › hit**; a commit hash opens the commit |
| Eyre bindings, cache, connections, authentication, channels | Same names under **Eyre**; *Clear Cache Entry* in the inspector |

Values are shown by type: tuples by field name, maps by key, lists by index,
atoms by aura. The inspector gives the type, size, where the value sits, and a
preview you can copy.

![The state of %chat in the dark theme](screenshots/app-state.png)

*An agent's state. Each column is one level of the noun.*

Keys: arrows move through rows and columns, ⌘R refreshes (⇧⌘R fetches
everything again, types included), ⌘F filters the last column, ⌘[ and ⌘] go back and forward, ⌘I toggles
the inspector, ⌘D toggles the documentation, ⌘L toggles the assistant, ⌘,
opens its settings, ⌘↩ runs a query. On Linux and Windows ⌘ is Ctrl.

In a map or a set, a key typed into the filter and followed by Return goes to
that entry, whether or not it is among the rows loaded. Write the key as a row
shows it: `~zod`, `%chat`, `/sys/kelvin`, `1.024`, `[~zod %chat]`. A ship may go
without its `~`, a name without its `%`, text without its quotes and a number
without its dots. `--select` reaches a row of a map the same way, so
`--select 'Desks|%base|hit|1|q|/sys/hoon/hoon'` works however far into the map
that file is.

A refresh keeps what is open. The ship is asked about each open column, and a
row it reports as new or different gets a dot, which stays until the next
refresh. A note says how many there were. The pulse button in the toolbar keeps
asking for as long as it is on, and a dot then stays for a few seconds. Between
one check and the next it waits two seconds, or four times as long as the last
check took if that is longer.

![Behn's timers, with the rows that have just changed marked](screenshots/watch.png)

*Timers, watched. The dots are on the timers that were set again a moment ago.*

A dot means the row itself reads differently. A change further down than a
row's preview reaches does not mark it; it shows once that column is open.

## Documentation panel

The panel between the columns and the path bar follows the selection. Click its
header or press ⌘D to close or open it; drag its top edge to resize it.

| Selection | Shows |
| --- | --- |
| **Apps**, an app | The Gall overview; App School on the agent core |
| **State**, **Subscriptions** | App School on versioned state and on subscriptions |
| **Events**, an event | `form:agent` and the arm that handled the event |
| **Threads** | The threads overview |
| **Peers**, **Chums**, **Timers**, **Desks** | The vane's overview |
| The **Eyre** places | The type each one lists, such as `$binding` |
| A value inside any of these | The entry for its type in that vane's data types, such as `$qos` or `$domo`, falling back to the nearest enclosing one |

Links to other pages of the documentation open in the panel, with a back button
to return to the selection; other links, and the `docs.urbit.org` button in the
header, open in a browser.

Pages are fetched from docs.urbit.org as Markdown when first needed and kept
until the program exits. Only page addresses from a fixed table, or links found
in those pages, are requested: nothing about the ship or what you select on it
is sent. While the panel is closed no request is made at all, and `--no-docs`
starts with it closed. Text in the panel cannot be selected.

![A verb event selected in the live event log](screenshots/events.png)

*The live event log of `%contacts`, with the inspector hidden. The panel shows
the arm that handled the selected event.*

## Assistant

The speech-bubble button in the toolbar, or ⌘L, opens a panel on the right
where you can ask about the ship in plain language. The sliders button in the
panel's header, or ⌘, opens the settings. Choose [OpenRouter](https://openrouter.ai)
with an API key, or a signed-in local Codex, Claude Code, or Antigravity CLI.
OpenRouter supports model selection and the `look` tool. The subscription CLIs
answer from the current selection and conversation, without `look`. The
OpenRouter key can be pasted as it sits in a shell
profile, quotes and `export OPENROUTER_API_KEY=` included: the key is picked
out of it. With no key saved, `$OPENROUTER_API_KEY` is used. The model is
`anthropic/claude-fable-5.2` until you choose another.

![The assistant answering a question about a peer](screenshots/assistant.png)

*A question about the selected peer, with the inspector hidden. The model read
the list of peers and another peer's `qos` before answering: what it read is
listed above the answer, and what the answer cost under it.*

Return sends a question and ⇧Return starts a new line. The button in the
question field stops an answer part-way by hanging up on the model. Under each
answer, *Copy* copies it as Markdown, and the figure beside it is what
OpenRouter charged. *New chat* in the header starts over. A conversation is not
saved anywhere, and ends when you disconnect.

### What a question carries

Each question is sent with the selection: where it is, the rows of its column
and of the column under it (60 at most), and what the inspector shows for it,
with the value cut at 3,000 characters. If the documentation panel has loaded a
section for the selection, the first 2,500 characters of that go too. The line
under the question field names what the next question will carry, and each
question in the conversation is marked with what it was sent with. A follow-up
about an unchanged selection does not send it again.

### Reading the ship

The model is given one tool, `look`. It takes a path, which is a place and then
row names, and returns what the columns and the inspector would show there. A
row of a map can be named by its key before the listing has reached it. The
model can use it up to eight times for one answer, and each place it read is
listed in the answer. It is given nothing else: it
cannot poke, run a query, kill a thread, clear a cache entry or listen to an
event log, and it does not write the Hoon that is sent to the ship. Lookups are
the same bounded requests the window makes. They go over a login of their own,
so they neither move your selection nor wait behind what the window is loading,
and they read the ship afresh. A model that cannot use tools answers from the
selection alone, and the panel says so.

What the model looked up for one question stays in the conversation for the
next. Once a later question is asked it is cut to its first 300 characters, so
that a long conversation does not grow, and cost more, with every lookup ever
made. Changing the model keeps the questions and answers and drops the lookups.

### What leaves your computer

Nothing, until you ask something. Then the question, the selection, the
documentation excerpt and, with OpenRouter, whatever the model looks up go to
the chosen provider. Subscription CLIs receive the question, selection, and
conversation through their existing local sign-in. The app does not pass them
the ship login. Opening OpenRouter settings fetches its public model list;
no key is sent for that.

A short list of secrets is taken out of what is sent:

- the value of any field named like a key or credential: `symmetric-key`,
  `private-key`, `secret`, `password`, `token`, `session-id` and names that end
  in one of those, such as `api-token`;
- the `cookie` and `authorization` headers of HTTP requests, and Eyre's login
  cookie wherever it appears;
- the session tokens in Eyre's state, which are cut to their first two groups.

That list covers the secrets the inspector is known to show. It does not
recognise something private that an app keeps in its state under another name,
and it does not touch the content of messages. Anything else you select, or
that the model reads, is sent as it appears.

Part of what the model reads was written by other ships, and could be written
to mislead it. The model can only read, so the worst such text can do is waste
lookups or skew an answer. A link in an answer opens in a browser only if it
leads to docs.urbit.org; any other is shown as text, with its address.

### Settings file

The provider, OpenRouter key, and model are kept in `settings.json`, readable only by you, in
`~/.config/ship-inspector/` (`$XDG_CONFIG_HOME` if set), in
`~/Library/Application Support/ship-inspector/` on macOS, or in
`%APPDATA%\ship-inspector\` on Windows:

```json
{ "provider": "openrouter", "openrouter_key": "sk-or-…", "model": "anthropic/claude-fable-5.2" }
```

A `base_url` there points the assistant at another service that speaks the same
chat-completions protocol, with streaming and tools, in place of
`https://openrouter.ai/api/v1`. The key is then sent to that service.

## Why it does not lock up the ship

The stock dashboard asks `%dbug` to pretty-print a whole value and send it as
JSON lines, so the cost grows with the size of the state. This tool uses the
same endpoint (`/~debug/app/<app>/state/<hoon>.json`) but sends a small Hoon
program that returns one bounded piece:

- **Pruned previews.** A value comes back cut off after a cell budget (64 cells
  for a root, 24 for a row). Atoms over 64 bytes come back as a length and
  their first 64 bytes.
- **One column per request.** A tuple's fields are fetched together. Lists come
  120 rows at a time. Maps and sets are walked in place with a cursor, 120
  entries at a time, without flattening the tree.
- **Keys looked up, not paged to.** Going to a key is one request. The ship
  goes down the map the way a map is ordered, one node per level, and sends back
  that entry alone. What was typed is never sent as Hoon: its shape is read
  here, and an atom that is not text goes as the bytes typed, which the ship
  parses as a literal.
- **Large atoms on demand.** Text and other big atoms load in 8 KB pages, only
  when selected.
- **Types fetched once.** The type of a root is fetched on first open and kept;
  later requests carry only its hash, and the type is refetched if that changes.
  All type-directed work happens in the client.
- **Nothing sent twice.** Every answer comes back headed by its hash. A refresh
  makes the same requests again, one for each open column, each with the hash of
  what the column holds, and the ship answers with a zero where the hash still
  stands. Where it does not, the new rows are matched to the old by name, so a
  column that is open below one of them stays open and is asked about in its
  turn.
- **No printing on the ship.** The answer is `jam`med rather than rendered with
  `sell`.
- **One request in flight.** Requests for columns you have left are dropped
  before they are sent.

![A Clay commit on the %base desk](screenshots/commit.png)

*A commit on `%base`. The 540 entries of `q` are counted on the ship, then
fetched 120 at a time once opened.*

Costs that remain:

- `%dbug` keeps nothing between requests, so the expression for a root is
  evaluated again on each one. For app state that is free. For a custom query,
  or a scry such as the Clay desks, every page pays for it again.
- Counting a list or a map walks it once. That allocates nothing and took well
  under a second for 300,000 items on a test ship, but it is not constant time.
- Reaching row *n* of a list walks to *n*.
- A key that is not there costs one walk of the map, as counting it does. So
  does any key of a `mop`, which is kept in an order of its own.
- A refresh is one request for the root and one for each open column, whether
  or not anything changed. The ship works each answer out again to hash it, so
  what is saved is the sending and the redrawing, not the walk. Watching pays
  that every few seconds.
- A column loaded over several pages is fetched again as one request the first
  time it is refreshed, up to 1,200 rows, and checked as one after that.
- A probe's Hoon is capped at 3,000 characters, which also limits how long a
  custom query can be.

## What the ship needs

- `%dbug` and `%hood` running, as on any ship. Vane and thread data is read
  through `%hood`'s debug endpoint.
- **State** and **Subscriptions** need the agent wrapped with `lib/dbug`.
  An agent that wraps `lib/negotiate` outside it, as the agents on the
  `%groups` desk do, answers for subscriptions under different paths; both
  forms are tried.
- **Events** needs the agent wrapped with `lib/verb`. The log is read over an
  Eyre channel in noun mode, so the agent's desk does not need JSON marks for
  verb events. `/verb/events-plus` is used when the agent offers it, otherwise
  `/verb/events`. The log keeps the newest 2,000 events, and the channel is
  closed when you stop listening or quit.

## Checking without a window

```bash
ship-inspector --dump --select 'Desks|base|hit'
ship-inspector --dump --select 'Peers|~zod|qos' --ask 'Is this peer reachable?'
ship-inspector --screenshot out.png --select 'Apps|chat|State' --theme dark
```

`--dump` prints the columns and inspector as text, with the cost of the last
request and the documentation sections the selection maps to. `--query HOON`
runs a query on the selected app first and `--then 'a|b'` opens rows of its
result. `--refresh` refreshes before printing and marks the rows that changed,
so `--select 'Apps|hood' --query '[now=now.bowl our=our.bowl]' --refresh` marks
`now` and leaves `our` alone. `--screenshot`
renders the window once it has loaded and exits; under `xvfb-run` it needs no
display. `--click X,Y` clicks a point of the window before the picture is
taken, and `--type TEXT` types into the field with the cursor and presses
Return.

`--ask` puts a question about the selection to the assistant. With `--dump`
the answer is printed, with what was looked up and what it cost; otherwise the
window opens the panel and asks. Given more than once, it asks follow-ups in
order. A picture waits for the answer unless `--impatient` is given.

## Source

| File | Holds |
| --- | --- |
| `noun.rs`, `aura.rs` | Nouns, `jam` and `cue`, atom formatting by aura |
| `wine.rs` | Types as the ship describes them, and reading a value by its type |
| `probe.rs` | The Hoon sent to the ship |
| `probe.hoon` | The arms a probe takes with it: pruning, paging, walking a map, finding a key |
| `key.rs` | Reading a key typed into the filter |
| `ship.rs` | Login, probes, pokes and subscriptions over Eyre |
| `verb.rs` | The types of verb events |
| `model.rs` | The tree of nodes, paging, refreshing, history, the worker thread, where the docs cover each node |
| `docs.rs` | Fetching and reading pages of docs.urbit.org |
| `chat.rs` | The assistant: the conversation, the OpenRouter client, the `look` tool, what is withheld |
| `settings.rs` | The settings file |
| `fonts.rs` | Finding the system's interface and monospace fonts |
| `ui.rs`, `ui/assist.rs`, `icons.rs` | The window; the assistant's panel and settings |
