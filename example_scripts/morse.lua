-- title:    Morse Code Trainer
-- api:      1
-- desc:     Tap dots and dashes; the letter lights up on the Morse tree as you key.
-- color:    0x2f8f4e
-- realtime: true

-- Morse Code Trainer: key Morse code and watch it decode live on a Morse
-- tree. Dashes branch left, dots branch right, so the path you light up while
-- keying ends on the letter you are sending.
--
-- Keys:
--   =            straight key: hold for a tone. A short press is a dot, one
--                held at least two dot lengths is a dash.
--   4 / 6        send a dot / a dash
--   0            add a space between words
--   backspace    drop the letter being keyed, or else the last decoded one
--   Super+bksp   clear the decoded text
--   + / -        faster / slower (words per minute)
--   *            practice mode: send the letter shown at the top
--
-- A letter is decoded once you stop keying for three dot lengths.

local CODES = {
    A = ".-",   B = "-...", C = "-.-.", D = "-..",  E = ".",    F = "..-.",
    G = "--.",  H = "....", I = "..",   J = ".---", K = "-.-",  L = ".-..",
    M = "--",   N = "-.",   O = "---",  P = ".--.", Q = "--.-", R = ".-.",
    S = "...",  T = "-",    U = "..-",  V = "...-", W = ".--",  X = "-..-",
    Y = "-.--", Z = "--..",
    ["0"] = "-----", ["1"] = ".----", ["2"] = "..---", ["3"] = "...--",
    ["4"] = "....-", ["5"] = ".....", ["6"] = "-....", ["7"] = "--...",
    ["8"] = "---..", ["9"] = "----.",
}
local LETTERS = "ABCDEFGHIJKLMNOPQRSTUVWXYZ"

local DECODE = {}
for letter, code in pairs(CODES) do DECODE[code] = letter end

-- Colors
local BG       = 0x17191c
local PANEL    = 0x24272b
local EDGE     = 0x5a5f66
local NODE     = 0x3a3e44
local NODE_TXT = 0xd8dde3
local LIT      = 0x35d45a
local LIT_TXT  = 0x0b1a0f
local CURRENT  = 0xff5a4e
local HINT     = 0xffc94a
local WRONG    = 0xff4040
local TEXT     = 0xffffff
local DIM      = 0x8a929c

-- Tree layout
local ROOT_X, ROOT_Y = 160, 22
local LEVEL_Y = { 58, 94, 130, 166 }
local MAX_DEPTH = #LEVEL_Y
local MAX_PATTERN = 6

-- Sound
local TONE = 76        -- E5, about 660 Hz
local GOOD_NOTE = 84
local BAD_NOTE = 48

-- State
local wpm, unit
local pattern          -- dots and dashes keyed for the current letter
local key_down         -- whether the straight key (=) is held
local press_start      -- when it went down
local last_end         -- when the last element's tone ends
local out              -- decoded text
local flash_code, flash_until, flash_color
local practice, target, score, tries, hint_code

local function set_wpm(n)
    wpm = math.max(5, math.min(30, n))
    unit = 1200 // wpm     -- PARIS timing: a dot lasts 1200 / wpm ms
end

local function new_target()
    local previous = target
    repeat
        local i = math.random(#LETTERS)
        target = LETTERS:sub(i, i)
    until target ~= previous
    hint_code = nil
end

function init()
    set_wpm(10)
    pattern = ""
    key_down = false
    press_start = 0
    last_end = 0
    out = ""
    flash_code, flash_until, flash_color = nil, 0, LIT
    practice = false
    target = nil
    score, tries = 0, 0
end

-- Where a code's node sits: each level splits the screen in two, dashes left.
local function pos(code)
    local depth = #code
    if depth == 0 then return ROOT_X, ROOT_Y end
    local slot = 0
    for k = 1, depth do
        slot = slot * 2 + (code:sub(k, k) == "." and 1 or 0)
    end
    return (slot + 0.5) * 320 / 2 ^ depth, LEVEL_Y[depth]
end

local function add_element(element)
    if #pattern < MAX_PATTERN then
        pattern = pattern .. element
    end
end

local function commit()
    local now = millis()
    local letter = DECODE[pattern] or "?"
    out = out .. letter
    if #out > 60 then out = out:sub(-60) end
    flash_code, flash_until, flash_color = pattern, now + 600, LIT
    if practice then
        tries = tries + 1
        if letter == target then
            score = score + 1
            beep(GOOD_NOTE, 120, 2)
            new_target()
        else
            flash_color = WRONG
            hint_code = CODES[target]
            beep(BAD_NOTE, 250, 2)
        end
    end
    pattern = ""
end

function on_key(key, action)
    local now = millis()
    if key == "=" and action == "enter" then
        if not key_down then
            key_down = true
            press_start = now
            note_on(TONE)
        end
    elseif action == "4" then
        add_element(".")
        beep(TONE, unit)
        last_end = math.max(now, last_end) + unit
    elseif action == "6" then
        add_element("-")
        beep(TONE, 3 * unit)
        last_end = math.max(now, last_end) + 3 * unit
    elseif action == "0" then
        if pattern ~= "" then commit() end
        if out ~= "" and out:sub(-1) ~= " " then out = out .. " " end
    elseif action == "backspace" then
        if pattern ~= "" then
            pattern = ""
        else
            out = out:sub(1, -2)
        end
    elseif action == "clear" then
        out = ""
        pattern = ""
    elseif action == "+" then
        set_wpm(wpm + 1)
    elseif action == "-" then
        set_wpm(wpm - 1)
    elseif action == "*" then
        practice = not practice
        score, tries = 0, 0
        pattern = ""
        if practice then new_target() else target, hint_code = nil, nil end
    end
end

function on_key_up(key)
    if key == "=" and key_down then
        key_down = false
        note_off()
        local now = millis()
        add_element(now - press_start < 2 * unit and "." or "-")
        last_end = now
    end
end

-- ---- Drawing ----

local function circle(x, y, r, color)
    round_rect(x - r, y - r, 2 * r, 2 * r, r, color)
end

-- Every node on the way to `code`, as a set of codes.
local function path_set(code)
    local set = {}
    if code then
        for k = 0, #code do set[code:sub(1, k)] = true end
    end
    return set
end

local function draw_edge(code, color, width)
    local x1, y1 = pos(code:sub(1, -2))
    local x2, y2 = pos(code)
    if #code == 1 then y1 = y1 + 6 end
    line(x1, y1, x2, y2, color, width)
end

local function draw_path(code, color)
    for k = 1, math.min(#code, MAX_DEPTH) do
        draw_edge(code:sub(1, k), color, 3)
    end
end

local function draw_tree(live, now)
    local flashing = flash_code and now < flash_until
    local lit = path_set(live)
    local flash = path_set(flashing and flash_code or nil)

    -- Branches, then the lit paths over them.
    for _, code in pairs(CODES) do
        if #code <= MAX_DEPTH then draw_edge(code, EDGE, 2) end
    end
    if hint_code then draw_path(hint_code, HINT) end
    if flashing then draw_path(flash_code, flash_color) end
    draw_path(live, LIT)

    -- The root: a funnel, like a key's lever.
    local root_color = (live ~= "" or flashing) and LIT or EDGE
    triangle(ROOT_X - 10, ROOT_Y - 8, ROOT_X + 10, ROOT_Y - 8, ROOT_X, ROOT_Y + 6, root_color)

    for letter, code in pairs(CODES) do
        local depth = #code
        if depth <= MAX_DEPTH then
            local x, y = pos(code)
            local r = depth == MAX_DEPTH and 8 or 9
            local fill, ink = NODE, NODE_TXT
            if hint_code and code == hint_code then
                circle(x, y, r + 2, HINT)
            end
            if code == live then
                fill, ink = CURRENT, TEXT
            elseif lit[code] then
                fill, ink = LIT, LIT_TXT
            elseif flash[code] then
                fill, ink = flash_color, LIT_TXT
                if code == flash_code then circle(x, y, r + 3, TEXT) end
            end
            circle(x, y, r, fill)
            text(letter, x, y + 0.6, 4, ink, "center")
        end
    end

    -- A path that leads to no letter: show where it went wrong.
    if live ~= "" and #live <= MAX_DEPTH and not DECODE[live] then
        local x, y = pos(live)
        circle(x, y, 8, WRONG)
        text("?", x, y + 0.6, 4, TEXT, "center")
    end
end

-- Dots and dashes of the letter being keyed, centered at y.
local function draw_pattern(code, y)
    local width = 0
    for k = 1, #code do
        width = width + (code:sub(k, k) == "." and 8 or 20) + 6
    end
    local x = 160 - (width - 6) / 2
    for k = 1, #code do
        if code:sub(k, k) == "." then
            circle(x + 4, y, 4, LIT)
            x = x + 14
        else
            round_rect(x, y - 4, 20, 8, 4, LIT)
            x = x + 26
        end
    end
end

function update()
    local now = millis()

    -- Decode once the key has been quiet for a letter gap.
    if pattern ~= "" and not key_down and now >= last_end + 3 * unit then
        commit()
    end

    -- The element being held shows as a dot until it's long enough for a dash.
    local live = pattern
    if key_down and #pattern < MAX_PATTERN then
        live = live .. (now - press_start < 2 * unit and "." or "-")
    end

    clear(BG)
    text(wpm .. " WPM", 6, 10, 4, DIM)
    if practice then
        text(score .. "/" .. tries, 314, 10, 4, DIM, "right")
        text("Send:", 6, 26, 4, DIM)
        text(target, 30, 38, 7, HINT, "center")
    else
        text("FREE", 314, 10, 4, DIM, "right")
    end

    draw_tree(live, now)

    -- Bottom panel: the letter being keyed and the decoded text.
    round_rect(4, 182, 312, 54, 6, PANEL)
    if live ~= "" then
        draw_pattern(live, 194)
    end
    local shown = out
    while shown ~= "" and text_width(shown, 6) > 296 do
        shown = shown:sub(2)
    end
    if shown == "" and live == "" then
        text("= key  4 dot  6 dash  0 space  * practice", 160, 224, 3.5, DIM, "center")
    else
        local cursor = (now // 500) % 2 == 0 and "_" or ""
        text(shown .. cursor, 12, 224, 6, TEXT)
    end
end
