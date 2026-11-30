# Venu plugins

A Venu plugin is a folder with a `plugin.json` and an entry script. Venu runs
the script, hands it a JSON request on stdin, and draws whatever JSON it writes
back. Plugins never draw: they describe a pill, a pod, a panel of widgets and an
optional toast, and Venu renders that in its own theme and language. That is why
a plugin looks native in every theme and cannot forge Venu's chrome.

Two working examples live in [`examples/plugins/`](../examples/plugins):
`system-pulse` (POSIX shell) and `weather-demo` (Python 3).

For a step-by-step walkthrough written in Turkish, see
[PLUGIN_GUIDE.md](PLUGIN_GUIDE.md).

## Folder layout

```
~/.config/venu/plugins/<id>/          # user plugins ($XDG_CONFIG_HOME is honoured)
/usr/share/venu/plugins/<id>/         # packaged plugins, lower priority
├── plugin.json                       # manifest, required
└── run.sh                            # entry script, must be executable
```

Discovery looks at the immediate subdirectories of each folder, in that order:
a user plugin shadows a packaged plugin with the same id. A directory without a
`plugin.json` is ignored silently; one whose manifest, entry or settings are
unusable is skipped with a line on stderr. Scaffold a starter with
`venu --plugins new <id>`.

## `plugin.json`

```json
{
  "api_version": 1,
  "id": "system-pulse",
  "name": { "en": "System Pulse", "tr": "Sistem Nabzı" },
  "version": "1.0.0",
  "description": "Uptime, load and root disk usage.",
  "icon": "stats",
  "entry": "run.sh",
  "mode": "poll",
  "interval_secs": 5,
  "timeout_ms": 2000,
  "capabilities": ["slide", "pod", "actions"],
  "preferred_width": 360,
  "preferred_height": 300,
  "settings_schema": []
}
```

| Field | Required | Default | Notes |
|---|---|---|---|
| `api_version` | yes | — | Must be `1`. Any other value is rejected. |
| `id` | yes | — | `[a-z0-9_-]{1,48}`. It is also the directory name. |
| `name` | yes | — | A string, or `{"en": "...", "tr": "..."}`. |
| `version` | no | `""` | Free-form, shown in Settings. |
| `description` | no | — | Same two shapes as `name`. |
| `icon` | no | — | An [`IconKind`](#icons) name, e.g. `"stats"`. |
| `entry` | yes | — | Path relative to the plugin folder. Absolute paths, `..` and empty segments are refused. |
| `mode` | no | `"poll"` | `poll`, `push` or `daemon`. |
| `interval_secs` | no | `60` | Clamped to `1..=86400`. |
| `timeout_ms` | no | `3000` | Clamped to `500..=10000`; the child is killed at the deadline. |
| `capabilities` | no | `[]` | Any of `slide`, `pod`, `actions`, `toast`. |
| `preferred_width` / `preferred_height` | no | — | Pixel hints for the panel, not a guarantee. |
| `settings_schema` | no | `[]` | Rows Settings renders for the plugin. |

### `settings_schema`

Each row is `{"key", "label", "kind", "default"}`. `kind` is tagged:

```json
[
  { "key": "city",  "label": "City",  "kind": { "kind": "text" },  "default": "Istanbul" },
  { "key": "units", "label": "Units", "kind": { "kind": "select", "options": ["metric", "imperial"] }, "default": "metric" },
  { "key": "days",  "label": "Days",  "kind": { "kind": "number", "min": 1, "max": 7 }, "default": 3 },
  { "key": "alerts","label": "Alerts","kind": { "kind": "bool" },  "default": true }
]
```

The saved answers arrive in the request's `settings` object, keyed exactly as
declared, so a plugin only ever sees its own keys.

## Where a plugin shows up

A plugin that declares the `slide` capability and answers with a `pill` joins
the notch's carousel: scroll the notch (or press ←/→ while it is open) past the
last built-in slide and the plugin face comes next, wrapping back to the first
built-in slide from there. The resting pill shows the plugin's `pill`, the open
panel shows its `panel`, and a split pill keeps the resting face for its own
segments — the plugin then only owns the open panel. A plugin that has not
answered yet stays out of the carousel, so an empty face is never seated.

Buttons and list rows in the panel come back as `action` requests, exactly as
declared. When a plugin fails, the panel shows the failure card with two
buttons Venu itself answers: **Retry** runs it again immediately, and **Disable**
adds its id to `plugins.disabled_ids` and saves the config.

## Modes
- **`poll`** — Venu runs the entry once per `interval_secs`, writes a `render`
  request on stdin and reads one response from stdout. This is the normal mode
  and the one both examples use.
- **`push`** — the plugin runs on its own and posts replies; Venu does not poll
  it. The fresh data arrives as an HTTP POST of the same response JSON:
  - over the Unix socket `$XDG_RUNTIME_DIR/venu-agent.sock` (owner-only, `0600`,
    no token needed):
    ```bash
    curl --unix-socket "$XDG_RUNTIME_DIR/venu-agent.sock" \
         -X POST http://localhost/plugin/weather-demo \
         -H 'Content-Type: application/json' \
         -d '{"api_version":1,"pill":{"title":"Weather","badge":"21°"}}'
    ```
  - or over TCP `127.0.0.1:18923`, which **requires** the token from
    `$XDG_RUNTIME_DIR/venu-webhook.token`:
    ```bash
    curl -X POST http://127.0.0.1:18923/plugin/weather-demo \
         -H "X-Venu-Token: $(cat "$XDG_RUNTIME_DIR/venu-webhook.token")" \
         -H 'Content-Type: application/json' \
         -d '{"api_version":1,"pill":{"title":"Weather","badge":"21°"}}'
    ```
  The id in the path must pass the same `PluginId` rules as the manifest.
- **`daemon`** — a long-lived process Venu supervises instead of restarting per
  interval; it reports through the same push endpoint.

## Protocol

Venu writes one JSON object to the plugin's stdin:

```json
{
  "api_version": 1,
  "event": "render",
  "settings": { "city": "Istanbul", "units": "metric" },
  "lang": "en",
  "theme": "dark"
}
```

A button or list row produces an action instead:

```json
{ "api_version": 1, "event": "action", "action_id": "refresh", "payload": null,
  "settings": {}, "lang": "tr", "theme": "dark" }
```

The plugin answers with one JSON object on stdout. Every field but
`api_version` is optional, so a plugin that only contributes a pod never has to
describe a panel:

```json
{
  "api_version": 1,
  "status": "ok",
  "pill": { "title": "System", "subtitle": "load 0.42", "icon": "stats", "badge": "73%" },
  "pod": { "label": "0.42 load", "icon": "stats", "progress": 0.73, "active": false },
  "panel": [
    { "type": "heading", "text": "System pulse" },
    { "type": "row", "gap": 12, "children": [
      { "type": "metric", "label": "Load 1m", "value": "0.42" },
      { "type": "metric", "label": "Disk /", "value": "73", "unit": "%" }
    ] },
    { "type": "progress", "label": "Root disk", "fraction": 0.73 },
    { "type": "button", "id": "refresh", "label": "Refresh", "icon": "refresh", "style": "accent" }
  ],
  "toast": { "title": "Rain", "body": "Take an umbrella", "duration_ms": 4000 }
}
```

`status` is `"ok"`, `"loading"` or `{"error": "message"}`. A plugin that reports
an error keeps its last good snapshot on screen; a plugin that exits non-zero or
writes invalid JSON counts as a failure.

`pill` is the resting face (`icon`, `title`, `subtitle`, `badge`, optional
`accent` as linear RGBA in `0..=1`). `pod` is the satellite (`icon`, `label`,
`progress` in `0..=1`, `active`). `toast` needs the `toast` capability.

## Widget IR

Nodes nest through `row` and `column`; a leaf paints itself and never positions
its siblings, so layout stays in Venu's hands.

| `type` | Fields | Notes |
|---|---|---|
| `heading` | `text` | Section title. |
| `text` | `text`, `muted` (default `false`) | A paragraph. |
| `metric` | `label`, `value`, `unit` (optional) | The panel's main unit of information. |
| `progress` | `label`, `fraction` | `fraction` is clamped to `0..=1`. |
| `row` | `children`, `gap` (optional) | Horizontal layout. |
| `column` | `children`, `gap` (optional) | Vertical layout. |
| `button` | `id`, `label`, `icon` (optional), `style` (optional) | Sends `event: "action"` with this `id`. |
| `list_item` | `title`, `subtitle`, `trailing`, `action_id` (all optional but `title`) | A tappable row. |
| `badge` | `text`, `tone` (optional) | `neutral`, `accent`, `success`, `warning`, `danger`. |
| `divider` | — | A hairline. |

Button `style` is `default`, `accent` or `danger`.

### Icons

`icon` fields take one of Venu's built-in names (snake_case is accepted too; an
unknown name draws nothing rather than failing):

```
mic-on  mic-off  sound-on  sound-off  moon  keep-awake  settings  pin  unpin
pointer  chevron-left  chevron-right  close  power  open-external  copy  link
folder  file  trash  add  clipboard  prev-track  next-track  play  pause
music-note  refresh  bell  clock  calendar  timer  stats  sparkle  check
```

## CLI

```bash
venu --plugins list                  # installed plugins: id, version, mode, state, folder
venu --plugins reload                # ask the running overlay to re-scan the folders
venu --plugins enable weather        # switch a plugin on  (config + best-effort reload)
venu --plugins disable weather       # switch a plugin off (config + best-effort reload)
venu --plugins new my-plug           # scaffold ~/.config/venu/plugins/my-plug/
```

`enable`/`disable` rewrite `plugins.disabled_ids` in `~/.config/venu/config.json`
atomically and only reach for the overlay when one is running; a stopped Venu
picks the change up on its next start. `new` refuses to overwrite an existing
plugin folder and writes an executable `run.sh` (mode `0755`).

After editing a plugin by hand, `venu --plugins reload` is enough — no restart.

## Security and resource limits

Venu treats plugin output as untrusted input:

- **Ids** are `[a-z0-9_-]{1,48}` — no separators, no dots, no uppercase — so an
  id can never escape its folder, and the id in `POST /plugin/<id>` is validated
  the same way.
- **Entry points** are resolved with `canonicalize` and must stay inside the
  plugin's own directory and be a regular file. A manifest cannot point Venu at
  `/usr/bin/curl`.
- **Environment** is cleared. The child sees `PATH`, `HOME`, `XDG_CONFIG_HOME`,
  `XDG_RUNTIME_DIR`, plus `VENU_PLUGIN_ID`, `VENU_PLUGIN_DIR` and `VENU_LANG`.
  Its working directory is the plugin folder.
- **Time**: a run is killed at `timeout_ms` (`500..=10000`, default `3000`).
- **Output**: at most **256 KiB** on stdout and **8 KiB** on stderr per run.
  Over the cap is an error, not something to parse.
- **Failures** back off at 5 s, 15 s, 60 s, then 300 s while the last good
  snapshot stays on screen.
- **Paused while locked**: the host stops polling when the session is locked
  (`PluginHost::set_paused`) and resumes afterwards.
- Plugins run as your user with your permissions. Venu cannot sandbox a shell
  script further than the points above, so install plugins you trust.

## Testing a plugin

A plugin is a normal program: feed it a request and read the reply.

```bash
echo '{"api_version":1,"event":"render"}' | examples/plugins/system-pulse/run.sh
echo '{"api_version":1,"event":"render","settings":{"city":"Ankara","units":"metric"}}' \
  | examples/plugins/weather-demo/run.py
```

Both commands print a single `PluginResponse` object. If the output parses as
JSON but nothing appears in the notch, check `venu --plugins list` for
`disabled`, then `journalctl --user -u venu -f` for the manifest rejection line.
