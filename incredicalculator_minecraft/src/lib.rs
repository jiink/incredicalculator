//! The calculator as a WebAssembly module for the Minecraft (Paper) plugin.
//!
//! The plugin runs this module with Chicory, presses keys with [`ic_key`] and
//! calls [`ic_update`] every few game ticks. Drawing is turned into a list of
//! [`Bar`]s, which the plugin shows as stretched `block_display` entities.
//! Every shape is made of bars: lines are bars, rectangles are one filled bar
//! plus four edge bars, rounded corners are a few short bars, and polygons are
//! drawn as their outline only.

use core::fmt;
use std::cell::RefCell;

use glam::{IVec2, Vec2};
use incredicalculator_core::input::IcKey;
use incredicalculator_core::platform::{CANVAS_HEIGHT, CANVAS_WIDTH, IcPlatform};
use incredicalculator_core::shell::IcShell;
use rgb::RGB8;

#[link(wasm_import_module = "env")]
unsafe extern "C" {
    /// Writes one UTF-8 line to the server log.
    fn host_log(ptr: *const u8, len: usize);
}

fn log_str(message: &str) {
    // SAFETY: the host only reads `len` bytes at `ptr` during the call.
    unsafe { host_log(message.as_ptr(), message.len()) };
}

/// A straight, square-ended stroke from `(x0, y0)` to `(x1, y1)` in canvas
/// pixels, `thickness` pixels wide. The plugin reads these straight out of
/// linear memory, so the layout is fixed: 7 little-endian 32-bit fields.
#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub struct Bar {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub thickness: f32,
    /// `0xRRGGBB`.
    pub color: u32,
    /// How far in front of the screen's back to put the bar, in steps, so
    /// that later drawing covers earlier drawing. A bar only steps above
    /// differently colored bars it may overlap, which keeps the stack shallow:
    /// same-colored bars in one layer look the same whichever is in front.
    pub layer: u32,
}

/// Side, in canvas pixels, of the square cells that track how many layers
/// have been drawn where.
const LAYER_CELL: u32 = 8;
const LAYER_COLS: usize = CANVAS_WIDTH.div_ceil(LAYER_CELL) as usize;
const LAYER_ROWS: usize = CANVAS_HEIGHT.div_ceil(LAYER_CELL) as usize;

/// Rounded corners are filled with at most this many strips each.
const MAX_CORNER_STRIPS: u32 = 4;
/// Arc segments per rounded corner outline.
const CORNER_ARC_SEGMENTS: u32 = 3;

struct MinecraftPlatform {
    /// The bars of the frame being drawn.
    drawing: Vec<Bar>,
    /// Whether anything has been drawn since the last update began.
    drew: bool,
    /// The topmost layer drawn in each cell, and the color of everything
    /// drawn in that layer there.
    layers: Vec<(u32, u32)>,
    millis: u64,
    brightness: u8,
    volume: u8,
    screen_timeout_seconds: u32,
}

impl MinecraftPlatform {
    fn new() -> Self {
        Self {
            drawing: Vec::new(),
            drew: false,
            layers: vec![(0, 0); LAYER_COLS * LAYER_ROWS],
            millis: 0,
            brightness: 255,
            volume: 255,
            screen_timeout_seconds: 0,
        }
    }

    fn push_bar(&mut self, start: Vec2, end: Vec2, thickness: f32, color: RGB8) {
        if !(thickness > 0.0) || !start.is_finite() || !end.is_finite() {
            return;
        }
        self.drew = true;
        // The bar's bounding box, clamped to the canvas, in cells.
        let half = thickness * 0.5;
        let lo = start.min(end) - Vec2::splat(half);
        let hi = start.max(end) + Vec2::splat(half);
        let cell = LAYER_CELL as f32;
        let col0 = (lo.x / cell).floor().clamp(0.0, LAYER_COLS as f32 - 1.0) as usize;
        let col1 = (hi.x / cell).floor().clamp(0.0, LAYER_COLS as f32 - 1.0) as usize;
        let row0 = (lo.y / cell).floor().clamp(0.0, LAYER_ROWS as f32 - 1.0) as usize;
        let row1 = (hi.y / cell).floor().clamp(0.0, LAYER_ROWS as f32 - 1.0) as usize;
        let color = hex(color);
        let mut layer = 0;
        for row in row0..=row1 {
            for col in col0..=col1 {
                let (top, top_color) = self.layers[row * LAYER_COLS + col];
                layer = layer.max(if top_color == color { top } else { top + 1 });
            }
        }
        for row in row0..=row1 {
            for col in col0..=col1 {
                self.layers[row * LAYER_COLS + col] = (layer, color);
            }
        }
        self.drawing.push(Bar {
            x0: start.x,
            y0: start.y,
            x1: end.x,
            y1: end.y,
            thickness,
            color,
            layer,
        });
    }

    /// A stroke with square caps reaching `width / 2` past each end, which
    /// closes the joints between the short strokes text is made of.
    fn push_stroke(&mut self, start: Vec2, end: Vec2, width: f32, color: RGB8) {
        let width = width.max(1.0);
        let along = (end - start).try_normalize().unwrap_or(Vec2::X) * (width * 0.5);
        self.push_bar(start - along, end + along, width, color);
    }

    /// Fills the axis-aligned box between two corners.
    fn push_fill(&mut self, lo: Vec2, hi: Vec2, color: RGB8) {
        if hi.x <= lo.x || hi.y <= lo.y {
            return;
        }
        let mid_y = (lo.y + hi.y) * 0.5;
        self.push_bar(
            Vec2::new(lo.x, mid_y),
            Vec2::new(hi.x, mid_y),
            hi.y - lo.y,
            color,
        );
    }

    fn push_outline(&mut self, points: &[Vec2], width: f32, color: RGB8) {
        for (index, &start) in points.iter().enumerate() {
            let end = points[(index + 1) % points.len()];
            self.push_stroke(start, end, width, color);
        }
    }
}

fn hex(color: RGB8) -> u32 {
    u32::from(color.r) << 16 | u32::from(color.g) << 8 | u32::from(color.b)
}

fn corners(start: IVec2, end: IVec2) -> (Vec2, Vec2) {
    (start.min(end).as_vec2(), start.max(end).as_vec2())
}

impl IcPlatform for MinecraftPlatform {
    fn draw_line(&mut self, start: Vec2, end: Vec2, color: RGB8, width: u32) {
        self.push_stroke(start, end, width as f32, color);
    }

    fn draw_polygon(&mut self, points: &[Vec2], fill_color: RGB8) {
        // Fills aren't drawn; the outline stands in for them.
        if points.len() >= 2 {
            self.push_outline(points, 1.0, fill_color);
        }
    }

    fn draw_rectangle(
        &mut self,
        start: IVec2,
        end: IVec2,
        stroke_color: RGB8,
        stroke_width: u32,
        fill_color: Option<RGB8>,
    ) {
        let (lo, hi) = corners(start, end);
        if let Some(fill) = fill_color {
            self.push_fill(lo, hi, fill);
        }
        if stroke_width > 0 {
            let points = [lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)];
            self.push_outline(&points, stroke_width as f32, stroke_color);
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
        let (lo, hi) = corners(start, end);
        let size = hi - lo;
        let r = (corner_radius as f32).min(size.x * 0.5).min(size.y * 0.5);
        if r < 1.0 {
            self.draw_rectangle(start, end, stroke_color, stroke_width, fill_color);
            return;
        }

        if let Some(fill) = fill_color {
            // The middle band, then strips narrowing towards the top and
            // bottom edges to follow the corners' curve.
            self.push_fill(Vec2::new(lo.x, lo.y + r), Vec2::new(hi.x, hi.y - r), fill);
            let strips = (r as u32).div_ceil(2).clamp(1, MAX_CORNER_STRIPS);
            let strip_height = r / strips as f32;
            for strip in 0..strips {
                let top = strip as f32 * strip_height;
                // Distance from the corners' centers to this strip's middle.
                let d = r - (top + strip_height * 0.5);
                let inset = r - (r * r - d * d).max(0.0).sqrt();
                let x0 = lo.x + inset;
                let x1 = hi.x - inset;
                self.push_fill(
                    Vec2::new(x0, lo.y + top),
                    Vec2::new(x1, lo.y + top + strip_height),
                    fill,
                );
                self.push_fill(
                    Vec2::new(x0, hi.y - top - strip_height),
                    Vec2::new(x1, hi.y - top),
                    fill,
                );
            }
        }

        if stroke_width > 0 {
            // Corner centers, in order around the outline, with the angle
            // each corner's arc starts at.
            let centers = [
                (Vec2::new(hi.x - r, lo.y + r), -core::f32::consts::FRAC_PI_2),
                (Vec2::new(hi.x - r, hi.y - r), 0.0),
                (Vec2::new(lo.x + r, hi.y - r), core::f32::consts::FRAC_PI_2),
                (Vec2::new(lo.x + r, lo.y + r), core::f32::consts::PI),
            ];
            let mut points = Vec::with_capacity(4 * (CORNER_ARC_SEGMENTS as usize + 1));
            for (center, start_angle) in centers {
                for step in 0..=CORNER_ARC_SEGMENTS {
                    let angle = start_angle
                        + core::f32::consts::FRAC_PI_2 * step as f32 / CORNER_ARC_SEGMENTS as f32;
                    points.push(center + Vec2::new(angle.cos(), angle.sin()) * r);
                }
            }
            self.push_outline(&points, stroke_width as f32, stroke_color);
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
        let points = [vertex1.as_vec2(), vertex2.as_vec2(), vertex3.as_vec2()];
        if stroke_width > 0 {
            self.push_outline(&points, stroke_width as f32, stroke_color);
        } else if let Some(fill) = fill_color {
            self.push_outline(&points, 1.0, fill);
        }
    }

    fn clear(&mut self, color: RGB8) {
        self.drawing.clear();
        self.layers.fill((0, hex(color)));
        self.drew = true;
        let lo = Vec2::ZERO;
        let hi = Vec2::new(CANVAS_WIDTH as f32, CANVAS_HEIGHT as f32);
        // The background is layer 0 everywhere.
        let mid_y = hi.y * 0.5;
        self.drawing.push(Bar {
            x0: lo.x,
            y0: mid_y,
            x1: hi.x,
            y1: mid_y,
            thickness: hi.y,
            color: hex(color),
            layer: 0,
        });
    }

    fn log(&mut self, arg: fmt::Arguments) {
        log_str(&arg.to_string());
    }

    fn millis(&self) -> u64 {
        self.millis
    }

    fn get_battery_soc(&self) -> Option<i32> {
        None
    }

    fn info(&mut self) -> String {
        String::from("Incredicalculator, running in Minecraft.\nDrawn with block displays.")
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
}

struct State {
    shell: IcShell,
    platform: MinecraftPlatform,
    /// The last frame shown, read by the plugin through [`ic_frame_ptr`].
    frame: Vec<Bar>,
    /// Scratch space for strings handed to the plugin.
    text: String,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn with_state<R>(default: R, f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|state| match state.borrow_mut().as_mut() {
        Some(state) => f(state),
        None => default,
    })
}

/// Sets up the shell. Call once, before anything else.
#[unsafe(no_mangle)]
pub extern "C" fn ic_init() {
    std::panic::set_hook(Box::new(|info| log_str(&format!("panic: {info}"))));
    STATE.with(|state| {
        *state.borrow_mut() = Some(State {
            shell: IcShell::new(),
            platform: MinecraftPlatform::new(),
            frame: Vec::new(),
            text: String::new(),
        });
    });
}

/// Presses (`down` = 1) or releases (`down` = 0) key number `key`, in
/// [`IcKey`] order. The shell sees it on the next [`ic_update`].
#[unsafe(no_mangle)]
pub extern "C" fn ic_key(key: u32, down: u32) {
    let Some(key) = key_from_index(key) else {
        return;
    };
    with_state((), |state| {
        if down != 0 {
            state.shell.key_down(key);
        } else {
            state.shell.key_up(key);
        }
    });
}

/// Frame changed since the last update; read it with [`ic_frame_ptr`].
pub const UPDATE_FRAME_CHANGED: u32 = 1;
/// The shell is animating and wants updating every tick.
pub const UPDATE_WANTS_REALTIME: u32 = 2;

/// Runs the shell for one step, `millis` milliseconds after start. Returns
/// [`UPDATE_FRAME_CHANGED`] and [`UPDATE_WANTS_REALTIME`] flags.
#[unsafe(no_mangle)]
pub extern "C" fn ic_update(millis: u64) -> u32 {
    with_state(0, |state| {
        let platform = &mut state.platform;
        platform.millis = millis;
        platform.drew = false;
        state.shell.update(platform);
        let mut flags = 0;
        if platform.drew && platform.drawing != state.frame {
            core::mem::swap(&mut state.frame, &mut platform.drawing);
            platform.drawing.clone_from(&state.frame);
            flags |= UPDATE_FRAME_CHANGED;
        }
        if state.shell.requires_realtime_updates() {
            flags |= UPDATE_WANTS_REALTIME;
        }
        flags
    })
}

/// Address of the current frame's first [`Bar`].
#[unsafe(no_mangle)]
pub extern "C" fn ic_frame_ptr() -> *const Bar {
    with_state(core::ptr::null(), |state| state.frame.as_ptr())
}

/// Number of [`Bar`]s in the current frame.
#[unsafe(no_mangle)]
pub extern "C" fn ic_frame_len() -> u32 {
    with_state(0, |state| state.frame.len() as u32)
}

/// Number of keys, for numbering [`ic_key`]'s `key`.
#[unsafe(no_mangle)]
pub extern "C" fn ic_key_count() -> u32 {
    IcKey::COUNT as u32
}

/// Puts a key's legend in the text buffer and returns its length in bytes;
/// read it from [`ic_text_ptr`]. `which` is 0 for the key alone, 1 with
/// Shift, 2 with Super. Gives the Latin-1 form, which Minecraft's font has.
#[unsafe(no_mangle)]
pub extern "C" fn ic_key_legend(key: u32, which: u32) -> u32 {
    let Some(key) = key_from_index(key) else {
        return 0;
    };
    let legends = key.legends();
    let legend = match which {
        0 => legends.primary,
        1 => legends.shift,
        _ => legends.super_,
    };
    with_state(0, |state| {
        state.text.clear();
        state.text.push_str(legend.plain);
        state.text.len() as u32
    })
}

/// Name scripts use for a key ("7", "backspace", ...), in the text buffer.
#[unsafe(no_mangle)]
pub extern "C" fn ic_key_name(key: u32) -> u32 {
    let Some(key) = key_from_index(key) else {
        return 0;
    };
    with_state(0, |state| {
        state.text.clear();
        state.text.push_str(key.name());
        state.text.len() as u32
    })
}

/// Address of the text buffer filled by [`ic_key_legend`] and [`ic_key_name`].
#[unsafe(no_mangle)]
pub extern "C" fn ic_text_ptr() -> *const u8 {
    with_state(core::ptr::null(), |state| state.text.as_ptr())
}

/// The key numbered `index` in [`IcKey`] order.
fn key_from_index(index: u32) -> Option<IcKey> {
    IcKey::all().nth(index as usize)
}
