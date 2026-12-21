-- Test configuration for the operation-reach test, amendment 1 (prereg-reach/amendment-1), WezTerm
-- 20240203-110809-5046fc22 on Windows. The same as reach.lua except the Enter gate: every key event that sends
-- CR or LF goes to the gate (Enter by position and by character with all 16 modifier sets, Ctrl+M and Ctrl+J
-- with every set that contains Ctrl), each queued key is released with its own key and modifiers, and WezTerm
-- logs every key event (debug_key_events).
-- Loaded only through --config-file from the test directory, in a fresh GUI process with its own --class;
-- nothing of the user's own configuration is read or changed. REACH_NAME names this GUI process.
--
-- Ctrl+Shift+V is the sender: it reads the interaction label drawn on screen, compares it with the session's
-- live publications (pub.tsv) and chooses once: an operation through the clipboard helper, an ordinary paste
-- for a confirmed legacy reader, or a visible refusal. Enter is held while an operation from this pane is
-- outstanding and released only after the application confirms the edit and the label is still current;
-- "Enter" is every key event in GATE below.
-- The driver's stand-in for key presses is a command file polled from update-status; commands call the
-- same functions the key bindings call.
local wezterm = require 'wezterm'
local act = wezterm.action
local G = wezterm.GLOBAL
local DIR = wezterm.config_dir
local NAME = os.getenv 'REACH_NAME' or 'test'

local function path(n) return DIR .. '\\' .. n end
local function read(n)
  local h = io.open(path(n), 'rb')
  if not h then return nil end
  local s = h:read 'a'
  h:close()
  return s
end
local function write(n, s)
  local h = io.open(path(n .. '.tmp'), 'wb')
  h:write(s)
  h:close()
  os.remove(path(n))
  os.rename(path(n .. '.tmp'), path(n))
end
local function log(ev, ...) -- measurement points 1, 6 and 7, with this process's own sequence number
  G.seq = (G.seq or 0) + 1
  local h = io.open(path('lua-' .. NAME .. '.log'), 'ab')
  h:write(table.concat({ G.seq, wezterm.time.now():format '%s%.3f', ev, ... }, '\t'), '\n')
  h:close()
end

if not G.ui then
  math.randomseed(os.time() + wezterm.procinfo.pid())
  G.ui = string.format('u%04x%04x', wezterm.procinfo.pid() % 65536, math.random(0, 65535))
  G.cmd, G.mode, G.gate, G.nop, G.status = 1, 'ordered', 'open', 0, ''
  write('info-' .. NAME .. '.txt', wezterm.procinfo.pid() .. ' ' .. G.ui .. '\n')
  log('ui.start', G.ui, wezterm.procinfo.pid(), 'amendment-1')
  wezterm.log_info('reach ui.start ' .. G.ui) -- WezTerm creates its log file, where debug_key_events writes, on the first line
end

local function show(s)
  G.status = s
end

local function release(window, pane, queue) -- each held key with the key and modifiers it was bound with
  for key, mods in queue:gmatch '(%S+) (%S+)\n' do
    window:perform_action(act.SendKey { key = key, mods = mods }, pane)
  end
end

local function labels(pane)
  local seen = {}
  for l in pane:get_lines_as_text(pane:get_dimensions().viewport_rows):gmatch '%[%[reach:([%w%-]+)%]%]' do
    seen[#seen + 1] = l
  end
  return seen
end

local function publications()
  local t = {}
  for line in (read 'pub.tsv' or ''):gmatch '[^\n]+' do
    local l, kind, group, ep, ix, ui = line:match '^(%S+)\t(%S+)\t(%S+)\t(%S+)\t(%S+)\t(%S+)$'
    if l then t[l] = { kind = kind, group = group, ep = ep, ix = ix, ui = ui } end
  end
  return t
end

local WORD = { ADMITTED = 'pending', RECEIVED = 'pending', REFUSED = 'refused', UNKNOWN = 'unknown' }

local function settle(window, pane, op, label, outcome)
  local id = tostring(pane:pane_id())
  G['pend' .. id] = nil
  local queue = G['q' .. id] or ''
  G['q' .. id] = ''
  local held = select(2, queue:gsub('\n', ''))
  if held == 0 then return end
  local still = false
  for _, l in ipairs(labels(pane)) do still = still or (l == label and publications()[l] ~= nil) end
  if outcome == 'applied' and still then
    log('enter.released', op, id, held, (queue:gsub('\n', ' ')))
    release(window, pane, queue)
  else
    log('enter.withheld', op, id, held, outcome)
    show(op .. ' ' .. outcome .. ': Enter withheld, press Enter again to submit')
  end
end

local function submit(window, pane, e, label, op)
  local id = tostring(pane:pane_id())
  G['pend' .. id], G['q' .. id] = op, ''
  log('helper.spawn', op, id, label, e.ep, e.ix)
  show(op .. ' pending')
  wezterm.background_child_process { path 'clip.exe', 'submit', op, G.ui, label, e.ep, e.ix }
  local shown, t0 = 'pending', os.time()
  local function poll()
    local last = (read('res-' .. op .. '.txt') or ''):match '([^\n]+)\n$' or ''
    local word, outcome = last:match '^(%u+)%s*(%S*)'
    local now = (word == 'RESULT' or outcome == 'expired') and outcome or WORD[word or ''] or shown
    if os.time() - t0 > 8 and now == 'pending' then now = 'unknown' end
    if now ~= shown then
      shown = now
      log('ui.status', op, id, now, last)
      show(op .. ' ' .. now)
    end
    if now == 'pending' then
      wezterm.time.call_after(0.03, poll)
    else
      settle(window, pane, op, label, now)
    end
  end
  poll()
end

local function paste(window, pane, via)
  G.nop = G.nop + 1
  local op = G.ui .. '-' .. G.nop
  local seen, pub = labels(pane), publications()
  local e = #seen == 1 and pub[seen[1]] or nil
  local route, why = 'refuse', nil
  if #seen ~= 1 then
    why = #seen == 0 and 'no-label' or 'ambiguous'
  elseif not e then
    why = 'stale-publication'
  elseif e.ui ~= G.ui then
    why = 'other-incarnation'
  elseif e.kind == 'legacy' then
    route = 'legacy'
  elseif e.kind == 'editor' then
    route = 'operation'
  else
    why = 'transition'
  end
  log('ui.action', op, tostring(pane:pane_id()), seen[1] or '-', #seen, route, why or '-', via)
  if route == 'legacy' then
    window:perform_action(act.PasteFrom 'Clipboard', pane)
    show(op .. ' ordinary paste')
  elseif route == 'operation' then
    submit(window, pane, e, seen[1], op)
  else
    show(op .. ' refused: ' .. why)
  end
end

local function enter(window, pane, via, key, mods)
  local id = tostring(pane:pane_id())
  local op = G['pend' .. id]
  log('enter.physical', id, op or '-', G.mode, G.gate, key, mods, via)
  if G.mode == 'ordered' and op then
    G['q' .. id] = (G['q' .. id] or '') .. key .. ' ' .. mods .. '\n'
    log('enter.queued', op, id, key, mods)
    show(op .. ' pending, Enter held')
  elseif G.gate == 'closed' then
    G.gated = (G.gated or '') .. key .. ' ' .. mods .. '\n'
    log('enter.gated', id, key, mods)
  else
    window:perform_action(act.SendKey { key = key, mods = mods }, pane)
    log('enter.sent', id, key, mods)
  end
end

local function unhex(s) return (s:gsub('..', function(h) return string.char(tonumber(h, 16)) end)) end

local function command(window, active, line)
  local w = {}
  for x in (line .. '\t'):gmatch '([^\t]*)\t' do w[#w + 1] = x end
  local pane = w[2] == 'active' and active or wezterm.mux.get_pane(tonumber(w[2]))
  local v = w[1]
  if v == 'text' then pane:send_text(unhex(w[3]))
  elseif v == 'native' then window:perform_action(act.PasteFrom 'Clipboard', pane)
  elseif v == 'paste' then paste(window, pane, 'command')
  elseif v == 'enter' then enter(window, pane, 'command', w[3] or 'Enter', w[4] or 'NONE')
  elseif v == 'paste-enter' then paste(window, pane, 'command'); enter(window, pane, 'command', w[3] or 'Enter', w[4] or 'NONE')
  elseif v == 'key' then window:perform_action(act.SendKey { key = w[3], mods = w[4] }, pane)
  elseif v == 'set' then G[w[3]] = w[4]
  elseif v == 'release' then
    G.gate = 'open'
    local queue = G.gated or ''
    G.gated = ''
    log('enter.released', 'gate', tostring(pane:pane_id()), select(2, queue:gsub('\n', '')), (queue:gsub('\n', ' ')))
    release(window, pane, queue)
  elseif v == 'screen' then return pane:get_lines_as_text(pane:get_dimensions().viewport_rows)
  elseif v == 'spawn' then
    local _, p = window:mux_window():spawn_tab { args = { table.unpack(w, 3) } }
    return tostring(p:pane_id())
  elseif v == 'activate' then pane:activate()
  elseif v == 'panes' then
    local out = {}
    for _, p in ipairs(window:mux_window():active_tab():panes()) do
      if not w[3] or p:get_domain_name() == w[3] then out[#out + 1] = tostring(p:pane_id()) end
    end
    return table.concat(out, ' ')
  elseif v == 'quit' then window:perform_action(act.QuitApplication, pane)
  end
  return 'ok'
end

wezterm.on('update-status', function(window, pane)
  local name = 'cmd-' .. NAME .. '-' .. G.cmd .. '.txt'
  local line = read(name)
  if line then
    os.remove(path(name))
    local k = G.cmd
    G.cmd = k + 1
    local ok, res = pcall(command, window, pane, line)
    log('command', k, line:sub(1, 40), ok and 'ok' or 'error')
    write('out-' .. NAME .. '-' .. k .. '.txt', (ok and 'ok\n' or 'error\n') .. tostring(res))
  end
  window:set_right_status(G.status or '')
end)

wezterm.on('user-var-changed', function(window, pane, name, value)
  log('user-var', tostring(pane:pane_id()), name, value)
  -- Gate GT2: a publication-shaped value comes back down as a challenge, only in the payload alphabet.
  if name == 'reachpub' and value:match '^reach%-[%w%-]*%d$' then
    pane:send_text(': ' .. value)
    log('challenge.sent', tostring(pane:pane_id()), value)
  end
end)

wezterm.on('format-window-title', function()
  return 'integrity-reach ' .. NAME .. ' (test window)'
end)

-- Arm M: a TLS domain on 127.0.0.1 to the WSL mux server; address and certificate paths are in mux.txt.
local tls_clients = {}
if os.getenv 'REACH_MUX' then
  local m = {}
  for a in (read 'mux.txt' or ''):gmatch '[^\n]+' do m[#m + 1] = a end
  tls_clients = { { name = 'reach-mux', remote_address = m[1], pem_root_certs = { m[2] }, pem_cert = m[3], pem_private_key = m[4],
    accept_invalid_hostnames = true, expected_cn = 'integrity-reach-mux' } }
end

local function v_paste(window, pane) paste(window, pane, 'key') end

-- The gate: every key event that sends CR or LF (amendment-1/bindings.tsv). Each binding emits its own event,
-- named after the key it releases, its modifiers and the binding, so `wezterm show-keys` shows what is gated.
local GATE = {}
local function modsets(required)
  local out = {}
  for bits = 0, 15 do
    local set = {}
    for i, m in ipairs { 'SHIFT', 'CTRL', 'ALT', 'SUPER' } do
      if bits & (1 << (i - 1)) ~= 0 then set[#set + 1] = m end
    end
    local s = table.concat(set, '|')
    if not required or s:find(required, 1, true) then out[#out + 1] = s ~= '' and s or 'NONE' end
  end
  return out
end
for _, b in ipairs {
  { 'phys:Return', 'Enter' }, { 'phys:KeypadEnter', 'Enter' }, { 'mapped:Enter', 'Enter' },
  { 'mapped:m', 'm', 'CTRL' }, { 'mapped:j', 'j', 'CTRL' },
} do
  for _, mods in ipairs(modsets(b[3])) do
    local name = 'reach-gate ' .. b[2] .. ' ' .. mods .. ' ' .. b[1]
    wezterm.on(name, function(window, pane) enter(window, pane, 'key', b[2], mods) end)
    GATE[#GATE + 1] = { key = b[1], mods = mods, action = act.EmitEvent(name) }
  end
end

return {
  check_for_updates = false,
  automatically_reload_config = false,
  status_update_interval = 50,
  window_close_confirmation = 'NeverPrompt',
  exit_behavior = 'Close',
  audible_bell = 'Disabled',
  initial_cols = 100,
  initial_rows = 30,
  use_fancy_tab_bar = false,
  hide_tab_bar_if_only_one_tab = false,
  default_prog = { 'wsl.exe', '--exec', '/bin/true' },
  launch_menu = {},
  tls_clients = tls_clients,
  debug_key_events = true,
  disable_default_key_bindings = true,
  disable_default_mouse_bindings = true,
  keys = {
    { key = 'V', mods = 'CTRL', action = wezterm.action_callback(v_paste) },
    { key = 'V', mods = 'CTRL|SHIFT', action = wezterm.action_callback(v_paste) },
    { key = 'v', mods = 'CTRL|SHIFT', action = wezterm.action_callback(v_paste) },
    table.unpack(GATE),
  },
}
