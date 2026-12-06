> [!WARNING]
> Scripting is an experimental feature.
> There may be missing things, things that don't work, and things that will break or change in the future.

> [!WARNING]
> AI wrote this. I don't like this, and I didn't even read it. A real version - perhaps similar to the [TIC-80 wiki](https://github.com/nesbox/TIC-80/wiki/API) - is coming soon-ish... if people want it... :|

>  [!NOTE]
> You can see example scripts [here](https://github.com/jiink/incredicalculator/tree/main/example_scripts)!

# Incredicalculator scripting quick reference

A scripted app is one Lua 5.4 file (`.lua`, at most **16 KiB**). Each file in
the root of the script drive becomes an app in the apps menu. For working
examples, see `bouncer.lua` (animation, raw keys), `ohmslaw.lua` (number
entry with `math_input`) and `macropad.lua` (typing on the computer).

## Getting scripts onto the calculator

| Where | How |
|---|---|
| **Calculator** | Plug it into a computer with a USB cable. The `INCREDICALC` drive appears whatever the calculator is doing, even with the screen asleep. Copy `.lua` files to the root of the drive. Subfolders, hidden files and dot files such as macOS `._name` files are ignored. Unplugged, USB is off entirely. |
| **Live editing** | About half a second after the computer saves, the scripts reload: new files show up in the menu, and an open scripted app restarts with the new code or shows the error. |
| **Web app** | Drop `.lua` files onto the page, or use **Add script…** in the ⋯ menu. |
| **PC app** | Only runs the bundled scripts (`bouncer.lua`, `colors.lua`, `face.lua`). |

If the computer says the drive needs formatting, the default FAT format works.

## Skeleton

```lua
-- title:    My App
-- api:      1
-- author:   You
-- desc:     Counts presses of the = key.
-- color:    0x2a6f97
-- realtime: false

local count                      -- state lives in top-level variables

function init()                  -- each time the app is opened
    count = 0
end

function on_key(key, action)     -- a key was pressed
    if action == "enter" then count = count + 1 end
end

function on_key_up(key)          -- a key was released
end

function update()                -- draw the whole screen
    clear(0x101820)
    text("Count: " .. count, 160, 120, 8, 0xffffff, "center")
end
```

- **Header:** see [the header comment](#header-comment) below. All of it is optional, but do set `api`.
- **Hooks:** all are optional global functions. Missing hooks do nothing.
- **Lifetime:** the file runs from the top every time the app is opened, then `init()` runs. Nothing is kept after you leave the app, and nothing persists across power cycles.
- **Drawing:** only works inside `update()`; drawing in another hook stops the script with an error. Draw the whole screen every time, starting with `clear()`.
- **Errors:** an error stops the script and shows the message with its line number. Reopen the app, or save the file again while editing live, to retry.

## Header comment

The comment lines at the very top of the file set how the app appears in the menu. The menu reads them without running the script, so the name and icon show even if the script has a bug.

| Field | Default | Meaning |
|---|---|---|
| `api` | the current version | the script API version the script was written for; currently `1`. See [API versions](#api-versions). |
| `title` | the file name without `.lua` | the name in the menu |
| `author` | none | who made it |
| `desc` | none | a one-line description |
| `color` | picked from the name | menu card color: `0x2a6f97`, `#2a6f97` or `2a6f97` |
| `icon` | the title's first two letters | a `VM1:...` string from the vitmap editor, on one line. The menu draws its first frame at 3× size, so make it about 16 × 16 around its origin. |
| `realtime` | `false` | `true` runs `update` every frame (about 60 per second). Otherwise `update` runs only after input. |
| `repeat` | `false` | which keys auto-repeat while held, as on a computer keyboard. `true` repeats the arrows and backspace (`left right up down backspace`); or list the `action`s to repeat, separated by spaces or commas, like `-- repeat: left right`. See [Keys](#keys). |

- **Where it ends:** the header is the run of `--` lines at the start of the file. The first line that isn't one ends it, so leave a blank line before any longer comment.
- **Format:** each field is `-- key: value`. Keys are lowercase. If a key appears twice, the first one counts. Other comment lines are ignored.
- **Mistakes:** a field with a bad value (like an `icon` that isn't a valid vitmap) leaves the menu with its default, and opening the app shows the error.

### API versions

Scripting is still experimental, so the script API will change in ways that break existing scripts, and old versions are not kept working. Each such change bumps the API version. A script whose `api` doesn't match the firmware still shows in the menu, but opening it shows an error saying whether the script or the firmware needs updating, instead of failing somewhere in the middle. A script without `api` is run as if written for the current version, so after a breaking change it may fail with a confusing error instead. Set it in any script you share.

To update a script, make the changes listed below for each version after the one it was written for, then set its `api` to the current version.

| Version | Changes |
|---|---|
| `1` | The first versioned API. |

## Keys

`on_key(key, action, is_repeat)` runs once per press, and `on_key_up(key)` once when that key is let go. `on_key_up` only runs for keys whose press your app received: not for one held down while the app opened, nor for the shell's own presses.

- **Auto-repeat:** keys only repeat if the [header](#header-comment) asks for them with `repeat`. Then holding one of those keys calls `on_key` again after 0.4 s, and every 0.05 s after that, with `is_repeat` set to `true`. The repeat stops when the key is let go, another key is pressed, or the modifiers change so the key's `action` isn't one you listed. `on_key_up` still runs once, at the end. For other held-key behavior, use `is_down(key)` with `realtime: true`.

- **`key`** is the physical key, named by its main legend: `"0"`–`"9"`, `"backspace"`, `"/"`, `"*"`, `"-"`, `"+"`, `"="`, `"shift"` or `"super"`.
- **`is_repeat`** is `true` when the call is an auto-repeat, and `false` for a real press. (Lua reserves the word `repeat`, so don't name the parameter that.)
- **`action`** is what the key's printed legend means with the modifier held. Prefer it, so your app uses the same keys as the built-in ones.
  - It is `nil` for Shift and Super themselves.
  - F1–F4 are the Super legends of * − + =, so `action == "F1"` means Super + *.

| `key` | alone | Shift | Super |
|---|---|---|---|
| `"0"` | `"0"` | `"A"` | `"."` |
| `"1"` | `"1"` | `"B"` | `"end"` |
| `"2"` | `"2"` | `"C"` | `"down"` |
| `"3"` | `"3"` | `"D"` | *(brightness)* |
| `"4"` | `"4"` | `"E"` | `"left"` |
| `"5"` | `"5"` | `"F"` | `"ok"` |
| `"6"` | `"6"` | `"~"` | `"right"` |
| `"7"` | `"7"` | `"("` | `"home"` |
| `"8"` | `"8"` | `")"` | `"up"` |
| `"9"` | `"9"` | `"0x"` | *(volume)* |
| `"backspace"` | `"backspace"` | `"&"` | `"clear"` |
| `"/"` | `"/"` | `"\|"` | `"undo"` |
| `"*"` | `"*"` | `"%"` | `"F1"` |
| `"-"` | `"-"` | `"<<"` | `"F2"` |
| `"+"` | `"+"` | `">>"` | `"F3"` |
| `"="` | `"enter"` | `"^"` | `"F4"` |

- **Reserved:** your app never sees Super + Shift, which returns to the menu, or Super with 9 or 3, which adjust volume and brightness. `is_down` also reports those keys as up until they are released.
- **Modifier modes:** Shift and Super follow the user's key mode (Normal, Sticky or Toggle). `action` and `is_down("shift")` already account for it.

## Number and expression entry: `math_input`

This is the same input box the built-in apps use, so don't write your own text entry.

```lua
local box = math_input{ x = 10, y = 40, w = 300, h = 32 }  -- top level or init()

function on_key(key, action)
    local r = box:key()            -- hand it the key being pressed
    if r == "enter" then result = box:value() end
end

function update()
    clear(0)
    box:draw(true)                 -- true = focused (highlighted, with cursor)
end
```

**Options** (all optional):

| Option | Default | Meaning |
|---|---|---|
| `x`, `y`, `w`, `h` | 10, 40, 300, 40 | position and size |
| `mode` | `"expression"` | `"expression"`, `"integer"` or `"hex"` |
| `text` | empty | starting text |
| `size` | `h * 0.4` | largest text size; long text shrinks to fit |
| `bg`, `focus_bg` | `0x1d2733`, `0xffffff` | fill when unfocused and focused. Text is white unfocused and black focused, so keep `focus_bg` light. |
| `border` | none | outline color |

**Methods** (call them with a colon):

| Method | Does |
|---|---|
| `box:key()` | Only inside `on_key`. Returns `"changed"`, `"handled"`, `"enter"`, `"up"`, `"down"`, `"left"`, `"right"`, or `nil` if the box doesn't use the key. Moving the cursor past either end, or pressing Super+8 or Super+2, returns a direction so you can move focus. A held, auto-repeating left or right arrow stops at the end of the text instead (returning `"handled"`), and one undo brings back everything a held backspace deleted. |
| `box:draw(focused)` | Only inside `update`. |
| `box:value()` | The number, or `nil` if the box is empty or invalid. Expressions are evaluated, so `3.3/2` gives `1.65`. Full double precision. |
| `box:text()`, `box:set_text(s)`, `box:clear()` | `set_text` returns `false`, and leaves the box unchanged, if `s` doesn't fit or has characters the mode can't type. |

**Keys in expression mode:**
- **Typing:** digits; `/ * - +` from the right column; `.` with Super+0 or Shift+6; parentheses with Shift+7 and Shift+8; `^` with Shift+=.
- **Editing:** ⌫ deletes; Super+⌫ clears; Super+/ undoes.
- **Moving:** Super+4 and Super+6 move the cursor; Super+7 and Super+1 jump to the start and end.

**Limits:**
- At most **8** boxes per script, each holding up to **40** characters.
- Expression mode can't hold `e` notation. Write `1.5*10^-5` instead.

## Drawing

The screen is **320 × 240** with (0, 0) at the top left. Colors are integers `0xRRGGBB`, or `rgb(r, g, b)` with each part 0–255. Coordinates may be fractional; rectangles round down to whole pixels.

| Function | Notes |
|---|---|
| `clear(color)` | fill the screen |
| `line(x1, y1, x2, y2, color [, width])` | width defaults to 2 |
| `rect(x, y, w, h, color)` | filled |
| `rect_outline(x, y, w, h, color, width)` | |
| `round_rect(x, y, w, h, radius, color)` | filled |
| `triangle(x1, y1, x2, y2, x3, y3, color)` | filled |
| `polygon({x1, y1, x2, y2, x3, y3, ...}, color)` | filled; 3 to 100 points |
| `text(s, x, y, size, color [, align])` | align: `"left"` (default), `"center"` or `"right"` |
| `text_width(s, size)` | width in pixels |

**Text:**
- **Font:** a stroke font, ASCII only. Characters outside ASCII draw as placeholders.
- **Size:** capitals are about **2.1 × size** pixels tall, and characters average about **2 × size** pixels wide.
- **Position:** capitals span from `y - 1.2*size` to `y + 0.9*size`. Use `y + 0.9*size` as the baseline.
- **Typical sizes:** 4–5 for small print, 6 for normal text, 8–10 for headings.
- **Line breaks:** `"\n"` starts a new line `2.5 × size` pixels lower.

## Vector graphics: `vitmap`

Vitmaps can be authored here: https://jiink.github.io/vitmap-maker/

Paste a vitmap exported from the vitmap editor (a `VM1:...` string) to draw shapes and animations without listing their points yourself.

```lua
local ship = vitmap[[VM1:AAEIAgRJZGxl...]]   -- top level or init(); a bad string is an error

function update()
    clear(0)
    ship:draw(160, 120)                                      -- first action, frame 1, actual size
    ship:draw(80, 60, { action = "Thrust", frame = ship:frame_at("Thrust"), scale = 2, rot = angle })
end
```

**`ship:draw(x, y [, options])`** draws one frame with the vitmap's origin at `x, y`. It only works inside `update`. The options are all optional:

| Option | Default | Meaning |
|---|---|---|
| `action` | 1 | the action's name, or its number in the editor's list |
| `frame` | 1 | frame number, from 1. A frame that doesn't exist is an error. |
| `scale` | 1 | size multiplier for both axes |
| `sx`, `sy` | `scale` | size multiplier per axis. A negative value mirrors the drawing. |
| `rot` | 0 | rotation in radians, clockwise on screen |

**Other methods** (call them with a colon). Wherever a method takes `action`, you can leave it out to use the first one.

| Method | Returns |
|---|---|
| `ship:frame_at([action] [, ms])` | The frame to show `ms` milliseconds into the action, at the vitmap's frame rate. `ms` defaults to `millis()`. Looping actions wrap around; the others stop on their last frame. To play a one-shot from the start, pass `millis() - started`. |
| `ship:frames([action])` | the number of frames |
| `ship:actions()` | a list of the action names, in order |
| `ship:fps()` | the frame rate the vitmap was made for |

**Colors:** a shape's alpha isn't blended. A fill with alpha 0 isn't drawn, and any other alpha is drawn opaque. Each shape's border is drawn first, then its fill.

## Other functions

| Function | Returns |
|---|---|
| `millis()` | milliseconds since the calculator started (integer) |
| `is_down(key)` | whether a key (named like `on_key`'s `key`) is held now |
| `print(...)` | writes to the log: browser console on web, terminal on PC. Discarded on the calculator. At most 8 lines per hook call are kept. |

## Sound

Scripts play notes on the calculator's synth: one note per channel, channels 1–3 (left out, the channel is 1). Notes are [MIDI note numbers](https://en.wikipedia.org/wiki/Piano_key_frequencies) 0–127: 60 is middle C, 69 is A 440 Hz, and each step is a semitone.

| Function | Does |
|---|---|
| `note_on(note, [channel])` | Plays `note` until `note_off`. Replaces the channel's note, starting over even if it's the same one. |
| `note_off([channel])` | Lets the channel's note fade out. |
| `notes_off()` | Lets every channel's note fade out. |
| `beep(note, ms, [channel])` | Plays `note` for `ms` milliseconds, then lets it fade out. Works without `realtime: true`. |

- **Sound:** every note uses the same short, plucky tone. The volume is the calculator's volume setting.
- **When it plays:** notes start after the hook that asked for them returns, so a `note_on` and `note_off` in the same call play nothing.
- **Let go for you:** every note fades out when you leave the app, when the script stops with an error, and when it reloads.
- **Holding:** to play a note while a key is held, `note_on` in `on_key` and `note_off` in `on_key_up`.

## Typing on the computer (USB keyboard)

Plugged into a computer, the calculator is a USB keyboard with media keys (and a gamepad, below) as well as a drive, so a script can press keys there: a macropad, a shortcut pad, a media remote. See `macropad.lua`. The keyboard stays silent until a script presses something.

**Permission:** the first time an app session tries to press a key or move a gamepad control, the app asks whether to allow it. Press Enter (`=`) to allow or ⌫ to deny; the script doesn't see either press. Until it is allowed, and for the rest of the session once denied, presses are dropped: the functions below return `false` and change nothing. It is asked again each time the app is opened.

| Function | Does |
|---|---|
| `hid_press(key)` | Holds `key` down on the computer until `hid_release`. Returns `false`, and presses nothing, when 6 keys (not counting modifiers) are already held or input isn't allowed. |
| `hid_release(key)` | Lets `key` up. Does nothing if it isn't held. |
| `hid_release_all()` | Lets every key the script holds up, and every gamepad control go. |
| `hid_connected()` | Whether a computer is connected to receive keys. Presses made while it isn't are dropped. |

- **Combos and taps:** press the modifier, then the key; release in reverse. A press and release in the same call is a tap: `hid_press("ctrl") hid_press("c") hid_release("c") hid_release("ctrl")`.
- **Holding:** to mirror a calculator key, press in `on_key` and release in `on_key_up`. The computer then repeats the key while it is held, as a keyboard would.
- **Let go for you:** every key the script holds is released when you leave the app, when the script stops with an error, and when it reloads.
- **Limits:** 6 keys plus modifiers at once, one media key at a time (pressing another replaces it), and at most 32 presses and releases (keys and gamepad together) per frame (more stops the script with an error). Axis moves in a row count once.
- **Layout:** keys are positions on a US keyboard. The computer's keyboard layout decides what they type, so `"z"` types `y` on a German layout.
- **PC and web:** nothing is typed; each change is written to the log, like `hid: keyboard: left_ctrl c` or `hid: gamepad: a up lx=-1.00`.

**Key names** (or pass a [HID usage](https://usb.org/document-library/hid-usage-tables-15) number: `hid_press(0x68)` for F13, `hid_press(0xE9, "media")` for a media key):

| Kind | Names |
|---|---|
| Letters, digits | `"a"`–`"z"`, `"0"`–`"9"` |
| Function keys | `"f1"`–`"f24"` |
| Modifiers | `"ctrl"`, `"shift"`, `"alt"`, `"gui"` (Windows/Command), or `"left_ctrl"`, `"right_ctrl"`, … `"right_gui"` |
| Editing | `"enter"`, `"escape"`, `"backspace"`, `"tab"`, `"space"`, `"delete"`, `"insert"`, `"caps_lock"` |
| Navigation | `"up"`, `"down"`, `"left"`, `"right"`, `"home"`, `"end"`, `"page_up"`, `"page_down"` |
| Symbols | `"minus"`, `"equal"`, `"left_bracket"`, `"right_bracket"`, `"backslash"`, `"semicolon"`, `"quote"`, `"grave"`, `"comma"`, `"period"`, `"slash"` |
| Number pad | `"kp_0"`–`"kp_9"`, `"kp_period"`, `"kp_plus"`, `"kp_minus"`, `"kp_multiply"`, `"kp_divide"`, `"kp_enter"`, `"num_lock"` |
| Other | `"print_screen"`, `"scroll_lock"`, `"pause"`, `"menu"` |
| Media | `"volume_up"`, `"volume_down"`, `"mute"`, `"play_pause"`, `"next_track"`, `"prev_track"`, `"stop"`, `"brightness_up"`, `"brightness_down"`, `"calculator"` |

These names are for the computer's keys, so they differ from `on_key`'s calculator key names (the calculator's `"="` key is not `"equal"`).

## Gamepad

The same USB device is also a gamepad with 16 buttons, a d-pad, two sticks and two analog triggers, for games on the computer. See `gamepad.lua`. Everything above about permission, letting go and the per-frame limit applies to it too.

| Function | Does |
|---|---|
| `gamepad_press(button)` | Holds `button` until `gamepad_release`. Returns `false` if input isn't allowed. |
| `gamepad_release(button)` | Lets `button` go. |
| `gamepad_axis(axis, value)` | Moves an axis and leaves it there. Sticks `"lx"`, `"ly"`, `"rx"`, `"ry"` take -1 to 1 (y is positive downwards); triggers `"lt"`, `"rt"` take 0 (let go) to 1 (pulled). Values outside are clamped. Returns `false` if input isn't allowed. |

**Buttons:** a number 1–16, or a name: `"a"` 1, `"b"` 2, `"x"` 3, `"y"` 4, `"lb"` 5, `"rb"` 6, `"back"` (or `"select"`) 7, `"start"` 8, `"l3"` 9, `"r3"` 10, `"home"` 11. Games only see the numbers, so how they label them is up to the game or the computer's controller mapping. Also:
- `"up"`, `"down"`, `"left"`, `"right"`: the d-pad (a hat switch). Opposite directions held together cancel out.
- `"lt"`, `"rt"`: pull a trigger fully, as a button; releasing lets it go to 0.

**What the computer sees:** the sticks are axes X/Y (left) and Z/Rz (right), the triggers are Rx/Ry, and the d-pad is a hat switch. A let-go trigger sits at the middle of its axis (0 in a browser gamepad tester) and a pulled one at the top (1), so mapping screens don't mistake a resting trigger for a held one.

Holding an arrow as a stick: set the axis when the key goes down and back to 0 when it comes up, like `gamepad_axis("lx", -1)` and `gamepad_axis("lx", 0)`.

## Lua environment

- **base:** `assert error pcall type tostring tonumber pairs ipairs next select rawget rawset rawequal rawlen setmetatable getmetatable load`
- **math:** `abs ceil floor fmod modf max min sqrt exp log sin cos tan asin acos atan deg rad tointeger type ult pi huge maxinteger mininteger random`
  - `math.random()` gives a float in [0, 1); `math.random(m)` gives 1…m; `math.random(m, n)` gives m…n.
- **string:** `byte char find format gsub len lower match rep reverse sub upper pack packsize unpack`, also callable as methods (`s:upper()`).
  - `string.format` supports `%d %i %u %c %x %X %o %f %e %E %g %G %s %q %%`, with flags, width and precision. `%a` is not supported.
- **table:** `concat insert remove sort unpack`
- **Missing:** `string.gmatch`, `table.move`, `utf8`, `os`, `io`, `coroutine` and `require`.
  - Instead of `gmatch`, loop with `string.find` or `string.match`.
  - There is no file access and no persistent storage.
- **Numbers:** integers and floats are separate, as in Lua 5.4. `7 // 2 == 3`, `7 / 2 == 3.5`.

## Limits

| Limit | Value |
|---|---|
| Script file size | 16 KiB |
| Work per hook call | about 100,000 jumps, loop iterations and calls. An endless loop stops with an error instead of freezing. |
| Recursion depth | about 2,000 stack slots |
| Computer key presses and releases per frame | 32 |
| `math_input` boxes | 8, of 40 characters each |
| Log lines per hook call | 8 |

**Memory:** the calculator has about 96 KB of heap shared with everything else, so keep tables small. Avoid building big strings every frame in realtime apps.
