#![no_std]
#![no_main]

extern crate alloc;

#[cfg(feature = "audio-bench")]
mod audio_bench;
mod backlight;
mod fuel_gauge;
mod memory;
mod power;
mod script_drive;
mod settings_storage;
mod usb_drive;

use core::cell::RefCell;
use core::fmt::Write as _;
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use core::{fmt, mem};

use defmt::*;
use embassy_embedded_hal::shared_bus::asynch::spi::SpiDeviceWithConfig;
use embassy_executor::{Executor, InterruptExecutor, Spawner};
use embassy_futures::select::{Either, Either3, Either4, select, select3, select4};
use embassy_rp::bind_interrupts;
use embassy_rp::flash::Flash;
use embassy_rp::gpio::{Input, Level, Output, Pull};
use embassy_rp::interrupt;
use embassy_rp::interrupt::{InterruptExt, Priority};
use embassy_rp::multicore::{Stack, spawn_core1};
use embassy_rp::peripherals::{PIO0, SPI1};
use embassy_rp::pio::{InterruptHandler, Pio};
use embassy_rp::pio_programs::i2s::{PioI2sOut, PioI2sOutProgram};
use embassy_rp::pwm::{Config as PwmConfig, Pwm};
use embassy_rp::spi;
use embassy_rp::spi::Spi;
use embassy_sync::blocking_mutex::NoopMutex;
use embassy_sync::blocking_mutex::raw::{CriticalSectionRawMutex, NoopRawMutex};
use embassy_sync::channel::{Channel, DynamicSender};
use embassy_sync::mutex::Mutex as AsyncMutex;
use embassy_sync::signal::Signal;
use embassy_sync::waitqueue::AtomicWaker;
use embassy_time::Timer;
use embassy_time::{Delay, Instant};
use embedded_graphics::mono_font::{MonoTextStyle, ascii::FONT_10X20};
use embedded_graphics::pixelcolor::raw::RawU16;
use embedded_graphics::pixelcolor::{IntoStorage, Rgb565};
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::PrimitiveStyleBuilder;
use embedded_graphics::text::Text;
use fuel_gauge::FuelGauge;
use glam::{IVec2, Vec2};
use incredicalculator_core::audio_engine::{AudioCommand, AudioEngine};
use incredicalculator_core::input::IcKey;
use incredicalculator_core::platform::{IcPlatform, SETTINGS_STORAGE_LEN, rgb8_hex};
use incredicalculator_core::shell::IcShell;
use lcd_async::interface::SpiInterface;
use lcd_async::models::ST7789;
use lcd_async::options::{ColorInversion, Orientation, Rotation};
use lcd_async::raw_framebuf::RawFrameBuf;
use lcd_async::{Builder, Display};
use rgb::RGB8;
use settings_storage::SettingsStorage;
use static_cell::{ConstStaticCell, StaticCell};
use {defmt_rtt as _, panic_probe as _};

const DISPLAY_FREQ: u32 = 60_000_000;

#[global_allocator]
static HEAP: memory::TrackingHeap = memory::TrackingHeap::empty();

/// Sized to also fit one scripted app's Lua engine (about 33 KB for the
/// example script, measured on the host) on top of the compiled apps.
const HEAP_SIZE: usize = 96 * 1024;

#[unsafe(link_section = ".uninit.HEAP_MEM")]
static mut HEAP_MEM: [u8; HEAP_SIZE] = [0; HEAP_SIZE];

const RENDER_W: u32 = 320;
const RENDER_H: u32 = 240;
const PIXEL_COUNT: usize = (RENDER_W * RENDER_H) as usize;
const FRAME_BUFFER_SIZE: usize = PIXEL_COUNT * 2;

// A canvas belongs either to the UI (where it is safe to draw into) or to the
// display task (while SPI DMA is reading from it). Never share one canvas
// between those two owners.
struct FrameBuffer {
    pixels: &'static mut [u8; FRAME_BUFFER_SIZE],
}

// `ConstStaticCell` keeps these large zeroed arrays in `.bss`. Do not use
// `StaticCell::init([0; FRAME_BUFFER_SIZE])` here: that would create a 150 KiB
// temporary on the core-0 stack before moving it into the cell.
static CANVAS_DATA0: ConstStaticCell<[u8; FRAME_BUFFER_SIZE]> =
    ConstStaticCell::new([0; FRAME_BUFFER_SIZE]);
static CANVAS_DATA1: ConstStaticCell<[u8; FRAME_BUFFER_SIZE]> =
    ConstStaticCell::new([0; FRAME_BUFFER_SIZE]);
static FREE_FRAME_BUFFERS: Channel<CriticalSectionRawMutex, FrameBuffer, 2> = Channel::new();
static READY_FRAME_BUFFERS: Channel<CriticalSectionRawMutex, FrameBuffer, 2> = Channel::new();
static DISPLAY_SLEEP_REQUEST: Signal<CriticalSectionRawMutex, bool> = Signal::new();

static DISPLAY_SPI_BUS: StaticCell<AsyncMutex<NoopRawMutex, Spi<'static, SPI1, spi::Async>>> =
    StaticCell::new();

type DisplaySpiDevice =
    SpiDeviceWithConfig<'static, NoopRawMutex, Spi<'static, SPI1, spi::Async>, Output<'static>>;
type LcdDisplay = Display<SpiInterface<DisplaySpiDevice, Output<'static>>, ST7789, Output<'static>>;

const CORE1_STACK_SIZE: usize = 4096;
static mut CORE1_STACK: Stack<CORE1_STACK_SIZE> = Stack::new();
static EXECUTOR1: StaticCell<Executor> = StaticCell::new();
static INPUT_BUFFER: Channel<CriticalSectionRawMutex, InputBufferEvent, 32> = Channel::new();

static BATTERY_SOC: AtomicI32 = AtomicI32::new(-1);
/// Raised whenever [`BATTERY_SOC`] changes, so the UI redraws the battery icon.
static BATTERY_CHANGED: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Fuel gauge alerts handled since boot, for the Info app.
static FUEL_GAUGE_ALERTS: AtomicU32 = AtomicU32::new(0);
/// When the last alert was handled, in ms since boot.
static FUEL_GAUGE_LAST_ALERT_MS: AtomicU32 = AtomicU32::new(0);
/// The STATUS flags behind the last alert.
static FUEL_GAUGE_LAST_ALERT_FLAGS: AtomicU32 = AtomicU32::new(0);

/// Shared by `battery_task` and the Info app, which both run on core 0's
/// thread executor and never hold it across an await.
type SharedFuelGauge = NoopMutex<RefCell<FuelGauge>>;
static FUEL_GAUGE: StaticCell<SharedFuelGauge> = StaticCell::new();

bind_interrupts!(struct Irqs {
    PIO0_IRQ_0 => InterruptHandler<PIO0>;
});

// `PioI2sOut::write` uses a single DMA transfer, so each buffer completion must
// be followed by a new transfer before the few-sample PIO FIFO drains. Running
// the audio task on the core-0 thread executor lets a long synchronous shell
// update or frame render delay that restart, producing a gap every buffer in
// real-time apps. This interrupt executor preempts thread-mode work instead.
// It runs at P2, above embassy-rp's DMA_IRQ_0 (P3), whose handler only wakes
// the task and pends this interrupt.
static AUDIO_EXECUTOR: InterruptExecutor = InterruptExecutor::new();

#[interrupt]
unsafe fn SWI_IRQ_0() {
    unsafe { AUDIO_EXECUTOR.on_interrupt() }
}
const AUDIO_SAMPLE_RATE: u32 = 48_000;
const AUDIO_BIT_DEPTH: u32 = 16;
const AUDIO_BUFFER_SIZE: usize = 2048;
const AUDIO_BUFFER_DURATION_US: u32 = (AUDIO_BUFFER_SIZE as u32 * 1_000_000) / AUDIO_SAMPLE_RATE;
// The PIO FIFO is only a few samples deep. Any synchronous operation longer
// than this can prevent the executor from queuing the next DMA transfer.
const AUDIO_FIFO_COVERAGE_US: u32 = 200;
const AUDIO_SLOW_WORK_WARN_US: u32 = 1_000;

// Keep instrumentation out of the real-time path: the audio task records
// counters only, while the main task prints a compact report once per second.
static AUDIO_BUFFERS_RENDERED: AtomicU32 = AtomicU32::new(0);
static AUDIO_RENDER_MAX_US: AtomicU32 = AtomicU32::new(0);
static AUDIO_DMA_TRANSFERS: AtomicU32 = AtomicU32::new(0);
static AUDIO_DMA_MAX_US: AtomicU32 = AtomicU32::new(0);
static AUDIO_LATE_DMA_COMPLETIONS: AtomicU32 = AtomicU32::new(0);
static AUDIO_STARVATIONS: AtomicU32 = AtomicU32::new(0);
static AUDIO_STARVATION_MAX_US: AtomicU32 = AtomicU32::new(0);
/// Buffers core 1 rendered without app audio because core 0's was late.
static APP_PCM_MISSES: AtomicU32 = AtomicU32::new(0);
static SHELL_UPDATES: AtomicU32 = AtomicU32::new(0);
static SHELL_UPDATE_MAX_US: AtomicU32 = AtomicU32::new(0);
static DISPLAY_TRANSFERS: AtomicU32 = AtomicU32::new(0);
static DISPLAY_TRANSFER_MAX_US: AtomicU32 = AtomicU32::new(0);
// Running totals, never reset, for `audio_bench`.
static AUDIO_STARVATIONS_TOTAL: AtomicU32 = AtomicU32::new(0);
static AUDIO_STARVATION_US_TOTAL: AtomicU32 = AtomicU32::new(0);
static SHELL_UPDATES_TOTAL: AtomicU32 = AtomicU32::new(0);
static SHELL_UPDATE_US_TOTAL: AtomicU32 = AtomicU32::new(0);

// Plain load/store inside a critical section rather than `fetch_max` and
// friends: hot LDREX/STREX loops have livelocked on this board, and these
// counters are now updated from both cores.
fn record_max(maximum: &AtomicU32, value: u32) {
    critical_section::with(|_| {
        if value > maximum.load(Ordering::Relaxed) {
            maximum.store(value, Ordering::Relaxed);
        }
    });
}

/// Reads a counter and resets it to zero.
fn take_count(counter: &AtomicU32) -> u32 {
    critical_section::with(|_| {
        let value = counter.load(Ordering::Relaxed);
        counter.store(0, Ordering::Relaxed);
        value
    })
}

fn add_count(counter: &AtomicU32, value: u32) {
    critical_section::with(|_| {
        let total = counter.load(Ordering::Relaxed).wrapping_add(value);
        counter.store(total, Ordering::Relaxed);
    });
}

fn elapsed_us(start: Instant) -> u32 {
    start.elapsed().as_micros().min(u32::MAX as u64) as u32
}

fn report_audio_diagnostics() {
    let rendered = take_count(&AUDIO_BUFFERS_RENDERED);
    let render_max_us = take_count(&AUDIO_RENDER_MAX_US);
    let dma_transfers = take_count(&AUDIO_DMA_TRANSFERS);
    let dma_max_us = take_count(&AUDIO_DMA_MAX_US);
    let late_dma_completions = take_count(&AUDIO_LATE_DMA_COMPLETIONS);
    let starvations = take_count(&AUDIO_STARVATIONS);
    let starvation_max_us = take_count(&AUDIO_STARVATION_MAX_US);
    let app_pcm_misses = take_count(&APP_PCM_MISSES);
    let shell_updates = take_count(&SHELL_UPDATES);
    let shell_update_max_us = take_count(&SHELL_UPDATE_MAX_US);
    let display_transfers = take_count(&DISPLAY_TRANSFERS);
    let display_transfer_max_us = take_count(&DISPLAY_TRANSFER_MAX_US);

    info!(
        "audio/s: rendered={} dma={} render_max={}us dma_max={}us dma_late={} starve={} starve_max={}us app_miss={} shell_updates={} update_max={}us display={} display_max={}us",
        rendered,
        dma_transfers,
        render_max_us,
        dma_max_us,
        late_dma_completions,
        starvations,
        starvation_max_us,
        app_pcm_misses,
        shell_updates,
        shell_update_max_us,
        display_transfers,
        display_transfer_max_us,
    );

    if starvations != 0 {
        warn!(
            "I2S buffer starvation: audio DMA finished before a filled buffer was ready; max wait={}us",
            starvation_max_us
        );
    }
    if late_dma_completions != 0 {
        warn!(
            "I2S DMA completion was serviced late {} times; expected buffer duration is {}us, observed maximum {}us",
            late_dma_completions, AUDIO_BUFFER_DURATION_US, dma_max_us,
        );
    }
}

fn memory_stats() -> memory::MemoryStats {
    let core1_stack = (core::ptr::addr_of!(CORE1_STACK) as usize, CORE1_STACK_SIZE);
    memory::stats(&HEAP, core1_stack)
}

fn report_memory(last: &mut Option<memory::MemoryStats>) {
    let stats = memory_stats();
    let grew = match last {
        Some(prev) => {
            stats.heap_peak > prev.heap_peak
                || stats.stack_peaks[0] > prev.stack_peaks[0]
                || stats.stack_peaks[1] > prev.stack_peaks[1]
        }
        None => true,
    };
    if grew {
        info!(
            "memory: heap now={}B peak={}B of {}B | core0 stack peak={}B of {}B | core1 stack peak={}B of {}B",
            stats.heap_used,
            stats.heap_peak,
            stats.heap_size,
            stats.stack_peaks[0],
            stats.stack_sizes[0],
            stats.stack_peaks[1],
            stats.stack_sizes[1],
        );
        *last = Some(stats);
    }
}

/// Draws `text` on a solid background and sends it straight to the display,
/// bypassing the display task. Only for use during boot.
async fn show_message(
    platform: &mut IcRpPlatform<'_>,
    display: &mut LcdDisplay,
    background: RGB8,
    position: Point,
    text: &str,
) {
    platform.clear(background);
    let mut fbuf = RawFrameBuf::<Rgb565, _>::new(
        &mut platform.canvas_data_mut()[..],
        RENDER_W as usize,
        RENDER_H as usize,
    );
    Text::new(
        text,
        position,
        MonoTextStyle::new(&FONT_10X20, Rgb565::WHITE),
    )
    .draw(&mut fbuf)
    .unwrap();
    let canvas = platform.take_canvas();
    display
        .show_raw_data(0, 0, RENDER_W as u16, RENDER_H as u16, &canvas.pixels[..])
        .await
        .unwrap();
    platform.set_canvas(canvas);
}

struct AudioBuffer {
    samples: &'static mut [u32; AUDIO_BUFFER_SIZE],
}
static EMPTY_BUFFERS: Channel<CriticalSectionRawMutex, AudioBuffer, 2> = Channel::new();

static FILLED_BUFFERS: Channel<CriticalSectionRawMutex, AudioBuffer, 2> = Channel::new();

// The synth runs on core 1 so that UI rendering on core 0 can never delay
// it. The shell's `AudioEngine` is in remote mode: core 0 forwards its note
// commands here, and core 1's engine renders them into the I2S buffers.
static SYNTH_COMMANDS: Channel<CriticalSectionRawMutex, AudioCommand, 32> = Channel::new();
/// How long core 0 waits for room in a full [`SYNTH_COMMANDS`] before it
/// drops commands. Core 1 normally makes room within one buffer (~43 ms).
const SYNTH_SEND_TIMEOUT_MS: u64 = 100;
static SYNTH_ENGINE: StaticCell<AudioEngine> = StaticCell::new();
/// Core 1's engine is still sounding (held notes or release tails).
static SYNTH_ACTIVE: AtomicBool = AtomicBool::new(false);
/// Core 1 finished a release tail, so core 0 may let the clocks idle.
static SYNTH_WENT_IDLE: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Core 0 started app audio, which core 1 must mix in.
static SYNTH_WAKE: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Core 0 sent the synth something. The I2S task needs this because core 1
/// cannot wake it: an interrupt executor's waker pends its interrupt in the
/// NVIC of whichever core runs the waker, and core 1's NVIC isn't the one
/// that dispatches SWI_IRQ_0.
static AUDIO_KICK: Signal<CriticalSectionRawMutex, ()> = Signal::new();

// Audio an app generates itself (Bytebeat) still has to be rendered on core
// 0, where the app lives. It travels to core 1 in these buffers to be mixed.
struct AppPcmBuffer {
    samples: &'static mut [i16; AUDIO_BUFFER_SIZE],
}
static APP_PCM_EMPTY: Channel<CriticalSectionRawMutex, AppPcmBuffer, 2> = Channel::new();
static APP_PCM_FILLED: Channel<CriticalSectionRawMutex, AppPcmBuffer, 2> = Channel::new();
static APP_PCM0: ConstStaticCell<[i16; AUDIO_BUFFER_SIZE]> =
    ConstStaticCell::new([0; AUDIO_BUFFER_SIZE]);
static APP_PCM1: ConstStaticCell<[i16; AUDIO_BUFFER_SIZE]> =
    ConstStaticCell::new([0; AUDIO_BUFFER_SIZE]);
static APP_AUDIO_ON: AtomicBool = AtomicBool::new(false);
static AUDIO_DMA0: StaticCell<[u32; AUDIO_BUFFER_SIZE]> = StaticCell::new();
static AUDIO_DMA1: StaticCell<[u32; AUDIO_BUFFER_SIZE]> = StaticCell::new();

enum KeyMovement {
    Up,
    Down,
}

struct InputBufferEvent {
    key: IcKey,
    movement: KeyMovement,
}

pub struct IcRpPlatform<'d> {
    canvas: Option<FrameBuffer>,
    // Flash access is async, so the main loop loads settings before the first
    // update and writes `pending_settings_save` after each update.
    loaded_settings: Option<[u8; SETTINGS_STORAGE_LEN]>,
    pending_settings_save: Option<[u8; SETTINGS_STORAGE_LEN]>,
    /// Bumped whenever the script drive may have changed: when the computer
    /// pauses after writing to it, and when the USB cable goes in or out.
    scripts_version: u32,
    backlight: Pwm<'d>,
    backlight2: Pwm<'d>,
    brightness: u8,
    applied_brightness: Option<u8>,
    display_sleep_requested: Option<bool>,
    last_key_activity: Instant,
    volume: u8,
    screen_timeout_seconds: u32,
    // Scanning the stacks for their high-water marks reads ~120 KiB, so the
    // on-screen readout reuses a recent result instead of rescanning per frame.
    memory_stats_cache: core::cell::Cell<Option<(Instant, memory::MemoryStats)>>,
    fuel_gauge: &'static SharedFuelGauge,
}

impl<'d> IcRpPlatform<'d> {
    fn new(
        backlight: Pwm<'d>,
        backlight2: Pwm<'d>,
        canvas: FrameBuffer,
        fuel_gauge: &'static SharedFuelGauge,
    ) -> Self {
        let mut platform = Self {
            canvas: Some(canvas),
            loaded_settings: None,
            pending_settings_save: None,
            scripts_version: 0,
            backlight,
            backlight2,
            brightness: 128,
            applied_brightness: None,
            display_sleep_requested: None,
            last_key_activity: Instant::now(),
            volume: 100,
            screen_timeout_seconds: 120,
            memory_stats_cache: core::cell::Cell::new(None),
            fuel_gauge,
        };
        platform.update_backlight();
        platform
    }

    fn record_key_activity(&mut self) {
        self.last_key_activity = Instant::now();
        self.update_backlight();
    }

    fn update_backlight(&mut self) -> Option<Instant> {
        let idle_ms = self.last_key_activity.elapsed().as_millis();
        // A 0% setting maps to a dim-but-visible floor so users never get a black screen.
        // Idle timeout can still turn the backlight fully off.
        const MIN_USER_BRIGHTNESS: u8 = 8;
        let (brightness, next_change_ms) = backlight::idle_backlight(
            self.brightness.max(MIN_USER_BRIGHTNESS),
            self.screen_timeout_seconds,
            idle_ms,
        );
        let sleep = backlight::idle_display_sleep(self.screen_timeout_seconds, idle_ms);
        if self.display_sleep_requested != Some(sleep) {
            DISPLAY_SLEEP_REQUEST.signal(sleep);
            self.display_sleep_requested = Some(sleep);
        }
        if self.applied_brightness != Some(brightness) {
            let mut config = PwmConfig::default();
            config.top = 0xffff;
            config.compare_b = ((u32::from(brightness) * 0xffff) / 255) as u16;
            self.backlight.set_config(&config);
            self.backlight2.set_config(&config);
            self.applied_brightness = Some(brightness);
        }
        next_change_ms.map(|ms| self.last_key_activity + embassy_time::Duration::from_millis(ms))
    }

    fn has_canvas(&self) -> bool {
        self.canvas.is_some()
    }

    fn set_canvas(&mut self, canvas: FrameBuffer) {
        self.canvas = Some(canvas);
    }

    fn take_canvas(&mut self) -> FrameBuffer {
        self.canvas
            .take()
            .expect("UI tried to submit a missing canvas")
    }

    fn canvas_data_mut(&mut self) -> &mut [u8; FRAME_BUFFER_SIZE] {
        self.canvas
            .as_mut()
            .expect("UI tried to draw while its canvas was in flight")
            .pixels
    }

    fn canvas_rgb565_mut(&mut self) -> &mut [Rgb565] {
        let raw = self.canvas_data_mut();
        let len = raw.len() / core::mem::size_of::<Rgb565>();
        unsafe { core::slice::from_raw_parts_mut(raw.as_mut_ptr() as *mut Rgb565, len) }
    }
}

impl<'d> IcPlatform for IcRpPlatform<'d> {
    fn draw_line(&mut self, start: Vec2, end: Vec2, color: RGB8, width: u32) {
        let c565 = rgbu8_to_rgb565(color);
        let canvas = self.canvas_rgb565_mut();
        if width <= 1 {
            draw_line_wu(
                canvas,
                start.x as f32,
                start.y as f32,
                end.x as f32,
                end.y as f32,
                c565,
            );
        } else {
            draw_line_aa_distance(
                canvas,
                start.x as f32,
                start.y as f32,
                end.x as f32,
                end.y as f32,
                width as f32,
                c565,
            );
        }
    }

    fn draw_polygon(&mut self, points: &[Vec2], fill_color: RGB8) {
        fill_simple_polygon(
            self.canvas_rgb565_mut(),
            points,
            rgbu8_to_rgb565(fill_color),
        );
    }

    fn draw_rectangle(
        &mut self,
        start: IVec2,
        end: IVec2,
        stroke_color: RGB8,
        stroke_width: u32,
        fill_color: Option<RGB8>,
    ) {
        let mut fbuf = RawFrameBuf::<Rgb565, _>::new(
            &mut self.canvas_data_mut()[..],
            RENDER_W as usize,
            RENDER_H as usize,
        );
        let mut style_builder = PrimitiveStyleBuilder::new()
            .stroke_color(rgbu8_to_rgb565(stroke_color))
            .stroke_width(stroke_width)
            .stroke_alignment(embedded_graphics::primitives::StrokeAlignment::Center);
        if let Some(c) = fill_color {
            style_builder = style_builder.fill_color(rgbu8_to_rgb565(c));
        }
        let style = style_builder.build();
        embedded_graphics::primitives::Rectangle::with_corners(
            embedded_graphics::prelude::Point::new(start.x, start.y),
            embedded_graphics::prelude::Point::new(end.x, end.y),
        )
        .into_styled(style)
        .draw(&mut fbuf)
        .unwrap();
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
        let mut fbuf = RawFrameBuf::<Rgb565, _>::new(
            &mut self.canvas_data_mut()[..],
            RENDER_W as usize,
            RENDER_H as usize,
        );
        let mut style_builder = PrimitiveStyleBuilder::new()
            .stroke_color(rgbu8_to_rgb565(stroke_color))
            .stroke_width(stroke_width)
            .stroke_alignment(embedded_graphics::primitives::StrokeAlignment::Center);
        if let Some(c) = fill_color {
            style_builder = style_builder.fill_color(rgbu8_to_rgb565(c));
        }
        let style = style_builder.build();
        embedded_graphics::primitives::RoundedRectangle::with_equal_corners(
            embedded_graphics::primitives::Rectangle::with_corners(
                embedded_graphics::prelude::Point::new(start.x, start.y),
                embedded_graphics::prelude::Point::new(end.x, end.y),
            ),
            embedded_graphics::prelude::Size::new(corner_radius, corner_radius),
        )
        .into_styled(style)
        .draw(&mut fbuf)
        .unwrap();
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
        let mut fbuf = RawFrameBuf::<Rgb565, _>::new(
            &mut self.canvas_data_mut()[..],
            RENDER_W as usize,
            RENDER_H as usize,
        );
        let mut style_builder = PrimitiveStyleBuilder::new()
            .stroke_color(rgbu8_to_rgb565(stroke_color))
            .stroke_width(stroke_width)
            .stroke_alignment(embedded_graphics::primitives::StrokeAlignment::Center);
        if let Some(c) = fill_color {
            style_builder = style_builder.fill_color(rgbu8_to_rgb565(c));
        }
        let style = style_builder.build();
        embedded_graphics::primitives::Triangle::new(
            embedded_graphics::prelude::Point::new(vertex1.x, vertex1.y),
            embedded_graphics::prelude::Point::new(vertex2.x, vertex2.y),
            embedded_graphics::prelude::Point::new(vertex3.x, vertex3.y),
        )
        .into_styled(style)
        .draw(&mut fbuf)
        .unwrap();
    }

    fn clear(&mut self, color: RGB8) {
        let mut fbuf = RawFrameBuf::<Rgb565, _>::new(
            &mut self.canvas_data_mut()[..],
            RENDER_W as usize,
            RENDER_H as usize,
        );
        fbuf.clear(rgbu8_to_rgb565(color)).unwrap();
    }

    fn log(&mut self, _arg: fmt::Arguments) {}

    fn millis(&self) -> u64 {
        Instant::now().as_millis()
    }

    fn get_battery_soc(&self) -> Option<i32> {
        let s = BATTERY_SOC.load(core::sync::atomic::Ordering::Relaxed);
        match s {
            0.. => Some(s),
            _ => None,
        }
    }

    fn is_charging(&self) -> bool {
        // VBUS both charges the battery and powers USB.
        usb_drive::plugged_in()
    }

    fn get_brightness(&self) -> u8 {
        self.brightness
    }

    fn set_brightness(&mut self, value: u8) {
        self.brightness = value;
        self.update_backlight();
    }

    fn get_volume(&self) -> u8 {
        // Nearly silent, but nonzero so the whole audio path still runs.
        if cfg!(feature = "audio-bench") {
            return 1;
        }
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
        self.update_backlight();
    }

    fn load_settings(&mut self) -> Option<[u8; SETTINGS_STORAGE_LEN]> {
        self.loaded_settings
    }

    fn save_settings(&mut self, data: &[u8; SETTINGS_STORAGE_LEN]) {
        self.pending_settings_save = Some(*data);
    }

    fn scripts_version(&self) -> u32 {
        self.scripts_version
    }

    // These also work while the drive is shared: reads run between the
    // computer's writes, and the calculator never writes then.
    fn list_scripts(&mut self) -> Option<alloc::vec::Vec<alloc::string::String>> {
        script_drive::list_scripts()
    }

    fn read_script(&mut self, file_name: &str) -> Option<alloc::string::String> {
        script_drive::read_script(file_name)
    }

    fn usb_drive_connected(&self) -> bool {
        usb_drive::connected()
    }

    fn send_hid_report(&mut self, report: incredicalculator_core::hid::HidReport) {
        usb_drive::send_hid_report(report);
    }

    fn memory_stats(&self) -> Option<memory::MemoryStats> {
        const REFRESH: embassy_time::Duration = embassy_time::Duration::from_millis(250);
        if let Some((taken_at, stats)) = self.memory_stats_cache.get() {
            if taken_at.elapsed() < REFRESH {
                return Some(stats);
            }
        }
        let stats = memory_stats();
        self.memory_stats_cache.set(Some((Instant::now(), stats)));
        Some(stats)
    }

    fn info(&mut self) -> alloc::string::String {
        let mut text = alloc::string::String::new();
        let readings = self.fuel_gauge.lock(|fuel_gauge| {
            let _clock_guard = power::keep_awake();
            fuel_gauge.try_borrow_mut().ok().map(|mut f| f.readings())
        });
        let _ = write_fuel_gauge_info(&mut text, readings);
        text
    }
}

/// The Info app's text: the fuel gauge's readings and its alert history.
fn write_fuel_gauge_info(
    text: &mut alloc::string::String,
    readings: Option<Result<fuel_gauge::Readings, embassy_rp::i2c::Error>>,
) -> fmt::Result {
    let usb = if usb_drive::plugged_in() { "yes" } else { "no" };
    match readings {
        Some(Ok(r)) => {
            core::writeln!(text, "Battery: {:.2}%", r.soc)?;
            core::writeln!(text, "Voltage: {:.3} V", r.voltage)?;
            core::writeln!(text, "Rate: {:+.2} %/hr", r.charge_rate)?;
            core::writeln!(text, "USB power: {usb}")?;
            core::writeln!(text, "MAX17048 v{:#06x} id {:#04x}", r.version, r.id)?;
            let sleep = yes_no(r.sleeping);
            core::writeln!(text, "RCOMP {:#04x}, sleep: {sleep}", r.rcomp)?;
            core::writeln!(text, "1% alert: {}", yes_no(r.soc_change_alert))?;
            core::writeln!(text, "Low alert: {}%", r.empty_alert)?;
            let (v_min, v_max) = (r.voltage_alert_min, r.voltage_alert_max);
            core::writeln!(text, "V alert: {v_min:.2}-{v_max:.2} V")?;
        }
        Some(Err(_)) => core::writeln!(text, "Fuel gauge: I2C error\nUSB power: {usb}")?,
        None => core::writeln!(text, "Fuel gauge busy\nUSB power: {usb}")?,
    }
    let alerts = FUEL_GAUGE_ALERTS.load(Ordering::Relaxed);
    core::write!(text, "Alerts: {alerts}")?;
    if alerts > 0 {
        let last_ms = FUEL_GAUGE_LAST_ALERT_MS.load(Ordering::Relaxed);
        let ago_s = (Instant::now().as_millis() as u32).wrapping_sub(last_ms) / 1000;
        core::write!(text, ", last {}m {}s ago", ago_s / 60, ago_s % 60)?;
        let flags = FUEL_GAUGE_LAST_ALERT_FLAGS.load(Ordering::Relaxed) as u16;
        for name in fuel_gauge::alert_flag_names(flags) {
            core::write!(text, "\n  {name}")?;
        }
    }
    Ok(())
}

fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

#[inline(always)]
fn blend_rgb565(dst_be: Rgb565, src_native: Rgb565, alpha: u8) -> Rgb565 {
    if alpha == 0 {
        return dst_be;
    }
    let src_u16 = unsafe { core::mem::transmute::<Rgb565, u16>(src_native) };
    if alpha == 255 {
        let out_be = src_u16.to_be();
        return unsafe { core::mem::transmute::<u16, Rgb565>(out_be) };
    }

    let dst_u16 = u16::from_be(unsafe { core::mem::transmute::<Rgb565, u16>(dst_be) });

    let a = ((alpha as u32) + 2) >> 2;
    if a == 0 {
        return dst_be;
    }
    if a >= 64 {
        let out_be = src_u16.to_be();
        return unsafe { core::mem::transmute::<u16, Rgb565>(out_be) };
    }
    let inv_a = 64 - a;

    let d = dst_u16 as u32;
    let s = src_u16 as u32;

    // Mask Red (15:11) & Blue (4:0) together: 0b11111_000000_11111 = 0xF81F
    let rb = ((s & 0xF81F) * a + (d & 0xF81F) * inv_a) >> 6;
    // Mask Green (10:5): 0b00000_111111_00000 = 0x07E0
    let g = ((s & 0x07E0) * a + (d & 0x07E0) * inv_a) >> 6;

    let blended = ((rb & 0xF81F) | (g & 0x07E0)) as u16;
    let out_be = blended.to_be();
    unsafe { core::mem::transmute::<u16, Rgb565>(out_be) }
}

#[inline]
fn trunc_f32(x: f32) -> f32 {
    if x >= 0.0 {
        x as i32 as f32
    } else {
        -((-x) as i32 as f32)
    }
}

#[inline]
fn floor_f32(x: f32) -> f32 {
    let truncated = trunc_f32(x);
    if x >= 0.0 || truncated == x {
        truncated
    } else {
        truncated - 1.0
    }
}

#[inline]
fn ceil_f32(x: f32) -> f32 {
    let truncated = trunc_f32(x);
    if x <= 0.0 || truncated == x {
        truncated
    } else {
        truncated + 1.0
    }
}

#[inline]
fn round_f32(x: f32) -> f32 {
    let abs_x = if x < 0.0 { -x } else { x };
    let rounded = if abs_x - floor_f32(abs_x) >= 0.5 {
        floor_f32(abs_x) + 1.0
    } else {
        floor_f32(abs_x)
    };
    if x < 0.0 { -rounded } else { rounded }
}

#[inline(always)]
fn sqrt_fast(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    #[cfg(all(target_arch = "arm", target_abi = "eabihf", target_feature = "vfp2"))]
    unsafe {
        let res: f32;
        core::arch::asm!(
            "vsqrt.f32 {0}, {1}",
            out(sreg) res,
            in(sreg) x,
            options(nomem, nostack, preserves_flags)
        );
        res
    }
    #[cfg(all(target_arch = "riscv32", target_feature = "f"))]
    unsafe {
        let res: f32;
        core::arch::asm!(
            "fsqrt.s {0}, {1}",
            out(freg) res,
            in(freg) x,
            options(nomem, nostack, preserves_flags)
        );
        res
    }
    #[cfg(not(any(
        all(target_arch = "arm", target_abi = "eabihf", target_feature = "vfp2"),
        all(target_arch = "riscv32", target_feature = "f")
    )))]
    {
        let i = x.to_bits();
        let i = 0x5f3759df - (i >> 1);
        let y = f32::from_bits(i);
        let y = y * (1.5 - 0.5 * x * y * y);
        x * y
    }
}

#[inline]
fn ipart(x: f32) -> i32 {
    floor_f32(x) as i32
}

#[inline]
fn fpart(x: f32) -> f32 {
    x - floor_f32(x)
}

#[inline]
fn rfpart(x: f32) -> f32 {
    1.0 - fpart(x)
}

#[inline]
fn plot_pixel(buf: &mut [Rgb565], x: i32, y: i32, color: Rgb565, alpha: f32) {
    if alpha <= 0.0 || x < 0 || x >= RENDER_W as i32 || y < 0 || y >= RENDER_H as i32 {
        return;
    }
    let idx = (y as usize) * (RENDER_W as usize) + (x as usize);

    let gamma_alpha = alpha * alpha;
    let a = (round_f32(gamma_alpha.min(1.0) * 255.0)) as u8;

    buf[idx] = blend_rgb565(buf[idx], color, a);
}

fn fill_simple_polygon(buf: &mut [Rgb565], points: &[Vec2], color: Rgb565) {
    if points.len() < 3 {
        return;
    }

    let mut min_x = RENDER_W as i32;
    let mut max_x = -1;
    let mut min_y = RENDER_H as i32;
    let mut max_y = -1;
    for point in points {
        min_x = min_x.min(point.x as i32 - 1);
        max_x = max_x.max(point.x as i32 + 1);
        min_y = min_y.min(point.y as i32 - 1);
        max_y = max_y.max(point.y as i32 + 1);
    }
    min_x = min_x.max(0);
    max_x = max_x.min(RENDER_W as i32 - 1);
    min_y = min_y.max(0);
    max_y = max_y.min(RENDER_H as i32 - 1);

    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let sample = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
            let mut inside = false;
            let mut previous = points[points.len() - 1];
            for &current in points {
                if (current.y > sample.y) != (previous.y > sample.y)
                    && sample.x
                        < (previous.x - current.x) * (sample.y - current.y)
                            / (previous.y - current.y)
                            + current.x
                {
                    inside = !inside;
                }
                previous = current;
            }
            if inside {
                buf[y as usize * RENDER_W as usize + x as usize] =
                    Rgb565::from(RawU16::new(color.into_storage().to_be()));
            }
        }
    }
}

fn draw_line_wu(
    buf: &mut [Rgb565],
    mut x1: f32,
    mut y1: f32,
    mut x2: f32,
    mut y2: f32,
    color: Rgb565,
) {
    let mut dx = x2 - x1;
    let mut dy = y2 - y1;

    if dx.abs() < 1e-6 && dy.abs() < 1e-6 {
        plot_pixel(buf, round_f32(x1) as i32, round_f32(y1) as i32, color, 1.0);
        return;
    }

    if dx.abs() > dy.abs() {
        if x1 > x2 {
            mem::swap(&mut x1, &mut x2);
            mem::swap(&mut y1, &mut y2);
        }
        dx = x2 - x1;
        dy = y2 - y1;
        let gradient = if dx == 0.0 { 1.0 } else { dy / dx };

        let x_end1 = round_f32(x1);
        let y_end1 = y1 + gradient * (x_end1 - x1);
        let gap1 = rfpart(x1 + 0.5);
        let ix1 = x_end1 as i32;
        let iy1 = ipart(y_end1);
        plot_pixel(buf, ix1, iy1, color, rfpart(y_end1) * gap1);
        plot_pixel(buf, ix1, iy1 + 1, color, fpart(y_end1) * gap1);
        let mut inter_y = y_end1 + gradient;

        let x_end2 = round_f32(x2);
        let y_end2 = y2 + gradient * (x_end2 - x2);
        let gap2 = fpart(x2 + 0.5);
        let ix2 = x_end2 as i32;
        let iy2 = ipart(y_end2);
        plot_pixel(buf, ix2, iy2, color, rfpart(y_end2) * gap2);
        plot_pixel(buf, ix2, iy2 + 1, color, fpart(y_end2) * gap2);

        for x in (ix1 + 1)..ix2 {
            plot_pixel(buf, x, ipart(inter_y), color, rfpart(inter_y));
            plot_pixel(buf, x, ipart(inter_y) + 1, color, fpart(inter_y));
            inter_y += gradient;
        }
    } else {
        if y1 > y2 {
            mem::swap(&mut x1, &mut x2);
            mem::swap(&mut y1, &mut y2);
        }
        dx = x2 - x1;
        dy = y2 - y1;
        let gradient = if dy == 0.0 { 1.0 } else { dx / dy };

        let y_end1 = round_f32(y1);
        let x_end1 = x1 + gradient * (y_end1 - y1);
        let gap1 = rfpart(y1 + 0.5);
        let iy1 = y_end1 as i32;
        let ix1 = ipart(x_end1);
        plot_pixel(buf, ix1, iy1, color, rfpart(x_end1) * gap1);
        plot_pixel(buf, ix1 + 1, iy1, color, fpart(x_end1) * gap1);
        let mut inter_x = x_end1 + gradient;

        let y_end2 = round_f32(y2);
        let x_end2 = x2 + gradient * (y_end2 - y2);
        let gap2 = fpart(y2 + 0.5);
        let iy2 = y_end2 as i32;
        let ix2 = ipart(x_end2);
        plot_pixel(buf, ix2, iy2, color, rfpart(x_end2) * gap2);
        plot_pixel(buf, ix2 + 1, iy2, color, fpart(x_end2) * gap2);

        for y in (iy1 + 1)..iy2 {
            plot_pixel(buf, ipart(inter_x), y, color, rfpart(inter_x));
            plot_pixel(buf, ipart(inter_x) + 1, y, color, fpart(inter_x));
            inter_x += gradient;
        }
    }
}

fn draw_line_aa_distance(
    buf: &mut [Rgb565],
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    thickness: f32,
    color: Rgb565,
) {
    let vx = x2 - x1;
    let vy = y2 - y1;
    let len2 = vx * vx + vy * vy;
    let radius = thickness * 0.5;
    let max_dist = radius + 0.5;
    let max_dist2 = max_dist * max_dist;
    let min_dist = (radius - 0.5).max(0.0);
    let min_dist2 = min_dist * min_dist;

    // Zero-length line (single point dot)
    if len2 < 1e-6 {
        let min_x = (floor_f32(x1 - max_dist) as i32).max(0);
        let max_x = (ceil_f32(x1 + max_dist) as i32).min(RENDER_W as i32 - 1);
        let min_y = (floor_f32(y1 - max_dist) as i32).max(0);
        let max_y = (ceil_f32(y1 + max_dist) as i32).min(RENDER_H as i32 - 1);

        for py in min_y..=max_y {
            let cy = py as f32 + 0.5;
            let dy = cy - y1;
            let dy2 = dy * dy;
            let row_idx = (py as usize) * (RENDER_W as usize);

            for px in min_x..=max_x {
                let cx = px as f32 + 0.5;
                let dx = cx - x1;
                let dist2 = dx * dx + dy2;

                if dist2 >= max_dist2 {
                    continue;
                }

                let alpha = if dist2 <= min_dist2 {
                    255
                } else {
                    let dist = sqrt_fast(dist2);
                    let a = max_dist - dist;
                    ((a * a) * 255.0 + 0.5) as u8
                };

                let idx = row_idx + (px as usize);
                buf[idx] = blend_rgb565(buf[idx], color, alpha);
            }
        }
        return;
    }

    let len = sqrt_fast(len2);
    let inv_len2 = 1.0 / len2;

    let min_x = (floor_f32(x1.min(x2) - max_dist) as i32).max(0);
    let max_x = (ceil_f32(x1.max(x2) + max_dist) as i32).min(RENDER_W as i32 - 1);
    let min_y = (floor_f32(y1.min(y2) - max_dist) as i32).max(0);
    let max_y = (ceil_f32(y1.max(y2) + max_dist) as i32).min(RENDER_H as i32 - 1);

    if min_x > max_x || min_y > max_y {
        return;
    }

    // Conservative scanline slab bounds:
    // Slashes horizontal scanning width to a narrow strip along diagonal/slanted lines.
    let use_slab = vy.abs() > 1e-4;
    let (x_step, x_half_span) = if use_slab {
        let inv_vy = 1.0 / vy;
        let step = vx * inv_vy;
        let half = (max_dist * len * inv_vy).abs() + 0.5;
        (step, half)
    } else {
        (0.0, 0.0)
    };

    for py in min_y..=max_y {
        let cy = py as f32 + 0.5;
        let wy = cy - y1;
        let wy_vy = wy * vy;
        let row_idx = (py as usize) * (RENDER_W as usize);

        // Calculate clamped X-extent for this specific scanline
        let (row_min_x, row_max_x) = if use_slab {
            let x_center = x1 + wy * x_step;
            let r_min = (floor_f32(x_center - x_half_span) as i32).max(min_x);
            let r_max = (ceil_f32(x_center + x_half_span) as i32).min(max_x);
            (r_min, r_max)
        } else {
            (min_x, max_x)
        };

        for px in row_min_x..=row_max_x {
            let cx = px as f32 + 0.5;
            let wx = cx - x1;

            // Clamped projection using precomputed inv_len2 (multiplication instead of division)
            let dot = wx * vx + wy_vy;
            let t = (dot * inv_len2).clamp(0.0, 1.0);
            let qx = x1 + t * vx;
            let qy = y1 + t * vy;

            let dx = cx - qx;
            let dy = cy - qy;
            let dist2 = dx * dx + dy * dy;

            // 1. FAST REJECTION: Skip outside pixels in ~10 cycles without taking a square root
            if dist2 >= max_dist2 {
                continue;
            }

            // 2. OPAQUE SHORTCUT: Full opacity core skips sqrt completely
            let alpha = if dist2 <= min_dist2 {
                255
            } else {
                // 3. AA FRINGE: Hardware sqrt for only the 1px edge fringe
                let dist = sqrt_fast(dist2);
                let a = max_dist - dist;
                ((a * a) * 255.0 + 0.5) as u8
            };

            let idx = row_idx + (px as usize);
            buf[idx] = blend_rgb565(buf[idx], color, alpha);
        }
    }
}

const MATRIX_ROWS: usize = 5;
const MATRIX_COLS: usize = 4;

struct KeyMatrix<'d> {
    rows: [Output<'d>; MATRIX_ROWS],
    cols: [Input<'d>; MATRIX_COLS],
    prev_pressed: [bool; IcKey::COUNT],
}

impl<'d> KeyMatrix<'d> {
    const MAP: [[Option<IcKey>; MATRIX_COLS]; MATRIX_ROWS] = [
        [None, None, Some(IcKey::Backspace), Some(IcKey::Divide)],
        [
            Some(IcKey::Num7),
            Some(IcKey::Num8),
            Some(IcKey::Num9),
            Some(IcKey::Multiply),
        ],
        [
            Some(IcKey::Num4),
            Some(IcKey::Num5),
            Some(IcKey::Num6),
            Some(IcKey::Minus),
        ],
        [
            Some(IcKey::Num1),
            Some(IcKey::Num2),
            Some(IcKey::Num3),
            Some(IcKey::Plus),
        ],
        [
            Some(IcKey::Shift),
            Some(IcKey::Num0),
            Some(IcKey::Super),
            Some(IcKey::Equals),
        ],
    ];

    pub fn new(rows: [Output<'d>; MATRIX_ROWS], cols: [Input<'d>; MATRIX_COLS]) -> Self {
        let mut matrix = KeyMatrix {
            rows,
            cols,
            prev_pressed: [false; IcKey::COUNT],
        };
        matrix.all_rows_high();
        matrix
    }

    fn all_rows_high(&mut self) {
        for row in self.rows.iter_mut() {
            row.set_high();
        }
    }

    // With every row low, a pressed switch holds its column low. This gives
    // the column GPIOs a stable level to use as an idle wake source.
    fn all_rows_low(&mut self) {
        for row in self.rows.iter_mut() {
            row.set_low();
        }
    }

    fn select_row(&mut self, idx: usize) {
        self.all_rows_high();
        self.rows[idx].set_low();
    }

    fn scan(&mut self) -> [bool; IcKey::COUNT] {
        let mut pressed = [false; IcKey::COUNT];

        for row in 0..MATRIX_ROWS {
            self.select_row(row);
            // if this delay isn't here, theres lots of weird inputs that
            // happen with the key on the next row
            cortex_m::asm::delay(100);
            for col in 0..MATRIX_COLS {
                if self.cols[col].is_low() {
                    if let Some(key) = Self::MAP[row][col] {
                        pressed[key as usize] = true;
                    }
                }
            }
        }

        self.all_rows_high();
        pressed
    }

    fn scan_and_send(&mut self, channel_sender: DynamicSender<'_, InputBufferEvent>) -> bool {
        let current_pressed = self.scan();
        let mut changed = false;
        for idx in 0..IcKey::COUNT {
            if current_pressed[idx] != self.prev_pressed[idx] {
                changed = true;
                if let Some(key) = Self::key_from_index(idx) {
                    if let Err(_) = channel_sender.try_send(InputBufferEvent {
                        key: key,
                        movement: if current_pressed[idx] {
                            KeyMovement::Down
                        } else {
                            KeyMovement::Up
                        },
                    }) {
                        warn!("Input buffer overflowed");
                    };
                }
            }
        }
        self.prev_pressed = current_pressed;
        changed
    }

    fn has_pressed_keys(&self) -> bool {
        self.prev_pressed.iter().any(|&pressed| pressed)
    }

    async fn wait_for_key_press(&mut self) {
        // A level-low wait intentionally also completes when a key is already
        // down. That closes the race between putting the rows into their idle
        // state and arming the GPIO interrupts.
        self.all_rows_low();
        info!("input idle: waiting for a matrix-column interrupt");
        let [col0, col1, col2, col3] = &mut self.cols;
        select4(
            col0.wait_for_low(),
            col1.wait_for_low(),
            col2.wait_for_low(),
            col3.wait_for_low(),
        )
        .await;
        info!("input wake: matrix column asserted; scanning keys");
    }

    fn key_from_index(idx: usize) -> Option<IcKey> {
        match idx {
            0 => Some(IcKey::Num0),
            1 => Some(IcKey::Num1),
            2 => Some(IcKey::Num2),
            3 => Some(IcKey::Num3),
            4 => Some(IcKey::Num4),
            5 => Some(IcKey::Num5),
            6 => Some(IcKey::Num6),
            7 => Some(IcKey::Num7),
            8 => Some(IcKey::Num8),
            9 => Some(IcKey::Num9),
            10 => Some(IcKey::Backspace),
            11 => Some(IcKey::Divide),
            12 => Some(IcKey::Multiply),
            13 => Some(IcKey::Minus),
            14 => Some(IcKey::Plus),
            15 => Some(IcKey::Equals),
            16 => Some(IcKey::Shift),
            17 => Some(IcKey::Super),
            _ => None,
        }
    }
}

fn rgbu8_to_rgb565(rgbu8_col: rgb::Rgb<u8>) -> Rgb565 {
    Rgb565::new(rgbu8_col.r >> 3, rgbu8_col.g >> 2, rgbu8_col.b >> 3)
}

fn reboot_into_bootloader() {
    const MS_BEFORE_BOOT: u32 = 500;
    info!("REBOOTING INTO BOOTSEL MODE IN {} MS!", &MS_BEFORE_BOOT);
    // see rp2350 datasheet section 5.4.8.24
    let reboot_type_bootsel: u32 = 0x0002; // "reboot into BOOTSEL mode."
    let no_return_on_success: u32 = 0x0100; // "the watchdog hardware is asynchronous. Setting this bit forces this method not to return if the reboot is successfully initiated."
    let gpio_pin_enabled: u32 = 0x20; // "Enable the activity indicator on the specified GPIO"
    let led_gpio_num = 22;
    embassy_rp::rom_data::reboot(
        reboot_type_bootsel | no_return_on_success,
        MS_BEFORE_BOOT,
        gpio_pin_enabled,
        led_gpio_num,
    );
}

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    // Before anything else uses the stack deeply: paint it for high-water
    // tracking and make overflowing it fault instead of corrupting RAM.
    memory::init_core0_stack();
    let previous_fault = memory::take_previous_fault();
    unsafe {
        // Get the raw address of the mutable static without creating a shared reference
        let base = core::ptr::addr_of_mut!(HEAP_MEM) as usize;
        // Align up to 8 bytes (RP2040/cortex-m alignment)
        let aligned = (base + 7) & !7;
        // Compute how many bytes we lost to alignment adjustment
        let adjust = aligned - base;
        // Total size of the static buffer (compile-time)
        let total = HEAP_SIZE;
        // Remaining usable bytes after alignment
        let usable = total - adjust;
        HEAP.init(aligned, usable);
    }
    let mut config = embassy_rp::config::Config::default();
    // Keep SPI's clock independent of the system divider used for idle scaling.
    config.clocks.peri_clk_src = Some(embassy_rp::clocks::PeriClkSrc::PllSys);
    config.clocks.usb_clk = None;
    // The unused ADC also defaults to PLL_USB; disable it before removing that PLL.
    config.clocks.adc_clk = None;
    if let Some(xosc) = config.clocks.xosc.as_mut() {
        xosc.usb_pll = None;
    }
    let p = embassy_rp::init(config);

    // Embassy leaves USBCTRL untouched at startup. Clear any boot-ROM USB state
    // and explicitly stop its clocks/PLL; BOOTSEL reinitializes USB after reboot.
    embassy_rp::pac::RESETS
        .reset()
        .modify(|w| w.set_usbctrl(true));
    embassy_rp::pac::CLOCKS
        .clk_usb_ctrl()
        .modify(|w| w.set_enable(false));
    embassy_rp::pac::CLOCKS
        .clk_adc_ctrl()
        .modify(|w| w.set_enable(false));
    embassy_rp::pac::PLL_USB.pwr().modify(|w| {
        w.set_pd(true);
        w.set_dsmpd(true);
        w.set_postdivpd(true);
        w.set_vcopd(true);
    });
    embassy_rp::pac::RESETS
        .reset()
        .modify(|w| w.set_pll_usb(true));
    info!("Hello World!");
    let test_str = alloc::string::String::from("test");
    info!(
        "alloc works: (len {}) - \"{}\"",
        test_str.len(),
        test_str.as_str()
    );

    // I2S audio init -----
    let Pio {
        common: mut pio_common,
        sm0,
        ..
    } = Pio::new(p.PIO0, Irqs);
    let audio_bit_clock_pin = p.PIN_29; // AKA BCLK or SCK
    let audio_lr_clock_pin = p.PIN_30; // AKA LRCLK or WS
    let audio_data_pin = p.PIN_28; // AKA DIN or SD
    let audio_pio_program = PioI2sOutProgram::new(&mut pio_common);
    // todo: in latest embassy-rp version 0.10.0, Irqs gets passed
    // (see https://github.com/embassy-rs/embassy/pull/5338). Also
    // makes it so you have to call i2c.start(). Try
    // updating embassy-rp to that version, and seeing
    // how that goes.
    // If upgrade successful and having audio trouble, look at this discussion:
    // https://github.com/embassy-rs/embassy/pull/5388
    let i2s = PioI2sOut::new(
        &mut pio_common,
        sm0,
        p.DMA_CH0,
        audio_data_pin,
        audio_bit_clock_pin,
        audio_lr_clock_pin,
        AUDIO_SAMPLE_RATE,
        AUDIO_BIT_DEPTH,
        &audio_pio_program,
    );
    info!(
        "I2S configured: {} Hz, {}-bit stereo, {} frames/buffer ({} us/buffer)",
        AUDIO_SAMPLE_RATE, AUDIO_BIT_DEPTH, AUDIO_BUFFER_SIZE, AUDIO_BUFFER_DURATION_US,
    );
    // --------------------

    // for pico 2
    // let mut btn0 = Input::new(p.PIN_26, embassy_rp::gpio::Pull::Up);
    // let mut btn1 = Input::new(p.PIN_12, embassy_rp::gpio::Pull::Up);
    // let mut btn2 = Input::new(p.PIN_11, embassy_rp::gpio::Pull::Up);
    // let mut btn3 = Input::new(p.PIN_2, embassy_rp::gpio::Pull::Up);
    // let mut btn4 = Input::new(p.PIN_1, embassy_rp::gpio::Pull::Up);
    // let mut btnl = Input::new(p.PIN_27, embassy_rp::gpio::Pull::Up);
    // let mut btnr = Input::new(p.PIN_0, embassy_rp::gpio::Pull::Up);
    // let mut led = Output::new(p.PIN_25, Level::Low);
    // let rst = p.PIN_4;
    // let display_cs = p.PIN_5;
    // let dcx = p.PIN_8;
    // let mosi = p.PIN_7;
    // let clk = p.PIN_6;
    // let lcd_spi_bus = p.SPI0;

    // for incredicalculator board
    // row/col
    // row0 gpio13
    // row1 gpio14
    // row2 gpio15
    // row3 gpio16
    // row4 gpio17
    // col0 gpio21
    // col1 gpio20
    // col2 gpio19
    // col3 gpio18
    // row  column  button num  button func
    // row0 col0    no button present
    // row0 col1    no button present
    // row0 col2    switch 1    Backspace
    // row0 col3    switch 2    Divide
    // row1 col0    switch 3    Num7
    // row1 col1    switch 4    Num8
    // row1 col2    switch 5    Num9
    // row1 col3    switch 6    Multiply
    // row2 col0    switch 7    Num4
    // row2 col1    switch 8    Num5
    // row2 col2    switch 9    Num6
    // row2 col3    switch 10   Minus
    // row3 col0    switch 11   Num1
    // row3 col1    switch 12   Num2
    // row3 col2    switch 13   Num3
    // row3 col3    switch 14   Plus
    // row4 col0    switch 15   Num0
    // row4 col1    switch 16   Shift
    // row4 col2    switch 17   Super
    // row4 col3    switch 18   Equals
    let matrix_rows = [
        Output::new(p.PIN_13, Level::High),
        Output::new(p.PIN_14, Level::High),
        Output::new(p.PIN_15, Level::High),
        Output::new(p.PIN_16, Level::High),
        Output::new(p.PIN_17, Level::High),
    ];

    let matrix_cols = [
        Input::new(p.PIN_21, Pull::Up),
        Input::new(p.PIN_20, Pull::Up),
        Input::new(p.PIN_19, Pull::Up),
        Input::new(p.PIN_18, Pull::Up),
    ];

    let mut key_matrix = KeyMatrix::new(matrix_rows, matrix_cols);
    // Sample once before display initialization; later key presses are normal input.
    let enter_bootsel = key_matrix.scan()[IcKey::Super as usize];

    // On a normal boot the LED stays lit while the display initializes.
    let mut led = Output::new(
        p.PIN_22,
        if enter_bootsel {
            Level::Low
        } else {
            Level::High
        },
    );
    let rst = p.PIN_47;
    let display_cs = p.PIN_45;
    let dcx = p.PIN_42;
    let mosi = p.PIN_43;
    let clk = p.PIN_46;
    let module_bl = p.PIN_31;
    let bare_display_bl = p.PIN_41;
    let lcd_spi_bus = p.SPI1;
    let audio_shutdown_n = Output::new(p.PIN_27, Level::Low);
    // The charger's status pin: VBUS (a USB cable) pulls it low.
    let vbus_present_n = Input::new(p.PIN_1, Pull::Up);

    // ST7789 datasheet: "If not used, please fix this pin at VDDI or DGND."
    let _tft_unused_d0 = Output::new(p.PIN_33, Level::Low);
    let _tft_unused_d1 = Output::new(p.PIN_34, Level::Low);
    let _tft_unused_d2 = Output::new(p.PIN_35, Level::Low);
    let _tft_unused_d3 = Output::new(p.PIN_36, Level::Low);
    let _tft_unused_d4 = Output::new(p.PIN_37, Level::Low);
    let _tft_unused_d5 = Output::new(p.PIN_38, Level::Low);
    let _tft_unused_d6 = Output::new(p.PIN_39, Level::Low);
    let _tft_unused_d7 = Output::new(p.PIN_40, Level::Low);

    // PWM backlight. Keep it off until the panel's power-on RAM contents have
    // been overwritten; `IcRpPlatform::new` turns it on afterwards.
    let mut pwm_config = PwmConfig::default();
    pwm_config.top = 0xFFFF;
    pwm_config.compare_b = 0;
    let backlight = Pwm::new_output_b(p.PWM_SLICE7, module_bl, pwm_config);
    let mut pwm_config2 = PwmConfig::default();
    pwm_config2.top = 0xFFFF;
    pwm_config2.compare_b = 0;
    let backlight2 = Pwm::new_output_b(p.PWM_SLICE8, bare_display_bl, pwm_config2);

    // create SPI
    let mut display_config = spi::Config::default();
    display_config.frequency = DISPLAY_FREQ;
    display_config.phase = spi::Phase::CaptureOnSecondTransition;
    display_config.polarity = spi::Polarity::IdleHigh;

    let spi = Spi::new_txonly(lcd_spi_bus, clk, mosi, p.DMA_CH1, display_config.clone());
    let spi_bus: &'static AsyncMutex<NoopRawMutex, Spi<'static, SPI1, spi::Async>> =
        DISPLAY_SPI_BUS.init(AsyncMutex::new(spi));

    let display_spi = SpiDeviceWithConfig::new(
        spi_bus,
        Output::new(display_cs, Level::High),
        display_config,
    );

    // dcx: 0 = command, 1 = data
    let dcx = Output::new(dcx, Level::Low);
    let rst = Output::new(rst, Level::Low);

    // display interface abstraction from the DMA-backed SPI device and DC pin
    let di = SpiInterface::new(display_spi, dcx);

    // Define the display from the display interface and initialize it
    let mut display: LcdDisplay = Builder::new(ST7789, di)
        .display_size(240, 320)
        .reset_pin(rst)
        .orientation(Orientation::new().rotate(Rotation::Deg270))
        .invert_colors(ColorInversion::Inverted)
        .init(&mut Delay)
        .await
        .unwrap();

    // The panel's RAM holds random data after power-on, and `init` has
    // already turned the display on. Overwrite it with the zeroed (black)
    // canvas while the backlight is still off so the junk is never visible.
    let initial_canvas = FrameBuffer {
        pixels: CANVAS_DATA0.take(),
    };
    display
        .show_raw_data(
            0,
            0,
            RENDER_W as u16,
            RENDER_H as u16,
            &initial_canvas.pixels[..],
        )
        .await
        .unwrap();
    led.set_low();

    // set up i2c
    // Default I2C config enables internal pull-up resistors.
    let i2c_cfg = embassy_rp::i2c::Config::default();
    let board_i2c = embassy_rp::i2c::I2c::new_blocking(p.I2C0, p.PIN_25, p.PIN_24, i2c_cfg);

    let buf0 = AudioBuffer {
        samples: AUDIO_DMA0.init([0; AUDIO_BUFFER_SIZE]),
    };

    let buf1 = AudioBuffer {
        samples: AUDIO_DMA1.init([0; AUDIO_BUFFER_SIZE]),
    };

    // Initially both buffers are empty.
    EMPTY_BUFFERS.send(buf0).await;
    EMPTY_BUFFERS.send(buf1).await;
    APP_PCM_EMPTY
        .send(AppPcmBuffer {
            samples: APP_PCM0.take(),
        })
        .await;
    APP_PCM_EMPTY
        .send(AppPcmBuffer {
            samples: APP_PCM1.take(),
        })
        .await;

    // The UI starts with one canvas; the other is immediately available for a
    // future frame once the display task has finished with it.
    // This board uses a MAX17048 battery fuel gauge.
    let fuel_gauge: &'static SharedFuelGauge =
        FUEL_GAUGE.init(NoopMutex::new(RefCell::new(FuelGauge::new(board_i2c))));
    let mut ic_rp_platform = IcRpPlatform::new(backlight, backlight2, initial_canvas, fuel_gauge);
    if enter_bootsel {
        show_message(
            &mut ic_rp_platform,
            &mut display,
            rgb8_hex(0x5B6EE1),
            Point::new(45, 120),
            "Entering BOOTSEL mode...",
        )
        .await;
        Timer::after_secs(1).await;
        reboot_into_bootloader();
        loop {
            Timer::after_secs(1).await;
        }
    }
    if let Some(fault) = previous_fault {
        error!("previous boot ended in a fault: {}", fault);
        let text = match fault {
            memory::PreviousFault::StackOverflow { core } => {
                alloc::format!("The last boot crashed:\nSTACK OVERFLOW on core {core}")
            }
            memory::PreviousFault::Panic { core } => {
                alloc::format!("The last boot crashed:\nPANIC on core {core}")
            }
            memory::PreviousFault::HardFault { core } => {
                alloc::format!("The last boot crashed:\nHARD FAULT on core {core}")
            }
        };
        show_message(
            &mut ic_rp_platform,
            &mut display,
            rgb8_hex(0xAC3232),
            Point::new(10, 100),
            &text,
        )
        .await;
        Timer::after_secs(5).await;
    }
    script_drive::init_flash(Flash::new_blocking(p.FLASH));
    let mut settings_storage = SettingsStorage::new();
    ic_rp_platform.loaded_settings = settings_storage.load().await;
    script_drive::mount_or_format();
    let spare_canvas = FrameBuffer {
        pixels: CANVAS_DATA1.take(),
    };
    FREE_FRAME_BUFFERS.send(spare_canvas).await;

    // The fuel gauge's open-drain ALRT output is on GPIO23.
    let fuel_gauge_alert_n = Input::new(p.PIN_23, Pull::Up);
    unwrap!(spawner.spawn(battery_task(fuel_gauge, fuel_gauge_alert_n)));
    interrupt::SWI_IRQ_0.set_priority(Priority::P2);
    let audio_spawner = AUDIO_EXECUTOR.start(interrupt::SWI_IRQ_0);
    unwrap!(audio_spawner.spawn(audio_task(i2s, audio_shutdown_n)));
    unwrap!(spawner.spawn(display_task(display)));
    unwrap!(spawner.spawn(usb_drive::usb_drive_task(p.USB, vbus_present_n)));
    #[cfg(feature = "audio-bench")]
    unwrap!(spawner.spawn(audio_bench::audio_bench_task()));

    let core1_stack = unsafe {
        // consider changing to new syntax: `&mut *&raw mut CORE1_STACK`
        &mut *core::ptr::addr_of_mut!(CORE1_STACK)
    };
    memory::paint_core1_stack(&mut core1_stack.mem);
    let core1_stack_bottom = core1_stack.mem.as_ptr() as usize;
    let synth_engine = SYNTH_ENGINE.init(AudioEngine::new());
    spawn_core1(p.CORE1, core1_stack, move || {
        memory::init_core1_stack(core1_stack_bottom);
        enable_core1_alarm();
        let exec1 = EXECUTOR1.init(Executor::new());
        exec1.run(|spawner| {
            unwrap!(spawner.spawn(inputs_core1_task(key_matrix)));
            unwrap!(spawner.spawn(synth_core1_task(synth_engine)));
        });
    });

    let mut icalc: IcShell = IcShell::new();
    icalc.audio_mut().make_remote();

    // render the first frame
    icalc.update(&mut ic_rp_platform);
    READY_FRAME_BUFFERS.send(ic_rp_platform.take_canvas()).await;

    let mut next_audio_report = None;
    // Memory peaks are checked at most once per second, only after a shell
    // update (so this never wakes an idle device), and logged when they grow.
    let mut last_memory_stats = None;
    report_memory(&mut last_memory_stats);
    let mut next_memory_check = Instant::now();
    let mut screen_dirty = false;
    // An input held back for the next update; see the drain below.
    let mut deferred_input: Option<InputBufferEvent> = None;
    // Keys whose press woke the screen; their releases are dropped too.
    let mut wake_keys = 0u32;
    let mut audio_is_running = false;
    info!("audio idle: no active voices; waiting for input");
    loop {
        icalc
            .audio_mut()
            .set_remote_synth_active(SYNTH_ACTIVE.load(Ordering::Relaxed));
        let clock_guard = power::keep_awake();
        let backlight_deadline = ic_rp_platform.update_backlight();
        power::set_idle_allowed(
            ic_rp_platform.display_sleep_requested == Some(true)
                && !icalc.has_active_audio()
                && !icalc.requires_realtime_updates(),
        );
        drop(clock_guard);
        // Backlight deadlines also wake an otherwise idle UI, without polling.
        let wait_mode = (
            icalc.app_produces_audio(),
            icalc.requires_realtime_updates(),
        );
        let wait_for_work = async {
            match wait_mode {
                (true, true) => match select3(
                    INPUT_BUFFER.receive(),
                    APP_PCM_EMPTY.receive(),
                    Timer::after_millis(16),
                )
                .await
                {
                    Either3::First(event) => (Some(event), None, false),
                    Either3::Second(buffer) => (None, Some(buffer), false),
                    Either3::Third(()) => (None, None, true),
                },
                (true, false) => {
                    match select(INPUT_BUFFER.receive(), APP_PCM_EMPTY.receive()).await {
                        Either::First(event) => (Some(event), None, false),
                        Either::Second(buffer) => (None, Some(buffer), false),
                    }
                }
                (false, true) => {
                    match select(INPUT_BUFFER.receive(), Timer::after_millis(16)).await {
                        Either::First(event) => (Some(event), None, false),
                        Either::Second(()) => (None, None, true),
                    }
                }
                // A finished release tail only changes the idle decision
                // at the top of the loop; it needs no redraw.
                (false, false) => {
                    match select(INPUT_BUFFER.receive(), SYNTH_WENT_IDLE.wait()).await {
                        Either::First(event) => (Some(event), None, false),
                        Either::Second(()) => (None, None, false),
                    }
                }
            }
        };
        let wait_for_backlight = async {
            match backlight_deadline {
                Some(deadline) => Timer::at(deadline).await,
                None => core::future::pending::<()>().await,
            }
        };
        // Something already wants a redraw (see the USB drive handling below).
        let (first_input, mut audio_buffer, realtime_tick) = if let Some(event) =
            deferred_input.take()
        {
            (Some(event), None, false)
        } else if screen_dirty {
            (None, None, false)
        } else {
            match select4(
                wait_for_work,
                wait_for_backlight,
                usb_drive::wait_for_change(),
                BATTERY_CHANGED.wait(),
            )
            .await
            {
                Either4::First(work) => work,
                Either4::Second(()) => (None, None, false),
                Either4::Third(()) => {
                    // The computer saved to the drive, or the cable went in
                    // or out: reload scripts and redraw (charging indicator).
                    ic_rp_platform.scripts_version = ic_rp_platform.scripts_version.wrapping_add(1);
                    screen_dirty = true;
                    (None, None, false)
                }
                Either4::Fourth(()) => {
                    // The battery level changed: redraw its icon.
                    screen_dirty = true;
                    (None, None, false)
                }
            }
        };
        let _clock_guard = power::keep_awake();
        ic_rp_platform.update_backlight();
        // The wait may have ended because core 1 went quiet.
        icalc
            .audio_mut()
            .set_remote_synth_active(SYNTH_ACTIVE.load(Ordering::Relaxed));

        // The shell sees key levels once per update, so a key that goes
        // down and up (or up and down) before the next update would lose
        // its press. Each update applies at most one change per key; a
        // second change waits for the next update, which runs right away.
        // Quick repeated taps of one key (+/- in the volume readout) would
        // otherwise drop presses whenever a frame takes longer to draw than
        // the gap between taps.
        let mut inputs_changed = false;
        let mut changed_keys = 0u32;
        let mut next_input = first_input;
        loop {
            let Some(event) = next_input
                .take()
                .or_else(|| INPUT_BUFFER.try_receive().ok())
            else {
                break;
            };
            let key_bit = 1u32 << (event.key as u32);
            if changed_keys & key_bit != 0 {
                deferred_input = Some(event);
                break;
            }
            changed_keys |= key_bit;
            match event.movement {
                KeyMovement::Up => {
                    if wake_keys & key_bit != 0 {
                        // The release of a key that only woke the screen.
                        wake_keys &= !key_bit;
                    } else {
                        debug!("input key={} up", event.key as usize);
                        icalc.key_up(event.key);
                    }
                }
                KeyMovement::Down => {
                    // A press that wakes a sleeping screen only wakes it; the
                    // shell never sees it (or its release), so it can't type
                    // into an app the user couldn't see.
                    let waking = ic_rp_platform.display_sleep_requested == Some(true);
                    ic_rp_platform.record_key_activity();
                    if waking {
                        debug!("input key={} down woke the screen", event.key as usize);
                        wake_keys |= key_bit;
                    } else {
                        debug!("input key={} down", event.key as usize);
                        icalc.key_down(event.key);
                    }
                }
            }
            inputs_changed = true;
        }
        if inputs_changed || realtime_tick {
            screen_dirty = true;
        }

        // `IcShell::update` creates and releases notes as part of handling
        // input, so perform it before deciding whether audio needs to run.
        // If both canvases are busy, await one rather than polling for it.
        if screen_dirty && !ic_rp_platform.has_canvas() {
            let canvas = FREE_FRAME_BUFFERS.receive().await;
            ic_rp_platform.set_canvas(canvas);
        }
        if screen_dirty {
            let update_start = Instant::now();
            icalc.update(&mut ic_rp_platform);
            let update_us = elapsed_us(update_start);
            add_count(&SHELL_UPDATES, 1);
            record_max(&SHELL_UPDATE_MAX_US, update_us);
            add_count(&SHELL_UPDATES_TOTAL, 1);
            add_count(&SHELL_UPDATE_US_TOTAL, update_us);
            if Instant::now() >= next_memory_check {
                report_memory(&mut last_memory_stats);
                next_memory_check = Instant::now() + embassy_time::Duration::from_secs(1);
            }
            if update_us > AUDIO_SLOW_WORK_WARN_US {
                warn!("shell update took {}us", update_us);
            }

            READY_FRAME_BUFFERS.send(ic_rp_platform.take_canvas()).await;
            screen_dirty = false;
        }

        if let Some(data) = ic_rp_platform.pending_settings_save.take() {
            settings_storage.save(&data).await;
        }

        // If `audio_task` ever misses a wake (see `CORE1_ALARM`), it stays
        // queued in its executor until something pends the executor on this
        // core. Pending it every pass revives it; with nothing queued, the
        // executor just returns.
        interrupt::SWI_IRQ_0.pend();

        let mut sent_commands = false;
        let mut dropped_commands = false;
        for command in icalc.audio_mut().drain_commands() {
            if dropped_commands {
                continue;
            }
            match SYNTH_COMMANDS.try_send(command) {
                Ok(()) => sent_commands = true,
                Err(embassy_sync::channel::TrySendError::Full(command)) => {
                    // Core 1 takes commands at least once per buffer, so a
                    // queue that stays full means it's stuck. Wait a little,
                    // then drop commands rather than freezing the UI.
                    match select(
                        SYNTH_COMMANDS.send(command),
                        Timer::after_millis(SYNTH_SEND_TIMEOUT_MS),
                    )
                    .await
                    {
                        Either::First(()) => sent_commands = true,
                        Either::Second(()) => dropped_commands = true,
                    }
                }
            }
        }
        if dropped_commands {
            warn!("synth command queue stayed full; dropped commands and releasing all notes");
            // The synth missed some changes. Releasing everything resyncs
            // both sides: apps send their held notes again on the next update.
            icalc.audio_mut().release_all();
        }
        let app_audio = icalc.app_produces_audio();
        // Only core 0 writes this flag, so a plain load/store is enough.
        let app_audio_started = app_audio && !APP_AUDIO_ON.load(Ordering::Relaxed);
        APP_AUDIO_ON.store(app_audio, Ordering::Relaxed);
        if app_audio_started {
            SYNTH_WAKE.signal(());
            sent_commands = true;
        }
        if sent_commands {
            AUDIO_KICK.signal(());
        }

        if icalc.has_active_audio() && !audio_is_running {
            info!("audio active: core 1 is rendering");
            audio_is_running = true;
        }

        if audio_buffer.is_none() && app_audio {
            audio_buffer = APP_PCM_EMPTY.try_receive().ok();
        }
        if let Some(buf) = audio_buffer {
            if app_audio {
                buf.samples.fill(0);
                icalc.mix_app_audio(&mut buf.samples[..]);
                APP_PCM_FILLED.send(buf).await;
            } else {
                APP_PCM_EMPTY.send(buf).await;
            }
        }

        if icalc.has_active_audio() {
            let next_report = next_audio_report
                .get_or_insert_with(|| Instant::now() + embassy_time::Duration::from_secs(1));
            if Instant::now() >= *next_report {
                report_audio_diagnostics();
                *next_report = Instant::now() + embassy_time::Duration::from_secs(1);
            }
        } else {
            next_audio_report = None;
            if audio_is_running {
                info!("audio idle: release tail finished; synth and I2S DMA stopped");
                audio_is_running = false;
            }
        }
    }
}

#[embassy_executor::task]
async fn display_task(mut display: LcdDisplay) {
    loop {
        let canvas = match select(DISPLAY_SLEEP_REQUEST.wait(), READY_FRAME_BUFFERS.receive()).await
        {
            Either::First(sleep) => {
                let _clock_guard = power::keep_awake();
                if sleep == display.is_sleeping() {
                    continue;
                }
                let mut latest_canvas = None;
                {
                    let transition = async {
                        if sleep {
                            display.sleep(&mut Delay).await.unwrap();
                        } else {
                            display.wake(&mut Delay).await.unwrap();
                        }
                    };
                    let mut transition = core::pin::pin!(transition);
                    loop {
                        // Keep returning buffers during the 120 ms settling
                        // delay so UI rendering cannot stall audio production.
                        match select(transition.as_mut(), READY_FRAME_BUFFERS.receive()).await {
                            Either::First(()) => break,
                            Either::Second(canvas) => {
                                if sleep {
                                    FREE_FRAME_BUFFERS.send(canvas).await;
                                } else if let Some(previous) = latest_canvas.replace(canvas) {
                                    FREE_FRAME_BUFFERS.send(previous).await;
                                }
                            }
                        }
                    }
                }
                match latest_canvas {
                    Some(canvas) => canvas,
                    None => continue,
                }
            }
            Either::Second(canvas) => canvas,
        };
        if display.is_sleeping() {
            // Keep rendering/audio responsive without sending pixels to a
            // sleeping panel or retaining the UI's frame buffers.
            FREE_FRAME_BUFFERS.send(canvas).await;
            continue;
        }
        let _clock_guard = power::keep_awake();
        let display_start = Instant::now();
        display
            .show_raw_data(0, 0, RENDER_W as u16, RENDER_H as u16, &canvas.pixels[..])
            .await
            .unwrap();
        let display_us = elapsed_us(display_start);
        add_count(&DISPLAY_TRANSFERS, 1);
        record_max(&DISPLAY_TRANSFER_MAX_US, display_us);

        // The UI may draw into this canvas only after DMA has completed.
        FREE_FRAME_BUFFERS.send(canvas).await;
    }
}

/// Publishes the state of charge, then releases the ALRT pin. Returns the
/// alert flags that were set.
fn update_battery_soc(fuel_gauge: &mut FuelGauge) -> Result<u16, embassy_rp::i2c::Error> {
    let soc = fuel_gauge.soc()? as i32;
    if BATTERY_SOC.swap(soc, Ordering::Relaxed) != soc {
        BATTERY_CHANGED.signal(());
    }
    fuel_gauge.clear_alert()
}

/// Reads the battery level at boot and then whenever the fuel gauge pulls
/// ALRT low (each 1% change, or a low-battery alert), instead of polling.
#[embassy_executor::task]
async fn battery_task(fuel_gauge: &'static SharedFuelGauge, mut alert_n: Input<'static>) {
    let mut enabled = false;
    loop {
        let alerted = alert_n.is_low();
        let result = fuel_gauge.lock(|fuel_gauge| {
            let fuel_gauge = &mut *fuel_gauge.borrow_mut();
            let _clock_guard = power::keep_awake();
            if !enabled {
                enabled = fuel_gauge.enable_alert().is_ok();
            }
            update_battery_soc(fuel_gauge)
        });
        if alerted && let Ok(flags) = result {
            add_count(&FUEL_GAUGE_ALERTS, 1);
            FUEL_GAUGE_LAST_ALERT_MS.store(Instant::now().as_millis() as u32, Ordering::Relaxed);
            FUEL_GAUGE_LAST_ALERT_FLAGS.store(flags as u32, Ordering::Relaxed);
        }
        if result.is_err() || !enabled {
            warn!("fuel gauge: I2C error, retrying");
            Timer::after_secs(1).await;
            continue;
        }
        // Let the pull-up raise the released line. If something holds it low
        // anyway, back off rather than hammering the bus.
        Timer::after_millis(10).await;
        if alert_n.is_low() {
            warn!("fuel gauge: ALRT still low after clearing");
            Timer::after_secs(1).await;
            continue;
        }
        // Waiting for the level (not an edge) means an alert that arrived
        // while we were servicing the last one is never missed.
        alert_n.wait_for_low().await;
    }
}

/// Waits for core 1's next filled buffer. Core 1 can't wake this task (see
/// [`AUDIO_KICK`]), so it polls while a buffer is expected soon: while the
/// synth or app audio is active, and for a while after core 0 sends the
/// synth something (core 1 may not have seen it yet). Otherwise it sleeps
/// until the next kick.
///
/// `poll_until` is when polling after the last kick ends. It lives with the
/// caller so a kick isn't forgotten when this future is dropped (as the
/// caller's shutdown timeout does) and started again.
async fn next_filled_buffer(poll_until: &mut Option<Instant>) -> AudioBuffer {
    const POLL_US: u64 = 100;
    const KICK_POLL_MS: u64 = 100;
    loop {
        if let Ok(buf) = FILLED_BUFFERS.try_receive() {
            return buf;
        }
        if AUDIO_KICK.try_take().is_some() {
            *poll_until = Some(Instant::now() + embassy_time::Duration::from_millis(KICK_POLL_MS));
        }
        let expecting = SYNTH_ACTIVE.load(Ordering::Relaxed)
            || APP_AUDIO_ON.load(Ordering::Relaxed)
            || poll_until.is_some_and(|until| Instant::now() < until);
        if expecting {
            Timer::after_micros(POLL_US).await;
        } else {
            AUDIO_KICK.wait().await;
            *poll_until = Some(Instant::now() + embassy_time::Duration::from_millis(KICK_POLL_MS));
        }
    }
}

#[embassy_executor::task]
async fn audio_task(mut i2s: PioI2sOut<'static, PIO0, 0>, mut audio_shutdown_n: Output<'static>) {
    let mut has_started = false;
    let mut clock_guard = None;
    let mut poll_until = None;
    loop {
        // `write` only returns after the DMA transfer has drained. If no next
        // buffer is queued at this point, the PIO runs out of FIFO data and an
        // audible gap is expected. Do not log here: RTT logging in this task
        // would itself perturb the timing.
        let buf = match FILLED_BUFFERS.try_receive() {
            Ok(buf) => buf,
            Err(_) => {
                let wait_start = Instant::now();
                // Allow the final PIO FIFO samples to play and tolerate brief
                // producer delays before putting the amplifier into shutdown.
                let buf = match select(next_filled_buffer(&mut poll_until), Timer::after_millis(1))
                    .await
                {
                    Either::First(buf) => buf,
                    Either::Second(()) => {
                        audio_shutdown_n.set_low();
                        // DMA completion precedes the last FIFO samples, so
                        // release the clock only after the drain grace period.
                        drop(clock_guard.take());
                        next_filled_buffer(&mut poll_until).await
                    }
                };
                // Waiting for the very first buffer is expected during boot;
                // after that it means the PIO had no next DMA transfer ready.
                if has_started {
                    let waited_us = elapsed_us(wait_start);
                    add_count(&AUDIO_STARVATIONS, 1);
                    record_max(&AUDIO_STARVATION_MAX_US, waited_us);
                    add_count(&AUDIO_STARVATIONS_TOTAL, 1);
                    add_count(&AUDIO_STARVATION_US_TOTAL, waited_us);
                }
                buf
            }
        };

        clock_guard.get_or_insert_with(power::keep_awake);
        audio_shutdown_n.set_high();
        let dma_start = Instant::now();
        i2s.write(buf.samples).await;
        let dma_us = elapsed_us(dma_start);
        add_count(&AUDIO_DMA_TRANSFERS, 1);
        record_max(&AUDIO_DMA_MAX_US, dma_us);
        if dma_us > AUDIO_BUFFER_DURATION_US + AUDIO_FIFO_COVERAGE_US {
            add_count(&AUDIO_LATE_DMA_COMPLETIONS, 1);
        }
        has_started = true;
        // ok now you have like 100 uS to start a new DMA transfer before
        // there's a pop (since the PIO only holds like 8 samples in its FIFO).
        // This is why the task runs on the interrupt-priority AUDIO_EXECUTOR.
        // The send wakes core 1's synth through its thread executor, whose
        // waker works across cores.
        EMPTY_BUFFERS.send(buf).await;
    }
}

/// Renders the synth (and any app audio from core 0) into I2S buffers on
/// core 1, which otherwise only scans the keys, so frame rendering on core 0
/// can't starve the audio.
/// Samples rendered between yields to the key scanner, about 2.5 ms of work.
const SYNTH_CHUNK: usize = 256;

#[embassy_executor::task]
async fn synth_core1_task(engine: &'static mut AudioEngine) {
    let mut clock_guard = None;
    let mut was_active = false;
    loop {
        while let Ok(command) = SYNTH_COMMANDS.try_receive() {
            engine.apply(command);
        }
        let synth_active = engine.is_active();
        SYNTH_ACTIVE.store(synth_active, Ordering::Relaxed);
        let app_audio = APP_AUDIO_ON.load(Ordering::Relaxed);
        if !synth_active && !app_audio {
            if was_active {
                was_active = false;
                SYNTH_WENT_IDLE.signal(());
            }
            drop(clock_guard.take());
            match select(SYNTH_COMMANDS.receive(), SYNTH_WAKE.wait()).await {
                Either::First(command) => engine.apply(command),
                Either::Second(()) => {}
            }
            continue;
        }
        was_active = true;
        clock_guard.get_or_insert_with(power::keep_awake);

        let buf = EMPTY_BUFFERS.receive().await;
        // Notes that arrived while waiting start one buffer sooner.
        while let Ok(command) = SYNTH_COMMANDS.try_receive() {
            engine.apply(command);
        }
        let render_start = Instant::now();
        let app_pcm = if app_audio {
            let app_pcm = APP_PCM_FILLED.try_receive().ok();
            if app_pcm.is_none() {
                add_count(&APP_PCM_MISSES, 1);
            }
            app_pcm
        } else {
            None
        };
        // A whole buffer takes ~20 ms to render. The key scanner shares this
        // executor, so yield between chunks: otherwise a quick tap can come
        // and go between two scans while audio is playing.
        for (chunk_idx, chunk) in buf.samples.chunks_mut(SYNTH_CHUNK).enumerate() {
            let app_chunk = app_pcm
                .as_ref()
                .map(|app_pcm| &app_pcm.samples[chunk_idx * SYNTH_CHUNK..][..chunk.len()]);
            for (i, dst) in chunk.iter_mut().enumerate() {
                let app_sample = app_chunk.map_or(0, |app_chunk| app_chunk[i] as i32);
                let mixed = (engine.next_sample() as i32 + app_sample)
                    .clamp(i16::MIN as i32, i16::MAX as i32);
                let sample_u16 = mixed as i16 as u16 as u32;
                *dst = (sample_u16 << 16) | sample_u16;
            }
            embassy_futures::yield_now().await;
        }
        let render_us = elapsed_us(render_start);
        add_count(&AUDIO_BUFFERS_RENDERED, 1);
        record_max(&AUDIO_RENDER_MAX_US, render_us);
        // Both buffers fit in each channel, so neither send waits.
        FILLED_BUFFERS.send(buf).await;
        if let Some(app_pcm) = app_pcm {
            APP_PCM_EMPTY.send(app_pcm).await;
        }
    }
}

// Core 1 must never use `embassy_time` timers. Scheduling one runs the
// wakers of timers that have already expired, on the scheduling core. If one
// of those belongs to `audio_task`, its `InterruptExecutor` pends `SWI_IRQ_0`
// on core 1's NVIC, where nothing handles it. The task stays marked as
// queued, so no later wake pends it either, and audio stops for good: core 1
// then waits forever for an empty buffer, stops taking synth commands, and
// core 0 blocks once their queue fills. Core 1 sleeps on TIMER0's alarm 1
// instead (the time driver only uses alarm 0), whose interrupt is enabled
// only on core 1 (see `enable_core1_alarm`).
const CORE1_ALARM: usize = 1;
static CORE1_ALARM_WAKER: AtomicWaker = AtomicWaker::new();
static CORE1_ALARM_FIRED: AtomicBool = AtomicBool::new(false);

/// Enables [`CORE1_ALARM`]'s interrupt. Call on core 1, so its NVIC is the
/// one that takes it.
fn enable_core1_alarm() {
    embassy_rp::pac::TIMER0
        .inte()
        .modify(|w| w.set_alarm(CORE1_ALARM, true));
    unsafe { interrupt::TIMER0_IRQ_1.enable() };
}

#[interrupt]
fn TIMER0_IRQ_1() {
    embassy_rp::pac::TIMER0
        .intr()
        .write(|w| w.set_alarm(CORE1_ALARM, true));
    CORE1_ALARM_FIRED.store(true, Ordering::Release);
    CORE1_ALARM_WAKER.wake();
}

/// Sleeps for `ms` on core 1 without the embassy timer queue. Only one task
/// may use it at a time.
async fn core1_sleep_ms(ms: u32) {
    let timer = embassy_rp::pac::TIMER0;
    let target = timer.timerawl().read().wrapping_add(ms * 1_000);
    CORE1_ALARM_FIRED.store(false, Ordering::Release);
    // Writing the alarm arms it.
    timer.alarm(CORE1_ALARM).write_value(target);
    core::future::poll_fn(|cx| {
        CORE1_ALARM_WAKER.register(cx.waker());
        if CORE1_ALARM_FIRED.load(Ordering::Acquire) {
            return core::task::Poll::Ready(());
        }
        // The alarm only fires when the counter equals the target, so one
        // armed too late would wait for the counter to wrap (over an hour).
        let now = timer.timerawl().read();
        if now.wrapping_sub(target) as i32 >= 0 {
            timer.armed().write(|w| w.set_armed(1 << CORE1_ALARM));
            return core::task::Poll::Ready(());
        }
        core::task::Poll::Pending
    })
    .await
}

#[embassy_executor::task]
async fn inputs_core1_task(mut key_matrix: KeyMatrix<'static>) {
    info!("Hello from the \"inputs core\"");
    let input_buf_sender = INPUT_BUFFER.dyn_sender();
    loop {
        // Release events cannot wake the matrix while every row is low, so
        // keep scanning only until all pressed keys have been released.
        // Otherwise the core-1 executor sleeps in the GPIO interrupt wait.
        if key_matrix.has_pressed_keys() {
            core1_sleep_ms(16).await;
        } else {
            key_matrix.wait_for_key_press().await;
        }

        let _clock_guard = power::keep_awake();
        key_matrix.scan_and_send(input_buf_sender);
    }
}
