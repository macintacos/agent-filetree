-- Runs in the embedded Neovim before the user's config, which can test `vim.g.agent_filetree`. The
-- companion calls the module it leaves in `package.loaded` through `require` from then on.

---@class agent_filetree.Map
---@field keys string
---@field action string The name of the companion's action.
---@field desc string

---@class agent_filetree.Options
---@field truecolor boolean
---@field edge 'h'|'l' The way from Neovim to the tree, as `<C-w>` takes it.
---@field maps agent_filetree.Map[] The keys that stay the companion's.
---@field background? 'light'|'dark'

---@type agent_filetree.Options
local opts = ...
-- The channel of the program that started `nvim --embed`.
local CHANNEL = 1

if vim.fn.has("nvim-0.12") == 0 then
  vim.rpcnotify(CHANNEL, "nvim_error_event", 0, "the look needs Neovim 0.12 or later")
  vim.cmd("cquit")
end

local M = {}
local namespace = vim.api.nvim_create_namespace("agent_filetree")
local group = vim.api.nvim_create_augroup("agent_filetree", {})

vim.g.agent_filetree = true
vim.o.termguicolors = opts.truecolor
if opts.background then
  vim.o.background = opts.background
end

local function tell(...)
  vim.rpcnotify(CHANNEL, "agent_filetree", ...)
end

local function on(events, run)
  vim.api.nvim_create_autocmd(events, { group = group, callback = run })
end

local function is_file(buf)
  return vim.bo[buf].buftype == "" and vim.api.nvim_buf_get_name(buf) ~= ""
end

-- What the agent changed: by buffer, its file's text at HEAD, and where the buffer differs from it.
local head, hunks = {}, {}

local function removed_lines(buf, head_lines, first, count)
  local tab = string.rep(" ", vim.bo[buf].tabstop)
  local lines = {}
  for at = first, first + count - 1 do
    local text = head_lines[at]:gsub("\t", tab)
    local pad = string.rep(" ", math.max(0, vim.o.columns - vim.fn.strdisplaywidth(text)))
    table.insert(lines, { { text .. pad, "DiffDelete" } })
  end
  return lines
end

--- Shows the lines that went from above line 1, which Neovim leaves out of a window at its top until
--- it scrolls up.
local function show_lines_above(buf)
  local _, removed, first_new, added = unpack((hunks[buf] or {})[1] or {})
  local is_above = first_new == 0 or (first_new == 1 and added > 0)
  if not is_above or removed == 0 then
    return
  end

  for _, win in ipairs(vim.fn.win_findbuf(buf)) do
    vim.api.nvim_win_call(win, function()
      if vim.fn.winsaveview().topline == 1 then
        vim.fn.winrestview({ topfill = removed })
      end
    end)
  end
end

local function mark_changes(buf)
  if not vim.api.nvim_buf_is_loaded(buf) then
    return
  end
  vim.api.nvim_buf_clear_namespace(buf, namespace, 0, -1)
  hunks[buf] = {}
  if not head[buf] then
    return
  end

  local text = table.concat(vim.api.nvim_buf_get_lines(buf, 0, -1, false), "\n") .. "\n"
  hunks[buf] = vim.text.diff(head[buf], text, { result_type = "indices" })
  local head_lines = vim.split(head[buf], "\n", { plain = true })
  for _, hunk in ipairs(hunks[buf]) do
    local first_old, removed, first_new, added = unpack(hunk)
    for line = first_new, first_new + added - 1 do
      vim.api.nvim_buf_set_extmark(
        buf,
        namespace,
        line - 1,
        0,
        { line_hl_group = "DiffAdd" }
      )
    end
    if removed > 0 then
      -- With nothing added, `first_new` is the line before the ones that went.
      vim.api.nvim_buf_set_extmark(buf, namespace, math.max(first_new - 1, 0), 0, {
        virt_lines = removed_lines(buf, head_lines, first_old, removed),
        virt_lines_above = added > 0 or first_new == 0,
      })
    end
  end
  show_lines_above(buf)
end

local function read_head(buf)
  local name = vim.api.nvim_buf_get_name(buf)
  local file = "HEAD:./" .. vim.fs.basename(name)
  -- Fails without git, when nothing is marked.
  pcall(
    vim.system,
    { "git", "-C", vim.fs.dirname(name), "show", file },
    { text = true },
    vim.schedule_wrap(function(shown)
      head[buf] = shown.code == 0 and shown.stdout:gsub("\n?$", "\n", 1) or nil
      mark_changes(buf)
    end)
  )
end

-- Whether the user's config has loaded, whether a file is being opened, and the file to open after.
local has_loaded, is_busy, waiting = false, false, nil
-- Whether the companion, not the user, is changing the file.
local is_opening = true

on("BufEnter", function(event)
  if is_file(event.buf) then
    tell("file", vim.api.nvim_buf_get_name(event.buf), not is_opening)
    read_head(event.buf)
  end
end)

-- Neovim is about to ask what to do with the file's swap file, before it shows the file.
on("SwapExists", function(event)
  tell("file", vim.fn.fnamemodify(event.file, ":p"), false)
end)

on(
  { "TextChanged", "InsertLeave", "BufWritePost", "FileChangedShellPost" },
  function(event)
    mark_changes(event.buf)
  end
)

on("BufWipeout", function(event)
  head[event.buf], hunks[event.buf] = nil, nil
end)

local unsaved = 0
local count_unsaved = vim.schedule_wrap(function()
  local files = vim.tbl_filter(function(info)
    -- Text that has no file yet counts too.
    return vim.bo[info.bufnr].buftype == ""
  end, vim.fn.getbufinfo({ bufmodified = 1 }))
  if #files ~= unsaved then
    unsaved = #files
    tell("unsaved", unsaved)
  end
end)
on({ "BufWritePost", "BufDelete" }, count_unsaved)
-- 0.13 replaced `BufModifiedSet` with `OptionSet` on `modified`.
if vim.fn.exists("##BufModifiedSet") == 1 then
  on("BufModifiedSet", count_unsaved)
else
  vim.api.nvim_create_autocmd("OptionSet", {
    group = group,
    pattern = "modified",
    callback = count_unsaved,
  })
end

-- The companion can end at any moment, and a swap file is what then keeps unsaved text. Neovim makes
-- one, and finds an old one, as it reads a file, so a config that turns them off is undone before.
local function keep_swap_files()
  vim.o.swapfile = true
end
on("SourcePost", function()
  if not has_loaded then
    keep_swap_files()
  end
end)

on("VimEnter", function()
  has_loaded = true
  keep_swap_files()
  vim.schedule(function()
    M.open(unpack(waiting or {}))
  end)
end)

-- A window of files to show another one in, the current one if it can be.
local function file_window()
  local current = vim.api.nvim_get_current_win()
  for _, win in ipairs({ current, unpack(vim.api.nvim_tabpage_list_wins(0)) }) do
    local is_split = vim.api.nvim_win_get_config(win).relative == ""
    if is_split and vim.bo[vim.api.nvim_win_get_buf(win)].buftype == "" then
      return win
    end
  end
  return current
end

local function go_to(line)
  vim.api.nvim_win_set_cursor(0, { math.min(line, vim.api.nvim_buf_line_count(0)), 0 })
  vim.cmd("normal! zz")
  show_lines_above(vim.api.nvim_get_current_buf())
end

--- Shows a file, or raises why it could not.
local function show(path, line)
  local buf = vim.fn.bufadd(path)
  vim.bo[buf].buflisted = true
  vim.cmd.stopinsert()
  vim.api.nvim_set_current_win(file_window())

  if vim.api.nvim_get_current_buf() ~= buf then
    if vim.bo.modified then
      -- Without 'hidden', Neovim refuses to leave unsaved text.
      vim.bo.bufhidden = "hide"
    end
    -- An autocommand of the user's can fail though the file shows, and 'winfixbuf' keeps it from
    -- showing.
    -- Unlike `nvim_win_set_buf`, `:buffer` asks what to do with a swap file.
    local _, problem = pcall(vim.cmd.buffer, buf)
    if vim.api.nvim_get_current_buf() ~= buf then
      error(problem or "another file took its place", 0)
    end
  end

  tell("file", path, false)
  if line then
    go_to(line)
  end
end

--- Shows a file, once the user's config has loaded and the file before has opened.
---@param path? string With none, only what the user opens from then on counts as theirs.
---@param line? integer Where to put the cursor, from 1; with none, Neovim chooses.
function M.open(path, line)
  -- Neovim can call this again while it asks about a swap file.
  if not has_loaded or is_busy then
    waiting = { path, line }
    return
  end

  waiting = nil
  is_opening, is_busy = true, true
  local is_shown, problem = true, nil
  if path then
    is_shown, problem = pcall(show, path, line)
  end
  is_opening, is_busy = false, false

  if waiting then
    M.open(unpack(waiting))
  elseif not is_shown then
    local buf = vim.api.nvim_get_current_buf()
    -- Another file asked for by now is next, and going to it makes this old news.
    vim.schedule(function()
      if vim.api.nvim_get_current_buf() == buf and is_file(buf) then
        -- As one the user went to, which the companion follows back.
        tell("file", vim.api.nvim_buf_get_name(buf), true)
      end
    end)
    error(problem, 0)
  end
end

--- Reads again the files that changed on disk.
function M.read_disk()
  vim.cmd("silent! checktime")
end

--- Reads again what git holds of the file shown, and marks its changes.
function M.read_head()
  local buf = vim.api.nvim_get_current_buf()
  if is_file(buf) then
    read_head(buf)
  end
end

--- Follows the terminal's background.
---@param background 'light'|'dark'
function M.set_background(background)
  vim.o.background = background
end

--- Goes to the next change of the file, or the one before, and past the last has the companion go to
--- another file.
---@param action 'next_change'|'prev_change'
function M.step(action)
  local from = vim.api.nvim_win_get_cursor(0)[1]
  local target
  for _, hunk in ipairs(hunks[vim.api.nvim_get_current_buf()] or {}) do
    local start = math.max(hunk[3], 1)
    if action == "next_change" and start > from then
      target = start
      break
    elseif action == "prev_change" and start < from then
      target = start
    end
  end

  if target then
    vim.cmd("normal! m'")
    go_to(target)
  else
    tell("action", action)
  end
end

local function step(action)
  return function()
    M.step(action)
  end
end

-- Moves to another window, or to the tree when `key` has none to go to.
local function leave(key)
  return function()
    local from = vim.fn.winnr()
    vim.cmd.wincmd(key)
    local has_wrapped = key == "w" and vim.fn.winnr() <= from
    if vim.fn.winnr() == from or has_wrapped then
      tell("action", "switch_region")
    end
  end
end

-- Keep in sync with the names of the actions in `src/app/changed.rs` and `src/app/preview.rs`.
local run_by_action = {
  next_change = step("next_change"),
  prev_change = step("prev_change"),
  switch_region = leave("w"),
}

local maps = {}
for _, map in ipairs(opts.maps) do
  local run = run_by_action[map.action] or function()
    tell("action", map.action)
  end
  table.insert(maps, { keys = map.keys, run = run, desc = map.desc })
end
table.insert(
  maps,
  { keys = "<C-w>" .. opts.edge, run = leave(opts.edge), desc = "window or tree" }
)

-- The companion's keys win over the user's. A plugin can map a buffer's keys at any time, so each is
-- looked at again whenever Neovim waits for a key.
on("SafeState", function()
  local buf = vim.api.nvim_get_current_buf()
  for _, map in ipairs(maps) do
    -- Lists and prompts keep their own `]` and `[`.
    if is_file(buf) or vim.startswith(map.keys, "<C-") then
      local current_map = vim.fn.maparg(map.keys, "n", false, true)
      if current_map.buffer ~= 1 or current_map.desc ~= map.desc then
        vim.keymap.set(
          "n",
          map.keys,
          map.run,
          { buffer = buf, nowait = true, desc = map.desc }
        )
      end
    end
  end
end)

package.loaded["agent_filetree"] = M
