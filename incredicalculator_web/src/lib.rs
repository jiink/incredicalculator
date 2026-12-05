use core::fmt;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use glam::{IVec2, Vec2};
use rgb::RGB8;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{console, window, CanvasRenderingContext2d, HtmlCanvasElement, Storage};

thread_local! {
    static APP: RefCell<Option<BrowserState>> = RefCell::new(None);
    /// Bumped whenever the page installs or deletes a script.
    static SCRIPTS_VERSION: Cell<u32> = const { Cell::new(0) };
    /// Log lines not yet collected by the page with [`take_logs`].
    static LOGS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// Set by [`use_default_settings`]: ignore saved settings and save none.
    static DEFAULT_SETTINGS: Cell<bool> = const { Cell::new(false) };
}

/// Most log lines kept for the page; older ones are dropped first.
const MAX_PENDING_LOGS: usize = 200;

struct BrowserState {
    shell: Rc<RefCell<IcShell>>,
    platform: Rc<RefCell<BrowserPlatform>>,
    pcm_buffer: Vec<i16>,
}

use incredicalculator_core::input::IcKey;
use incredicalculator_core::platform::{
    CANVAS_HEIGHT, CANVAS_WIDTH, IcPlatform, MAX_SCRIPT_BYTES, SCRIPT_EXTENSION,
    SETTINGS_STORAGE_LEN,
};
use incredicalculator_core::shell::IcShell;

const RENDER_SCALE: f64 = 2.0;

fn scaled(v: impl Into<f64>) -> f64 {
    v.into() * RENDER_SCALE
}

struct BrowserPlatform {
    ctx: CanvasRenderingContext2d,
    start_ms: f64,
    brightness: u8,
    volume: u8,
    screen_timeout_seconds: u32,
}

impl BrowserPlatform {
    fn rgb_css(color: RGB8) -> String {
        format!("rgb({},{},{})", color.r, color.g, color.b)
    }

    fn rounded_rect_path(&self, x: f64, y: f64, width: f64, height: f64, radius: f64) {
        let x0 = x;
        let y0 = y;
        let x1 = x + width;
        let y1 = y + height;
        let r = radius.min(width / 2.0).min(height / 2.0);

        self.ctx.begin_path();
        self.ctx.move_to(x0 + r, y0);
        self.ctx.line_to(x1 - r, y0);
        let _ = self.ctx.arc_to(x1, y0, x1, y0 + r, r);
        self.ctx.line_to(x1, y1 - r);
        let _ = self.ctx.arc_to(x1, y1, x1 - r, y1, r);
        self.ctx.line_to(x0 + r, y1);
        let _ = self.ctx.arc_to(x0, y1, x0, y1 - r, r);
        self.ctx.line_to(x0, y0 + r);
        let _ = self.ctx.arc_to(x0, y0, x0 + r, y0, r);
        self.ctx.close_path();
    }
}

impl IcPlatform for BrowserPlatform {
    fn draw_line(&mut self, start: Vec2, end: Vec2, color: RGB8, width: u32) {
        self.ctx.begin_path();
        self.ctx.move_to(scaled(start.x), scaled(start.y));
        self.ctx.line_to(scaled(end.x), scaled(end.y));
        self.ctx.set_line_width(scaled(width));
        self.ctx.set_line_cap("round");
        self.ctx.set_line_join("round");
        self.ctx
            .set_stroke_style(&JsValue::from_str(&Self::rgb_css(color)));
        self.ctx.stroke();
    }

    fn draw_polygon(&mut self, points: &[Vec2], fill_color: RGB8) {
        if points.is_empty() {
            return;
        }

        self.ctx.begin_path();
        self.ctx.move_to(scaled(points[0].x), scaled(points[0].y));
        for point in points.iter().skip(1) {
            self.ctx.line_to(scaled(point.x), scaled(point.y));
        }
        self.ctx.close_path();
        self.ctx
            .set_fill_style(&JsValue::from_str(&Self::rgb_css(fill_color)));
        self.ctx.fill();
    }

    fn draw_rectangle(
        &mut self,
        start: IVec2,
        end: IVec2,
        stroke_color: RGB8,
        stroke_width: u32,
        fill_color: Option<RGB8>,
    ) {
        let x = scaled(start.x.min(end.x));
        let y = scaled(start.y.min(end.y));
        let w = scaled(start.x.abs_diff(end.x));
        let h = scaled(start.y.abs_diff(end.y));

        if let Some(fill) = fill_color {
            self.ctx
                .set_fill_style(&JsValue::from_str(&Self::rgb_css(fill)));
            self.ctx.fill_rect(x, y, w, h);
        }

        if stroke_width > 0 {
            self.ctx
                .set_stroke_style(&JsValue::from_str(&Self::rgb_css(stroke_color)));
            self.ctx.set_line_width(scaled(stroke_width));
            self.ctx.stroke_rect(x, y, w, h);
        }
    }

    fn draw_rectangle_rounded(
        &mut self,
        start: IVec2,
        end: IVec2,
        stroke_color: RGB8,
        stroke_width: u32,
        fill_color: Option<RGB8>,
        corner_radius: u32,
    ) {
        let x = scaled(start.x.min(end.x));
        let y = scaled(start.y.min(end.y));
        let w = scaled(start.x.abs_diff(end.x));
        let h = scaled(start.y.abs_diff(end.y));
        let r = scaled(corner_radius);

        self.rounded_rect_path(x, y, w, h, r);

        if let Some(fill) = fill_color {
            self.ctx
                .set_fill_style(&JsValue::from_str(&Self::rgb_css(fill)));
            self.ctx.fill();
        }

        if stroke_width > 0 {
            self.ctx
                .set_stroke_style(&JsValue::from_str(&Self::rgb_css(stroke_color)));
            self.ctx.set_line_width(scaled(stroke_width));
            self.ctx.stroke();
        }
    }

    fn draw_triangle(
        &mut self,
        vertex1: IVec2,
        vertex2: IVec2,
        vertex3: IVec2,
        stroke_color: RGB8,
        stroke_width: u32,
        fill_color: Option<RGB8>,
    ) {
        self.ctx.begin_path();
        self.ctx.move_to(scaled(vertex1.x), scaled(vertex1.y));
        self.ctx.line_to(scaled(vertex2.x), scaled(vertex2.y));
        self.ctx.line_to(scaled(vertex3.x), scaled(vertex3.y));
        self.ctx.close_path();

        if let Some(fill) = fill_color {
            self.ctx
                .set_fill_style(&JsValue::from_str(&Self::rgb_css(fill)));
            self.ctx.fill();
        }

        if stroke_width > 0 {
            self.ctx
                .set_stroke_style(&JsValue::from_str(&Self::rgb_css(stroke_color)));
            self.ctx.set_line_width(scaled(stroke_width));
            self.ctx.stroke();
        }
    }

    fn clear(&mut self, color: RGB8) {
        self.ctx
            .set_fill_style(&JsValue::from_str(&Self::rgb_css(color)));
        self.ctx
            .fill_rect(0.0, 0.0, scaled(CANVAS_WIDTH), scaled(CANVAS_HEIGHT));
    }

    fn log(&mut self, arg: fmt::Arguments) {
        let message = format!("{}", arg);
        console::log_1(&message.as_str().into());
        LOGS.with(|logs| {
            let mut logs = logs.borrow_mut();
            if logs.len() >= MAX_PENDING_LOGS {
                logs.remove(0);
            }
            logs.push(message);
        });
    }

    fn millis(&self) -> u64 {
        window()
            .and_then(|w| w.performance())
            .map(|p| (p.now() - self.start_ms) as u64)
            .unwrap_or(0)
    }

    fn get_battery_soc(&self) -> Option<i32> {
        None
    }

    fn info(&mut self) -> String {
        String::from("Incredicalculator web build.\nNo hardware info to show.")
    }

    fn get_brightness(&self) -> u8 {
        self.brightness
    }

    fn set_brightness(&mut self, value: u8) {
        self.brightness = value;
    }

    fn get_volume(&self) -> u8 {
        self.volume
    }

    fn set_volume(&mut self, value: u8) {
        self.volume = value;
    }

    fn get_screen_timeout_seconds(&self) -> u32 {
        self.screen_timeout_seconds
    }

    fn set_screen_timeout_seconds(&mut self, seconds: u32) {
        self.screen_timeout_seconds = seconds;
    }

    fn load_settings(&mut self) -> Option<[u8; SETTINGS_STORAGE_LEN]> {
        if DEFAULT_SETTINGS.get() {
            return None;
        }
        let hex = local_storage()?.get_item(SETTINGS_STORAGE_KEY).ok()??;
        decode_hex(&hex)
    }

    fn save_settings(&mut self, data: &[u8; SETTINGS_STORAGE_LEN]) {
        if DEFAULT_SETTINGS.get() {
            return;
        }
        let Some(storage) = local_storage() else {
            return;
        };
        let hex: String = data.iter().map(|b| format!("{:02x}", b)).collect();
        if storage.set_item(SETTINGS_STORAGE_KEY, &hex).is_err() {
            console::warn_1(&"failed to save settings to localStorage".into());
        }
    }

    fn scripts_version(&self) -> u32 {
        SCRIPTS_VERSION.with(Cell::get)
    }

    fn list_scripts(&mut self) -> Option<Vec<String>> {
        Some(script_file_names(&local_storage()?))
    }

    fn read_script(&mut self, file_name: &str) -> Option<String> {
        local_storage()?.get_item(&script_key(file_name)).ok()?
    }
}

/// localStorage key holding the settings blob as a hex string.
const SETTINGS_STORAGE_KEY: &str = "incredicalculator.settings";

/// Returns `None` when storage is unavailable, e.g. blocked by privacy settings.
fn local_storage() -> Option<Storage> {
    window()?.local_storage().ok()?
}

/// Installed scripts are stored under this prefix plus their file name.
const SCRIPT_KEY_PREFIX: &str = "incredicalculator.script.";
/// Set once the example script has been installed on first run, so deleting
/// it sticks.
const SCRIPTS_SEEDED_KEY: &str = "incredicalculator.scripts_seeded";
/// Longest script file name accepted, extension included.
const MAX_SCRIPT_NAME_LEN: usize = 48;

fn script_key(file_name: &str) -> String {
    format!("{SCRIPT_KEY_PREFIX}{file_name}")
}

fn script_file_names(storage: &Storage) -> Vec<String> {
    let len = storage.length().unwrap_or(0);
    let mut names: Vec<String> = (0..len)
        .filter_map(|i| storage.key(i).ok().flatten())
        .filter_map(|key| key.strip_prefix(SCRIPT_KEY_PREFIX).map(String::from))
        .collect();
    names.sort();
    names
}

fn bump_scripts_version() {
    SCRIPTS_VERSION.with(|v| v.set(v.get().wrapping_add(1)));
}

/// Checks a dropped file's name and returns the name to store it under.
fn validate_script_name(file_name: &str) -> Result<String, String> {
    // Browsers give just the name, but strip any path to be safe.
    let name = file_name.rsplit(['/', '\\']).next().unwrap_or(file_name);
    let extension = format!(".{SCRIPT_EXTENSION}");
    let Some(stem) = name
        .len()
        .checked_sub(extension.len())
        .filter(|&i| name.is_char_boundary(i) && name[i..].eq_ignore_ascii_case(&extension))
        .map(|i| &name[..i])
    else {
        return Err(format!("\"{name}\" isn't a {extension} file."));
    };
    if stem.is_empty() || stem.starts_with('.') || stem.chars().any(char::is_control) {
        return Err(format!("\"{name}\" isn't a usable file name."));
    }
    if name.len() > MAX_SCRIPT_NAME_LEN {
        return Err(format!(
            "\"{name}\" has a name longer than {MAX_SCRIPT_NAME_LEN} characters."
        ));
    }
    Ok(format!("{stem}{extension}"))
}

/// Installs (or replaces) a script, returning the file name it was stored
/// under. The error is a message for the user.
#[wasm_bindgen]
pub fn install_script(file_name: &str, source: &str) -> Result<String, String> {
    let name = validate_script_name(file_name)?;
    if source.len() > MAX_SCRIPT_BYTES {
        return Err(format!(
            "\"{name}\" is {} KiB; scripts can be at most {} KiB.",
            source.len().div_ceil(1024),
            MAX_SCRIPT_BYTES / 1024
        ));
    }
    let storage = local_storage().ok_or("Browser storage isn't available.")?;
    storage
        .set_item(&script_key(&name), source)
        .map_err(|_| String::from("Browser storage is full."))?;
    bump_scripts_version();
    Ok(name)
}

/// Deletes an installed script by its file name.
#[wasm_bindgen]
pub fn delete_script(file_name: &str) {
    if let Some(storage) = local_storage() {
        let _ = storage.remove_item(&script_key(file_name));
        bump_scripts_version();
    }
}

/// File names of the installed scripts, sorted.
#[wasm_bindgen]
pub fn installed_scripts() -> Vec<String> {
    local_storage()
        .map(|storage| script_file_names(&storage))
        .unwrap_or_default()
}

/// Installs the example script the first time the page is opened.
#[cfg(feature = "scripting")]
fn seed_example_script() {
    let Some(storage) = local_storage() else {
        return;
    };
    if let Ok(Some(_)) = storage.get_item(SCRIPTS_SEEDED_KEY) {
        return;
    }
    let installed = incredicalculator_core::script::EXAMPLE_SCRIPTS
        .iter()
        .all(|&(file_name, source)| install_script(file_name, source).is_ok());
    if installed {
        let _ = storage.set_item(SCRIPTS_SEEDED_KEY, "1");
    }
}

/// Log lines (including scripts' `log` calls and errors) written since the
/// last call, oldest first.
#[wasm_bindgen]
pub fn take_logs() -> Vec<String> {
    LOGS.with(|logs| core::mem::take(&mut *logs.borrow_mut()))
}

/// Opens the installed script `file_name` as the current app, starting it
/// over if it was already open and `restart` is set. Returns whether it was
/// found.
#[cfg(feature = "scripting")]
#[wasm_bindgen]
pub fn open_script(file_name: &str, restart: bool) -> bool {
    APP.with(|app| {
        let app = app.borrow();
        let Some(app) = app.as_ref() else {
            return false;
        };
        let mut platform = app.platform.borrow_mut();
        app.shell
            .borrow_mut()
            .open_script(&mut *platform, file_name, restart)
    })
}

/// The scripts in `example_scripts/`, for the script editor to start from.
const EDITOR_EXAMPLES: &[(&str, &str)] = &[
    (
        "bouncer.lua",
        include_str!("../../example_scripts/bouncer.lua"),
    ),
    (
        "ohmslaw.lua",
        include_str!("../../example_scripts/ohmslaw.lua"),
    ),
    (
        "colors.lua",
        include_str!("../../example_scripts/colors.lua"),
    ),
    ("face.lua", include_str!("../../example_scripts/face.lua")),
    (
        "macropad.lua",
        include_str!("../../example_scripts/macropad.lua"),
    ),
    (
        "gamepad.lua",
        include_str!("../../example_scripts/gamepad.lua"),
    ),
    (
        "vitmap.lua",
        include_str!("../../example_scripts/vitmap.lua"),
    ),
];

/// The example scripts the editor offers, as file name, source, file name,
/// source and so on.
#[wasm_bindgen]
pub fn example_scripts() -> Vec<String> {
    EDITOR_EXAMPLES
        .iter()
        .flat_map(|&(name, source)| [name.into(), source.into()])
        .collect()
}

/// Makes this page's shell start with the default settings, leaving the saved
/// ones alone: it neither loads them nor saves changes over them. Call before
/// the first [`tick`], since the shell loads its settings then.
#[wasm_bindgen]
pub fn use_default_settings() {
    DEFAULT_SETTINGS.set(true);
}

/// Deletes the saved settings. The running shell keeps its current values, so
/// the page reloads afterwards to start from the defaults.
#[wasm_bindgen]
pub fn clear_settings() {
    if let Some(storage) = local_storage() {
        let _ = storage.remove_item(SETTINGS_STORAGE_KEY);
    }
}

fn decode_hex(hex: &str) -> Option<[u8; SETTINGS_STORAGE_LEN]> {
    // Blobs saved by older versions can be shorter; the core decodes the
    // zeros they're padded with as defaults.
    if hex.len() > SETTINGS_STORAGE_LEN * 2 || hex.len() % 2 != 0 || !hex.is_ascii() {
        return None;
    }
    let mut bytes = [0; SETTINGS_STORAGE_LEN];
    for (byte, pair) in bytes.iter_mut().zip(hex.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(core::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(bytes)
}

fn map_code(code: &str) -> Option<IcKey> {
    match code {
        "Digit0" => Some(IcKey::Num0),
        "Digit1" => Some(IcKey::Num1),
        "Digit2" => Some(IcKey::Num2),
        "Digit3" => Some(IcKey::Num3),
        "Digit4" => Some(IcKey::Num4),
        "Digit5" => Some(IcKey::Num5),
        "Digit6" => Some(IcKey::Num6),
        "Digit7" => Some(IcKey::Num7),
        "Digit8" => Some(IcKey::Num8),
        "Digit9" => Some(IcKey::Num9),
        "Numpad0" => Some(IcKey::Num0),
        "Numpad1" => Some(IcKey::Num1),
        "Numpad2" => Some(IcKey::Num2),
        "Numpad3" => Some(IcKey::Num3),
        "Numpad4" => Some(IcKey::Num4),
        "Numpad5" => Some(IcKey::Num5),
        "Numpad6" => Some(IcKey::Num6),
        "Numpad7" => Some(IcKey::Num7),
        "Numpad8" => Some(IcKey::Num8),
        "Numpad9" => Some(IcKey::Num9),
        "KeyA" => Some(IcKey::Backspace),
        "KeyB" => Some(IcKey::Divide),
        "KeyC" => Some(IcKey::Multiply),
        "KeyD" => Some(IcKey::Minus),
        "KeyE" => Some(IcKey::Equals),
        "KeyF" => Some(IcKey::Plus),
        "Backspace" => Some(IcKey::Backspace),
        "Slash" => Some(IcKey::Divide),
        "NumpadMultiply" => Some(IcKey::Multiply),
        "Minus" | "NumpadSubtract" => Some(IcKey::Minus),
        "NumpadAdd" => Some(IcKey::Plus),
        "Equal" | "NumpadEnter" => Some(IcKey::Equals),
        "ShiftLeft" | "ShiftRight" => Some(IcKey::Shift),
        "MetaLeft" | "MetaRight" | "ControlLeft" | "ControlRight" => Some(IcKey::Super),
        _ => None,
    }
}

/// The keycap legends (alone, with Shift, with Super) of the key that the
/// `KeyboardEvent.code` `code` presses, or an empty list for other codes.
#[wasm_bindgen]
pub fn key_legends(code: &str) -> Vec<String> {
    let Some(key) = map_code(code) else {
        return Vec::new();
    };
    let legends = key.legends();
    [legends.primary, legends.shift, legends.super_]
        .iter()
        .map(|legend| legend.label.into())
        .collect()
}

#[wasm_bindgen]
pub fn key_down(code: &str) {
    let Some(key) = map_code(code) else {
        return;
    };

    APP.with(|app| {
        let mut app = app.borrow_mut();
        let Some(app) = app.as_mut() else {
            return;
        };
        app.shell.borrow_mut().key_down(key);
    });
}

#[wasm_bindgen]
pub fn key_up(code: &str) {
    let Some(key) = map_code(code) else {
        return;
    };

    APP.with(|app| {
        let mut app = app.borrow_mut();
        let Some(app) = app.as_mut() else {
            return;
        };
        app.shell.borrow_mut().key_up(key);
    });
}

/// Fills `out` with mono 48 kHz samples in the -1.0..1.0 range expected by Web
/// Audio. Writes silence until the shell has started.
#[wasm_bindgen]
pub fn fill_audio(out: &mut [f32]) {
    APP.with(|app| {
        let mut app = app.borrow_mut();
        let Some(app) = app.as_mut() else {
            out.fill(0.0);
            return;
        };
        app.pcm_buffer.resize(out.len(), 0);
        app.shell.borrow_mut().fill_audio(&mut app.pcm_buffer);
        for (dst, &sample) in out.iter_mut().zip(app.pcm_buffer.iter()) {
            *dst = sample as f32 / 32768.0;
        }
    });
}

/// Whether the synth can still produce sound, so the page can suspend audio
/// output while silent.
#[wasm_bindgen]
pub fn has_active_audio() -> bool {
    APP.with(|app| {
        app.borrow()
            .as_ref()
            .is_some_and(|app| app.shell.borrow().has_active_audio())
    })
}

/// Which modifiers were in effect on the last frame: 1 for Shift, 2 for
/// Super, added together.
#[wasm_bindgen]
pub fn modifiers_in_effect() -> u8 {
    APP.with(|app| {
        app.borrow().as_ref().map_or(0, |app| {
            let (shift, super_) = app.shell.borrow().modifiers_in_effect();
            u8::from(shift) | (u8::from(super_) << 1)
        })
    })
}

/// Updates and redraws the shell. Returns whether another frame should be
/// scheduled right away; otherwise the page waits for the next input, like the
/// RP firmware does.
#[wasm_bindgen]
pub fn tick() -> bool {
    APP.with(|app| {
        let mut app = app.borrow_mut();
        let Some(app) = app.as_mut() else {
            return false;
        };
        let mut shell = app.shell.borrow_mut();
        let mut platform = app.platform.borrow_mut();
        shell.update(&mut *platform);
        shell.requires_realtime_updates()
    })
}

#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
    #[cfg(feature = "scripting")]
    seed_example_script();

    let window = window().expect("browser window should exist");
    let document = window.document().expect("document should exist");

    let canvas = document
        .get_element_by_id("incredicalculator")
        .expect("#incredicalculator canvas should exist")
        .dyn_into::<HtmlCanvasElement>()
        .expect("element is not a canvas");

    canvas.set_width(scaled(CANVAS_WIDTH) as u32);
    canvas.set_height(scaled(CANVAS_HEIGHT) as u32);

    let context = canvas
        .get_context("2d")
        .expect("canvas cannot create 2d context")
        .expect("canvas 2d context missing")
        .dyn_into::<CanvasRenderingContext2d>()
        .expect("context is not 2d");
    context.set_image_smoothing_enabled(true);

    let shell = Rc::new(RefCell::new(IcShell::new()));
    let platform = Rc::new(RefCell::new(BrowserPlatform {
        ctx: context,
        start_ms: window.performance().map(|p| p.now()).unwrap_or(0.0),
        brightness: 255,
        volume: 255,
        screen_timeout_seconds: 30,
    }));

    APP.with(|slot| {
        *slot.borrow_mut() = Some(BrowserState {
            shell: Rc::clone(&shell),
            platform: Rc::clone(&platform),
            pcm_buffer: Vec::new(),
        });
    });
}
