-- Runs inside mpv: switches between the TV channels and shows the banner and the channel list.
--
-- CLOUDKEY_CHANNELS  file with one stream per line: id, name, group, user agent and URL, separated
--                    by tabs; the streams of a channel follow each other, best first
-- CLOUDKEY_CHANNEL   id of the first channel
-- CLOUDKEY_LAST      file that receives the id of the channel being watched
-- CLOUDKEY_PLAYLIST  file for the playlist handed to the demuxer
-- CLOUDKEY_LOG       file for messages, optional
-- CLOUDKEY_VOLUME    file with the volume as text, optional
-- CLOUDKEY_LANGUAGE  de or en
-- CLOUDKEY_ONCE      set for a single video, after which mpv ends

local ZAP_DELAY = 0.4 -- seconds without another key press before a channel is loaded
local STABLE = 30     -- seconds after which a stream that ends is opened again
local LOG_LINES = 5000
local ONCE = os.getenv("CLOUDKEY_ONCE") ~= nil
local BANNER = 4       -- seconds the banner stays after the picture has appeared
local LIST_TIMEOUT = 60
local ENGLISH = os.getenv("CLOUDKEY_LANGUAGE") == "en"
local function tr(german, english) return ENGLISH and english or german end
local KEYS = ONCE and tr("Esc: zurück", "Esc: back") or
    tr("Hoch/Runter: umschalten    OK: Senderliste    Esc: Startbildschirm",
        "Up/Down: switch    OK: channel list    Esc: home screen")

local channels, groups, current = {}, {}, 1
for line in io.lines(os.getenv("CLOUDKEY_CHANNELS")) do
    local id, name, group, agent, url = line:match("^(.-)\t(.-)\t(.-)\t(.-)\t(.+)$")
    local last = channels[#channels]
    if not last or last.id ~= id then
        last = { id = id, name = name, streams = {} }
        channels[#channels + 1] = last
        if not groups[group] then
            groups[group] = { name = group }
            groups[#groups + 1] = groups[group]
        end
        last.group = groups[group]
        last.group[#last.group + 1] = #channels -- the number of the channel
        if id == os.getenv("CLOUDKEY_CHANNEL") then current = #channels end
    end
    last.streams[#last.streams + 1] = { agent = agent, url = url }
end

local log = os.getenv("CLOUDKEY_LOG") and io.open(os.getenv("CLOUDKEY_LOG"), "w")
local log_lines = 0
local function note(text)
    log_lines = log_lines + 1
    if log and log_lines <= LOG_LINES then
        log:write(string.format("[%8.3f] %s\n", mp.get_time(), text))
        log:flush()
    end
end

-- entry is the playlist entry being played, nil while none is. whole is set if the
-- playlist of the broadcaster is used as it is. Every request has a number, so that
-- answers for a channel left meanwhile are recognised.
local stream, whole, entry, loaded_at = 1, false, nil, nil
local request, started_at = 0, 0

-- Drawing. Colours are BGR, transparency goes from 00 (solid) to FF.
local WHITE, SOFT, INK, NIGHT, DUSK, SUN = "FFFFFF", "DCC8BC", "1F0B07", "38160E", "63342A", "9CCFF8"
local overlay = mp.create_osd_overlay("ass-events")
overlay.res_x, overlay.res_y = 1920, 1080

local function box(x, y, w, h, colour, alpha, radius)
    local r, k = radius or 0, (radius or 0) * 0.45
    return string.format("{\\an7\\pos(%d,%d)\\bord0\\shad0\\1c&H%s&\\1a&H%s&\\p1}" ..
        "m %d 0 l %d 0 b %d 0 %d %d %d %d l %d %d b %d %d %d %d %d %d " ..
        "l %d %d b %d %d 0 %d 0 %d l 0 %d b 0 %d %d 0 %d 0{\\p0}",
        x, y, colour, alpha,
        r, w - r, w - k, w, k, w, r, w, h - r, w, h - k, w - k, h, w - r, h,
        r, h, k, h, h - k, h - r, r, k, k, r)
end

-- align: 4 left, 5 centre, 6 right, always in the middle of the line at y
local function text(x, y, size, colour, align, value, right)
    value = value:gsub("[\r\n]", " "):gsub("\\", "/"):gsub("{", "("):gsub("}", ")")
    local clip = right and string.format("\\clip(0,0,%d,1080)", right) or ""
    return string.format("{\\an%d\\pos(%d,%d)\\q2\\bord0\\shad0\\fnOpen Sans\\fs%d\\1c&H%s&%s}%s",
        align, x, y, size, colour, clip, value)
end

local function draw(events)
    overlay.data = table.concat(events, "\n")
    overlay:update()
end

local list -- the open channel list: selected group and row
local banner -- second line of the banner while it is shown

local function draw_banner()
    local channel = channels[current]
    draw({
        box(96, 868, 1728, 152, NIGHT, "28", 24),
        text(208, 944, ONCE and 40 or 64, SUN, 5, ONCE and "Video" or tostring(current)),
        text(320, 922, 56, WHITE, 4, channel.name, 1580),
        text(320, 980, 32, SOFT, 4, banner, 1580),
        text(1776, 944, 56, WHITE, 6, os.date("%H:%M")),
    })
end

-- First of the visible rows, so that the selected one is in the middle if possible.
local function first_row(selected, count, visible)
    return math.max(1, math.min(selected - math.floor(visible / 2), count - visible + 1))
end

local ROWS, ROW = 11, 72
local function draw_list()
    local group = groups[list.group]
    local events = {
        box(0, 0, 1260, 1080, INK, "24"),
        text(96, 84, 48, WHITE, 4, tr("Sender", "Channels")),
        text(1200, 84, 40, SOFT, 6, os.date("%H:%M")),
        text(96, 1024, 28, SOFT, 4,
            tr("Links/Rechts: Rubrik    Hoch/Runter: Sender    OK: ansehen    Esc: schließen",
                "Left/Right: group    Up/Down: channel    OK: watch    Esc: close")),
    }
    local function add(event) events[#events + 1] = event end

    local first = first_row(list.group, #groups, ROWS)
    for index = first, math.min(first + ROWS - 1, #groups) do
        local y = 196 + (index - first) * ROW
        if index == list.group then add(box(72, y - 32, 410, 64, DUSK, "00", 14)) end
        add(text(96, y, 34, index == list.group and SUN or SOFT, 4, groups[index].name, 470))
    end

    first = first_row(list.row, #group, ROWS)
    for row = first, math.min(first + ROWS - 1, #group) do
        local y, number = 196 + (row - first) * ROW, group[row]
        local chosen, playing = row == list.row, number == current
        if chosen then add(box(510, y - 34, 702, 68, SUN, "00", 14)) end
        add(text(596, y, 30, chosen and INK or SOFT, 6, tostring(number)))
        add(text(624, y, 38, chosen and INK or WHITE, 4, channels[number].name, playing and 1090 or 1196))
        if playing then add(text(1192, y, 28, chosen and INK or SUN, 6, tr("läuft", "playing"))) end
    end
    draw(events)
end

local function redraw()
    if list then
        draw_list()
    elseif banner then
        draw_banner()
    else
        overlay:remove()
    end
end

local banner_timer = mp.add_timeout(BANNER, function()
    banner = nil
    redraw()
end)
banner_timer:kill()

-- Shows the banner, for a while or until it is replaced.
local function show(line, briefly)
    banner = line
    banner_timer:kill()
    if briefly then banner_timer:resume() end
    redraw()
end

local function absolute(url, base)
    if url:find("^%a[%w+.-]*://") then return url end
    if url:find("^//") then return base:match("^%a+:") .. url end
    if url:find("^/") then return base:match("^%a+://[^/]+") .. url end
    return base:gsub("[?#].*", ""):match("^(.*/)") .. url
end

-- Reduces a master playlist to its best variant up to 1080p with the main sound. mpv would
-- open all variants first, which takes seconds, and may then pick one of unknown size, which
-- the hardware decoder refuses. Returns nil if there is nothing to choose from.
local function best_variant(text, base)
    local best, sounds, info = nil, {}, nil
    for line in text:gmatch("[^\r\n]+") do
        local kind, attributes = line:match("^#EXT%-X%-([%u-]+):(.*)$")
        if kind == "STREAM-INF" then
            info = "," .. attributes
        elseif kind == "MEDIA" and attributes:find("TYPE=AUDIO") then
            local group = attributes:match('GROUP%-ID="(.-)"')
            local known = group and sounds[group]
            if group and (not known or
                attributes:find("DEFAULT=YES") and not known:find("DEFAULT=YES")) then
                sounds[group] = line
            end
        elseif info and not line:find("^#") then
            local rate = tonumber(info:match(",BANDWIDTH=(%d+)"))
            local height = tonumber(info:match("RESOLUTION=%d+x(%d+)"))
            if rate and height and height <= 1080 and (not best or rate > best.rate) then
                best = { rate = rate, info = info:sub(2), url = line }
            end
            info = nil
        end
    end
    if not best then return nil end
    local lines = { "#EXTM3U" }
    local sound = sounds[best.info:match('AUDIO="(.-)"') or ""]
    if sound then
        lines[2] = sound:gsub('URI="(.-)"', function(url)
            return 'URI="' .. absolute(url, base) .. '"'
        end)
    end
    lines[#lines + 1] = "#EXT-X-STREAM-INF:" .. best.info:gsub(',SUBTITLES=".-"', "")
    lines[#lines + 1] = absolute(best.url, base)
    return table.concat(lines, "\n") .. "\n"
end

local function play(url)
    local channel = channels[current]
    local agent = channel.streams[stream].agent
    local options = { ["force-media-title"] = channel.name }
    if agent ~= "" then options["user-agent"] = agent end
    loaded_at = nil
    local result = mp.command_native({ name = "loadfile", url = url, options = options })
    entry = result and result.playlist_entry_id
end

local function play_whole()
    whole = true
    note("using the whole playlist")
    play(channels[current].streams[stream].url)
end

local function load()
    local source = channels[current].streams[stream]
    request, entry, whole = request + 1, nil, false
    local this = request
    note(channels[current].name .. ": " .. source.url)
    if ONCE then return play_whole() end
    local args = { "curl", "-sSfL", "--max-time", "8", "--max-filesize", "1000000",
        "--proto", "=http,https", "-w", "\n%{url_effective}" }
    if source.agent ~= "" then
        args[#args + 1] = "-A"
        args[#args + 1] = source.agent
    end
    args[#args + 1] = "--"
    args[#args + 1] = source.url
    mp.command_native_async({
        name = "subprocess", args = args, capture_stdout = true, playback_only = false,
    }, function(_, result)
        if this ~= request then return end
        local playlist
        if result and result.status == 0 then
            playlist = best_variant(result.stdout:match("^(.*)\n(.-)$"))
        end
        local file = playlist and io.open(os.getenv("CLOUDKEY_PLAYLIST"), "w")
        if not file then return play_whole() end
        file:write(playlist)
        file:close()
        play(os.getenv("CLOUDKEY_PLAYLIST"))
    end)
end

local function start()
    stream, started_at = 1, mp.get_time()
    load()
end

local timer = mp.add_timeout(ZAP_DELAY, start)
timer:kill()

local function switch(index, at_once)
    current = index
    request, entry = request + 1, nil
    show(tr("wird geladen …", "loading …"))
    timer:kill()
    if at_once then start() else timer:resume() end
end

local list_timer = mp.add_timeout(LIST_TIMEOUT, function()
    list = nil
    redraw()
end)
list_timer:kill()

local function open_list()
    if ONCE then return end
    for index, group in ipairs(groups) do
        for row, number in ipairs(group) do
            if number == current then list = { group = index, row = row } end
        end
    end
end

local function limit(value, count)
    return math.max(1, math.min(value, count))
end

-- What the keys do: the first function while watching, the second in the list.
local function zap(step)
    return function()
        if not ONCE then switch((current - 1 + step) % #channels + 1) end
    end
end
local function move(step)
    return function() list.row = limit(list.row + step, #groups[list.group]) end
end
local function turn(step)
    return function()
        local group = limit(list.group + step, #groups)
        if group ~= list.group then list = { group = group, row = 1 } end
    end
end
local function choose()
    local number = groups[list.group][list.row]
    list = nil
    if number ~= current or not entry then switch(number, true) end
end
local function close() list = nil end
local function leave() mp.command("quit") end
local function nothing() end
-- The keys themselves are handled outside mpv, which writes down the new volume.
local function volume()
    mp.add_timeout(0.15, function()
        local file = io.open(os.getenv("CLOUDKEY_VOLUME") or "")
        -- A channel that is loading or not available keeps its line.
        if file and entry then show(file:read("*a"), true) end
        if file then file:close() end
    end)
end

mp.register_event("file-loaded", function()
    if not entry then return end
    loaded_at = mp.get_time()
    if ONCE then return end
    local file = io.open(os.getenv("CLOUDKEY_LAST"), "w")
    if file then
        file:write(channels[current].id)
        file:close()
    end
end)

-- The picture follows some time after the file has been opened.
mp.register_event("playback-restart", function()
    if not entry then return end
    show(channels[current].group.name, true)
    note(string.format("%s: picture after %.1f s, decoder %s", channels[current].name,
        mp.get_time() - started_at, mp.get_property("hwdec-current", "none")))
end)

mp.register_event("end-file", function(event)
    if event.playlist_entry_id ~= entry or (event.reason ~= "error" and event.reason ~= "eof") then
        return
    end
    if ONCE and event.reason == "eof" then return mp.command("quit") end
    if loaded_at and mp.get_time() - loaded_at > STABLE then return start() end
    if not whole then return play_whole() end
    if channels[current].streams[stream + 1] then
        stream = stream + 1
        load()
    else
        entry = nil
        show(tr("ist gerade nicht erreichbar.    ", "is not available at the moment.    ") .. KEYS)
    end
end)

local function bind(keys, watching, choosing)
    for _, key in ipairs(keys) do
        mp.add_forced_key_binding(key, "cloudkey-" .. key, function()
            if list then choosing() else watching() end
            list_timer:kill()
            if list then list_timer:resume() end
            redraw()
        end, { repeatable = true })
    end
end
bind({ "UP" }, zap(1), move(-1))
bind({ "DOWN" }, zap(-1), move(1))
bind({ "PGUP", "CHANNEL_UP" }, zap(1), move(-ROWS))
bind({ "PGDWN", "CHANNEL_DOWN" }, zap(-1), move(ROWS))
bind({ "LEFT" }, nothing, turn(-1))
bind({ "RIGHT" }, nothing, turn(1))
bind({ "ENTER", "KP_ENTER" }, open_list, choose)
bind({ "TAB", "MENU" }, open_list, close)
bind({ "ESC", "BS" }, leave, close)
bind({ "HOME", "q" }, leave, leave)
bind({ "SPACE", "PLAYPAUSE" }, function() mp.command("cycle pause") end, nothing)
bind({ "F8", "F9", "F10" }, volume, volume)

if log then
    mp.enable_messages("info")
    mp.register_event("log-message", function(event)
        note(event.level .. " " .. event.prefix .. ": " .. event.text:gsub("%s+$", ""))
    end)
    local dropped = 0
    mp.add_periodic_timer(10, function()
        local count = mp.get_property_number("frame-drop-count", 0)
        if count ~= dropped then
            dropped = count
            note(count .. " frames dropped in this channel")
        end
    end)
end

show(tr("wird geladen …    ", "loading …    ") .. KEYS)
start()
