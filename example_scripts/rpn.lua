-- title: RPN Calculator
-- api:   1
-- desc:  Reverse Polish notation calculator with a stack and undo.
-- color: 0x8a4f7d
-- repeat: true

-- RPN calculator: type a number, press = (Enter) to push it onto the stack,
-- then press an operator to apply it to the top of the stack.
--
--   2 = 3 + 4 *      gives (2 + 3) * 4 = 20
--
-- An operator pushes any number you are still typing first, so "2 = 3 +" works
-- too. Pressing = on an empty entry duplicates the top of the stack.
--
--   0-9, Super+0   type a number (digits and ".")
--   =              push the entry (or duplicate the top)
--   + - * /        add, subtract, multiply, divide
--   Shift+=  ^     power              Shift+*  %   remainder
--   Shift+6  ~     negate the entry (or the top of the stack)
--   F1 (Super+*)   swap the top two   F2 (Super+-)  duplicate the top
--   F3 (Super++)   square root        F4 (Super+=)  1/x
--   Backspace      delete a digit; with an empty entry, drop the top
--   Super+Bksp     clear everything   Super+/       undo

local BG     = 0x161018
local EDGE   = 0x8a4f7d
local TEXT   = 0xffffff
local DIM    = 0x9a8aa5
local ERR    = 0xff8a8a
local VISIBLE = 5      -- stack levels on screen
local MAX_STACK = 20
local MAX_UNDO = 10

local entry = math_input{
    x = 10, y = 182, w = 300, h = 32,
    bg = 0x2a2030, focus_bg = 0xffffff, size = 12,
}

local stack   -- stack[#stack] is the top (level 1)
local history -- earlier copies of the stack, for undo
local msg     -- error shown in the title bar, cleared on the next key

-- About 10 significant digits for display.
local function show(n)
    if n ~= n then return "nan" end
    if n == math.huge then return "inf" end
    if n == -math.huge then return "-inf" end
    return string.format("%.10g", n)
end

-- As show(), but as an expression the entry box can hold
-- (1.5e-05 becomes 1.5*10^-5).
local function as_text(n)
    local s = show(n)
    local mantissa, exp = s:match("^(.-)e([-+]%d+)$")
    if mantissa then
        s = mantissa .. "*10^" .. tonumber(exp)
    end
    return s
end

local function snapshot()
    local copy = {}
    for i = 1, #stack do copy[i] = stack[i] end
    history[#history + 1] = copy
    if #history > MAX_UNDO then table.remove(history, 1) end
end

local function entry_empty()
    return entry:text() == ""
end

-- Pushes the entry onto the stack. Returns false (with msg set) if it can't.
local function commit()
    if entry_empty() then return true end
    local v = entry:value()
    if v == nil then
        msg = "bad number"
        return false
    end
    if #stack >= MAX_STACK then
        msg = "stack full"
        return false
    end
    stack[#stack + 1] = v
    entry:clear()
    return true
end

-- Number of values available: the stack plus a pending entry.
local function available()
    return #stack + (entry_empty() and 0 or 1)
end

local BINARY = {
    ["+"] = function(a, b) return a + b end,
    ["-"] = function(a, b) return a - b end,
    ["*"] = function(a, b) return a * b end,
    ["/"] = function(a, b)
        if b == 0 then return nil, "divide by zero" end
        return a / b
    end,
    ["^"] = function(a, b)
        local r = a ^ b
        if r ~= r then return nil, "undefined" end
        return r
    end,
    ["%"] = function(a, b)
        if b == 0 then return nil, "divide by zero" end
        return math.fmod(a, b)
    end,
}

local UNARY = {
    F3 = function(a)
        if a < 0 then return nil, "sqrt of negative" end
        return math.sqrt(a)
    end,
    F4 = function(a)
        if a == 0 then return nil, "divide by zero" end
        return 1 / a
    end,
}

local function binary(op)
    if available() < 2 then
        msg = "need two values"
        return
    end
    snapshot()
    if not commit() then return end
    local b = table.remove(stack)
    local a = table.remove(stack)
    local r, err = BINARY[op](a, b)
    if r == nil then
        stack[#stack + 1] = a
        stack[#stack + 1] = b
        msg = err
    else
        stack[#stack + 1] = r
    end
end

local function unary(action)
    if available() < 1 then
        msg = "stack empty"
        return
    end
    snapshot()
    if not commit() then return end
    local a = table.remove(stack)
    local r, err = UNARY[action](a)
    if r == nil then
        stack[#stack + 1] = a
        msg = err
    else
        stack[#stack + 1] = r
    end
end

local function negate()
    if not entry_empty() then
        local v = entry:value()
        if v == nil then
            msg = "bad number"
        else
            entry:set_text(as_text(-v))
        end
    elseif #stack > 0 then
        snapshot()
        stack[#stack] = -stack[#stack]
    else
        msg = "stack empty"
    end
end

local function swap()
    if available() < 2 then
        msg = "need two values"
        return
    end
    snapshot()
    if not commit() then return end
    local n = #stack
    stack[n], stack[n - 1] = stack[n - 1], stack[n]
end

local function enter()
    if entry_empty() then
        -- Duplicate the top of the stack.
        if #stack == 0 then
            msg = "stack empty"
        elseif #stack >= MAX_STACK then
            msg = "stack full"
        else
            snapshot()
            stack[#stack + 1] = stack[#stack]
        end
    else
        snapshot()
        commit()
    end
end

local function drop()
    if #stack == 0 then
        msg = "stack empty"
        return
    end
    snapshot()
    stack[#stack] = nil
end

local function undo()
    local last = table.remove(history)
    if last then
        stack = last
        entry:clear()
    else
        msg = "nothing to undo"
    end
end

function init()
    stack = {}
    history = {}
    msg = nil
    entry:clear()
end

-- Actions the entry box handles itself: typing a number and moving the cursor.
local function is_typing(action)
    return action:match("^%d$") ~= nil
        or action == "." or action == "left" or action == "right"
        or action == "home" or action == "end"
end

function on_key(key, action, is_repeat)
    msg = nil
    if action == nil then return end

    if is_typing(action) then
        entry:key()
    elseif action == "backspace" then
        if entry_empty() then
            -- Only a fresh press drops; holding backspace to clear the entry
            -- shouldn't go on to empty the stack.
            if not is_repeat then drop() end
        else
            entry:key()
        end
    elseif action == "enter" then
        enter()
    elseif BINARY[action] then
        binary(action)
    elseif UNARY[action] then
        unary(action)
    elseif action == "~" then
        negate()
    elseif action == "F1" then
        swap()
    elseif action == "F2" then
        if not entry_empty() then enter() end
        enter()
    elseif action == "clear" then
        snapshot()
        stack = {}
        entry:clear()
    elseif action == "undo" then
        undo()
    end
end

function update()
    clear(BG)
    line(0, 20, 320, 20, EDGE)
    line(0, 220, 320, 220, EDGE)
    text("RPN", 6, 15, 6, TEXT)
    if msg then
        text(msg, 314, 15, 5, ERR, "right")
    end

    -- The top of the stack is level 1, just above the entry box.
    for level = VISIBLE, 1, -1 do
        local y = 52 + (VISIBLE - level) * 25
        local v = stack[#stack - level + 1]
        if v ~= nil then
            text(level .. ":", 10, y, 5, DIM)
            text(show(v), 310, y, 6, TEXT, "right")
        end
    end
    if #stack > VISIBLE then
        text("+" .. (#stack - VISIBLE) .. " more", 160, 36, 4, DIM, "center")
    end

    entry:draw(true)
    text("F1 swap  F2 dup  F3 sqrt  F4 1/x  ~ neg  ^ pow", 160, 233, 3.5, DIM, "center")
end
