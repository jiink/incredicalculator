# Example scripted apps

See [SCRIPTING.md](SCRIPTING.md) for the full scripting quick reference.

Lua scripts that run as apps on the Incredicalculator.

- **Web app:** drop a `.lua` file onto the page, or use **Add script…** in the
  ⋯ menu, then find it in the apps menu.
- **Device:** plug the calculator into a computer with a USB cable; the
  `INCREDICALC` drive appears whatever the calculator is doing. Copy `.lua`
  files onto it and they show up in the apps menu about half a second later.
- **Editing on the device:** with a scripted app open, edit its file on the
  drive and save: about half a second later the app restarts with the new
  code, or shows the error.

`bouncer.lua` is also bundled into the firmware as the default example (it is
put on the drive when the calculator first formats it), and its header comment
documents the script API: hooks, keys, input boxes and drawing.

`ohmslaw.lua` shows `math_input` boxes and the `action` argument of `on_key`:
use those rather than mapping raw keys yourself, so a script types numbers and
moves around with the same keys as the built-in apps.

`macropad.lua` turns the calculator into extra keys for the computer it is
plugged into, with `hid_press`/`hid_release` and the `on_key_up` hook. Edit its
`PAD` table to make your own.

`gamepad.lua` makes the calculator a USB gamepad: keys hold buttons, tilt
the left stick (or press the d-pad) and pull the triggers, with
`gamepad_press`/`gamepad_release`/`gamepad_axis`. Like any app that sends
input, it asks first: press Enter (`=`) to allow it.

`sound.lua` is the smallest use of the sound API: hold 1-8 for a scale with
`note_on`/`note_off`, or press `=` for a chord of three `beep`s.

`morse.lua` is a Morse code trainer: tap dots and dashes (hold `=` as a
straight key, or `4`/`6`) and the path lights up on a Morse tree as you key,
with a sidetone from `note_on`/`beep`. `*` starts a practice mode.

`vitmap.lua` is the smallest use of `vitmap`: it pastes in a picture exported
from the vitmap editor and draws it twice. The same picture is its menu icon,
through the `icon:` field of its header comment.

Scripts must be at most 16 KiB. Every script here is loaded and run for a few
frames by `crates/incredicalculator_core/tests/example_scripts.rs`, so keep
them working when the API changes.
