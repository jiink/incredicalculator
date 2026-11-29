use crate::app::IcApp;
use crate::app::InputContext;
use crate::audio_engine::AudioEngine;
use crate::fonts::{self, FontId};
use crate::graphics;
use crate::input::IcKey;
use crate::platform::CANVAS_WIDTH;
use crate::platform::IcPlatform;
use crate::platform::rgb8_hex;
use crate::text::{TextStyle, draw_text, text_to_pos, text_vertical_bounds, text_width};
use crate::ui::{TextSnapshot, UndoHistory};
use alloc::boxed::Box;
use alloc::string::ToString;
use alloc::{format, string::String};
use bitwise_expr::IntFormat;
use glam::{IVec2, Vec2};
use rgb::*;

#[derive(Clone, Copy)]
struct EqEntry {
    equation: [u8; Self::EQUATION_MAX_SIZE],
    equation_len: usize,
    result: [u8; Self::EQUATION_MAX_SIZE],
    result_len: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EqEntryPart {
    Equation,
    Result,
}

impl EqEntry {
    pub const EQUATION_MAX_SIZE: usize = 48;
    pub fn default() -> EqEntry {
        EqEntry {
            equation: [0; Self::EQUATION_MAX_SIZE],
            equation_len: 0,
            result: [0; Self::EQUATION_MAX_SIZE],
            result_len: 0,
        }
    }
}

#[derive(Clone, Copy)]
struct HistorySelection {
    idx: usize,
    part: EqEntryPart,
}

#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum KeyAction {
    InsertChar(u8),
    InsertChar2(u8, u8),
    InsertChar3(u8, u8, u8),
    InsertChar4(u8, u8, u8, u8),
    InsertChar5(u8, u8, u8, u8, u8),
    CycleRadixPrefix,
    MoveLeft,
    MoveRight,
    MoveUp,
    MoveDown,
    Backspace,
    Delete,
    Enter,
    Clear,
    Home,
    End,
    Mode,
    ToggleSigned,
    CycleBitWidth,
    Undo,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FocusUi {
    Equation,
    Widget,
}

enum NavDir {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EngineMode {
    Programmer,
    Scientific,
}

const EQ_HISTORY_MAX: usize = 10;
/// How many history entries fit on screen above the equation.
const HISTORY_ROWS: usize = 3;

#[derive(Clone, Copy)]
struct CalculatorTheme {
    background: RGB8,
    foreground: RGB8,
    subtle: RGB8,
    emphasis_0: RGB8,
    emphasis_1: RGB8,
    emphasis_2: RGB8,
    icon: RGB8,
}

const PROGRAMMER_THEME: CalculatorTheme = CalculatorTheme {
    background: Rgb {
        r: 40,
        g: 41,
        b: 35,
    },
    foreground: Rgb {
        r: 255,
        g: 255,
        b: 255,
    },
    subtle: Rgb {
        r: 116,
        g: 112,
        b: 93,
    },
    emphasis_0: Rgb {
        r: 103,
        g: 216,
        b: 239,
    },
    emphasis_1: Rgb {
        r: 231,
        g: 219,
        b: 116,
    },
    emphasis_2: Rgb {
        r: 249,
        g: 36,
        b: 114,
    },
    icon: Rgb {
        r: 52,
        g: 54,
        b: 46,
    },
};

const SCIENTIFIC_THEME: CalculatorTheme = CalculatorTheme {
    background: Rgb {
        r: 245,
        g: 246,
        b: 239,
    },
    foreground: Rgb {
        r: 39,
        g: 45,
        b: 42,
    },
    subtle: Rgb {
        r: 139,
        g: 148,
        b: 137,
    },
    emphasis_0: Rgb {
        r: 20,
        g: 116,
        b: 132,
    },
    emphasis_1: Rgb {
        r: 157,
        g: 112,
        b: 28,
    },
    emphasis_2: Rgb {
        r: 207,
        g: 69,
        b: 91,
    },
    icon: Rgb {
        r: 229,
        g: 232,
        b: 222,
    },
};

struct FittedText {
    scale: f32,
    y: f32,
    height: f32,
}

impl FittedText {
    fn new(text: &str, max_scale: f32, width: f32, height: f32, center_y: f32) -> Self {
        let font_id = FontId::System;
        let width = width.max(0.0);
        let height = height.max(0.0);
        let max_width = text_width(text, max_scale, font_id);
        let mut scale = max_scale;
        if max_width > width {
            scale = scale.min(max_scale * width / max_width);
        }
        let bounds = text_vertical_bounds(text, font_id);
        let units_per_em = fonts::get_font(font_id).units_per_em;
        if let Some((min_y, max_y)) = bounds {
            let max_height = (max_y - min_y) * max_scale / units_per_em;
            if max_height > height {
                scale = scale.min(max_scale * height / max_height);
            }
        }
        let font_scale = scale / units_per_em;
        Self {
            scale,
            y: bounds
                .map(|(min_y, max_y)| center_y - (min_y + max_y) * 0.5 * font_scale)
                .unwrap_or(center_y),
            height: bounds
                .map(|(min_y, max_y)| (max_y - min_y) * font_scale)
                .unwrap_or(4.0 * scale)
                .max(4.0)
                .min(height),
        }
    }
}

struct LineBuffer<const N: usize> {
    pub data: [u8; N],
    pub len: usize,
    pub cursor: usize,
}

impl<const N: usize> LineBuffer<N> {
    pub fn default() -> Self {
        Self {
            data: [0; N],
            len: 0,
            cursor: 0,
        }
    }

    pub fn insert_char(&mut self, char_code: u8) {
        if self.cursor < EqEntry::EQUATION_MAX_SIZE {
            for i in (self.cursor..=(self.len)).rev() {
                if i == EqEntry::EQUATION_MAX_SIZE - 1 {
                    break;
                }
                self.data[i + 1] = self.data[i];
            }
            self.data[self.cursor] = char_code;
            self.cursor += 1;
            self.len += 1;
            if self.len > EqEntry::EQUATION_MAX_SIZE {
                self.len = EqEntry::EQUATION_MAX_SIZE;
            }
        }
    }

    pub fn move_cursor(&mut self, right: bool) {
        if right {
            if self.cursor < self.len {
                self.cursor += 1;
            }
        } else {
            if self.cursor > 0 {
                self.cursor -= 1;
            }
        }
    }

    pub fn move_cursor_home(&mut self) {
        self.cursor = 0;
    }

    pub fn move_cursor_end(&mut self) {
        self.cursor = self.len;
    }

    /// Function names the keypad inserts as a unit (followed by `(`). Longer
    /// names come first so `asin(` is matched before `sin(`.
    const FUNCTION_NAMES: [&'static [u8]; 7] =
        [b"asin", b"acos", b"atan", b"sqrt", b"sin", b"cos", b"tan"];

    /// Length of a `name(` function token ending right before the cursor, if any.
    fn function_token_before_cursor(&self) -> Option<usize> {
        let before = &self.data[..self.cursor];
        let name_end = before.len().checked_sub(1)?;
        if before[name_end] != b'(' {
            return None;
        }
        let head = &before[..name_end];
        Self::FUNCTION_NAMES
            .iter()
            .find(|name| head.ends_with(name))
            .map(|name| name.len() + 1)
    }

    /// Cycles the radix prefix right before the cursor: inserts `0x`, turns
    /// `0x` into `0b`, and removes `0b`.
    pub fn cycle_radix_prefix(&mut self) {
        let before = &self.data[..self.cursor];
        if before.ends_with(b"0x") {
            self.data[self.cursor - 1] = b'b';
        } else if before.ends_with(b"0b") {
            self.backspace_char();
            self.backspace_char();
        } else {
            self.insert_char(b'0');
            self.insert_char(b'x');
        }
    }

    pub fn backspace(&mut self) {
        if let Some(token_len) = self.function_token_before_cursor() {
            for _ in 0..token_len {
                self.backspace_char();
            }
        } else {
            self.backspace_char();
        }
    }

    fn backspace_char(&mut self) {
        if self.cursor > 0 {
            for i in self.cursor..self.len {
                self.data[i - 1] = self.data[i];
            }
            self.cursor -= 1;
            self.len -= 1;
            self.data[self.len] = 0;
        }
    }

    pub fn backspace_del(&mut self) {
        // delete is the same thing as pressing right and then backspace
        self.move_cursor(true);
        self.backspace();
    }

    pub fn as_str(&self) -> &str {
        core::str::from_utf8(self.as_bytes()).unwrap_or("Invalid UTF-8")
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.data[..self.len]
    }

    pub fn snapshot(&self) -> TextSnapshot<N> {
        TextSnapshot::new(self.as_bytes(), self.cursor)
    }

    pub fn restore(&mut self, snapshot: &TextSnapshot<N>) {
        self.data = snapshot.data;
        self.len = snapshot.len;
        self.cursor = snapshot.cursor;
    }

    pub fn set_content(&mut self, content: &[u8]) {
        let copy_len = content.len().min(N);
        self.data[..copy_len].copy_from_slice(&content[..copy_len]);
        self.len = copy_len;
        self.cursor = copy_len;
    }

    pub fn clear(&mut self) {
        self.data = [0; N];
        self.len = 0;
        self.cursor = 0;
    }
}

trait CalcEngine {
    fn evaluate(&self, equation: &str) -> String;
    fn draw_widgets(
        &self,
        platform: &mut dyn IcPlatform,
        result_str: &str,
        is_focused: bool,
        theme: CalculatorTheme,
    );
    // true means this CalcEngine consumed the input
    fn on_widget_key(
        &mut self,
        key: KeyAction,
        buffer: &mut LineBuffer<{ EqEntry::EQUATION_MAX_SIZE }>,
        current_result: &str,
    ) -> bool;
    fn has_widget(&self) -> bool;
    // engine-specific settings, such as the programmer engine's integer format
    fn on_engine_key(&mut self, _key: KeyAction) {}
    fn get_action(&self, key: IcKey, is_shifted: bool, is_super: bool) -> Option<KeyAction>;
}

pub struct ScientificEngine {}

impl ScientificEngine {
    pub fn default() -> Self {
        Self {}
    }

    fn expand_implicit_multiplication(equation: &str) -> String {
        use exp_rs::{lexer::Lexer, types::TokenKind};

        let mut expanded = String::with_capacity(equation.len());
        let mut lexer = Lexer::new(equation);
        let mut previous = TokenKind::End;
        let mut copied = 0;
        while let Some(token) = lexer.next_token() {
            if token.kind == TokenKind::Error {
                break;
            }
            if (token.kind == TokenKind::Open
                && matches!(previous, TokenKind::Number | TokenKind::Close))
                || (previous == TokenKind::Close && token.kind == TokenKind::Number)
            {
                expanded.push_str(&equation[copied..token.position]);
                expanded.push('*');
                copied = token.position;
            }
            previous = token.kind;
        }
        expanded.push_str(&equation[copied..]);
        expanded
    }
}

impl CalcEngine for ScientificEngine {
    fn evaluate(&self, equation: &str) -> String {
        let equation = Self::expand_implicit_multiplication(equation);
        match exp_rs::interp(&equation, None) {
            Ok(v) => format!("{}", v),
            Err(msg) => msg.to_string(),
        }
    }

    fn draw_widgets(
        &self,
        platform: &mut dyn IcPlatform,
        _result_str: &str,
        _is_focused: bool,
        theme: CalculatorTheme,
    ) {
        draw_text(
            platform,
            "Scientific",
            Vec2::new(2.0, 222.0),
            TextStyle::new(10.0, theme.subtle),
        );
    }

    fn on_widget_key(
        &mut self,
        _key: KeyAction,
        _buffer: &mut LineBuffer<{ EqEntry::EQUATION_MAX_SIZE }>,
        _current_result: &str,
    ) -> bool {
        false
    }

    fn has_widget(&self) -> bool {
        false
    }

    fn get_action(&self, key: IcKey, is_shifted: bool, is_super: bool) -> Option<KeyAction> {
        if is_shifted {
            match key {
                IcKey::Num0 => Some(KeyAction::InsertChar4(b's', b'i', b'n', b'(')),
                IcKey::Num1 => Some(KeyAction::InsertChar4(b'c', b'o', b's', b'(')),
                IcKey::Num2 => Some(KeyAction::InsertChar4(b't', b'a', b'n', b'(')),
                IcKey::Num3 => Some(KeyAction::InsertChar5(b'a', b's', b'i', b'n', b'(')),
                IcKey::Num4 => Some(KeyAction::InsertChar(b'E')),
                IcKey::Num5 => Some(KeyAction::InsertChar5(b'a', b't', b'a', b'n', b'(')),
                IcKey::Num6 => Some(KeyAction::InsertChar(b'.')),
                IcKey::Num7 => Some(KeyAction::InsertChar(b'(')),
                IcKey::Num8 => Some(KeyAction::InsertChar(b')')),
                IcKey::Num9 => Some(KeyAction::InsertChar5(b's', b'q', b'r', b't', b'(')),
                IcKey::Backspace => None,
                IcKey::Divide => None,
                IcKey::Multiply => None,
                IcKey::Minus => None,
                IcKey::Plus => None,
                IcKey::Equals => Some(KeyAction::InsertChar(b'^')),
                IcKey::Shift => None,
                IcKey::Super => None,
                IcKey::_Max => None,
            }
        } else if is_super {
            match key {
                IcKey::Num0 => Some(KeyAction::InsertChar(b'.')),
                IcKey::Num1 => Some(KeyAction::End),
                IcKey::Num2 => Some(KeyAction::MoveDown),
                IcKey::Num3 => None,
                IcKey::Num4 => Some(KeyAction::MoveLeft),
                IcKey::Num5 => Some(KeyAction::Mode),
                IcKey::Num6 => Some(KeyAction::MoveRight),
                IcKey::Num7 => Some(KeyAction::Home),
                IcKey::Num8 => Some(KeyAction::MoveUp),
                IcKey::Num9 => None,
                IcKey::Backspace => Some(KeyAction::Clear),
                IcKey::Divide => Some(KeyAction::Undo),
                IcKey::Multiply => None,
                IcKey::Minus => None,
                IcKey::Plus => None,
                IcKey::Equals => None,
                IcKey::Shift => None,
                IcKey::Super => None,
                IcKey::_Max => None,
            }
        } else {
            match key {
                IcKey::Num0 => Some(KeyAction::InsertChar(b'0')),
                IcKey::Num1 => Some(KeyAction::InsertChar(b'1')),
                IcKey::Num2 => Some(KeyAction::InsertChar(b'2')),
                IcKey::Num3 => Some(KeyAction::InsertChar(b'3')),
                IcKey::Num4 => Some(KeyAction::InsertChar(b'4')),
                IcKey::Num5 => Some(KeyAction::InsertChar(b'5')),
                IcKey::Num6 => Some(KeyAction::InsertChar(b'6')),
                IcKey::Num7 => Some(KeyAction::InsertChar(b'7')),
                IcKey::Num8 => Some(KeyAction::InsertChar(b'8')),
                IcKey::Num9 => Some(KeyAction::InsertChar(b'9')),
                IcKey::Backspace => Some(KeyAction::Backspace),
                IcKey::Divide => Some(KeyAction::InsertChar(b'/')),
                IcKey::Multiply => Some(KeyAction::InsertChar(b'*')),
                IcKey::Minus => Some(KeyAction::InsertChar(b'-')),
                IcKey::Plus => Some(KeyAction::InsertChar(b'+')),
                IcKey::Equals => Some(KeyAction::Enter),
                IcKey::Shift => None,
                IcKey::Super => None,
                IcKey::_Max => None,
            }
        }
    }
}

pub struct ProgrammerEngine {
    binary_selection_idx: u8,
    signed: bool,
    bit_width: u8,
}

impl ProgrammerEngine {
    pub fn default() -> Self {
        Self {
            binary_selection_idx: 0,
            signed: true,
            bit_width: 32,
        }
    }

    fn int_format(&self) -> IntFormat {
        IntFormat::new(self.bit_width as u32, self.signed)
    }

    fn cycle_bit_width(&mut self) {
        self.bit_width = match self.bit_width {
            8 => 16,
            16 => 32,
            _ => 8,
        };
        self.binary_selection_idx = self.binary_selection_idx.min(self.bit_width - 1);
    }

    // Parses a decimal result into its bit pattern at the current width. Accepts
    // both the signed and unsigned ranges, so 0x80 and -128 are the same 8 bits.
    fn parse_bits(&self, input: &str) -> Option<u64> {
        let val = input.parse::<i64>().ok()?;
        let fmt = self.int_format();
        let min = -(1i64 << (fmt.bits - 1));
        let max = fmt.mask() as i64;
        if val >= min && val <= max {
            Some(val as u64 & fmt.mask())
        } else {
            None
        }
    }

    fn binary_widget_set_bit(
        &self,
        bit_idx: u8,
        buffer: &mut LineBuffer<{ EqEntry::EQUATION_MAX_SIZE }>,
        current_result: &str,
    ) {
        let current_val = self.parse_bits(current_result).unwrap_or(0);
        let new_val = self
            .int_format()
            .wrap((current_val ^ (1 << bit_idx)) as i64);
        let new_str = format!("{}", new_val);
        buffer.set_content(new_str.as_bytes());
    }

    fn set_bit_state(
        &self,
        target_state: bool,
        buffer: &mut LineBuffer<{ EqEntry::EQUATION_MAX_SIZE }>,
        current_result: &str,
    ) {
        let current_val = self.parse_bits(current_result).unwrap_or(0);
        let is_set = (current_val & (1 << self.binary_selection_idx)) != 0;

        if target_state != is_set {
            self.binary_widget_set_bit(self.binary_selection_idx, buffer, current_result);
        }
    }

    // If we wanted to stick to heapless no_std, then we would use write!()
    // instead of format!() and make a struct with a buffer and cursor and
    // implement as_str and fmt::Write for that
    fn bits_to_hex_str(
        raw_bits: u64,
        digits: usize,
        include_prefix: bool,
        uppercase: bool,
    ) -> String {
        let hex_str = if uppercase {
            format!("{:0width$X}", raw_bits, width = digits)
        } else {
            format!("{:0width$x}", raw_bits, width = digits)
        };
        if include_prefix {
            format!("0x{}", hex_str)
        } else {
            hex_str
        }
    }

    fn format_label(&self) -> String {
        format!(
            "{}int{}",
            if self.signed { "u" } else { "" },
            self.bit_width
        )
    }
}

impl CalcEngine for ProgrammerEngine {
    fn evaluate(&self, equation: &str) -> String {
        bitwise_expr::evaluate_str_as(equation, self.int_format())
    }

    fn on_engine_key(&mut self, key: KeyAction) {
        match key {
            KeyAction::ToggleSigned => self.signed = !self.signed,
            KeyAction::CycleBitWidth => self.cycle_bit_width(),
            _ => {}
        }
    }
    fn has_widget(&self) -> bool {
        true
    }
    fn on_widget_key(
        &mut self,
        key: KeyAction,
        buffer: &mut LineBuffer<{ EqEntry::EQUATION_MAX_SIZE }>,
        current_result: &str,
    ) -> bool {
        match key {
            KeyAction::MoveUp => {
                let in_top_row = self.binary_selection_idx > 15 || self.bit_width <= 16;
                if in_top_row {
                    // go back to focus equation
                    return false;
                } else {
                    self.binary_selection_idx += 16;
                }
            }
            KeyAction::MoveDown => {
                let in_bottom_row = self.binary_selection_idx <= 15;
                if !in_bottom_row {
                    self.binary_selection_idx -= 16;
                }
            }
            KeyAction::MoveLeft => {
                if self.binary_selection_idx < self.bit_width - 1 {
                    self.binary_selection_idx += 1;
                }
            }
            KeyAction::MoveRight => {
                if self.binary_selection_idx > 0 {
                    self.binary_selection_idx -= 1;
                }
            }
            KeyAction::InsertChar(c) => match c {
                b'0'..=b'9' => {
                    let set = c != b'0';
                    self.set_bit_state(set, buffer, current_result);
                }
                _ => {}
            },
            KeyAction::Enter => {
                self.binary_widget_set_bit(self.binary_selection_idx, buffer, current_result);
            }
            _ => return false,
        }
        true
    }

    fn draw_widgets(
        &self,
        platform: &mut dyn IcPlatform,
        result_str: &str,
        is_focused: bool,
        theme: CalculatorTheme,
    ) {
        let margin = 2;
        draw_text(
            platform,
            &self.format_label(),
            Vec2::new(margin as f32 + 2.0, 12.0),
            TextStyle::new(6.0, theme.subtle),
        );
        draw_text(
            platform,
            "F1/F2: Cycle",
            Vec2::new(262.0, 12.0),
            TextStyle::new(6.0, theme.subtle).align(crate::text::HAlign::Right),
        );
        if let Some(result_as_int) = self.parse_bits(result_str) {
            // draw hex form of ans
            let result_as_hex =
                Self::bits_to_hex_str(result_as_int, self.bit_width as usize / 4, true, true);
            draw_text(
                platform,
                &result_as_hex,
                Vec2::new(margin as f32, 226.0),
                TextStyle::new(7.0, theme.emphasis_0),
            );
            // draw bin form of ans
            let bin_widget_bit1_x: i32 = 305;
            let bin_widget_bit1_y: i32 = 225;
            let bin_widget_element_w: i32 = 8;
            let bin_widget_element_margin: i32 = 2;
            let gap_4bit: i32 = 2;
            let gap_8bit: i32 = 3;
            for i in 0..self.bit_width as i32 {
                let row_idx = i % 16;
                let extra_gap = (row_idx / 4) * gap_4bit + (row_idx / 8) * gap_8bit;
                let bit_x: i32 = bin_widget_bit1_x
                    - (row_idx * (bin_widget_element_w + bin_widget_element_margin) + extra_gap);
                let bit_y: i32 = if i < 16 {
                    bin_widget_bit1_y
                } else {
                    bin_widget_bit1_y - bin_widget_element_margin - bin_widget_element_w - 4
                };
                let bit_val: bool = (result_as_int >> i) & 1 != 0;
                let color: Rgb<u8> = if is_focused {
                    if i == self.binary_selection_idx as i32 {
                        theme.foreground
                    } else {
                        theme.subtle
                    }
                } else {
                    theme.emphasis_1
                };
                if bit_val {
                    platform.draw_line(
                        Vec2::new((bit_x + bin_widget_element_w / 2) as f32, bit_y as f32),
                        Vec2::new(
                            (bit_x + bin_widget_element_w / 2) as f32,
                            (bit_y + bin_widget_element_w) as f32,
                        ),
                        color,
                        2,
                    );
                } else {
                    platform.draw_rectangle(
                        IVec2::new(bit_x + 1, bit_y),
                        IVec2::new(
                            bit_x + bin_widget_element_w - 1,
                            bit_y + bin_widget_element_w,
                        ),
                        color,
                        1,
                        None,
                    );
                }
            }
        } else {
            draw_text(
                platform,
                "Programmer",
                Vec2::new(margin as f32, 222.0),
                TextStyle::new(10.0, theme.subtle),
            );
        }
    }

    fn get_action(&self, key: IcKey, is_shifted: bool, is_super: bool) -> Option<KeyAction> {
        if is_shifted {
            match key {
                IcKey::Num0 => Some(KeyAction::InsertChar(b'A')),
                IcKey::Num1 => Some(KeyAction::InsertChar(b'B')),
                IcKey::Num2 => Some(KeyAction::InsertChar(b'C')),
                IcKey::Num3 => Some(KeyAction::InsertChar(b'D')),
                IcKey::Num4 => Some(KeyAction::InsertChar(b'E')),
                IcKey::Num5 => Some(KeyAction::InsertChar(b'F')),
                IcKey::Num6 => Some(KeyAction::InsertChar(b'~')),
                IcKey::Num7 => Some(KeyAction::InsertChar(b'(')),
                IcKey::Num8 => Some(KeyAction::InsertChar(b')')),
                IcKey::Num9 => Some(KeyAction::CycleRadixPrefix),
                IcKey::Backspace => Some(KeyAction::InsertChar(b'&')),
                IcKey::Divide => Some(KeyAction::InsertChar(b'|')),
                IcKey::Multiply => Some(KeyAction::InsertChar(b'%')),
                IcKey::Minus => Some(KeyAction::InsertChar2(b'<', b'<')),
                IcKey::Plus => Some(KeyAction::InsertChar2(b'>', b'>')),
                IcKey::Equals => Some(KeyAction::InsertChar(b'^')),
                IcKey::Shift => None,
                IcKey::Super => None,
                IcKey::_Max => None,
            }
        } else if is_super {
            match key {
                IcKey::Num0 => Some(KeyAction::InsertChar(b'.')),
                IcKey::Num1 => Some(KeyAction::End),
                IcKey::Num2 => Some(KeyAction::MoveDown),
                IcKey::Num3 => None,
                IcKey::Num4 => Some(KeyAction::MoveLeft),
                IcKey::Num5 => Some(KeyAction::Mode),
                IcKey::Num6 => Some(KeyAction::MoveRight),
                IcKey::Num7 => Some(KeyAction::Home),
                IcKey::Num8 => Some(KeyAction::MoveUp),
                IcKey::Num9 => None,
                IcKey::Backspace => Some(KeyAction::Clear),
                IcKey::Divide => Some(KeyAction::Undo),
                IcKey::Multiply => Some(KeyAction::ToggleSigned),
                IcKey::Minus => Some(KeyAction::CycleBitWidth),
                IcKey::Plus => None,
                IcKey::Equals => None,
                IcKey::Shift => None,
                IcKey::Super => None,
                IcKey::_Max => None,
            }
        } else {
            match key {
                IcKey::Num0 => Some(KeyAction::InsertChar(b'0')),
                IcKey::Num1 => Some(KeyAction::InsertChar(b'1')),
                IcKey::Num2 => Some(KeyAction::InsertChar(b'2')),
                IcKey::Num3 => Some(KeyAction::InsertChar(b'3')),
                IcKey::Num4 => Some(KeyAction::InsertChar(b'4')),
                IcKey::Num5 => Some(KeyAction::InsertChar(b'5')),
                IcKey::Num6 => Some(KeyAction::InsertChar(b'6')),
                IcKey::Num7 => Some(KeyAction::InsertChar(b'7')),
                IcKey::Num8 => Some(KeyAction::InsertChar(b'8')),
                IcKey::Num9 => Some(KeyAction::InsertChar(b'9')),
                IcKey::Backspace => Some(KeyAction::Backspace),
                IcKey::Divide => Some(KeyAction::InsertChar(b'/')),
                IcKey::Multiply => Some(KeyAction::InsertChar(b'*')),
                IcKey::Minus => Some(KeyAction::InsertChar(b'-')),
                IcKey::Plus => Some(KeyAction::InsertChar(b'+')),
                IcKey::Equals => Some(KeyAction::Enter),
                IcKey::Shift => None,
                IcKey::Super => None,
                IcKey::_Max => None,
            }
        }
    }
}

pub struct Calculator {
    current_eq: LineBuffer<{ EqEntry::EQUATION_MAX_SIZE }>,
    undo_history: UndoHistory<{ EqEntry::EQUATION_MAX_SIZE }>,
    eq_history: [EqEntry; EQ_HISTORY_MAX],
    eq_history_len: usize,
    eq_history_write_idx: usize,
    current_result: [u8; EqEntry::EQUATION_MAX_SIZE],
    current_result_len: usize,
    history_selection: Option<HistorySelection>, // none means youre editing the current equation
    /// How many of the newest history entries are scrolled off the bottom of
    /// the history, so an older selected entry is on screen.
    history_scroll: usize,
    focused_ui: FocusUi,
    engine: Box<dyn CalcEngine>,
    engine_mode: EngineMode,
    shift_tap_pending: bool,
}

impl Calculator {
    pub fn new(engine_mode: EngineMode) -> Calculator {
        Calculator {
            current_eq: LineBuffer::default(),
            undo_history: UndoHistory::new(),
            eq_history: [EqEntry::default(); EQ_HISTORY_MAX],
            eq_history_len: 0,
            eq_history_write_idx: 0,
            current_result: [0; EqEntry::EQUATION_MAX_SIZE],
            current_result_len: 0,
            history_selection: None,
            history_scroll: 0,
            focused_ui: FocusUi::Equation,
            engine: match engine_mode {
                EngineMode::Programmer => Box::new(ProgrammerEngine::default()),
                EngineMode::Scientific => Box::new(ScientificEngine::default()),
            },
            engine_mode: engine_mode,
            shift_tap_pending: false,
        }
    }

    fn handle_shift_tap(&mut self, ctx: &InputContext) {
        if self.engine_mode != EngineMode::Scientific {
            self.shift_tap_pending = false;
            return;
        }

        // A tap is shift engaging then disengaging (which takes two presses in
        // Sticky/Toggle). Keys already held when shift engages don't count;
        // only key edges in between interrupt. Edges are raw, so shell-consumed
        // keys also interrupt the tap.
        if ctx.shift_engaged {
            self.shift_tap_pending = true;
        }
        if ctx.key_states.iter().enumerate().any(|(i, state)| {
            i != IcKey::Shift as usize && (state.just_pressed || state.just_released)
        }) {
            self.shift_tap_pending = false;
        }
        if ctx.shift_disengaged {
            // Like typing, a tap doesn't edit the equation while a history
            // entry is selected.
            if self.shift_tap_pending && self.history_selection.is_none() {
                let before = self.current_eq.snapshot();
                self.current_eq.insert_char(b'.');
                self.undo_history
                    .record_if_changed(before, self.current_eq.as_bytes());
                self.update_realtime_result();
            }
            self.shift_tap_pending = false;
        }
    }

    fn current_theme(&self) -> CalculatorTheme {
        match self.engine_mode {
            EngineMode::Programmer => PROGRAMMER_THEME,
            EngineMode::Scientific => SCIENTIFIC_THEME,
        }
    }

    fn draw_mode_icon(&self, platform: &mut dyn IcPlatform, theme: CalculatorTheme) {
        // match self.engine_mode {
        //     EngineMode::Programmer => {
        //         let left = 250;
        //         let top = 28;
        //         let right = 294;
        //         let bottom = 72;
        //         platform.draw_rectangle(
        //             IVec2::new(left, top),
        //             IVec2::new(right, bottom),
        //             theme.icon,
        //             2,
        //             None,
        //         );
        //         for offset in [8, 18, 28, 38] {
        //             platform.draw_line(
        //                 Vec2::new((left + offset) as f32, top as f32),
        //                 Vec2::new((left + offset) as f32, (top - 6) as f32),
        //                 theme.icon,
        //                 2,
        //             );
        //             platform.draw_line(
        //                 Vec2::new((left + offset) as f32, bottom as f32),
        //                 Vec2::new((left + offset) as f32, (bottom + 6) as f32),
        //                 theme.icon,
        //                 2,
        //             );
        //         }
        //         for (row, column) in [(0, 0), (0, 1), (1, 1)] {
        //             let x = left + 9 + column * 14;
        //             let y = top + 9 + row * 14;
        //             platform.draw_rectangle(
        //                 IVec2::new(x, y),
        //                 IVec2::new(x + 7, y + 7),
        //                 theme.icon,
        //                 1,
        //                 Some(theme.icon),
        //             );
        //         }
        //     }
        //     EngineMode::Scientific => {
        //         platform.draw_line(
        //             Vec2::new(250.0, 70.0),
        //             Vec2::new(250.0, 28.0),
        //             theme.icon,
        //             2,
        //         );
        //         platform.draw_line(
        //             Vec2::new(250.0, 70.0),
        //             Vec2::new(296.0, 70.0),
        //             theme.icon,
        //             2,
        //         );
        //         let curve = [
        //             Vec2::new(254.0, 62.0),
        //             Vec2::new(262.0, 58.0),
        //             Vec2::new(270.0, 45.0),
        //             Vec2::new(278.0, 39.0),
        //             Vec2::new(286.0, 43.0),
        //             Vec2::new(294.0, 58.0),
        //         ];
        //         for segment in curve.windows(2) {
        //             platform.draw_line(segment[0], segment[1], theme.icon, 2);
        //         }
        //     }
        // }
    }

    fn ui_nav(&mut self, dir: NavDir) {
        match self.focused_ui {
            FocusUi::Equation => match dir {
                NavDir::Up => self.history_nav(true),
                NavDir::Down => {
                    if self.history_selection.is_none() {
                        if self.engine.has_widget() {
                            self.focused_ui = FocusUi::Widget;
                        }
                    } else {
                        self.history_nav(false);
                    }
                }
                NavDir::Left => self.current_eq.move_cursor(false),
                NavDir::Right => self.current_eq.move_cursor(true),
            },
            FocusUi::Widget => {}
        }
    }

    fn run_equation(&mut self) {
        if self.current_eq.len == 0 {
            return;
        }
        let answer_str = self.engine.evaluate(self.current_eq.as_str());
        let mut new_hist_entry = EqEntry {
            equation: self.current_eq.data,
            equation_len: self.current_eq.len,
            result: [0; EqEntry::EQUATION_MAX_SIZE],
            result_len: 0,
        };
        Self::copy_str_to_buffer(
            &mut new_hist_entry.result,
            &mut new_hist_entry.result_len,
            &answer_str,
        );
        self.history_append(&new_hist_entry);
        self.current_eq.clear();
        self.current_result_len = 0;
    }

    fn undo(&mut self) {
        if let Some(snapshot) = self.undo_history.pop() {
            self.current_eq.restore(&snapshot);
            self.history_selection = None;
        }
    }

    /// Actions that type into or move around the current equation.
    fn edits_equation(act: KeyAction) -> bool {
        matches!(
            act,
            KeyAction::InsertChar(..)
                | KeyAction::InsertChar2(..)
                | KeyAction::InsertChar3(..)
                | KeyAction::InsertChar4(..)
                | KeyAction::InsertChar5(..)
                | KeyAction::CycleRadixPrefix
                | KeyAction::Delete
                | KeyAction::MoveLeft
                | KeyAction::MoveRight
                | KeyAction::Home
                | KeyAction::End
        )
    }

    fn apply_action(&mut self, act: KeyAction) {
        if self.focused_ui == FocusUi::Widget {
            if act == KeyAction::Backspace {
                self.focused_ui = FocusUi::Equation;
                return;
            }
            let current_result_str =
                core::str::from_utf8(&self.current_result[..self.current_result_len])
                    .unwrap_or("0");
            let handled = self
                .engine
                .on_widget_key(act, &mut self.current_eq, current_result_str);
            if !handled {
                if act == KeyAction::MoveUp {
                    self.focused_ui = FocusUi::Equation;
                    return;
                }
            } else {
                self.update_realtime_result();
                return;
            }
        }
        // While a history entry is selected, the keys act on it (Enter copies,
        // Backspace deletes, up/down move); the hidden equation isn't edited.
        if self.history_selection.is_some() && Self::edits_equation(act) {
            return;
        }
        match act {
            KeyAction::InsertChar(c) => self.current_eq.insert_char(c),
            KeyAction::InsertChar2(c1, c2) => {
                self.current_eq.insert_char(c1);
                self.current_eq.insert_char(c2);
            }
            KeyAction::InsertChar3(c1, c2, c3) => {
                self.current_eq.insert_char(c1);
                self.current_eq.insert_char(c2);
                self.current_eq.insert_char(c3);
            }
            KeyAction::InsertChar4(c1, c2, c3, c4) => {
                self.current_eq.insert_char(c1);
                self.current_eq.insert_char(c2);
                self.current_eq.insert_char(c3);
                self.current_eq.insert_char(c4);
            }
            KeyAction::InsertChar5(c1, c2, c3, c4, c5) => {
                self.current_eq.insert_char(c1);
                self.current_eq.insert_char(c2);
                self.current_eq.insert_char(c3);
                self.current_eq.insert_char(c4);
                self.current_eq.insert_char(c5);
            }
            KeyAction::CycleRadixPrefix => self.current_eq.cycle_radix_prefix(),
            KeyAction::Backspace => {
                if self.history_selection.is_none() {
                    self.current_eq.backspace()
                } else {
                    self.delete_current_history_entry()
                }
            }
            KeyAction::Clear => {
                // With a history entry selected, Clear acts on the history
                // rather than the hidden equation.
                if self.current_eq.len == 0 || self.history_selection.is_some() {
                    self.clear_history();
                } else {
                    self.current_eq.clear();
                }
            }
            KeyAction::Delete => self.current_eq.backspace_del(),
            KeyAction::Enter => {
                if self.history_selection.is_none() {
                    self.run_equation();
                } else {
                    self.copy_from_history();
                }
            }
            KeyAction::MoveUp => self.ui_nav(NavDir::Up),
            KeyAction::MoveDown => self.ui_nav(NavDir::Down),
            KeyAction::MoveLeft => self.ui_nav(NavDir::Left),
            KeyAction::MoveRight => self.ui_nav(NavDir::Right),
            KeyAction::Home => self.current_eq.move_cursor_home(),
            KeyAction::End => self.current_eq.move_cursor_end(),
            KeyAction::Mode => (),
            KeyAction::ToggleSigned | KeyAction::CycleBitWidth => self.engine.on_engine_key(act),
            KeyAction::Undo => self.undo(),
        }
        self.update_realtime_result();
    }

    fn update_realtime_result(&mut self) {
        let eq_str = self.current_eq.as_str();
        if eq_str.is_empty() {
            self.current_result_len = 0;
            return;
        }
        let answer_str = self.engine.evaluate(eq_str);
        Self::copy_str_to_buffer(
            &mut self.current_result,
            &mut self.current_result_len,
            &answer_str,
        );
    }

    fn copy_str_to_buffer(buffer: &mut [u8], len: &mut usize, s: &str) {
        let bytes = s.as_bytes();
        let copy_len = bytes.len().min(buffer.len());
        buffer[..copy_len].copy_from_slice(&bytes[..copy_len]);
        *len = copy_len;
    }

    fn get_physical_idx(&self, logical_idx: usize) -> usize {
        let oldest_idx =
            (self.eq_history_write_idx + EQ_HISTORY_MAX - self.eq_history_len) % EQ_HISTORY_MAX;
        (oldest_idx + logical_idx) % EQ_HISTORY_MAX
    }

    fn history_append(&mut self, new_entry: &EqEntry) {
        self.eq_history[self.eq_history_write_idx] = *new_entry;
        self.eq_history_write_idx = (self.eq_history_write_idx + 1) % EQ_HISTORY_MAX;
        if self.eq_history_len < EQ_HISTORY_MAX {
            self.eq_history_len += 1;
        }
    }

    fn clear_history(&mut self) {
        self.eq_history = [EqEntry::default(); EQ_HISTORY_MAX];
        self.eq_history_len = 0;
        self.eq_history_write_idx = 0;
        self.history_selection = None;
    }

    /// Scrolls the history just enough to show the selected entry, or back to
    /// the newest entries when nothing is selected.
    fn scroll_history_to_selection(&mut self) {
        let Some(selection) = self.history_selection else {
            self.history_scroll = 0;
            return;
        };
        let from_newest = self.eq_history_len - 1 - selection.idx;
        if from_newest < self.history_scroll {
            self.history_scroll = from_newest;
        } else if from_newest >= self.history_scroll + HISTORY_ROWS {
            self.history_scroll = from_newest + 1 - HISTORY_ROWS;
        }
        // After deleting entries, don't leave empty rows at the top.
        self.history_scroll = self
            .history_scroll
            .min(self.eq_history_len.saturating_sub(HISTORY_ROWS));
    }

    fn history_nav(&mut self, up: bool) {
        if self.eq_history_len == 0 {
            self.history_selection = None;
            return;
        }
        match self.history_selection.as_mut() {
            None => {
                if up && self.eq_history_len > 0 {
                    self.history_selection = Some(HistorySelection {
                        idx: self.eq_history_len - 1,
                        part: EqEntryPart::Result,
                    });
                }
            }
            Some(selection) => {
                if up {
                    match selection.part {
                        EqEntryPart::Equation => {
                            if selection.idx > 0 {
                                selection.idx = selection.idx - 1;
                                selection.part = EqEntryPart::Result;
                            }
                        }
                        EqEntryPart::Result => {
                            selection.part = EqEntryPart::Equation;
                        }
                    }
                } else {
                    match selection.part {
                        EqEntryPart::Equation => {
                            selection.part = EqEntryPart::Result;
                        }
                        EqEntryPart::Result => {
                            if (selection.idx + 1) < self.eq_history_len {
                                selection.idx = selection.idx + 1;
                                selection.part = EqEntryPart::Equation;
                            } else {
                                self.history_selection = None;
                            }
                        }
                    }
                }
            }
        }
    }

    fn copy_from_history(&mut self) {
        if let Some(hs) = self.history_selection {
            let idx = self.get_physical_idx(hs.idx);
            let entry = self.eq_history[idx];
            self.current_eq.move_cursor_end();
            let to_append = match hs.part {
                EqEntryPart::Equation => &entry.equation[..entry.equation_len],
                EqEntryPart::Result => &entry.result[..entry.result_len],
            };
            for &b in to_append {
                self.current_eq.insert_char(b);
            }
            self.history_selection = None;
        }
    }

    fn delete_current_history_entry(&mut self) {
        let logical_idx = match self.history_selection {
            Some(s) => s.idx,
            None => return,
        };
        if self.eq_history_len == 0 {
            self.history_selection = None;
            return;
        }
        let prev_history_selection_idx = logical_idx;
        let n = EQ_HISTORY_MAX;
        let mut p = self.get_physical_idx(logical_idx);
        let w = self.eq_history_write_idx;
        let most_recent = (w + n - 1) % n;
        while p != most_recent {
            let next = (p + 1) % n;
            self.eq_history[p] = self.eq_history[next];
            p = next;
        }
        self.eq_history[most_recent] = EqEntry::default();
        self.eq_history_write_idx = most_recent;
        if self.eq_history_len > 0 {
            self.eq_history_len -= 1;
        }
        if self.eq_history_len == 0 {
            self.history_selection = None;
        } else {
            if let Some(ref mut current_selection) = self.history_selection {
                current_selection.idx = match prev_history_selection_idx {
                    0 => 0,
                    x => x - 1,
                };
            }
        }
    }

    fn draw_history(&self, platform: &mut dyn IcPlatform, theme: CalculatorTheme) {
        // draw_text_f(
        //     platform,
        //     format_args!("{}, b{}", self.focused_ui as u8, self.binary_selection_idx),
        //     0.0,
        //     0.0,
        //     2.0,
        //     Rgb {
        //         r: 0xff,
        //         g: 0xff,
        //         b: 0,
        //     },
        // );
        let mut draw_row: u32 = 0;
        let row_height: u32 = 40;
        let margin: u32 = 2;
        let font_size: f32 = 6.0;
        let scroll = self.history_scroll.min(self.eq_history_len);
        let num_entries_to_disp = (self.eq_history_len - scroll).min(HISTORY_ROWS) as u32;
        for row in 0..num_entries_to_disp {
            // Entries counted back from the newest; row 0 is the bottom row.
            let i = row as usize + scroll;
            let most_recent_phys_idx =
                (self.eq_history_write_idx + EQ_HISTORY_MAX - 1) % EQ_HISTORY_MAX;
            let phys_idx = (most_recent_phys_idx + EQ_HISTORY_MAX - i) % EQ_HISTORY_MAX;
            let entry = &self.eq_history[phys_idx];
            let eq_disp = core::str::from_utf8(&entry.equation[..entry.equation_len])
                .unwrap_or("Invalid UTF-8");
            let base_y: u32 = 108;
            let y = base_y + margin - draw_row * row_height;
            let line_height: u32 = 20;
            let y2 = base_y + line_height + margin - draw_row * row_height;
            let mut h_exp_col = theme.foreground;
            let mut h_ans_col = theme.emphasis_1;
            if let Some(selection) = self.history_selection {
                let y_pos = match selection.part {
                    EqEntryPart::Equation => y,
                    EqEntryPart::Result => y2,
                };
                let logical_idx = self.eq_history_len - 1 - i;
                if logical_idx == selection.idx {
                    platform.draw_rectangle(
                        IVec2::new(0, y_pos as i32 - margin as i32),
                        IVec2::new(CANVAS_WIDTH as i32, y_pos as i32 + line_height as i32 - 5),
                        Rgb::new(0, 0, 0),
                        0,
                        Some(theme.emphasis_2),
                    );
                    let marker_layout =
                        FittedText::new("*", font_size, 10.0, 13.0, y_pos as f32 + 6.5);
                    draw_text(
                        platform,
                        "*",
                        Vec2::new((CANVAS_WIDTH - margin - 10) as f32, marker_layout.y),
                        TextStyle::new(marker_layout.scale, theme.background),
                    );
                    h_exp_col = theme.foreground;
                    h_ans_col = theme.foreground;
                }
            }
            let text_x = margin as f32 + 2.0;
            // Reserve space for the selection marker, even on unselected rows.
            let text_width = CANVAS_WIDTH as f32 - text_x * 2.0 - 14.0;
            let eq_layout = FittedText::new(eq_disp, font_size, text_width, 13.0, y as f32 + 6.5);
            draw_text(
                platform,
                eq_disp,
                Vec2::new(text_x, eq_layout.y),
                TextStyle::new(eq_layout.scale, h_exp_col),
            );
            let ans_disp =
                core::str::from_utf8(&entry.result[..entry.result_len]).unwrap_or("Invalid UTF-8");
            let result_center_y = y2 as f32 + 6.5;
            let equals_layout = FittedText::new("=", font_size, 12.0, 13.0, result_center_y);
            let ans_layout = FittedText::new(
                ans_disp,
                font_size,
                text_width - 14.0,
                13.0,
                result_center_y,
            );
            draw_text(
                platform,
                "=",
                Vec2::new(text_x, equals_layout.y),
                TextStyle::new(equals_layout.scale, theme.subtle),
            );
            draw_text(
                platform,
                ans_disp,
                Vec2::new(text_x + 14.0, ans_layout.y),
                TextStyle::new(ans_layout.scale, h_ans_col),
            );

            platform.draw_line(
                Vec2::new(margin as f32, (y2 + 16) as f32),
                Vec2::new((CANVAS_WIDTH - margin) as f32, (y2 + 16) as f32),
                theme.subtle,
                2,
            );
            draw_row += 1;
        }
    }

    fn draw_editor(&self, platform: &mut dyn IcPlatform, theme: CalculatorTheme) {
        let margin = 4.0;
        let equation_disp = core::str::from_utf8(&self.current_eq.data[..self.current_eq.len])
            .unwrap_or("Invalid UTF-8");
        let eq_center_y = 162.0;
        let eq_layout = FittedText::new(
            equation_disp,
            10.0,
            CANVAS_WIDTH as f32 - margin * 2.0,
            28.0,
            eq_center_y,
        );
        draw_text(
            platform,
            equation_disp,
            Vec2::new(margin, eq_layout.y),
            TextStyle::new(eq_layout.scale, theme.foreground).weight(0.3),
        );
        if self.focused_ui == FocusUi::Equation && self.history_selection.is_none() {
            // draw cursor
            let cursor_x = text_to_pos(
                equation_disp,
                margin,
                eq_layout.scale,
                self.current_eq.cursor,
                FontId::System,
            );
            platform.draw_line(
                Vec2::new(cursor_x, eq_center_y - eq_layout.height * 0.5),
                Vec2::new(cursor_x, eq_center_y + eq_layout.height * 0.5),
                theme.emphasis_0,
                2,
            );
            let cursor_top = eq_center_y - eq_layout.height * 0.5;
            let cursor_bottom = eq_center_y + eq_layout.height * 0.5;
            let cursor_tip_width = 5.0;
            let cursor_tip_height = 8.0;
            platform.draw_polygon(
                &[
                    Vec2::new(cursor_x - cursor_tip_width, cursor_top - cursor_tip_height),
                    Vec2::new(cursor_x + cursor_tip_width, cursor_top - cursor_tip_height),
                    Vec2::new(cursor_x, cursor_top),
                ],
                theme.emphasis_0,
            );
            platform.draw_polygon(
                &[
                    Vec2::new(
                        cursor_x - cursor_tip_width,
                        cursor_bottom + cursor_tip_height,
                    ),
                    Vec2::new(
                        cursor_x + cursor_tip_width,
                        cursor_bottom + cursor_tip_height,
                    ),
                    Vec2::new(cursor_x, cursor_bottom),
                ],
                theme.emphasis_0,
            );
        }

        let result_disp = core::str::from_utf8(&self.current_result[..self.current_result_len])
            .unwrap_or("Invalid UTF-8");
        let result_center_y = 194.0;
        let equals_layout = FittedText::new("=", 10.0, 22.0, 26.0, result_center_y);
        let ans_layout = FittedText::new(
            result_disp,
            10.0,
            CANVAS_WIDTH as f32 - margin * 2.0 - 24.0,
            26.0,
            result_center_y,
        );
        draw_text(
            platform,
            "=",
            Vec2::new(margin, equals_layout.y),
            TextStyle::new(equals_layout.scale, theme.emphasis_2),
        );
        draw_text(
            platform,
            result_disp,
            Vec2::new(margin + 24.0, ans_layout.y),
            TextStyle::new(ans_layout.scale, theme.foreground).weight(0.4),
        );
    }
}

impl IcApp for Calculator {
    fn name(&self) -> &str {
        match self.engine_mode {
            EngineMode::Programmer => "Programmer Calculator",
            EngineMode::Scientific => "Scientific Calculator",
        }
    }

    fn icon(&self) -> crate::app::AppIcon<'_> {
        crate::app::AppIcon::Static(match self.engine_mode {
            EngineMode::Programmer => &graphics::CODE_ICON,
            EngineMode::Scientific => &graphics::SCIENTIFIC_ICON,
        })
    }

    fn color(&self) -> RGB8 {
        match self.engine_mode {
            EngineMode::Programmer => PROGRAMMER_THEME.background,
            EngineMode::Scientific => SCIENTIFIC_THEME.background,
        }
    }

    fn requires_realtime_updates(&self) -> bool {
        false
    }

    fn key_repeats(&self, key: IcKey, ctx: &InputContext) -> bool {
        match self
            .engine
            .get_action(key, ctx.is_shifted(), ctx.is_super())
        {
            Some(
                KeyAction::MoveLeft
                | KeyAction::MoveRight
                | KeyAction::MoveUp
                | KeyAction::MoveDown,
            ) => true,
            // With a history entry selected, backspace deletes the entry;
            // holding it shouldn't wipe out the history one entry at a time.
            Some(KeyAction::Backspace) => self.history_selection.is_none(),
            _ => false,
        }
    }

    fn on_key(&mut self, key: IcKey, ctx: &InputContext) {
        let action = self
            .engine
            .get_action(key, ctx.is_shifted(), ctx.is_super());
        if let Some(act) = action {
            let before = self.current_eq.snapshot();
            self.apply_action(act);
            self.scroll_history_to_selection();
            // A held key's repeats belong to the undo step of its first
            // press, so one undo brings back everything a held backspace
            // deleted.
            if act != KeyAction::Undo && !ctx.repeat {
                self.undo_history
                    .record_if_changed(before, self.current_eq.as_bytes());
            }
        }
    }

    fn update(
        &mut self,
        platform: &mut dyn IcPlatform,
        ctx: &InputContext,
        _audio: &mut AudioEngine,
    ) {
        self.handle_shift_tap(ctx);
        let theme = self.current_theme();
        platform.clear(theme.background);
        self.draw_mode_icon(platform, theme);
        self.draw_history(platform, theme);
        self.draw_editor(platform, theme);
        let result_str =
            core::str::from_utf8(&self.current_result[..self.current_result_len]).unwrap_or("0");
        self.engine.draw_widgets(
            platform,
            result_str,
            self.focused_ui == FocusUi::Widget,
            theme,
        );
    }

    fn on_enter(&mut self, _platform: &mut dyn IcPlatform) {
        self.shift_tap_pending = false;
    }
}

#[cfg(test)]
#[path = "calculator_tests.rs"]
mod tests;
