# Project notes

Working notes on Ship Inspector: why it is built the way it is, what was
measured, what the programs it talks to were seen to do, how to test it, and
what is still open. The [README](README.md) says what the program does and how
to use it. This file is for whoever changes it next.

Written 10 December 2026, at `6caede4`. Timings come from one fake `~zod` on a
Linux desktop. Versions and behaviour of other programs (vere, egui, the
command-line assistants, OpenRouter) are as seen that week, so check them
before leaning on them.

## Where it stands

- Crate `ship-inspector` 0.1.0: about 17,000 lines of Rust and 400 of Hoon.
  eframe/egui 0.38 on wgpu, ureq 3.6, serde_json, png, fontique 0.13, skrifa
  0.49.
- Public at `github.com/tloncorp/ship-inspector`. Tracked in Linear as
  TLON-7621.
- No tag has been pushed and no release cut. The release workflow is on
  `main`, but its macOS job cannot run until the signing secrets are added
  (see [Building and releasing](#building-and-releasing)).
- Developed on Linux. Apple-silicon builds were made on GitHub and run by
  hand. Windows has never been built.
- 81 unit tests. `cargo clippy` gives two warnings that predate most of the
  code and were left alone: `identity_op` in a test in `src/aura.rs` and
  `type_complexity` in `src/model.rs`.

The order things were built in, which explains some of the layering:

1. The columns browser and the probes it reads the ship with.
2. The documentation panel.
3. The assistant, on OpenRouter, with one tool (`look`).
4. Codex, Claude Code and Antigravity as assistants, run blind: no tools, the
   conversation flattened into one prompt (pull request 1).
5. System fonts, the icon, the release workflow.
6. Going to a map entry by its key.
7. Change detection: refresh in place, changed rows marked, watching.
8. The probe's Hoon rewritten to be read (`src/probe.hoon`).
9. `find` and `tally`, and the MCP bridge that gives the command-line
   assistants the ship's tools, with "Use my setup".

## Rules the design follows

These came from the project's owner or were settled with them. Do not undo one
without asking.

- **Nothing is installed on the ship.** Everything goes through the stock
  `%dbug` agent and Eyre. A helper agent was considered and put off (see
  [Not built](#not-built)).
- **Every request is small and bounded.** The point of the tool is that
  looking at a large noun cannot lock up the ship.
- **A model never writes Hoon.** "An expression that never terminates could
  stall the ship." Field names from a model are matched against the type here
  and become axes; values become atoms, or literal text the ship reads with
  `slay`, which parses and does not evaluate. The only free-form Hoon is the
  custom query box, typed by the person at the keyboard.
- **The assistant only reads.** It has no way to poke. The two pokes the
  window can make (stop a thread, clear a cache entry) are buttons.
- **The ship's login stays with the inspector.** A command-line assistant gets
  a socket to ask questions through, never the `+code` or the cookie.
- **A command-line assistant's permissions are never loosened.** No
  `--dangerously-*` or bypass flag, and no change to the program's saved
  configuration: every override is for the one run.
- **Secrets are withheld from what a model is sent.** See
  [What is sent and withheld](#what-is-sent-and-withheld).
- **Text on screen is plain.** Settings and notices are written for someone
  who has not read the code. An earlier draft of the settings text was
  rejected as making no sense to a normal user. The same holds for the README.
- **The prompt-injection risk is stated, not hidden.** A ship holds text other
  people wrote. Wherever an assistant can do more than read the ship, the
  window and the README say so.

## How changes land

- Work on a branch, never on `main`. Commit there, ask, then fast-forward
  `main` and push: `git fetch`, `git checkout main`,
  `git merge --ff-only <branch>`, `git push origin main`, delete the branch.
- Commit subjects are in kernel style: `probe: …`, `model: …`, `ui: …`,
  `assistant: …`, `readme: …`, `ci: …`. The body says why.
- No tag and no release without being asked.
- Before a commit: `cargo fmt --check`, `cargo clippy`, `cargo test`, and for
  a change to the Hoon, `hoon-lint check --deny-warnings src/probe.hoon` and
  `hoon-lint analyze --json src/probe.hoon`.
- The remote branch `codex/subscription-assistant-providers` is the merged
  pull request's and is not ours to delete.

## Reading the ship

### The endpoint

`/~debug/app/<app>/state/<query>.json` evaluates a query against the agent's
state with `bowl` and `..zuse` in reach, and answers `{"state": [lines]}`, the
lines being `sell` of the result at 80 columns.

- The query is one path segment encoded as `(scot %t …)`: a `~~` prefix, `a-z`
  `0-9` `-` as they are, space as `.`, `.` as `~.`, `~` as `~~`, anything else
  as `~<hex codepoint>.` (`probe::knot`).
- **If the segment does not decode, `%dbug` prints the whole state.** That is
  the lock-up this tool exists to avoid, so the encoding has to be exact.
- A compile error or a crash answers with the head of the trace as text. A
  scry that crashes answers HTTP 500 with the trace inside `<code>…</code>`,
  lines separated by `<br />`.
- The same endpoint is what the stock dashboard uses to print a whole state.

### The shape of a probe

```
=>  :-  +  ^=  target  !>
<expression>
=<  `(list @ux)`(rip 7 (jam <call>))  |%  <arms>  --
```

- The expression is evaluated in `%dbug`'s subject, where `-` is the app's
  state. After the first line the subject is `[[bowl=bowl ..zuse] target=vase]`,
  so the arms cannot be shadowed by faces in an app's state.
- Places that are not an app (peers, timers, desks, bindings) are read through
  `hood`, which is always running and wrapped with `dbug`. Their expressions
  start `=>  +  ` so names resolve against `[bowl ..zuse]`.
- The answer is the jam of the result cut into 128-bit atoms, which `sell`
  prints as `~[0x… 0x…]`. The client gathers every `0x[0-9a-f.]+` in order and
  `cue`s. `~` alone is zero. Anything else is an error message.
- A value is sent pruned: an atom of up to 64 bytes as itself, `[0 size head]`
  for a larger one (its length and first 64 bytes), `[1 head tail]` for a
  cell, `[2 0]` where the budget ran out. The budget counts cells, head first.
- A place in a value is a list of steps from the root expression: an axis, or
  an item of a list (reached with `snag`). Map and set entries are addressed
  by the axis of their node.
- The type comes once per root as the pretty-printer's own description
  (`~(dole us type)`), with its `mug`. All reading by type happens here. Later
  requests carry the mug, and the type is fetched again only if it differs.
- Every answer but a page of bytes is headed by its own `mug` (the `tag` arm).
  A request may carry the mug it already has and get `0` back for "the same".
- The arms live in `src/probe.hoon`, written in tall form with whole-word
  names. `probe.rs` splits the file at `++  ` and `+$  `, strips comments, and
  sends only the arms a call names, following names from arm to arm.

### What a request costs

- A trivial query takes 35 to 50 ms. A browsing probe takes 150 to 200 ms. A
  search or count request takes about a third of a second before it has looked
  at a row.
- The ship parses the Hoon on every request, at about 0.04 ms per byte of URL.
  The URL is about 1.7 times the source because of the encoding.
- Eyre's own cost grows faster than the URL: 1 KB took 66 ms, 4 KB 133 ms,
  16 KB 655 ms. **A 64 KB URL crashed vere 4.6** (`recover: top: meme`, then
  `loom: external fault`). Hence `MAX_SOURCE = 3_600` characters of Hoon and
  `MAX_URL = 7_000`. Never test with a URL of 16 KB or more.
- Compiling a wet gate or a mold costs milliseconds each time: `as-list` and
  `as-tree` about 5 ms each, `lent` and `~(wyt in …)` about 15 ms. So a probe
  that does not count does not name a counter: the counter is passed by name
  as `(unit $-(* @))`.
- Fetching the type of the `%channels` state took 310 ms, once (10.7 KB
  jammed).
- The readable Hoon costs 9 to 13 percent more per request than the dense
  version it replaced (root +14 ms, fields +20, list +16, map page +32, key
  lookup +26). That was accepted.
- vere keeps a noun's `mug` on its cells and `mug` is a jet, so hashing state
  that has not changed is cheap after the first time.
- A row of a search costs the ship 5 to 20 microseconds. A count over 20,000
  rows took 0.7 s.

### Hoon that tripped

- Number literals: decimals are dotted every three digits (`1.000`), hex
  every four (`0x1.0000`), no leading zeros.
- Inside the wide `(jam …)` call everything must be wide: `=+(a=… …)`, not a
  tall `=/`. Unbalanced parentheses come back as `syntax error` with no place.
- `mule` is no use around a scry. Tried live: a failed scry was not caught,
  and code under `mule` cannot scry at all. So a root that may crash has a
  second expression the client tries (`RootSpec.fallback`), and the gate that
  opens each peer is not wrapped.
- A noun is cast to a list or a set without clamming it:
  `!<((list) [-:!>(*(list)) n])`.
- `scot %da` pads month and day on this kernel: `~2026.12.08..16.20.45..3edd`.
- `hoon-lint`'s formatter wants `|-` and `^-` on lines of their own and no
  aligned columns inside `%=` and `?-`.

### Particular vanes and agents

- `%cv` gives `domo:clay`, not `dome:clay`. The Desks expression casts to
  `(map desk domo:clay)`.
- A map built by hand with `gas` has the unfolded type
  `?(~ [n=X l=(tree X) r=(tree X)])`. `Cape::see` recognises it as a tree.
- Peers is `(map ship ?(%alien %known))` from `%ax /peers`. A peer's state is
  its own scry (`/peers/~ship`, `ship-state:ames`; `chum-state:ames` under
  `/chums`), which is why each row of Peers and Chums is a link and a search
  of them costs a scry per row.
- `qos:ames` is `[?(%live %dead %unborn) last-contact=@da]`: a tuple headed by
  a tag, not a tagged union. That is why an atom asked of a field that may be
  a cell is compared with its head.
- A commit hash in Clay links to `.^(yaki:clay %cs … /yaki/<hash>)`.
- Threads come from `%gx %spider /tree/noun`; timers from
  `%bx /debug/timers`.
- Stopping a thread pokes `%spider` with mark `spider-stop` and
  `{tid, nice: false}`. Clearing a cache entry pokes `%dbug` with mark `json`
  and `{"clear-eyre-cache": {"url": …}}`.
- The agents on the `%groups` desk wrap `lib/negotiate` outside `lib/dbug`.
  Negotiate answers `/x/dbug/wex`, `/sup`, `/bowl` and `/state` but not
  `/x/dbug/subscriptions`, so Subscriptions has a fallback built from `wex`
  and `sup`.
- The `%groups` desk has no marks for verb events. A JSON channel subscribed
  to `/verb/events` there is kicked after the first fact, which the stock
  dashboard suffers too. The inspector reads the log in noun mode instead.
- Do not make test events with lens: stopping the dojo thread it starts left
  lens answering HTTP 500 until the ship was restarted. Subscribing and
  leaving over an Eyre channel makes events safely.

### Eyre

- Login is `POST /~/login` with `password=<+code>`, answered with the cookie
  `urbauth-~ship=0v…`. Redirects are not followed: a redirect to the login
  page means the cookie has expired.
- A channel is `PUT /~/channel/<uid>` with a list of actions. The `PUT`
  answers 204 even when a poke is refused: the refusal arrives on the event
  stream as `{"response": "poke", "id": N, "err": …}`. Events must be
  acknowledged: Eyre ends a subscription once 50 of its events are
  unacknowledged and the last acknowledgement is more than 30 seconds old
  (`clog-threshold` and `clog-timeout` in `eyre.hoon`).
- Noun mode: the `PUT` carries `content-type: application/x-urb-jam` and a
  body of `(scot %uw (jam (list channel-request)))`; the `GET` carries
  `x-channel-format: application/x-urb-jam`; each `data:` line is the `@uw` of
  `(jam [request-id channel-event])`. The first `PUT` fixes the mode and the
  `GET` must match it.
- The channel is deleted on quitting (`Ship::hang_up`, `Model::shutdown`,
  eframe's `on_exit`). A subscribe that is in flight at that moment is covered
  by holding the list of open subscriptions under a lock across the request.
- ureq 3.6: `send_json` needs the `json` feature, which is not on, so bodies
  go as strings with a content-type header. `into_body().into_reader()` reads
  the event stream. A test that sets `HTTPS_PROXY` also needs
  `NO_PROXY=localhost,127.0.0.1`, or the ship is asked through the proxy.

## Types (`wine.rs`)

- `Wine` mirrors the pretty-printer's `wine`: `Noun`, `Void`, `Path`, `Type`,
  `Wall`, `Wool`, `Yarn`, `Mato(aura)`, `Core`, `Face`, `List`, `Pear` (a
  constant), `Bcwt` (a union), `Plot` (a tuple), `Stop(n)` (a reference into
  the table of recursive types), `Tree`, `Unit`, `Name`. A `Cape` is the table
  and the top.
- Maps, sets and mops all arrive as `%tree`. `Cape::entry` tells a map from a
  set by the entry being a pair faced `p`/`q` (a map) or `key`/`val` (a mop).
- `Cape::see` peels faces, names and references, picks the branch of a union
  that fits the value, and steps through a non-null unit. `Cape::fields`
  flattens a trailing unnamed tuple, so `[%known a b c]` shows three fields
  under its tag and not two.
- Keys and values print as Hoon literals. A key's faces are peeled first, so
  an entry is named `'/profile'` and not `url='/profile'`.

## The model (`model.rs`)

- One worker thread owns the `Ship`. One request is in flight at a time.
  Queued requests for columns no longer on screen are dropped before sending.
- A job runs `probe` → `ask` → `enqueue` → `dispatch`, and its answer runs
  `absorb` → `finish` → `deliver` → an `on_*` handler.
- Types are kept in `Model.capes`, keyed by host and expression, with their
  mug.
- Sizes: `PAGE = 120` rows; cell budgets `ROOT 64`, `FIELD 24`, `ITEM 24`,
  `KEY 12`, `VALUE 20`; `BLOB_PAGE = 8_192` bytes; `MAX_EVENTS = 2_000`.
- A crash worth remembering: drawing looped over a count of columns taken
  before the loop, and a click inside the loop shortened the path, so the next
  column indexed past it. It only happened on a click with two or more columns
  to the right, which no test click had made. A draw loop must not trust a
  length read before it handled input.

### Going to a key

- What is typed is read against the key's type (`key.rs`). Text becomes an
  atom sent as hex. Any other atom goes as `(literal 0x<bytes typed>)`, which
  the ship reads with `slay` under `mule`, so a literal it cannot read answers
  `1` instead of crashing.
- The ship goes down the tree by `gor` (`find-key`, one node per level). On a
  miss it looks at every node (`scan-key`), which is also how a `mop` is
  searched, since a `mop` keeps an order of its own.
- The answer is `0` for absent, `1` for unreadable, or the entry's axis and
  its row.

### Change detection

- Each column keeps the requests that filled it (`chunks`: the kind, the call,
  the mug of the answer). A refresh walks from the nearest root down the open
  columns, asking each chunk again with its mug.
- Where the answer differs, new rows are matched to old by name, keeping a
  row's id and its open children when it still fits (same steps, kind, axis
  and type). Changed and new rows are marked. A selection that has vanished is
  found again by name.
- A column that was loaded over several pages is asked again as one request of
  up to `WIDE = 1_200` rows. Found the hard way: with per-page checks, a
  change on a later page made the column fall back to its first page and
  report that nothing had changed.
- A change of type, a refresh that asks for types, or a source that is not a
  root falls back to a full reload.
- Watching polls every 2 seconds or four times the last check's duration,
  whichever is longer. Marks stay for `LINGER = 8 s`, because a mark that
  lasted one poll was gone before it could be read.

## Searching and counting (`model/query.rs`)

- `find` returns the rows of a list, map or set that pass tests on their
  fields. `tally` counts what the rows hold at a field. Both go through every
  row on the ship, in runs.
- A field path is compiled here into trails of axes, one for each branch of a
  union that has the field. A path cannot go into a list, a map or a set.
- A map is laid out with the jetted `~(tap in …)` and a run is
  `(scag step (slag offset items))`. The cursor is a row offset (`after`). An
  earlier version walked the tree with a cursor of its own, and its Hoon did
  not fit under the cap.
- `STEP = 8_000` rows per request, `LINKED_STEP = 400` for Peers and Chums.
  One call keeps asking until it is done, has its rows (50 by default, 200 at
  most), or `PATIENCE = 20 s` has passed, and then says how to go on.
- A test is held to its field's type before anything is sent, because the ship
  compares atoms and knows nothing of what they mean. A date against a
  duration, a bare word against a number, `has` on something that is not text,
  and `min`/`max` on a cell are refused with a sentence that says how to write
  the value.
- A tag may be written bare (`dead` for `%dead`). Anything that opens like a
  literal is read as one.
- A count of 20,000 rows came back as a list long enough to overflow the stack
  when it was dropped. `release()` unlinks it one link at a time.
- Without help a small model answered "none are dead" from the Peers listing,
  where every row reads `%known`. `look` now ends a listing with a hint that
  `tally` and `find` exist for it (`rows_hint`), and the system prompt says
  the same.
- Test shapes: `{"path": ["Peers"], "by": ["qos"]}` for `tally`, and
  `{"path": ["Peers"], "where": [{"at": ["qos"], "is": "%dead"}]}` for `find`.
  The key is `at`. `@key` stands for a map's key.

## The assistant (`chat.rs`)

- Each question carries a `<selection>` snapshot of what is selected (60 rows,
  3,000 characters) and, only if the page is already in memory, an excerpt of
  the documentation for it (2,500 characters). A follow-up about the same
  selection sends `unchanged="true"` in place of the snapshot.
- Tools run on a second connection, the scout: its own `Model`, login and
  thread, so a lookup never moves what is on screen. It forgets what it holds
  before each lookup so the answer is fresh. It refuses event logs and
  corrects a row name that is nearly right.
- A lookup returns up to 120 rows and 6,000 characters, 24,000 in all for one
  answer. Once a later question is asked, old lookups are cut to 300
  characters.
- On OpenRouter there are eight tool rounds (`ROUNDS`), then one more request
  with `tool_choice: "none"` so the model must answer.
- A model that cannot use tools is asked again without them, the panel says
  so, and the fact is remembered for that model.
- Changing the model flattens the history into text (`hand_over`), since one
  model's reasoning blocks and tool calls mean nothing to another.
- Stop sets a flag and drops the connection, and the window moves on at once.
- In an answer only links under `https://docs.urbit.org/` can be clicked.
  Others are shown as text with their address.

### What is sent and withheld

`withhold()` runs over the snapshot and every lookup:

- the value of any field or row named `symmetric-key`, `private-key`,
  `secret-key`, `access-key`, `api-key`, `secret`, `password`, `passcode`,
  `token`, `cookie` or `session-id`, or ending in `-` and one of those;
- the value of the HTTP headers `cookie`, `set-cookie`, `authorization` and
  `proxy-authorization`, and an `urbauth-…=` cookie wherever it appears;
- in Authentication, Connections and Channels, every `@uv`, cut to its first
  two groups;
- everything about a selection that is inside a secret, except where it is.

The first version sent Ames symmetric keys and Eyre session tokens to the
provider. A check against a real ship later found `session-id=0v…` still
getting through in Connections. Anything that adds a place or a new way of
printing a value should be checked the same way: read what the model is sent
with `--dump --ask`.

### OpenRouter

- Chat completions, streamed. Lines starting `:` are comments
  (`: OPENROUTER PROCESSING`). The stream ends with `data: [DONE]`.
- Tool calls arrive in pieces under `delta.tool_calls[]`, joined by `index`,
  with `finish_reason: "tool_calls"`. `tools` must be sent with every request.
- A reasoning model's `delta.reasoning_details` must be sent back unchanged in
  the assistant message while a tool loop is running.
- The last chunk carries `usage.cost` in dollars. A model priced `-1` is a
  router, and its price is unknown.
- An error before the stream starts is an HTTP status with
  `{"error": {"code", "message"}}`. One in mid-stream is a chunk with a
  top-level `error` and `finish_reason: "error"`.
- A model with no provider that takes tools answers 404, "No endpoints found
  that support tool use". An account whose privacy settings rule out all of a
  model's providers gets 404, "All providers have been ignored", which is why
  the notice reads "OpenRouter cannot run this model" and not "does not have".
- `GET /api/v1/models` needs no key. `GET /api/v1/key` checks a key for free.
- What a 401 means, from trying each case with made-up keys: "Missing
  Authentication header" is a bearer that does not start `sk-or-` (a quoted
  key, or a whole `export OPENROUTER_API_KEY=…` line pasted in); "User not
  found." is a well-formed key nobody holds; "No cookie auth credentials
  found" is no header at all; "Invalid API key: this is not an OpenRouter API
  key" is an Anthropic key. The settings dialog therefore picks the key out of
  whatever was pasted and warns about text that is not one.
- The default model is `anthropic/claude-fable-5.2`.
  `anthropic/claude-haiku-5.5` is cheap enough for test runs.

### Command-line assistants

All three run through one function, `follow()`, which starts the program,
reads its output a line at a time, and hands each line to a reader for that
program. They wait up to ten minutes (`CLI_PATIENCE`).

**The bridge (`bridge.rs`).** The inspector's own binary is the MCP server:
`ship-inspector --mcp <socket>` speaks MCP on its standard streams
(`initialize`, `ping`, `tools/list`, `tools/call`) and passes each call as one
line of JSON down a Unix socket to the running inspector, which runs it on the
scout. The socket lives in a folder of its own with mode 0700 under the
temporary directory, made for one question and removed after it.
`Bridge::room()` makes an empty folder beside it for an assistant that is to
be kept from the person's files. The tools are marked `readOnlyHint: true`,
which matters to Codex. On a system without Unix sockets the bridge cannot
open, so on Windows only OpenRouter works; the blind mode that would have run
there was removed with the old code.

Each program has two modes. Shut is the default: the ship's tools and as
little else as the program allows. "Use my setup" (`own_setup` and `folder` in
the settings file) runs it in a folder the person chose, with their own
instructions, skills and servers, under their own permission settings.

**Claude Code** (2.1.339).

```
claude --print --verbose --no-session-persistence --output-format stream-json
       --permission-prompts none --mcp-config '{"mcpServers": {"ship": …}}'
       --allowedTools mcp__ship__look,mcp__ship__find,mcp__ship__tally
shut:  --tools "" --strict-mcp-config --disable-slash-commands --system-prompt …
own:   --append-system-prompt …        (run in the chosen folder)
```

- `--permission-prompts none` refuses whatever would have asked.
  `--tools ""` removes the built-in tools and keeps the MCP ones.
  `--strict-mcp-config` leaves out the person's own servers.
- Its `init` event was read to check this: shut mode has the three ship tools
  and no skills; own mode has those, the built-in tools, and the person's own
  servers and skills, with permission mode `default`.
- A message whose model is `<synthetic>` is the program talking, not the
  model, and is skipped. Without that a failed login was reported twice.
- Text arrives a message at a time, not a token at a time. No cost is shown.

**Codex** (codex-cli 0.156.1).

```
codex exec --json --ephemeral --skip-git-repo-check
      -c 'mcp_servers.ship.command="…"' -c 'mcp_servers.ship.args=["--mcp","…"]'
shut: --sandbox read-only --ignore-user-config --ignore-rules
      --disable shell_tool --disable unified_exec --disable apps --disable plugins
      -c 'web_search="disabled"'       (run in an empty folder)
own:  (run in the chosen folder)
```

- `-c` values are TOML. A JSON string or array is valid TOML, so they are
  written with `json!`.
- `codex exec` refuses anything that needs approval instead of asking. An MCP
  tool without `readOnlyHint` fails with "interactive approval is unavailable
  in exec mode". A command that needs more than the sandbox allows comes back
  with `exit_code: null`. Tools marked read-only run without asking.
- The read-only sandbox still runs commands and reads any file. It stops
  writes and the network. So shut mode turns the shell off altogether.
- `apps` and `plugins` are on by default even with `--ignore-user-config`, so
  both are disabled by name.
- **An unknown name after `--disable`, or an unknown `-c` key, is a hard
  error.** If a later Codex renames one of these, shut mode will fail to start
  rather than run open. That is the right way round, but it will look like a
  bug when it happens.
- `--ephemeral` keeps no session, checked by the dates in Codex's sessions
  folder. `--skip-git-repo-check` is there because the folder may not be a
  repository.
- The instructions go at the top of the prompt on standard input. No flag
  for a system prompt was looked for.
- Events: `item.completed` with an `item.type` of `agent_message`,
  `mcp_tool_call`, `command_execution`, `reasoning`, `todo_list`, `error`,
  `file_change` or `web_search`; then `turn.completed` or `turn.failed`. A
  top-level `error` is also sent for a passing "Reconnecting… n/5", so it only
  counts as the failure if the turn does not complete after it.

**Antigravity** (`agy` 1.5.15).

- `agy --settings` rejects an MCP servers key, and `agy mcp add` writes the
  saved configuration, which is not ours to change. `agy acp` takes servers
  for one session, so the inspector speaks the Agent Client Protocol to it:
  `initialize`, then `session/new` with `cwd`, `mcpServers` and the
  instructions under `_meta.antigravity.systemPrompt.append`, then
  `session/prompt`.
- Text arrives as `session/update` notifications (`agent_message_chunk`). It
  asks leave with `session/request_permission`, which the inspector answers
  `allow_once` for the ship's tools and `reject_once` for anything else.
- The ship's tools go by two names, `mcp_ship_look` and `call_mcp_tool` with
  `ServerName: "ship"`. The first real run refused its own lookup because only
  the first name was known.
- **A refusal ends its turn with nothing said.** The inspector then sends one
  more prompt telling it the thing was refused and to go on (`NUDGE`), at most
  three times, and reports what it was refused if it never answers.
- It asks leave to run a command, to read a file outside its folder, and to
  use an MCP tool. It does not ask before searching the web, or before reading
  and writing inside its folder. That is why shut mode gives it an empty
  folder, and why the settings text for it says to pick a folder that can be
  restored. Asking it for a stricter mode over the protocol changed nothing.
- It keeps every question as a conversation in its history and caches the
  tools' descriptions in its data folder. The inspector cannot stop that, the
  README says so, and testing leaves conversations behind.
- It exits a fraction of a second after its input closes.

## Documentation panel (`docs.rs`)

- Every page of docs.urbit.org is served as Markdown at `<page>.md`, and
  `llms.txt` lists the pages.
- A page ends with a rule and a heading "Agent Instructions", boilerplate
  addressed to language models. It is cut off and never acted on.
- Headings carry anchors (``## `$qos` <a href="#qos" id="qos"></a>``). Some
  lower headings have none.
- Pages are fetched while the program runs and kept in memory only, on a
  thread of their own, with certificate checks always on. Only addresses from
  the model's own table, or links found in a page on the same site, are ever
  requested, so nothing about the ship is sent. Nothing is fetched while the
  panel is closed.
- Topics for a selection are tried deepest first. A guess that a face is named
  after its type is dropped once the page is loaded and has no such section.
- The assistant's answers are drawn with the same block renderer, which knows
  headings, paragraphs, list items and code. Bold and tables are not drawn.

## The window (egui 0.38)

- The app implements `App::ui(&mut self, ui, frame)`, which replaced `update`.
  Panels are `Panel::left/right/top/bottom(id).show(ui, …)` and nest.
- Renames from older egui that cost time: `wants_keyboard_input` →
  `text_edit_focused`, `ui.id()` → `ui.scope_id()`, `Id::new` → `Id::unique`,
  `ColorImage.size` → `resolution()`, `.pixels` → `.pixels()`, scroll
  `state.offset` → `clamped_offset()`.
- A bottom panel sizes itself to its content.
  `ui.expand_to_include_rect(rect)` at the top holds it to the size asked for.
- `TextEdit::frame(…)` makes `.margin(…)` do nothing. Padding goes in the
  frame's `inner_margin`.
- The wgpu renderer keeps no mipmaps, so the icon is halved on the CPU before
  it is drawn small.
- egui panics on a configured font it cannot parse. Fonts it finds for itself
  only warn.
- `Response::has_focus()` is false while the window does not have the
  system's focus, which under Xvfb is always. The screenshot runs set
  `raw.focused` in `raw_input_hook` so `--type` can press Return.

### Fonts and the icon

- The `egui-system-fonts` crate targets egui 0.36 and cannot take a 0.38
  context. Its lookup also reaches Arial before San Francisco on a Mac. eframe
  already brings in `fontique`, so `fonts.rs` asks that for the system's
  interface and monospace faces.
- On macOS the interface font is the hidden `.SF NS`, which fontique finds by
  reading the system's font folder. On Linux the names `system-ui` and
  `monospace` go through fontconfig.
- `assets/icon.png` is 512 pixels square. On macOS the window icon is padded
  by 3/32 so it matches its neighbours in the Dock. The app bundle's icon set
  is made in the release workflow from `packaging/macos/icon.png`.

## Testing

### A ship to test against

- A fake `~zod` on a spare port: `urbit -t -p <ames port> --http-port <port> zod`,
  run in the background. Booting it from a pill that includes the `%groups`
  desk gives agents wrapped with negotiate and verb to test against.
- Run the inspector with `SHIP_URL` and `SHIP_CODE` set, and with `HOME` and
  `XDG_CONFIG_HOME` pointed at a scratch folder, so the real settings file is
  not read or written. **Never `git commit` from a shell with `HOME`
  overridden**: git cannot find who is committing.
- Useful data on such a ship: `Peers` (a handful of rows, some `%dead`, some
  `%unborn`); `Desks|%base|hit|1|q`, a map from path to hash with several
  hundred entries, good for paging and key lookup; `Timers`, which change
  every two minutes because Ames re-arms them; `Connections`, which holds
  session tokens and so tests what is withheld.
- A ship left running in a background task dies between sessions. Check for a
  live process before starting another on the same pier.

### Without a window

The README lists the flags. Recipes that proved useful:

- One tool, no model: `--dump --tool tally '{"path": ["Peers"], "by": ["qos"]}'`.
- Change detection:
  `--dump --select 'Apps|hood' --query '[now=now.bowl our=our.bowl eny=eny.bowl]' --refresh`
  marks `now` and `eny` and leaves `our`.
- A change deep in a tuple:
  `--query '[a=[b=[c=now.bowl d=7] e=8] f=(gulf 1 300)]' --then 'a|b|c' --refresh`.
- A change on a later page of a list needs `--more` before `--refresh`.
  Leaving it out looked like a bug once. List rows are named by index without
  padding (`f|5`).
- A large set made on the spot:
  `--select 'Apps|hood' --query '(silt (gulf 1 300))'`.
- Pictures: `xvfb-run -a -s "-screen 0 1400x900x24" ship-inspector --size 1400x900 --screenshot out.png …`.
  `WINIT_X11_SCALE_FACTOR=2` on a 2800x1800 screen gives a picture at twice
  the scale. Mesa prints warnings about DRI3 that mean nothing.
- `--click X,Y` clicks after `--wait`, so a row that takes time to appear can
  be clicked. Points move when the toolbar changes, so find them from a
  picture first. In a 1400x900 window the assistant's button was at 1171,23
  and, with the panel open, settings at 1377,23. The settings dialog only
  appears if the panel was opened first.
- Verb events for an Events picture: a small script that subscribes to an
  agent's path over an Eyre channel and leaves again, a few times.

### Testing the command-line assistants

- A real run is slow and costs the person's subscription, so most testing used
  a stand-in: a script named `claude` put first on `PATH`, which reads
  `--mcp-config`, starts the server it names, makes the tool calls a test asks
  for (through an environment variable) and prints stream-json as Claude Code
  does. Switches made it fail, hang, or print stray text. The stand-in sends
  tool names with the `mcp__ship__` prefix, as the real one does.
- For Antigravity, a short Python client of `agy acp` that printed every
  message was how its protocol and its permission requests were learned. For
  Codex, the events were read from `codex exec --json` saved to a file, with a
  throwaway MCP server offering one tool that was not read-only, to see a
  refusal.
- These scripts were kept in a scratch folder and are not in the repository.
- Checked against the real programs and a live ship: Codex shut (about 10 s,
  one tool call, right answer, and "no shell" when asked to run a command);
  Codex with its own setup (used its shell and `tally`); Antigravity shut
  (about 25 s, right answer); Antigravity with its own setup and a refused
  command (the nudge, then an answer using a file read and `tally`). No socket
  folders were left behind.
- After any change here, look for leftovers: `ls /tmp/si-*`.

### Old against new

To check that a rewrite changes nothing, build `main` in a second worktree
with its own `CARGO_TARGET_DIR`, run the same `--dump` cases through both
binaries, and compare the output without the `last request:` line. The
rewrite of the Hoon was checked this way. Pointing `CARGO_TARGET_DIR` at
another tree's folder can report "fresh" without compiling, so let the first
build run in full.

### The README's pictures

Taken at the default window size on a 1400x900 screen, with a settings folder
that holds no key:

- peer: `--theme light --select 'Peers|~fen|qos'`
- app state: `--theme dark --select 'Apps|chat|State'`
- commit: `--theme dark --select 'Desks|%base|hit|1'`
- events: light theme, `--no-inspector --select 'Apps|contacts|Events' --wait 7`
  with a click on an event, while a script makes events
- assistant: a real question to a cheap model with `--ask`, in a 1180x700
  window

A picture must not show a key or a path that names the person's home folder.

## Building and releasing

- `.github/workflows/release.yml` runs on a tag `v<version>` and by hand. The
  README describes what it makes. Actions are pinned by commit.
- Locally the release profile keeps debug information and the binary is over
  200 MB. The workflow sets `CARGO_PROFILE_RELEASE_DEBUG=false` and strips.
- The macOS job checks for its five secrets first and stops if one is
  missing. **This repository has none of them yet**, so a run by hand shows
  the macOS job as failed for that reason and no other. The Linux job is
  fine.
- Signing and notarizing have therefore never run. Expect to fix something
  the first time they do.
- The certificate to make is **Developer ID Application**. The `.p12` has to
  be exported from the keychain that made the signing request. Apple never
  holds the private key, so the account owner cannot download it later.
- A workflow can be run by hand only once its file is on the default branch.
- There is no Apple SDK on the Linux machine this was written on, so a Mac
  build means a GitHub runner. One takes about five minutes.

### A Mac build without the secrets

Used twice to hand over a build for testing:

1. Branch `build/macos-unsigned` from `main`.
2. In `release.yml`: add `branches: [build/macos-unsigned]` under `push`; put
   `if: false` on the Linux job and on the steps "Check the signing secrets",
   "Import the certificate", "Sign" and "Notarize"; and add a step after
   "Sign":

   ```yaml
   - name: Sign ad hoc
     run: |
       codesign --force --sign - "$APP"
       codesign --verify --strict --verbose=2 "$APP"
   ```

3. Commit it with a subject that says it is not for merging, and push the
   branch.
4. `gh run watch <id> --exit-status`, then
   `gh run download <id> --name macos-arm64`.
5. Delete the branch, on GitHub and locally.

The result is signed ad hoc, so Gatekeeper refuses it until
`xattr -dr com.apple.quarantine "Ship Inspector.app"` has been run.

## Traps

- A draw loop that reads a length, then handles a click that changes it.
- Sending a model what is on screen without reading it first for secrets.
- A test that passes because the test asked the wrong thing: a missing
  `--more`, a `find` test keyed `field` instead of `at`, a stand-in fed tool
  names without their prefix. Each was taken for a bug in the program.
- A model given only a listing will answer from the listing.
- A program that fails closed will look broken when its flags are renamed.
- GitHub detects a licence some time after the push. A 404 from the licence
  API straight away means nothing.
- `git rev-parse --short a b` fails with "Needed a single revision" and stops
  an `&&` chain. Ask for one at a time.
- `strings | grep` misses text with an ellipsis character in it. `grep -a`
  finds it.

## Open

- **Claude Code has not answered a real question through the bridge.** Its
  flags and the MCP handshake were checked against the real program's `init`
  event, and the answer path with a stand-in. A run with a signed-in
  `claude`, in both modes, is still owed.
- **The bridge has not run on a Mac.** The path of a Unix socket is limited to
  about 104 bytes there. The path is kept short, but it should be seen
  working.
- **The Apple secrets are missing**, so no signed build and no release.
- **Windows** has no bridge and has never been built. A named pipe would be
  the way if anyone needs it.
- Codex's shut mode depends on four feature names and one configuration key
  (see above). A release of Codex that renames one will stop it starting.
- Antigravity keeps conversations and cannot be told not to.
- The command-line assistants show no cost and do not stream by the token.
- Answers do not draw bold or tables.
- The two clippy warnings.

## Not built

From a list of ways to ask the ship a question instead of for a page. Going
to a key, change detection, and the search and count tools came from it.
These did not:

- **A size map.** Where an agent's state is heavy, by cell count for each
  field. Nothing answers that today. It walks the whole state, so it needs the
  same run-and-resume as `find`.
- **An incremental mirror.** Take change detection down the whole tree and
  keep a local copy that syncs only what differs, so search and "what changed
  in the last five minutes" run here. The largest payoff and the largest
  build. A first sync of a huge state is the naive approach in slow motion, so
  it would be per subtree and by choice.
- **A helper agent on the ship.** The same slices served as scries: no Hoon
  parsed per request, no cap on the query, changes pushed over a subscription.
  It gives up "nothing is installed", so it would be used when present with
  `%dbug` as the fallback, and it is Hoon to maintain and distribute.
- **A snapshot.** One jammed export of an agent's state, read offline: full
  search, a diff of two snapshots, and no load on the ship afterwards. One
  large jam can cost a big ship seconds and memory, so it would be by choice.
- Smaller: an evenly spaced sample and the range of keys for a big container,
  alongside `tally`; refreshing an app only after a verb event shows it did
  something.
