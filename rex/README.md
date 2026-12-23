# Rex

The Rex custom UI runs Eukhe's studio layout (`eukhe --rex`) in a pane and
adds Rex command-palette actions for sessions, the context window, the model
hub, slash commands, clipboard images and prompts.

## Install the Rex integration

`eukhe rex install` writes `eukhe.lua` to the Rex config directory: the
directory of `$REX_CONFIG`, else `$XDG_CONFIG_HOME/rex`, else
`~/.config/rex`. `eukhe rex install --dir <DIR>` writes to another directory.

Add one line to the Rex configuration file:

```lua
require("eukhe")
```

Load it:

```sh
rex config reload
```

`eukhe rex lua` prints the same Lua to stdout. The file is `rex/eukhe.lua`.

## Actions

Every action appears in the Rex command palette under **Eukhe** and runs
from the CLI as `rex do <name>`.

| Action | Key | Effect |
| --- | --- | --- |
| `eukhe_open` | `alt+cmd+e` | Split the focused pane and start `eukhe --rex` in its working directory. |
| `eukhe_attach` | `alt+shift+cmd+e` | Pick a session from `eukhe list --all --json`, with status, model, working directory and context usage on each row, then open `eukhe attach <id> --rex` in a split. |
| `eukhe_context` | `alt+cmd+c` | Send `/context` to the focused Eukhe pane: tokens, cost and context usage for the agent and sub-agents. |
| `eukhe_model` | `alt+cmd+m` | Send `/model` to the focused Eukhe pane: the model hub. |
| `eukhe_commands` | `alt+cmd+p` | Pick an Eukhe slash command and send it to the focused Eukhe pane; ask for its arguments when the command takes any. |
| `eukhe_paste_image` | `alt+cmd+v` | Send Eukhe's image paste key (`ctrl+v`) to the focused Eukhe pane so the clipboard image attaches to the draft. |
| `eukhe_prompt` | `alt+cmd+s` | Ask for a line of text and send it to the focused Eukhe pane. |

The pane actions require the focused block's foreground process to be
`eukhe`; another program in focus fails the action with
`eukhe: focus an eukhe pane first`. `eukhe --rex` reports run state with the
Program Status Protocol (OSC 7501), which Rex shows on tabs and session
pickers.

## Customize

`rex.bind` and `rex.unbind` set the keys; the defaults are at the end of
`rex/eukhe.lua`. The actions are in the palette without a key.

```lua
rex.unbind("alt+cmd+c")
rex.bind("alt+cmd+k", "eukhe_context")
```

`eukhe_paste_image` sends `ctrl+v` because Eukhe's `app.clipboard.pasteImage`
binding defaults to `ctrl+v`. A different Eukhe binding needs the byte in
`eukhe_paste_image` changed to match.

## Limits

- Clipboard image reading happens on the machine running Eukhe (the Rex
  server host); a remote server reads that host's clipboard.
- The Rex custom UI is the command palette (`rex.ui.input`, `rex.ui.pick`)
  and terminal output. The transcript stays in Eukhe's studio layout.
- The actions that start Eukhe or list sessions need `eukhe` on the `PATH`
  of the machine running the Rex configuration.
