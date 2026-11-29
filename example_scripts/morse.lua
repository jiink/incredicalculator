-- title:    Morse Code Trainer
-- api:      1
-- desc:     Tap dots and dashes; the letter lights up on the Morse tree as you key.
-- color:    0x2f8f4e
-- realtime: true

-- Keys: hold = as a straight key (short press dot, long press dash), or tap
-- 4 for a dot and 6 for a dash. A letter decodes after a pause of three dot
-- lengths. 0 adds a space, backspace deletes, Super+backspace clears,
-- + / - change the speed, * starts practice mode.

-- The Morse tree in heap order: node i's dash child is 2i and its dot child
-- 2i+1, starting from the root at 1. Spaces are codes with no letter.
local TREE = " TEMNAIOGKDWRUS  QZYCXBJP L FVH"
local NODES = #TREE

local BG, PANEL, EDGE, NODE = 0x17191c, 0x24272b, 0x5a5f66, 0x3a3e44
local NODE_TXT, LIT, LIT_TXT = 0xd8dde3, 0x35d45a, 0x0b1a0f
local CURRENT, HINT, WRONG = 0xff5a4e, 0xffc94a, 0xff4040
local TEXT, DIM = 0xffffff, 0x8a929c

local LEVEL_Y = { 22, 58, 94, 130, 166 } -- by depth, root first
local MAX_PATTERN = 5
local TONE, GOOD_NOTE, BAD_NOTE = 76, 84, 48

local wpm, unit
local node, pattern    -- the tree node keyed so far, and its dots and dashes
local key_down, press_start, last_end
local out
local flash, flash_until, flash_color
local practice, target, score, tries, hint

local function set_wpm(n)
    wpm = math.max(5, math.min(30, n))
    unit = 1200 // wpm -- a dot lasts 1200 / wpm ms
end

local function letter(i)
    local c = i <= NODES and TREE:sub(i, i) or " "
    return c ~= " " and c or nil
end

local function new_target()
    local previous = target
    repeat
        target = math.random(2, NODES)
    until letter(target) and target ~= previous
    hint = nil
end

function init()
    set_wpm(10)
    node, pattern = 1, ""
    key_down, press_start, last_end = false, 0, 0
    out = ""
    flash, flash_until, flash_color = nil, 0, LIT
    practice, target, score, tries, hint = false, nil, 0, 0, nil
end

local function depth(i)
    local d, p = 0, 1
    while i >= 2 * p do
        d, p = d + 1, 2 * p
    end
    return d, p
end

-- Each level splits the screen in two, dashes on the left.
local function pos(i)
    local d, p = depth(i)
    return (i - p + 0.5) * 320 / p, LEVEL_Y[d + 1]
end

-- Whether node a is on the way from the root to node b.
local function on_path(a, b)
    if not b then return false end
    while b > a do b = b // 2 end
    return a == b
end

local function add(dot)
    if #pattern < MAX_PATTERN then
        pattern = pattern .. (dot and "." or "-")
        node = node * 2 + (dot and 1 or 0)
    end
end

local function commit()
    local got = letter(node)
    out = (out .. (got or "?")):sub(-60)
    flash, flash_until, flash_color = node, millis() + 600, LIT
    if practice then
        tries = tries + 1
        if node == target then
            score = score + 1
            beep(GOOD_NOTE, 120, 2)
            new_target()
        else
            flash_color, hint = WRONG, target
            beep(BAD_NOTE, 250, 2)
        end
    end
    node, pattern = 1, ""
end

function on_key(key, action)
    local now = millis()
    if action == "enter" then
        if not key_down then
            key_down, press_start = true, now
            note_on(TONE)
        end
    elseif action == "4" or action == "6" then
        local length = action == "4" and unit or 3 * unit
        add(action == "4")
        beep(TONE, length)
        last_end = math.max(now, last_end) + length
    elseif action == "0" then
        if node > 1 then commit() end
        if out ~= "" and out:sub(-1) ~= " " then out = out .. " " end
    elseif action == "backspace" then
        if node > 1 then node, pattern = 1, "" else out = out:sub(1, -2) end
    elseif action == "clear" then
        out, node, pattern = "", 1, ""
    elseif action == "+" or action == "-" then
        set_wpm(wpm + (action == "+" and 1 or -1))
    elseif action == "*" then
        practice = not practice
        score, tries, node, pattern = 0, 0, 1, ""
        if practice then new_target() else target, hint = nil, nil end
    end
end

function on_key_up(key)
    if key == "=" and key_down then
        key_down = false
        note_off()
        local now = millis()
        add(now - press_start < 2 * unit)
        last_end = now
    end
end

local function circle(x, y, r, color)
    round_rect(x - r, y - r, 2 * r, 2 * r, r, color)
end

local function draw_tree(live, flashing)
    for i = 2, NODES do
        if letter(i) or i == live then
            local x1, y1 = pos(i // 2)
            local x2, y2 = pos(i)
            if i < 4 then y1 = y1 + 6 end
            local color, width = EDGE, 2
            if on_path(i, hint) then color, width = HINT, 3 end
            if on_path(i, flashing) then color, width = flash_color, 3 end
            if on_path(i, live) then color, width = LIT, 3 end
            line(x1, y1, x2, y2, color, width)
        end
    end

    local root = (live > 1 or flashing) and LIT or EDGE
    triangle(150, 14, 170, 14, 160, 28, root)

    for i = 2, NODES do
        local c = letter(i)
        if c or i == live then
            local x, y = pos(i)
            local r = i >= 16 and 8 or 9
            local fill, ink = NODE, NODE_TXT
            if i == hint then circle(x, y, r + 2, HINT) end
            if i == live then
                fill, ink = c and CURRENT or WRONG, TEXT
            elseif on_path(i, live) then
                fill, ink = LIT, LIT_TXT
            elseif on_path(i, flashing) then
                fill, ink = flash_color, LIT_TXT
                if i == flashing then circle(x, y, r + 3, TEXT) end
            end
            circle(x, y, r, fill)
            text(c or "?", x, y + 0.6, 4, ink, "center")
        end
    end
end

-- Dots and dashes of the letter being keyed, centered at y.
local function draw_pattern(code, y)
    local x = 160 - (#code * 20 - 6) / 2
    for k = 1, #code do
        if code:sub(k, k) == "." then
            circle(x + 7, y, 4, LIT)
        else
            round_rect(x, y - 4, 14, 8, 4, LIT)
        end
        x = x + 20
    end
end

function update()
    local now = millis()
    if node > 1 and not key_down and now >= last_end + 3 * unit then
        commit()
    end

    -- A held key shows as a dot until it's long enough for a dash.
    local live, code = node, pattern
    if key_down and #pattern < MAX_PATTERN then
        local dot = now - press_start < 2 * unit
        live = node * 2 + (dot and 1 or 0)
        code = code .. (dot and "." or "-")
    end

    clear(BG)
    text(wpm .. " WPM", 6, 10, 4, DIM)
    if practice then
        text(score .. "/" .. tries, 314, 10, 4, DIM, "right")
        text("Send:", 6, 26, 4, DIM)
        text(letter(target), 30, 38, 7, HINT, "center")
    else
        text("FREE", 314, 10, 4, DIM, "right")
    end

    draw_tree(live, now < flash_until and flash or nil)

    round_rect(4, 182, 312, 54, 6, PANEL)
    draw_pattern(code, 194)
    local shown = out
    while text_width(shown, 6) > 296 do shown = shown:sub(2) end
    if shown == "" and code == "" then
        text("= key  4 dot  6 dash  0 space  * practice", 160, 224, 3.5, DIM, "center")
    else
        text(shown .. ((now // 500) % 2 == 0 and "_" or ""), 12, 224, 6, TEXT)
    end
end
