# Ship Inspector

A native desktop inspector for a running Urbit ship. It covers what the `%dbug`
dashboard covers, laid out like Finder: a sidebar of places, columns you drill
through, and an inspector pane for the selected item. Requests are bounded, so
opening a large piece of state does not stall the ship. A panel under the
columns shows what [docs.urbit.org](https://docs.urbit.org) says about the part
of the system you have selected.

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

Developed and checked on Linux. Nothing in it is platform-specific, but the
macOS and Windows builds have not been run.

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

Keys: arrows move through rows and columns, ⌘R reloads (⇧⌘R also refetches the
type), ⌘F filters the last column, ⌘[ and ⌘] go back and forward, ⌘I toggles
the inspector, ⌘D toggles the documentation, ⌘↩ runs a query. On Linux and
Windows ⌘ is Ctrl.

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
- **Large atoms on demand.** Text and other big atoms load in 8 KB pages, only
  when selected.
- **Types fetched once.** The type of a root is fetched on first open and kept;
  later requests carry only its hash, and the type is refetched if that changes.
  All type-directed work happens in the client.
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
- A probe's Hoon is capped at 2,400 characters, which also limits how long a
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
ship-inspector --screenshot out.png --select 'Apps|chat|State' --theme dark
```

`--dump` prints the columns and inspector as text, with the cost of the last
request and the documentation sections the selection maps to. `--screenshot`
renders the window once it has loaded and exits; under `xvfb-run` it needs no
display. `--click X,Y` clicks a point of the window before the picture is
taken.

## Source

| File | Holds |
| --- | --- |
| `noun.rs`, `aura.rs` | Nouns, `jam` and `cue`, atom formatting by aura |
| `wine.rs` | Types as the ship describes them, and reading a value by its type |
| `probe.rs` | The Hoon sent to the ship |
| `ship.rs` | Login, probes, pokes and subscriptions over Eyre |
| `verb.rs` | The types of verb events |
| `model.rs` | The tree of nodes, paging, history, the worker thread, where the docs cover each node |
| `docs.rs` | Fetching and reading pages of docs.urbit.org |
| `ui.rs`, `icons.rs` | The window |
