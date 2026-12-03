//! Taleeq Universal Language Engine.
//!
//! Language packs are plain UTF-8 `key = value` files. The engine deliberately
//! has no allocator and no filesystem dependency, so the same parser runs in
//! the UEFI loader, the HUR kernel, userland and the desktop environment.
//!
//! Core packs are embedded for early boot. Additional packs can be registered
//! at runtime with [`Locale::from_static`] after the VFS mounts
//! `/usr/share/taleeq/locales`; no code changes or recompilation are required.

#![no_std]

use core::str;

/// Embedded English pack (also the fallback for every other language).
pub const ENGLISH: &[u8] = include_bytes!("../../../assets/locales/en.lang");
/// Embedded Arabic pack.
pub const ARABIC: &[u8] = include_bytes!("../../../assets/locales/ar.lang");

/// Text direction for BiDi-aware layout.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Direction {
    Ltr,
    Rtl,
}

impl Direction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ltr => "ltr",
            Self::Rtl => "rtl",
        }
    }
}

/// A parsed language pack.
///
/// The pack is parsed lazily: lookup walks the text, which keeps the structure
/// tiny and makes hot-reloading a pack a matter of swapping one slice.
#[derive(Clone, Copy)]
pub struct Locale {
    pack: &'static [u8],
    fallback: &'static [u8],
}

impl Locale {
    /// Builds a locale from two static packs.
    pub const fn from_static(pack: &'static [u8], fallback: &'static [u8]) -> Self {
        Self { pack, fallback }
    }

    /// English, with no fallback chain.
    pub const fn english() -> Self {
        Self::from_static(ENGLISH, ENGLISH)
    }

    /// Arabic, falling back to English for missing keys.
    pub const fn arabic() -> Self {
        Self::from_static(ARABIC, ENGLISH)
    }

    /// Selects an embedded pack by BCP-47-ish code (`en`, `en-US`, `ar`, `ar-EG`).
    pub fn for_code(code: &str) -> Option<Self> {
        let primary = code.split(['-', '_']).next().unwrap_or(code);
        match primary {
            "en" => Some(Self::english()),
            "ar" => Some(Self::arabic()),
            _ => None,
        }
    }

    /// The active pack bytes.
    pub const fn pack(&self) -> &'static [u8] {
        self.pack
    }

    /// Pack metadata such as `code`, `name` or `direction`.
    pub fn meta(&self, key: &str) -> Option<&'static str> {
        lookup(self.pack, key).or_else(|| lookup(self.fallback, key))
    }

    /// The pack language code.
    pub fn code(&self) -> &'static str {
        self.meta("code").unwrap_or("en")
    }

    /// The language name in that language.
    pub fn native_name(&self) -> &'static str {
        self.meta("native_name").unwrap_or("English")
    }

    /// Layout direction declared by the pack.
    pub fn direction(&self) -> Direction {
        match self.meta("direction") {
            Some("rtl") => Direction::Rtl,
            _ => Direction::Ltr,
        }
    }

    /// Looks up a UI string with English fallback.
    ///
    /// Missing keys return the key itself instead of panicking, so a partially
    /// translated pack can never take down the boot path.
    pub fn get<'a>(&self, key: &'a str) -> &'a str {
        lookup(self.pack, key)
            .or_else(|| lookup(self.fallback, key))
            .unwrap_or(key)
    }
}

/// Looks up `key` in a raw pack, returning the exact declared spelling.
pub fn lookup(pack: &'static [u8], key: &str) -> Option<&'static str> {
    let text = str::from_utf8(pack).ok()?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty()
            || line.starts_with('#')
            || line.starts_with(';')
            || line.starts_with('[')
        {
            continue;
        }
        let Some((candidate, value)) = line.split_once('=') else {
            continue;
        };
        if candidate.trim() == key {
            return Some(value.trim());
        }
    }
    None
}
