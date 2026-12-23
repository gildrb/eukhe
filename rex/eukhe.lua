-- Eukhe in Rex: the studio layout (`eukhe --rex`) in a pane, and the
-- command-palette actions around it. Rex loads this file from its
-- configuration file (`require("eukhe")`); `eukhe rex install` writes it
-- there. See rex/README.md for the actions, keys and limits.

local terminal = "com.superlogical.terminal"

local function trim(text)
  return (text:gsub("^%s+", ""):gsub("%s+$", ""))
end

-- Cut `text` to `limit` bytes without splitting a UTF-8 character.
local function clip(text, limit)
  if #text <= limit then
    return text
  end
  if utf8 and utf8.offset then
    local cut = utf8.offset(text, limit + 1)
    if not cut then
      return text
    end
    return text:sub(1, cut - 1) .. "..."
  end
  local cut = limit
  while cut > 0 do
    local byte = text:byte(cut + 1)
    if byte == nil or byte < 0x80 or byte >= 0xC0 then
      break
    end
    cut = cut - 1
  end
  return text:sub(1, cut) .. "..."
end

local function first_line(text)
  if type(text) ~= "string" then
    return nil
  end
  local line = text:match("^%s*([^\r\n]*)")
  if line == nil then
    return nil
  end
  line = trim(line)
  if line == "" then
    return nil
  end
  return line
end

-- `999`, `128K`, `1.3M`, `1M`, `2B`.
local function format_count(count)
  local function scaled(value, unit)
    local text = string.format("%.1f", value)
    if text:sub(-2) == ".0" then
      text = text:sub(1, -3)
    end
    return text .. unit
  end
  if count >= 1000000000 then
    return scaled(count / 1000000000, "B")
  end
  if count >= 1000000 then
    return scaled(count / 1000000, "M")
  end
  if count >= 1000 then
    return scaled(count / 1000, "K")
  end
  return string.format("%d", count)
end

local function context_detail(usage)
  if type(usage) ~= "table" then
    return nil
  end
  local tokens = usage.tokens
  local window = usage.contextWindow
  local percent = usage.percent
  local text = nil
  if type(percent) == "number" then
    text = string.format("%.1f%%", percent)
  end
  if type(tokens) == "number" and type(window) == "number" and window > 0 then
    local ratio = format_count(tokens) .. "/" .. format_count(window)
    text = text and (text .. " " .. ratio) or ratio
  end
  if text == nil then
    return nil
  end
  return "ctx " .. text
end

local function model_name(session)
  local model = session.model
  if type(model) ~= "table" then
    return nil
  end
  local provider = type(model.provider) == "string" and model.provider or nil
  local id = type(model.id) == "string" and model.id or nil
  if id == nil then
    return provider
  end
  if provider == nil or id == provider or id:sub(1, #provider + 1) == provider .. "/" then
    return id
  end
  return provider .. "/" .. id
end

local function session_title(session)
  for _, field in ipairs({ "sessionName", "name" }) do
    local value = session[field]
    local text = type(value) == "string" and trim(value) or ""
    if text ~= "" then
      return clip(text, 72)
    end
  end
  local first = first_line(session.firstMessage)
  if first ~= nil then
    return clip(first, 72)
  end
  return session.id or session.activeSessionId or session.sessionId
end

local function session_item(session)
  local id = session.activeSessionId or session.id or session.sessionId
  if type(id) ~= "string" or id == "" then
    return nil
  end
  local subtitle = {}
  if type(session.activity) == "string" then
    subtitle[#subtitle + 1] = session.activity
  end
  local model = model_name(session)
  if model ~= nil then
    subtitle[#subtitle + 1] = model
  end
  if type(session.cwd) == "string" then
    subtitle[#subtitle + 1] = session.cwd
  end
  return {
    id = id,
    title = session_title(session) or id,
    subtitle = #subtitle > 0 and table.concat(subtitle, " | ") or nil,
    icon = "terminal",
    detail = context_detail(session.contextUsage),
  }
end

local function load_sessions()
  local listed, exec_error = rex.exec({ "eukhe", "list", "--all", "--json" })
  if listed == nil then
    error("eukhe: " .. tostring(exec_error), 0)
  end
  if not listed.ok then
    local reason = trim(listed.stderr or "")
    if reason == "" then
      reason = "exit " .. tostring(listed.code)
    end
    error("eukhe: eukhe list failed: " .. reason, 0)
  end
  local decoded, decode_error = rex.json.decode(listed.stdout)
  if type(decoded) ~= "table" then
    error("eukhe: bad session list: " .. tostring(decode_error or "no document"), 0)
  end
  return decoded.sessions or {}
end

local function terminal_call(ctx, method, args)
  if type(ctx.block_id) == "string" then
    args.block_id = ctx.block_id
  end
  return rex.block.call(terminal, method, args)
end

-- The focused terminal's working directory; percent-decodes a file:// URL.
local function cwd_of(ctx)
  local pwd = terminal_call(ctx, "pwd", {})
  if type(pwd) ~= "table" or type(pwd.pwd) ~= "string" then
    return nil
  end
  local path = pwd.pwd:gsub("^file://", "")
  path = path:gsub("%%(%x%x)", function(hex)
    return string.char(tonumber(hex, 16))
  end)
  return path
end

local function open_split(argv, cwd, label)
  local options = { command = argv, shell = "none" }
  if cwd ~= nil then
    options.cwd = cwd
  end
  local result, err = rex.session.new_split({
    direction = "horizontal",
    focus = true,
    layout = rex.layout.block({
      flavor = terminal .. ".shell",
      options = options,
      label = label,
    }),
  })
  if result == nil then
    error("eukhe: could not open a pane: " .. tostring(err or "no result"), 0)
  end
  return result
end

local function is_eukhe_process(info)
  if type(info) ~= "table" then
    return false
  end
  for _, field in ipairs({ "name", "argv0", "path", "invoked_path" }) do
    local value = info[field]
    if type(value) == "string" then
      local name = value:match("([^/\\]+)$") or value
      if name == "eukhe" or name == "eukhe.exe" then
        return true
      end
    end
  end
  return false
end

local function focused_block_is_eukhe(ctx)
  local info = terminal_call(ctx, "process", {})
  if type(info) ~= "table" then
    return false
  end
  if info.foreground ~= nil then
    return is_eukhe_process(info.foreground)
  end
  return is_eukhe_process(info.child)
end

local function require_eukhe_pane(ctx)
  if not focused_block_is_eukhe(ctx) then
    error("eukhe: focus an eukhe pane first", 0)
  end
end

local function write_to_focused(ctx, data)
  local result, err = terminal_call(ctx, "write", { data = data })
  if result == nil then
    error("eukhe: could not write to the focused pane: " .. tostring(err or "no result"), 0)
  end
  return result
end

local function send_command(ctx, line)
  require_eukhe_pane(ctx)
  return write_to_focused(ctx, line .. "\r")
end

local function ask(title, placeholder, confirm)
  local text, why = rex.ui.input({
    title = title,
    placeholder = placeholder,
    confirm = confirm,
  })
  if text == nil then
    if why ~= "cancelled" then
      rex.log("debug", "eukhe: prompt ended: " .. tostring(why))
    end
    return nil
  end
  return text
end

-- The Eukhe slash commands offered by `eukhe_commands`. `argument_title`
-- marks a command that asks for arguments; `optional` accepts an empty
-- answer and sends the bare command.
local COMMANDS = {
  {
    name = "context",
    icon = "database",
    summary = "Token, cost, and context usage for the agent and sub-agents",
  },
  {
    name = "model",
    icon = "gear",
    summary = "Open the model hub",
  },
  {
    name = "effort",
    icon = "gear",
    summary = "Select the reasoning level",
  },
  {
    name = "compact",
    icon = "package",
    summary = "Compact the session context",
    argument_title = "Optional instructions",
    optional = true,
  },
  {
    name = "diff",
    icon = "code",
    summary = "Show what changed since the last prompt started",
    argument_title = "Optional argument (all)",
    optional = true,
  },
  {
    name = "undo",
    icon = "clock",
    summary = "Restore the workspace to the start of the last prompt",
  },
  {
    name = "effects",
    icon = "server",
    summary = "List the irreversible effects that ran and the steps a crash left unknown",
  },
  {
    name = "budget",
    icon = "clock",
    summary = "Show, set or add to this session's budget",
    argument_title = "Budget command (on | off | set ... | audit)",
    optional = true,
  },
  {
    name = "tree",
    icon = "branch",
    summary = "Navigate the session tree",
  },
  {
    name = "fork",
    icon = "branch",
    summary = "Create a fork from a previous user message",
  },
  {
    name = "agents",
    icon = "person",
    summary = "List this session's agents",
  },
  {
    name = "memory",
    icon = "database",
    summary = "Browse the chat memory tree",
  },
  {
    name = "copy",
    icon = "document",
    summary = "Copy the last agent message to the clipboard",
  },
  {
    name = "hotkeys",
    icon = "terminal",
    summary = "Show every keyboard shortcut",
  },
  {
    name = "reload",
    icon = "gear",
    summary = "Reload keybindings, skills, prompts, and themes",
  },
  {
    name = "accounts",
    icon = "person",
    summary = "List provider accounts and usage limits",
  },
  {
    name = "session",
    icon = "document",
    summary = "Show session info",
  },
  {
    name = "system-prompt",
    icon = "document",
    summary = "Show the exact system prompt sent to the model",
  },
  {
    name = "btw",
    icon = "person",
    summary = "Ask a side question without adding it to the session",
    argument_title = "Question",
  },
  {
    name = "name",
    icon = "tag",
    summary = "Set or show the session display name",
    argument_title = "Session name",
    optional = true,
  },
  {
    name = "new",
    icon = "plus",
    summary = "Start a new session, optionally named or with a prompt",
    argument_title = "Optional prompt",
    optional = true,
  },
  {
    name = "rules",
    icon = "star",
    summary = "Turn a complaint into a project rule",
    argument_title = "Complaint",
  },
  {
    name = "remind",
    icon = "clock",
    summary = "Put a reminder on the Director stack",
    argument_title = "Reminder",
  },
  {
    name = "auto",
    icon = "clock",
    summary = "Toggle autonomous mode or start it on a task",
    argument_title = "on | off | status | task",
    optional = true,
  },
  {
    name = "accept",
    icon = "star",
    summary = "Set or view the acceptance checks",
    argument_title = "status | clear | cmd <command> | judge <condition> | ...",
    optional = true,
  },
}

local COMMANDS_BY_NAME = {}
for _, command in ipairs(COMMANDS) do
  COMMANDS_BY_NAME[command.name] = command
end

rex.action({
  name = "eukhe_open",
  title = "eukhe: Open Here",
  description = "Open a split in the focused pane's working directory, running eukhe --rex",
  category = "Eukhe",
  keywords = "eukhe rex studio chat pane split",
  run = function(ctx)
    return open_split({ "eukhe", "--rex" }, cwd_of(ctx), "eukhe")
  end,
})

rex.action({
  name = "eukhe_attach",
  title = "eukhe: Attach Session",
  description = "Pick a session and open it in a split with the studio layout",
  category = "Eukhe",
  keywords = "eukhe rex studio chat sessions resume switch",
  run = function()
    local items = {}
    for _, session in ipairs(load_sessions()) do
      if type(session) == "table" then
        local item = session_item(session)
        if item ~= nil then
          items[#items + 1] = item
        end
      end
    end
    if #items == 0 then
      rex.log("info", "eukhe: no sessions")
      return
    end
    local chosen = rex.ui.pick({
      title = "Attach eukhe session",
      placeholder = "Filter sessions",
      confirm = "Attach",
      items = items,
    })
    if chosen == nil then
      return
    end
    return open_split({ "eukhe", "attach", chosen, "--rex" }, nil, "eukhe")
  end,
})

rex.action({
  name = "eukhe_context",
  title = "eukhe: Context Window",
  description = "Show token, cost, and context usage for the focused eukhe pane",
  category = "Eukhe",
  keywords = "eukhe context window tokens usage cost",
  run = function(ctx)
    return send_command(ctx, "/context")
  end,
})

rex.action({
  name = "eukhe_model",
  title = "eukhe: Model Hub",
  description = "Open the model hub in the focused eukhe pane",
  category = "Eukhe",
  keywords = "eukhe model provider switch role",
  run = function(ctx)
    return send_command(ctx, "/model")
  end,
})

rex.action({
  name = "eukhe_commands",
  title = "eukhe: Commands",
  description = "Pick a slash command and send it to the focused eukhe pane",
  category = "Eukhe",
  keywords = "eukhe slash command palette",
  run = function(ctx)
    require_eukhe_pane(ctx)
    local items = {}
    for _, command in ipairs(COMMANDS) do
      items[#items + 1] = {
        id = command.name,
        title = "/" .. command.name,
        subtitle = command.summary,
        icon = command.icon,
      }
    end
    local chosen = rex.ui.pick({
      title = "Eukhe command",
      placeholder = "Filter commands",
      confirm = "Run",
      items = items,
    })
    if chosen == nil then
      return
    end
    local command = COMMANDS_BY_NAME[chosen]
    if command == nil then
      return
    end
    local line = "/" .. command.name
    if command.argument_title ~= nil then
      local argument = ask("eukhe " .. line, command.argument_title, "Run")
      if argument == nil then
        return
      end
      argument = trim(argument)
      if argument == "" and not command.optional then
        return
      end
      if argument ~= "" then
        line = line .. " " .. argument
      end
    end
    return write_to_focused(ctx, line .. "\r")
  end,
})

rex.action({
  name = "eukhe_paste_image",
  title = "eukhe: Paste Image",
  description = "Send the image paste key to the focused eukhe pane",
  category = "Eukhe",
  keywords = "eukhe image clipboard paste screenshot",
  run = function(ctx)
    require_eukhe_pane(ctx)
    -- Eukhe's `app.clipboard.pasteImage` keybinding defaults to Ctrl+V.
    return write_to_focused(ctx, string.char(22))
  end,
})

rex.action({
  name = "eukhe_prompt",
  title = "eukhe: Send Prompt",
  description = "Ask for a line of text and send it to the focused eukhe pane",
  category = "Eukhe",
  keywords = "eukhe prompt message send",
  run = function(ctx)
    require_eukhe_pane(ctx)
    local text = ask("Send to eukhe", "Message", "Send")
    if text == nil then
      return
    end
    text = trim(text)
    if text == "" then
      return
    end
    return write_to_focused(ctx, text .. "\r")
  end,
})

rex.bind("alt+cmd+e", "eukhe_open")
rex.bind("alt+shift+cmd+e", "eukhe_attach")
rex.bind("alt+cmd+c", "eukhe_context")
rex.bind("alt+cmd+m", "eukhe_model")
rex.bind("alt+cmd+p", "eukhe_commands")
rex.bind("alt+cmd+v", "eukhe_paste_image")
rex.bind("alt+cmd+s", "eukhe_prompt")
