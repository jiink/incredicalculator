use crate::FIRMWARE_VERSION;
use crate::app::InputContext;
use crate::fonts::{self, FontId};
use crate::input::{IcKey, KeyMode};
use crate::platform::{CANVAS_WIDTH, IcPlatform, SETTINGS_STORAGE_LEN, rgb8_hex};
use crate::text::{HAlign, TextStyle, draw_text_f};
use crate::ui::{MathInput, MathInputMode};
use glam::{IVec2, Vec2};
use rgb::RGB8;

const VISIBLE_ENTRIES: usize = 5;
const ENTRY_HEIGHT: i32 = 31;
const INPUT_CHAR_LIMIT: usize = 10;

#[derive(Clone, Copy)]
enum IntegerSettingKind {
    ScreenTimeout,
}

#[allow(dead_code)]
#[derive(Clone, Copy)]
enum CheckboxSettingKind {
    StickyKeys,
    ShowMemory,
}

#[derive(Clone, Copy)]
enum ChoiceSettingKind {
    KeyMode,
    Font,
}

#[derive(Clone, Copy)]
struct SettingEntry {
    label: &'static str,
    display: SettingDisplay,
}

#[derive(Clone, Copy)]
enum SettingDisplay {
    Integer {
        kind: IntegerSettingKind,
        suffix: &'static str,
        zero_suffix: Option<&'static str>,
    },
    Checkbox {
        kind: CheckboxSettingKind,
    },
    Choice {
        kind: ChoiceSettingKind,
    },
}

enum EntryValue {
    Integer { value: u32, suffix: &'static str },
    Checkbox { checked: bool },
    Choice { label: &'static str },
}

const SETTINGS: [SettingEntry; 4] = [
    SettingEntry {
        label: "Screen timeout",
        display: SettingDisplay::Integer {
            kind: IntegerSettingKind::ScreenTimeout,
            suffix: " sec",
            zero_suffix: Some(" (Never)"),
        },
    },
    SettingEntry {
        label: "Keys",
        display: SettingDisplay::Choice {
            kind: ChoiceSettingKind::KeyMode,
        },
    },
    SettingEntry {
        label: "Font",
        display: SettingDisplay::Choice {
            kind: ChoiceSettingKind::Font,
        },
    },
    SettingEntry {
        label: "Show memory",
        display: SettingDisplay::Checkbox {
            kind: CheckboxSettingKind::ShowMemory,
        },
    },
];

// Bump the trailing digit whenever the stored layout changes, so old blobs are
// ignored instead of being misread.
const STORED_SETTINGS_MAGIC: [u8; 4] = *b"ICS1";

/// The settings that persist between sessions.
#[derive(Clone, Copy, PartialEq, Eq)]
struct StoredSettings {
    screen_timeout_seconds: u32,
    key_mode: KeyMode,
    show_memory: bool,
    font: FontId,
}

const FLAG_SHOW_MEMORY: u8 = 0x10;
const KEY_MODE_MASK: u8 = 0x0F;
// Index into FontId::SELECTABLE. Blobs saved before this existed have it
// clear, which is the default font.
const FONT_MASK: u8 = 0x60;
const FONT_SHIFT: u8 = 5;

impl StoredSettings {
    // Layout: magic (4), screen timeout LE (4), then one byte holding the key
    // mode in the low nibble and flags plus the font index in the high
    // nibble. Blobs saved before those existed have them all clear, so they
    // still decode. Integrity
    // checking is left to the platform's storage.
    fn encode(&self) -> [u8; SETTINGS_STORAGE_LEN] {
        let mut bytes = [0; SETTINGS_STORAGE_LEN];
        bytes[0..4].copy_from_slice(&STORED_SETTINGS_MAGIC);
        bytes[4..8].copy_from_slice(&self.screen_timeout_seconds.to_le_bytes());
        let key_mode = match self.key_mode {
            KeyMode::Normal => 0,
            KeyMode::Sticky => 1,
            KeyMode::Toggle => 2,
        };
        let flags = if self.show_memory {
            FLAG_SHOW_MEMORY
        } else {
            0
        };
        let font = (self.font.to_index() << FONT_SHIFT) & FONT_MASK;
        bytes[8] = key_mode | flags | font;
        bytes
    }

    fn decode(bytes: &[u8; SETTINGS_STORAGE_LEN]) -> Option<Self> {
        if bytes[0..4] != STORED_SETTINGS_MAGIC {
            return None;
        }
        let flags = bytes[8] & !KEY_MODE_MASK & !FONT_MASK;
        if flags & !FLAG_SHOW_MEMORY != 0 {
            return None;
        }
        let font = FontId::from_index((bytes[8] & FONT_MASK) >> FONT_SHIFT)?;
        let key_mode = match bytes[8] & KEY_MODE_MASK {
            0 => KeyMode::Normal,
            1 => KeyMode::Sticky,
            2 => KeyMode::Toggle,
            _ => return None,
        };
        Some(Self {
            screen_timeout_seconds: u32::from_le_bytes(bytes[4..8].try_into().unwrap()),
            key_mode,
            show_memory: flags & FLAG_SHOW_MEMORY != 0,
            font,
        })
    }
}

pub struct SettingsMenu {
    selected_entry: usize,
    first_visible_entry: usize,
    editing_value: bool,
    sticky_keys_enabled: bool,
    key_mode: KeyMode,
    show_memory: bool,
    value_input: MathInput<INPUT_CHAR_LIMIT>,
    /// What the platform currently has stored, or `None` before `load`.
    persisted: Option<StoredSettings>,
}

impl SettingsMenu {
    pub const fn new() -> Self {
        Self {
            selected_entry: 0,
            first_visible_entry: 0,
            editing_value: false,
            sticky_keys_enabled: false,
            key_mode: KeyMode::Toggle,
            show_memory: false,
            value_input: MathInput::new(
                IVec2::new(200, 38),
                IVec2::new(112, 23),
                MathInputMode::Integer,
                4.0,
                5.0,
                RGB8::new(0x30, 0x30, 0x30),
                RGB8::new(0xff, 0xff, 0x00),
                None,
            ),
            persisted: None,
        }
    }

    pub fn key_mode(&self) -> KeyMode {
        self.key_mode
    }

    pub fn show_memory(&self) -> bool {
        self.show_memory
    }

    /// Applies the settings saved by a previous session, if there are any.
    pub fn load(&mut self, platform: &mut dyn IcPlatform) {
        if let Some(stored) = platform
            .load_settings()
            .and_then(|bytes| StoredSettings::decode(&bytes))
        {
            platform.set_screen_timeout_seconds(stored.screen_timeout_seconds);
            self.key_mode = stored.key_mode;
            self.show_memory = stored.show_memory;
            fonts::set_system_font(stored.font);
        }
        self.persisted = Some(self.stored_settings(platform));
    }

    /// Call when leaving the menu: saves the settings only if they changed.
    pub fn close(&mut self, platform: &mut dyn IcPlatform) {
        let current = self.stored_settings(platform);
        if self.persisted != Some(current) {
            platform.save_settings(&current.encode());
            self.persisted = Some(current);
        }
    }

    fn stored_settings(&self, platform: &dyn IcPlatform) -> StoredSettings {
        StoredSettings {
            screen_timeout_seconds: platform.get_screen_timeout_seconds(),
            key_mode: self.key_mode,
            show_memory: self.show_memory,
            font: fonts::system_font(),
        }
    }

    pub fn open(&mut self) {
        self.selected_entry = 0;
        self.first_visible_entry = 0;
        self.editing_value = false;
        self.value_input.clear();
    }

    /// Whether holding `key` repeats it: moving through the list with 8/2,
    /// or the arrows while editing a value.
    pub fn key_repeats(&self, key: IcKey, ctx: &InputContext) -> bool {
        if self.editing_value {
            self.value_input.key_repeats(key, ctx)
        } else {
            matches!(key, IcKey::Num8 | IcKey::Num2)
        }
    }

    pub fn handle_key(
        &mut self,
        key: IcKey,
        ctx: &InputContext,
        platform: &mut dyn IcPlatform,
    ) -> bool {
        if self.editing_value {
            match key {
                IcKey::Equals => {
                    if let Ok(value) = self.value_input.text().parse::<u32>() {
                        if let SettingDisplay::Integer { kind, .. } =
                            SETTINGS[self.selected_entry].display
                        {
                            set_entry_value(kind, value, platform);
                        }
                        self.editing_value = false;
                        self.value_input.clear();
                    }
                }
                _ => {
                    self.value_input.handle_key(key, ctx);
                }
            }
            return false;
        }
        match key {
            IcKey::Num8 if self.selected_entry > 0 => {
                self.selected_entry -= 1;
                self.update_scroll();
            }
            IcKey::Num2 if self.selected_entry + 1 < SETTINGS.len() => {
                self.selected_entry += 1;
                self.update_scroll();
            }
            IcKey::Equals => {
                let entry = SETTINGS[self.selected_entry];
                match entry.display {
                    SettingDisplay::Integer { kind, .. } => {
                        let text = alloc::format!("{}", entry_value(kind, platform));
                        self.value_input
                            .set_text(&text)
                            .expect("u32 setting value fits the integer input");
                        self.editing_value = true;
                    }
                    SettingDisplay::Checkbox { kind } => match kind {
                        CheckboxSettingKind::StickyKeys => {
                            self.sticky_keys_enabled = !self.sticky_keys_enabled;
                        }
                        CheckboxSettingKind::ShowMemory => self.show_memory = !self.show_memory,
                    },
                    SettingDisplay::Choice { kind } => match kind {
                        ChoiceSettingKind::KeyMode => self.key_mode = self.key_mode.next(),
                        ChoiceSettingKind::Font => {
                            fonts::set_system_font(fonts::system_font().next())
                        }
                    },
                }
            }
            IcKey::Backspace => return true,
            _ => {}
        }
        false
    }

    pub fn draw(&mut self, platform: &mut dyn IcPlatform) {
        platform.clear(rgb8_hex(0x000000));
        draw_text_f(
            platform,
            format_args!("Settings"),
            Vec2::new(5.0, 12.0),
            TextStyle::new(6.0, rgb8_hex(0xffffff)),
        );

        let visible_count = SETTINGS.len().min(VISIBLE_ENTRIES);
        for visible_index in 0..visible_count {
            let entry_index = self.first_visible_entry + visible_index;
            let entry = SETTINGS[entry_index];
            let y = 26 + visible_index as i32 * ENTRY_HEIGHT;
            let selected = entry_index == self.selected_entry;
            platform.draw_rectangle_rounded(
                IVec2::new(4, y),
                IVec2::new(316, y + ENTRY_HEIGHT - 3),
                rgb8_hex(if selected { 0xffffff } else { 0x666666 }),
                1,
                Some(rgb8_hex(if selected { 0x303030 } else { 0x111111 })),
                3,
            );
            draw_text_f(
                platform,
                format_args!("{}", entry.label),
                Vec2::new(11.0, (y + 19) as f32),
                TextStyle::new(5.0, rgb8_hex(0xffffff)),
            );

            if selected && self.editing_value {
                self.value_input.pos = IVec2::new(200, y + 2);
                self.value_input.draw(platform, true);
            } else {
                let value = self.resolve_entry_value(entry.display, platform);
                let color = rgb8_hex(if selected { 0xffff00 } else { 0xaaaaaa });
                draw_entry_value(platform, value, y, color);
            }
        }

        draw_text_f(
            platform,
            format_args!("{} / {}", self.selected_entry + 1, SETTINGS.len()),
            Vec2::new(280.0, 204.0),
            TextStyle::new(4.0, rgb8_hex(0xaaaaaa)),
        );
        let instructions = if self.editing_value {
            ""
        } else {
            "8/2: Navigate  =: Edit/Cycle"
        };
        draw_text_f(
            platform,
            format_args!("{}", instructions),
            Vec2::new(5.0, 230.0),
            TextStyle::new(4.0, rgb8_hex(0xffffff)),
        );
        draw_text_f(
            platform,
            format_args!("{}", FIRMWARE_VERSION),
            Vec2::new(CANVAS_WIDTH as f32 - 5.0, 230.0),
            TextStyle::new(4.0, rgb8_hex(0x666666)).align(HAlign::Right),
        );
    }

    fn resolve_entry_value(
        &self,
        display: SettingDisplay,
        platform: &dyn IcPlatform,
    ) -> EntryValue {
        match display {
            SettingDisplay::Integer {
                kind,
                suffix,
                zero_suffix,
            } => {
                let value = entry_value(kind, platform);
                EntryValue::Integer {
                    value,
                    suffix: if value == 0 {
                        zero_suffix.unwrap_or(suffix)
                    } else {
                        suffix
                    },
                }
            }
            SettingDisplay::Checkbox { kind } => EntryValue::Checkbox {
                checked: match kind {
                    CheckboxSettingKind::StickyKeys => self.sticky_keys_enabled,
                    CheckboxSettingKind::ShowMemory => self.show_memory,
                },
            },
            SettingDisplay::Choice { kind } => EntryValue::Choice {
                label: match kind {
                    ChoiceSettingKind::KeyMode => self.key_mode.label(),
                    ChoiceSettingKind::Font => fonts::system_font().label(),
                },
            },
        }
    }

    fn update_scroll(&mut self) {
        if self.selected_entry < self.first_visible_entry {
            self.first_visible_entry = self.selected_entry;
        } else if self.selected_entry >= self.first_visible_entry + VISIBLE_ENTRIES {
            self.first_visible_entry = self.selected_entry + 1 - VISIBLE_ENTRIES;
        }
    }
}

fn draw_entry_value(platform: &mut dyn IcPlatform, value: EntryValue, y: i32, color: RGB8) {
    match value {
        EntryValue::Integer { value, suffix } => {
            draw_text_f(
                platform,
                format_args!("{}{}", value, suffix),
                Vec2::new(205.0, (y + 19) as f32),
                TextStyle::new(5.0, color),
            );
        }
        EntryValue::Choice { label } => {
            draw_text_f(
                platform,
                format_args!("{}", label),
                Vec2::new(205.0, (y + 19) as f32),
                TextStyle::new(5.0, color),
            );
        }
        EntryValue::Checkbox { checked } => {
            let top_left = IVec2::new(294, y + 7);
            let bottom_right = top_left + IVec2::new(16, 16);
            platform.draw_rectangle(top_left, bottom_right, color, 1, None);
            if checked {
                platform.draw_line(
                    Vec2::new(297.0, (y + 15) as f32),
                    Vec2::new(301.0, (y + 19) as f32),
                    color,
                    2,
                );
                platform.draw_line(
                    Vec2::new(301.0, (y + 19) as f32),
                    Vec2::new(308.0, (y + 10) as f32),
                    color,
                    2,
                );
            }
        }
    }
}

fn entry_value(kind: IntegerSettingKind, platform: &dyn IcPlatform) -> u32 {
    match kind {
        IntegerSettingKind::ScreenTimeout => platform.get_screen_timeout_seconds(),
    }
}

fn set_entry_value(kind: IntegerSettingKind, value: u32, platform: &mut dyn IcPlatform) {
    match kind {
        IntegerSettingKind::ScreenTimeout => platform.set_screen_timeout_seconds(value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_settings_round_trip() {
        for show_memory in [false, true] {
            let settings = StoredSettings {
                screen_timeout_seconds: 300,
                key_mode: KeyMode::Sticky,
                show_memory,
                font: FontId::Classic,
            };
            assert!(StoredSettings::decode(&settings.encode()) == Some(settings));
        }
    }

    #[test]
    fn blob_saved_before_flags_still_decodes() {
        let mut bytes = [0; SETTINGS_STORAGE_LEN];
        bytes[0..4].copy_from_slice(&STORED_SETTINGS_MAGIC);
        bytes[4..8].copy_from_slice(&120u32.to_le_bytes());
        bytes[8] = 2;
        let decoded = StoredSettings::decode(&bytes).unwrap();
        assert!(decoded.key_mode == KeyMode::Toggle);
        assert!(!decoded.show_memory);
    }

    #[test]
    fn unknown_flags_are_rejected() {
        let mut bytes = StoredSettings {
            screen_timeout_seconds: 120,
            key_mode: KeyMode::Normal,
            show_memory: false,
            font: FontId::Futural,
        }
        .encode();
        bytes[8] |= 0x80;
        assert!(StoredSettings::decode(&bytes).is_none());
    }
}
