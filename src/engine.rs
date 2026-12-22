#![allow(dead_code)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

pub const APP_BRAND_NAME: &str = "KeySwitch";
pub const APP_VERSION: &str = "3.0";
pub const APP_AUTHOR: &str = "KeySwitch";

pub const DEFAULT_MIN_MIDWORD_LEN: usize = 4;
pub const DEFAULT_MAX_THRESHOLD: usize = 8;
pub const NOTIFIER_DEFAULT_OPACITY: f32 = 0.92;
pub const NOTIFIER_DISPLAY_INTERVAL_MS: f32 = 2600.0;
pub const ENG_TRIM_END: &[char] = &['.', ',', ';', ':', '!', '?', ' '];
pub const THAI_TRIM_END: &[char] = &['ๆ', 'ฯ', '.', ',', ';', ':', '!', '?', ' '];

pub const EMBEDDED_ENG_DICT: &str = include_str!("../dict/eng.txt");
pub const EMBEDDED_THAI_DICT: &str = include_str!("../dict/thai.txt");
pub const EMBEDDED_USER_EN: &str = include_str!("../dict/user.en.txt");
pub const EMBEDDED_USER_TH: &str = include_str!("../dict/user.th.txt");

const COMMON_SHORT_EN: &[&str] = &[
    "am", "an", "as", "at", "be", "by", "do", "go", "he", "hi", "if", "in", "is", "it", "me", "my",
    "no", "of", "ok", "on", "or", "so", "to", "up", "us", "we",
];

const COMMON_MODERN_EN: &[&str] = &[
    "discord", "youtube", "github", "chatgpt", "facebook", "instagram", "tiktok", "spotify",
    "netflix", "vscode", "rust", "docker", "typescript", "javascript", "valorant", "roblox",
    "minecraft", "reddit", "twitter", "gmail", "logout", "wifi", "bluetooth", "iphone", "android",
    "deploy", "npm", "git", "sql", "api", "json", "html", "css", "http", "https", "url", "app",
    "apps", "uninstall", "restart", "shutdown", "figma", "canva", "shopee", "lazada", "prompt",
    "claude", "openai", "username", "keyswitch", "sudo", "cursor", "antigravity", "gemini",
    "supabase", "vercel", "netlify", "firebase", "cloudflare", "tailwind", "nextjs", "nodejs",
    "golang", "kotlin", "flutter", "ubuntu", "kubernetes", "terraform", "graphql", "oauth",
    "regex", "async", "await", "mutex", "struct", "cargo", "localhost", "frontend", "backend",
    "fullstack", "webhook", "markdown", "refactor", "workflow", "sandbox", "tooltip", "checkbox",
    "dropdown", "autostart", "clipboard", "esports", "podcast", "emoji", "avatar", "unmute",
    "unban", "webcam", "headset", "mousepad", "router", "modem", "torrent", "bitrate", "ffmpeg",
    "anime", "manga", "cosplay", "meme", "memes", "vlog", "diff", "func", "repo", "stash",
    "rebase", "lint", "vpn", "dns", "ssl", "ssh", "cli", "gui", "ide", "llm", "cpu", "ram",
    "ssd", "usb", "fps", "afk", "obs", "pdf", "zip", "exe", "apk", "png", "jpg", "svg", "gif",
    "twitch", "steam", "nvidia", "slack", "notion", "zoom", "chrome",
];

pub fn is_sane_user_word_en(w: &str) -> bool {
    let len = w.len();
    if !(4..=24).contains(&len) || !w.bytes().all(|b| b.is_ascii_alphabetic()) {
        return false;
    }
    let mut prev = 0u8;
    let mut run = 0u8;
    let mut has_vowel = false;
    let mut counts = [0u8; 26];
    for b in w.bytes() {
        let lb = b.to_ascii_lowercase();
        if lb == prev {
            run += 1;
            if run >= 3 {
                return false;
            }
        } else {
            prev = lb;
            run = 1;
        }
        if matches!(lb, b'a' | b'e' | b'i' | b'o' | b'u' | b'y') {
            has_vowel = true;
        }
        counts[(lb - b'a') as usize] += 1;
    }
    if !has_vowel {
        return false;
    }
    if len >= 6 && counts.iter().any(|&c| (c as usize) > len / 2) {
        return false;
    }
    true
}

pub fn is_sane_user_word_th(w: &str) -> bool {
    let len = w.chars().count();
    if !(2..=24).contains(&len) || !has_valid_thai_sequence(w) || w.contains('ๅ') {
        return false;
    }
    let mut chars = w.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    let fu = first as u32;
    if !((0x0E01..=0x0E2E).contains(&fu) || (0x0E40..=0x0E44).contains(&fu)) {
        return false;
    }
    let mut has_consonant = (0x0E01..=0x0E2E).contains(&fu);
    let mut prev = first;
    let mut run = 1u8;
    for c in chars {
        if (0x0E01..=0x0E2E).contains(&(c as u32)) {
            has_consonant = true;
        }
        if c == prev {
            run += 1;
            if run >= 4 {
                return false;
            }
        } else {
            prev = c;
            run = 1;
        }
    }
    has_consonant
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    English,
    Thai,
}

impl Language {
    pub fn opposite(self) -> Self {
        match self {
            Language::English => Language::Thai,
            Language::Thai => Language::English,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CorrectionMode {
    Disabled = 0,
    Offline = 1,
    Online = 2,
}

impl CorrectionMode {
    pub fn label(self, thai_ui: bool) -> &'static str {
        match (self, thai_ui) {
            (CorrectionMode::Online, false) => "Auto Mode",
            (CorrectionMode::Offline, false) => "Manual Mode",
            (CorrectionMode::Disabled, false) => "Disabled",
            (CorrectionMode::Online, true) => "แก้ไขอัตโนมัติ",
            (CorrectionMode::Offline, true) => "แก้ไขโดยผู้ใช้",
            (CorrectionMode::Disabled, true) => "ไม่ใช้งาน",
        }
    }
}

pub fn is_thai_vowel_char(c: char) -> bool {
    let u = c as u32;
    (0x0E40..=0x0E44).contains(&u)
        || u == 0x0E31
        || (0x0E34..=0x0E3A).contains(&u)
        || u == 0x0E47
        || u == 0x0E4D
        || u == 0x0E30
        || u == 0x0E32
        || u == 0x0E33
        || u == 0x0E45
}

pub fn is_thai_tone_char(c: char) -> bool {
    (0x0E48..=0x0E4B).contains(&(c as u32))
}

const US_TO_THAI_PAIRS: &[(char, char)] = &[
    ('`', '_'),
    ('1', 'ๅ'),
    ('2', '/'),
    ('3', '-'),
    ('4', 'ภ'),
    ('5', 'ถ'),
    ('6', 'ุ'),
    ('7', 'ึ'),
    ('8', 'ค'),
    ('9', 'ต'),
    ('0', 'จ'),
    ('-', 'ข'),
    ('=', 'ช'),
    ('~', '%'),
    ('!', '+'),
    ('@', '๑'),
    ('#', '๒'),
    ('$', '๓'),
    ('%', '๔'),
    ('^', 'ู'),
    ('&', '฿'),
    ('*', '๕'),
    ('(', '๖'),
    (')', '๗'),
    ('_', '๘'),
    ('+', '๙'),
    ('q', 'ๆ'),
    ('w', 'ไ'),
    ('e', 'ำ'),
    ('r', 'พ'),
    ('t', 'ะ'),
    ('y', 'ั'),
    ('u', 'ี'),
    ('i', 'ร'),
    ('o', 'น'),
    ('p', 'ย'),
    ('[', 'บ'),
    (']', 'ล'),
    ('\\', 'ฃ'),
    ('Q', '๐'),
    ('W', '"'),
    ('E', 'ฎ'),
    ('R', 'ฑ'),
    ('T', 'ธ'),
    ('Y', 'ํ'),
    ('U', '๊'),
    ('I', 'ณ'),
    ('O', 'ฯ'),
    ('P', 'ญ'),
    ('{', 'ฐ'),
    ('}', ','),
    ('|', 'ฅ'),
    ('a', 'ฟ'),
    ('s', 'ห'),
    ('d', 'ก'),
    ('f', 'ด'),
    ('g', 'เ'),
    ('h', '้'),
    ('j', '่'),
    ('k', 'า'),
    ('l', 'ส'),
    (';', 'ว'),
    ('\'', 'ง'),
    ('A', 'ฤ'),
    ('S', 'ฆ'),
    ('D', 'ฏ'),
    ('F', 'โ'),
    ('G', 'ฌ'),
    ('H', '็'),
    ('J', '๋'),
    ('K', 'ษ'),
    ('L', 'ศ'),
    (':', 'ซ'),
    ('"', '.'),
    ('z', 'ผ'),
    ('x', 'ป'),
    ('c', 'แ'),
    ('v', 'อ'),
    ('b', 'ิ'),
    ('n', 'ื'),
    ('m', 'ท'),
    (',', 'ม'),
    ('.', 'ใ'),
    ('/', 'ฝ'),
    ('Z', '('),
    ('X', ')'),
    ('C', 'ฉ'),
    ('V', 'ฮ'),
    ('B', 'ฺ'),
    ('N', '์'),
    ('M', '?'),
    ('<', 'ฒ'),
    ('>', 'ฬ'),
    ('?', 'ฦ'),
];

const US_TO_THAI_LUT: [char; 128] = build_us_to_thai_lut();
const THAI_TO_US_LUT: [char; 128] = build_thai_to_us_lut();
const THAI_ASCII_TO_US_LUT: [char; 128] = build_thai_ascii_to_us_lut();

const fn build_us_to_thai_lut() -> [char; 128] {
    let mut lut = ['\0'; 128];
    let mut i = 0;
    while i < 128 {
        lut[i] = (i as u8) as char;
        i += 1;
    }
    let mut j = 0;
    while j < US_TO_THAI_PAIRS.len() {
        let (en, th) = US_TO_THAI_PAIRS[j];
        let code = en as usize;
        if code < 128 {
            lut[code] = th;
        }
        j += 1;
    }
    lut
}

const fn build_thai_to_us_lut() -> [char; 128] {
    let mut lut = ['\0'; 128];
    let mut i = 0;
    while i < 128 {
        if let Some(c) = char::from_u32(0x0E00 + (i as u32)) {
            lut[i] = c;
        }
        i += 1;
    }
    let mut j = US_TO_THAI_PAIRS.len();
    while j > 0 {
        j -= 1;
        let (en, th) = US_TO_THAI_PAIRS[j];
        let code = th as usize;
        if code >= 0x0E00 && code <= 0x0E7F {
            lut[code - 0x0E00] = en;
        }
    }
    lut
}

const fn build_thai_ascii_to_us_lut() -> [char; 128] {
    let mut lut = ['\0'; 128];
    let mut i = 0;
    while i < 128 {
        lut[i] = (i as u8) as char;
        i += 1;
    }
    let mut j = US_TO_THAI_PAIRS.len();
    while j > 0 {
        j -= 1;
        let (en, th) = US_TO_THAI_PAIRS[j];
        let code = th as usize;
        if code < 128 {
            lut[code] = en;
        }
    }
    lut
}

#[inline]
pub fn us_to_thai_char(c: char) -> char {
    let u = c as usize;
    if u < 128 {
        US_TO_THAI_LUT[u]
    } else {
        c
    }
}

#[inline]
pub fn thai_to_us_char(c: char) -> char {
    let u = c as usize;
    if u >= 0x0E00 && u <= 0x0E7F {
        THAI_TO_US_LUT[u - 0x0E00]
    } else if u < 128 {
        THAI_ASCII_TO_US_LUT[u]
    } else {
        c
    }
}

#[inline]
fn is_thai_combining_mark(u: u32) -> bool {
    u == 0x0E31 || (0x0E34..=0x0E3A).contains(&u) || (0x0E47..=0x0E4E).contains(&u)
}

#[inline]
fn is_thai_above_below_vowel(u: u32) -> bool {
    u == 0x0E31 || (0x0E34..=0x0E3A).contains(&u) || u == 0x0E47
}

pub fn has_valid_thai_sequence(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if is_thai_combining_mark(first as u32) {
        return false;
    }
    let mut prev_u = first as u32;
    for c in chars {
        let u = c as u32;
        if (0x0E48..=0x0E4B).contains(&prev_u) && (0x0E48..=0x0E4B).contains(&u) {
            return false;
        }
        if is_thai_above_below_vowel(prev_u) && is_thai_above_below_vowel(u) {
            return false;
        }
        prev_u = u;
    }
    true
}

#[inline]
pub fn strip_surrounding_punct(s: &str) -> &str {
    s.trim_start_matches(['(', '[', '{', '"', '\'', '“', '‘'])
        .trim_end_matches([
            '.', ',', ';', ':', '!', '?', ')', ']', '}', '"', '\'', '”', '’', 'ๆ', 'ฯ',
        ])
}

#[inline]
pub fn convert_char_language(c: char) -> char {
    if (c as u32) >= 0x0E00 && (c as u32) <= 0x0E7F {
        thai_to_us_char(c)
    } else {
        let mapped = us_to_thai_char(c);
        if mapped != c {
            mapped
        } else {
            thai_to_us_char(c)
        }
    }
}

pub fn is_all_caps_ascii_word(s: &str) -> bool {
    let mut upper = 0usize;
    for b in s.bytes() {
        if b.is_ascii_lowercase() {
            return false;
        }
        if b.is_ascii_uppercase() {
            upper += 1;
        }
    }
    upper >= 2
}

pub fn convert_string_language(s: &str) -> String {
    s.chars().map(convert_char_language).collect()
}

pub fn convert_string_language_smart(s: &str, smart_caps: bool) -> String {
    if smart_caps
        && !s.chars().any(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c))
        && is_all_caps_ascii_word(s)
    {
        return s
            .chars()
            .map(|c| {
                let low = c.to_ascii_lowercase();
                let mapped = us_to_thai_char(low);
                if mapped != low {
                    mapped
                } else {
                    convert_char_language(c)
                }
            })
            .collect();
    }
    convert_string_language(s)
}

const EN_GOOD_BIGRAMS: &[[u8; 2]] = &[
    *b"th", *b"he", *b"in", *b"er", *b"an", *b"re", *b"on", *b"at", *b"en", *b"nd", *b"ti",
    *b"es", *b"or", *b"te", *b"of", *b"ed", *b"is", *b"it", *b"al", *b"ar", *b"st", *b"to",
    *b"nt", *b"ng", *b"se", *b"ha", *b"as", *b"ou", *b"io", *b"le", *b"ve", *b"co", *b"me",
    *b"de", *b"hi", *b"ri", *b"ro", *b"ic", *b"ne", *b"ea", *b"ra", *b"ce", *b"li", *b"ch",
    *b"ll", *b"be", *b"ma", *b"si", *b"om", *b"ur", *b"di", *b"sc", *b"rd", *b"sh", *b"pr",
    *b"tr", *b"pl", *b"cl", *b"gr", *b"cr", *b"br", *b"dr", *b"fr",
];

const EN_BAD_BIGRAMS: &[[u8; 2]] = &[
    *b"qx", *b"qz", *b"xq", *b"zq", *b"jq", *b"vx", *b"wx", *b"qp", *b"kd", *b"dq", *b"pz",
];

const TH_GOOD_BIGRAMS: &[(char, char)] = &[
    ('ส', 'ว'), ('ว', 'ั'), ('ส', 'ด'), ('ด', 'ี'), ('ก', 'า'), ('า', 'ร'), ('ร', 'ะ'),
    ('จ', 'ะ'), ('ไ', 'ม'), ('ม', '่'), ('ไ', 'ด'), ('ด', '้'), ('เ', 'ป'), ('ป', '็'),
    ('ท', 'ี'), ('ี', '่'), ('ข', 'อ'), ('อ', 'ง'), ('แ', 'ล'), ('ล', '้'), ('้', 'ว'),
    ('ค', 'ว'), ('ว', 'า'), ('า', 'ม'), ('อ', 'ย'), ('ย', 'ู'), ('ค', 'น'), ('ท', 'ำ'),
    ('น', 'า'), ('า', 'น'), ('ม', 'า'), ('า', 'ก'), ('ไ', 'ป'), ('ก', 'ร'), ('ป', 'ร'),
    ('ค', 'ร'), ('ต', 'ร'), ('พ', 'ร'), ('ก', 'ล'), ('ค', 'ล'), ('ใ', 'ห'), ('ห', '้'),
    ('น', 'ี'), ('น', 'ั'), ('น', 'ะ'), ('ร', 'ั'), ('ั', 'บ'), ('ค', 'ะ'), ('ค', '่'),
];

pub fn en_bigram_score(s: &str) -> i32 {
    let mut bytes = [0u8; 64];
    let mut n = 0usize;
    let mut vowels = 0i32;
    for b in s.bytes() {
        if !b.is_ascii() {
            return -20;
        }
        let lb = b.to_ascii_lowercase();
        if lb.is_ascii_alphabetic() {
            if matches!(lb, b'a' | b'e' | b'i' | b'o' | b'u' | b'y') {
                vowels += 1;
            }
            if n < 64 {
                bytes[n] = lb;
                n += 1;
            }
        }
    }
    if n < 2 {
        return 0;
    }
    let mut score = if vowels == 0 { -12 } else { 4 };
    for pair in bytes[..n].windows(2) {
        let p = [pair[0], pair[1]];
        if EN_GOOD_BIGRAMS.contains(&p) {
            score += 4;
        } else if EN_BAD_BIGRAMS.contains(&p) {
            score -= 5;
        }
    }
    score
}

pub fn thai_bigram_score(s: &str) -> i32 {
    if s.is_empty() || !has_valid_thai_sequence(s) {
        return -20;
    }
    let mut score = 6i32;
    let mut prev: Option<char> = None;
    let mut rare_shifted = 0i32;
    let mut thai_count = 0i32;
    for c in s.chars() {
        let u = c as u32;
        if (0x0E01..=0x0E5B).contains(&u) {
            thai_count += 1;
            if matches!(
                c,
                '็' | 'ฎ' | 'ฏ' | 'ฑ' | 'ฒ' | 'ฆ' | 'ฌ' | 'ญ' | 'ษ' | 'ฯ' | 'ฤ' | 'ฦ' | 'ฮ' | 'ฬ'
            ) {
                rare_shifted += 1;
            }
        }
        if let Some(p) = prev {
            if TH_GOOD_BIGRAMS.contains(&(p, c)) {
                score += 4;
            }
        }
        prev = Some(c);
    }
    if thai_count == 0 {
        return -20;
    }
    score - rare_shifted * 5
}

pub fn map_keystroke_to_both(c: char, _active_lang: Language) -> (char, char) {
    if (c as u32) >= 0x0E00 && (c as u32) <= 0x0E7F {
        (thai_to_us_char(c), c)
    } else {
        (c, us_to_thai_char(c))
    }
}

pub fn vk_to_us_char_for_lang(
    vk: u32,
    shift: bool,
    caps_lock: bool,
    active_lang: Language,
    smart_caps: bool,
) -> Option<char> {
    let eff_caps = if smart_caps && active_lang == Language::Thai {
        false
    } else {
        caps_lock
    };
    vk_to_us_char(vk, shift, eff_caps)
}

pub fn vk_to_us_char(vk: u32, shift: bool, caps_lock: bool) -> Option<char> {
    let upper = shift ^ caps_lock;
    match vk {
        0x41..=0x5A => {
            let base = (b'a' + (vk as u8 - 0x41)) as char;
            Some(if upper {
                base.to_ascii_uppercase()
            } else {
                base
            })
        }
        0x30 => Some(if shift { ')' } else { '0' }),
        0x31 => Some(if shift { '!' } else { '1' }),
        0x32 => Some(if shift { '@' } else { '2' }),
        0x33 => Some(if shift { '#' } else { '3' }),
        0x34 => Some(if shift { '$' } else { '4' }),
        0x35 => Some(if shift { '%' } else { '5' }),
        0x36 => Some(if shift { '^' } else { '6' }),
        0x37 => Some(if shift { '&' } else { '7' }),
        0x38 => Some(if shift { '*' } else { '8' }),
        0x39 => Some(if shift { '(' } else { '9' }),
        0xBA => Some(if shift { ':' } else { ';' }),
        0xBB => Some(if shift { '+' } else { '=' }),
        0xBC => Some(if shift { '<' } else { ',' }),
        0xBD => Some(if shift { '_' } else { '-' }),
        0xBE => Some(if shift { '>' } else { '.' }),
        0xBF => Some(if shift { '?' } else { '/' }),
        0xC0 => Some(if shift { '~' } else { '`' }),
        0xDB => Some(if shift { '{' } else { '[' }),
        0xDC => Some(if shift { '|' } else { '\\' }),
        0xDD => Some(if shift { '}' } else { ']' }),
        0xDE => Some(if shift { '"' } else { '\'' }),
        _ => None,
    }
}

#[derive(Debug, Clone, Default)]
pub struct FilterEval {
    pub is_exact_match: bool,
    pub is_close_match: bool,
    pub is_close_prefix_match: bool,
}

pub struct WordDictFilter {
    pub language: Language,
    pub user_words: BTreeSet<String>,
    arena: String,
    entries: Vec<(u32, u16)>,
    pub buffer: String,
}

impl WordDictFilter {
    pub fn new(language: Language, base_words: Vec<String>, user_words: Vec<String>) -> Self {
        let mut filter = Self {
            language,
            user_words: BTreeSet::new(),
            arena: String::new(),
            entries: Vec::new(),
            buffer: String::with_capacity(32),
        };
        filter.rebuild(base_words, user_words);
        filter
    }

    #[inline]
    fn entry_str(&self, off: u32, len: u16) -> &str {
        let s = off as usize;
        &self.arena[s..s + len as usize]
    }

    pub fn rebuild(&mut self, base_words: Vec<String>, user_words: Vec<String>) {
        self.user_words.clear();
        self.arena.clear();
        self.entries.clear();

        let mut all: Vec<String> = Vec::with_capacity(
            base_words.len() + user_words.len() + COMMON_SHORT_EN.len() + COMMON_MODERN_EN.len(),
        );
        for w in base_words {
            let trimmed = w.trim().to_lowercase();
            if !trimmed.is_empty() && trimmed.len() <= u16::MAX as usize {
                all.push(trimmed);
            }
        }
        if self.language == Language::English {
            for &short_w in COMMON_SHORT_EN.iter().chain(COMMON_MODERN_EN.iter()) {
                all.push(short_w.to_string());
            }
        }
        for w in user_words {
            let trimmed = w.trim().to_lowercase();
            let valid = match self.language {
                Language::English => is_sane_user_word_en(&trimmed),
                Language::Thai => is_sane_user_word_th(&trimmed),
            };
            if valid && trimmed.len() <= u16::MAX as usize {
                all.push(trimmed.clone());
                self.user_words.insert(trimmed);
            }
        }

        all.sort_unstable();
        all.dedup();

        let total_bytes: usize = all.iter().map(|s| s.len()).sum();
        self.arena.reserve_exact(total_bytes);
        self.entries.reserve_exact(all.len());
        for w in all {
            let off = self.arena.len() as u32;
            let len = w.len() as u16;
            self.arena.push_str(&w);
            self.entries.push((off, len));
        }
    }

    #[inline]
    pub fn contains_word(&self, w: &str) -> bool {
        self.entries
            .binary_search_by(|&(off, len)| self.entry_str(off, len).cmp(w))
            .is_ok()
    }

    pub fn add_user_word(&mut self, word: &str) -> bool {
        let trimmed = word.trim().to_lowercase();
        if trimmed.is_empty() || trimmed.len() > u16::MAX as usize {
            return false;
        }
        match self
            .entries
            .binary_search_by(|&(off, len)| self.entry_str(off, len).cmp(trimmed.as_str()))
        {
            Ok(_) => false,
            Err(pos) => {
                let off = self.arena.len() as u32;
                let len = trimmed.len() as u16;
                self.arena.push_str(&trimmed);
                self.entries.insert(pos, (off, len));
                self.user_words.insert(trimmed);
                true
            }
        }
    }

    #[inline]
    pub fn contains_lower(&self, s: &str) -> bool {
        if !s.bytes().any(|b| b.is_ascii_uppercase()) {
            return self.contains_word(s);
        }
        if s.len() <= 128 {
            let mut buf = [0u8; 128];
            for (i, &b) in s.as_bytes().iter().enumerate() {
                buf[i] = b.to_ascii_lowercase();
            }
            if let Ok(lower) = std::str::from_utf8(&buf[..s.len()]) {
                return self.contains_word(lower);
            }
        }
        self.contains_word(&s.to_ascii_lowercase())
    }

    pub fn clear_buffer(&mut self) {
        self.buffer.clear();
    }

    pub fn has_prefix(&self, prefix: &str) -> bool {
        if prefix.is_empty() {
            return false;
        }
        if !prefix.bytes().any(|b| b.is_ascii_uppercase()) {
            return self.has_prefix_lower(prefix);
        }
        if prefix.len() <= 128 {
            let mut buf = [0u8; 128];
            for (i, &b) in prefix.as_bytes().iter().enumerate() {
                buf[i] = b.to_ascii_lowercase();
            }
            if let Ok(lower) = std::str::from_utf8(&buf[..prefix.len()]) {
                return self.has_prefix_lower(lower);
            }
        }
        let lower = prefix.to_lowercase();
        self.has_prefix_lower(&lower)
    }

    #[inline]
    fn has_prefix_lower(&self, lower: &str) -> bool {
        let idx = self
            .entries
            .partition_point(|&(off, len)| self.entry_str(off, len) < lower);
        if let Some(&(off, len)) = self.entries.get(idx) {
            self.entry_str(off, len).starts_with(lower)
        } else {
            false
        }
    }

    pub fn try_compose(&self, s: &str) -> bool {
        let mut offsets = [0usize; 129];
        let Some(n) = collect_char_offsets(s, &mut offsets) else {
            return false;
        };
        let mut memo = [0u8; 129];
        self.try_compose_from(s, &offsets[..=n], 0, &mut memo)
    }

    fn try_compose_from(
        &self,
        s: &str,
        offsets: &[usize],
        idx: usize,
        memo: &mut [u8; 129],
    ) -> bool {
        let n = offsets.len() - 1;
        if idx == n {
            return true;
        }
        if memo[idx] != 0 {
            return memo[idx] == 1;
        }
        let max_end = (idx + 24).min(n);
        for end in (idx + 1..=max_end).rev() {
            let sub = &s[offsets[idx]..offsets[end]];
            if self.contains_word(sub) && self.try_compose_from(s, offsets, end, memo) {
                memo[idx] = 1;
                return true;
            }
        }
        memo[idx] = 2;
        false
    }

    pub fn try_compose_prefix(&self, s: &str) -> bool {
        let mut offsets = [0usize; 129];
        let Some(n) = collect_char_offsets(s, &mut offsets) else {
            return false;
        };
        let mut memo = [0u8; 129];
        self.try_compose_prefix_from(s, &offsets[..=n], 0, &mut memo)
    }

    fn try_compose_prefix_from(
        &self,
        s: &str,
        offsets: &[usize],
        idx: usize,
        memo: &mut [u8; 129],
    ) -> bool {
        let n = offsets.len() - 1;
        if idx == n {
            return true;
        }
        if memo[idx] != 0 {
            return memo[idx] == 1;
        }
        let tail = &s[offsets[idx]..offsets[n]];
        if self.contains_word(tail) || self.has_prefix_lower(tail) {
            memo[idx] = 1;
            return true;
        }
        let max_end = (idx + 24).min(n);
        for end in (idx + 1..max_end).rev() {
            let sub = &s[offsets[idx]..offsets[end]];
            if self.contains_word(sub)
                && self.try_compose_prefix_from(s, offsets, end, memo)
            {
                memo[idx] = 1;
                return true;
            }
        }
        memo[idx] = 2;
        false
    }

    pub fn evaluate(&self) -> FilterEval {
        self.evaluate_mode(false)
    }

    pub fn evaluate_mode(&self, prefix_only: bool) -> FilterEval {
        let trimmed = strip_leading_open_bracket(&self.buffer);
        if trimmed.is_empty() {
            return FilterEval::default();
        }
        if !trimmed.bytes().any(|b| b.is_ascii_uppercase()) {
            return self.eval_normalized(trimmed, prefix_only);
        }
        if trimmed.len() <= 192 {
            let mut buf = [0u8; 192];
            for (i, &b) in trimmed.as_bytes().iter().enumerate() {
                buf[i] = b.to_ascii_lowercase();
            }
            if let Ok(lower) = std::str::from_utf8(&buf[..trimmed.len()]) {
                return self.eval_normalized(lower, prefix_only);
            }
        }
        let lower = trimmed.to_lowercase();
        self.eval_normalized(&lower, prefix_only)
    }

    fn eval_normalized(&self, norm: &str, prefix_only: bool) -> FilterEval {
        let char_len = norm.chars().count();
        if char_len == 0 {
            return FilterEval::default();
        }
        if self.contains_word(norm)
            || (self.language == Language::Thai && char_len >= 4 && self.try_compose(norm))
        {
            return FilterEval {
                is_exact_match: true,
                is_close_match: true,
                is_close_prefix_match: true,
            };
        }
        if prefix_only
            && (self.has_prefix_lower(norm)
                || (self.language == Language::Thai && self.try_compose_prefix(norm)))
        {
            return FilterEval {
                is_exact_match: false,
                is_close_match: false,
                is_close_prefix_match: true,
            };
        }
        FilterEval::default()
    }
}

fn collect_char_offsets(s: &str, offsets: &mut [usize; 129]) -> Option<usize> {
    let mut n = 0usize;
    for (byte_idx, _) in s.char_indices() {
        if n >= 128 {
            return None;
        }
        offsets[n] = byte_idx;
        n += 1;
    }
    if n == 0 {
        return None;
    }
    offsets[n] = s.len();
    Some(n)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationKind {
    AutoCorrection,
    ManualCorrection,
    NewWordLearned,
    Status,
}

impl NotificationKind {
    pub fn title(self, thai_ui: bool) -> &'static str {
        match (self, thai_ui) {
            (NotificationKind::AutoCorrection, false) => "KeySwitch — Auto Switched",
            (NotificationKind::ManualCorrection, false) => "KeySwitch — Manual Switch",
            (NotificationKind::NewWordLearned, false) => "KeySwitch — Learned Word",
            (NotificationKind::Status, false) => "KeySwitch — Status",
            (NotificationKind::AutoCorrection, true) => "KeySwitch — เปลี่ยนภาษาอัตโนมัติ",
            (NotificationKind::ManualCorrection, true) => "KeySwitch — เปลี่ยนภาษาด้วยตนเอง",
            (NotificationKind::NewWordLearned, true) => "KeySwitch — เรียนรู้คำใหม่",
            (NotificationKind::Status, true) => "KeySwitch — สถานะ",
        }
    }
}

#[derive(Debug, Clone)]
pub struct NotificationBanner {
    pub kind: NotificationKind,
    pub message: String,
    pub opacity: f32,
    pub remaining_ms: f32,
}

#[derive(Debug, Clone)]
pub struct PendingOsReplacement {
    pub backspaces: usize,
    pub target_lang: Language,
    pub replacement_text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeferredKey {
    Printable(char),
    Boundary(char),
    Backspace,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconciledReplacement {
    pub backspaces: usize,
    pub base_text: String,
    pub replay_keys: Vec<DeferredKey>,
    pub aborted: bool,
}

pub fn reconcile_replacement_queue(
    rep: &PendingOsReplacement,
    leaked_events: &[DeferredKey],
) -> ReconciledReplacement {
    let mut backspaces = rep.backspaces;
    let mut base_text = rep.replacement_text.clone();
    let mut replay_keys = Vec::with_capacity(leaked_events.len());
    let mut aborted = false;

    for &ev in leaked_events {
        match ev {
            DeferredKey::Printable(c) => {
                backspaces += 1;
                replay_keys.push(DeferredKey::Printable(c));
            }
            DeferredKey::Boundary(ch) if ch == ' ' || ch == '\t' => {
                backspaces += 1;
                replay_keys.push(DeferredKey::Boundary(ch));
            }
            DeferredKey::Boundary(_) => {
                aborted = true;
                break;
            }
            DeferredKey::Backspace => {
                if replay_keys.pop().is_some() {
                    backspaces = backspaces.saturating_sub(1);
                } else if backspaces > 0 {
                    backspaces -= 1;
                    let _ = base_text.pop();
                }
            }
        }
    }

    ReconciledReplacement {
        backspaces,
        base_text,
        replay_keys,
        aborted,
    }
}

fn strip_leading_open_bracket(s: &str) -> &str {
    if let Some(first) = s.chars().next() {
        if matches!(first, '(' | '[' | '{' | '"' | '\'' | '“' | '‘') {
            return &s[first.len_utf8()..];
        }
    }
    s
}

fn tail_is_ascii_alpha(s: &str, k: usize) -> bool {
    let mut count = 0usize;
    for c in s.chars().rev().take(k) {
        if !c.is_ascii_alphabetic() {
            return false;
        }
        count += 1;
    }
    count == k
}

pub fn chromium_extra_backspaces(proc_name: &str, is_first_word: bool, backspaces: usize) -> usize {
    if is_first_word
        && backspaces >= 2
        && matches!(
            proc_name,
            "chrome" | "msedge" | "brave" | "opera" | "vivaldi"
        )
    {
        1
    } else {
        0
    }
}

pub struct RightLangEngine {
    pub mode: CorrectionMode,
    pub auto_start: bool,
    pub learn_new_word: bool,
    pub show_popup: bool,
    pub smart_caps_lock: bool,
    pub switch_buffer_shortcut: String,
    pub switch_select_shortcut: String,
    pub thai_ui: bool,
    pub eng_filter: WordDictFilter,
    pub thai_filter: WordDictFilter,
    pub active_process_name: String,
    pub active_language: Language,
    pub char_counts: Vec<i32>,
    pub thai_vowels: usize,
    pub thai_tone_marks: usize,
    pub learn_this: bool,
    pub can_undo: bool,
    pub just_auto_switched_midword: bool,
    pub last_uncorrected: String,
    pub last_corrected: String,
    pub last_undo_backspaces: usize,
    pub last_space_eng: String,
    pub last_space_thai: String,
    pub last_space_char_counts: Vec<i32>,
    pub last_space_lang: Language,
    pub notification: Option<NotificationBanner>,
    pub pending_os_replacement: Option<PendingOsReplacement>,
}

impl RightLangEngine {
    pub fn new() -> Self {
        let (eng_base, thai_base, eng_user, thai_user) = load_dictionaries_with_fallback();
        let eng_filter = WordDictFilter::new(Language::English, eng_base, eng_user);
        let thai_filter = WordDictFilter::new(Language::Thai, thai_base, thai_user);

        let mut engine = Self {
            mode: CorrectionMode::Online,
            auto_start: true,
            learn_new_word: true,
            show_popup: true,
            smart_caps_lock: true,
            switch_buffer_shortcut: "Shift + Backspace".to_string(),
            switch_select_shortcut: "Shift + Caps Lock".to_string(),
            thai_ui: true,
            eng_filter,
            thai_filter,
            active_process_name: String::new(),
            active_language: Language::English,
            char_counts: Vec::with_capacity(16),
            thai_vowels: 0,
            thai_tone_marks: 0,
            learn_this: false,
            can_undo: false,
            just_auto_switched_midword: false,
            last_uncorrected: String::new(),
            last_corrected: String::new(),
            last_undo_backspaces: 0,
            last_space_eng: String::new(),
            last_space_thai: String::new(),
            last_space_char_counts: Vec::new(),
            last_space_lang: Language::English,
            notification: None,
            pending_os_replacement: None,
        };

        engine.load_config_if_exists();
        engine
    }

    pub fn set_active_process(&mut self, proc_name: &str) {
        let lower = proc_name
            .trim()
            .trim_end_matches(".exe")
            .to_ascii_lowercase();
        if self.active_process_name != lower {
            self.active_process_name = lower;
        }
    }

    pub fn effective_mode(&self) -> CorrectionMode {
        if matches!(
            self.active_process_name.as_str(),
            "cmd" | "powershell" | "pwsh" | "windowsterminal" | "wt"
        ) {
            return CorrectionMode::Disabled;
        }
        self.mode
    }

    pub fn clear_current_word(&mut self) {
        self.eng_filter.clear_buffer();
        self.thai_filter.clear_buffer();
        self.char_counts.clear();
        self.thai_vowels = 0;
        self.thai_tone_marks = 0;
        self.learn_this = false;
    }

    fn clear_last_space(&mut self) {
        self.last_space_eng.clear();
        self.last_space_thai.clear();
        self.last_space_char_counts.clear();
    }

    pub fn reset_all_buffers(&mut self) {
        self.clear_current_word();
        self.clear_last_space();
        self.can_undo = false;
        self.just_auto_switched_midword = false;
        self.last_uncorrected.clear();
        self.last_corrected.clear();
        self.last_undo_backspaces = 0;
    }

    fn recompute_thai_metrics(&mut self) {
        self.thai_vowels = 0;
        self.thai_tone_marks = 0;
        for c in self.thai_filter.buffer.chars() {
            if is_thai_vowel_char(c) {
                self.thai_vowels += 1;
            } else if is_thai_tone_char(c) {
                self.thai_tone_marks += 1;
            }
        }
    }

    pub fn handle_backspace(&mut self) {
        self.can_undo = false;
        if self.eng_filter.buffer.is_empty() && !self.last_space_eng.is_empty() {
            let _ = self.last_space_eng.pop();
            let _ = self.last_space_thai.pop();
            let _ = self.last_space_char_counts.pop();
            if self.last_space_eng.is_empty() {
                self.clear_last_space();
                return;
            }
            if !self.last_space_eng.ends_with(' ') {
                self.eng_filter.buffer = std::mem::take(&mut self.last_space_eng);
                self.thai_filter.buffer = std::mem::take(&mut self.last_space_thai);
                self.char_counts = std::mem::take(&mut self.last_space_char_counts);
                self.active_language = self.last_space_lang;
                self.recompute_thai_metrics();
            }
            return;
        }

        let _ = self.thai_filter.buffer.pop();
        let _ = self.eng_filter.buffer.pop();
        let _ = self.char_counts.pop();
        if self.eng_filter.buffer.is_empty() {
            self.clear_current_word();
        } else {
            self.recompute_thai_metrics();
        }
    }

    fn is_valid_thai_text(&self, s: &str) -> bool {
        if s.is_empty() || !has_valid_thai_sequence(s) {
            return false;
        }
        self.thai_filter.contains_word(s)
            || (s.chars().count() >= 4 && self.thai_filter.try_compose(s))
    }

    fn is_valid_english_token(&self, s: &str) -> bool {
        if s.is_empty() {
            return false;
        }
        let lower = s.to_ascii_lowercase();
        if lower.contains(":\x2F\x2F") || lower.contains('@') || lower.contains("www.") {
            return true;
        }
        let core = strip_surrounding_punct(&lower);
        !core.is_empty() && self.eng_filter.contains_word(core)
    }

    fn find_mixed_suffix_split(
        &self,
        min_suffix_len: usize,
        allow_alpha_fallback: bool,
    ) -> Option<usize> {
        let eng_str = &self.eng_filter.buffer;
        let thai_str = &self.thai_filter.buffer;
        let mut eng_off = [0usize; 129];
        let mut thai_off = [0usize; 129];
        let eng_len = collect_char_offsets(eng_str, &mut eng_off)?;
        let thai_len = collect_char_offsets(thai_str, &mut thai_off)?;
        if eng_len != thai_len {
            return None;
        }
        let mut core_len = eng_len;
        while core_len > 0 && &eng_str[eng_off[core_len - 1]..eng_off[core_len]] == " " {
            core_len -= 1;
        }
        if core_len < min_suffix_len + 2 {
            return None;
        }

        let full_eng = &eng_str[..eng_off[core_len]];
        let full_thai = &thai_str[..thai_off[core_len]];

        match self.active_language {
            Language::Thai => {
                if self.is_valid_thai_text(full_thai)
                    || self.is_valid_english_token(full_eng)
                    || (full_eng.chars().all(|c| c.is_ascii_alphabetic())
                        && self.eng_filter.has_prefix(full_eng))
                {
                    return None;
                }
            }
            Language::English => {
                if self.is_valid_english_token(full_eng)
                    || self.is_valid_thai_text(full_thai)
                {
                    return None;
                }
            }
        }

        let start_split = core_len.saturating_sub(min_suffix_len);
        for split in (2..=start_split).rev() {
            let suffix_len = core_len - split;
            if suffix_len < min_suffix_len {
                continue;
            }
            let prefix_eng = &eng_str[..eng_off[split]];
            let prefix_thai = &thai_str[..thai_off[split]];
            let suffix_eng = &eng_str[eng_off[split]..eng_off[core_len]];
            let suffix_thai = &thai_str[thai_off[split]..thai_off[core_len]];

            match self.active_language {
                Language::Thai => {
                    if split < 3 && self.eng_filter.has_prefix(prefix_eng) {
                        continue;
                    }
                    let prefix_ok = has_valid_thai_sequence(prefix_thai)
                        && (self.thai_filter.contains_word(prefix_thai)
                            || self.thai_filter.try_compose(prefix_thai));
                    if !prefix_ok {
                        continue;
                    }
                    if self.is_valid_thai_text(suffix_thai) {
                        continue;
                    }
                    if !suffix_eng.chars().all(|c| c.is_ascii_alphabetic()) {
                        continue;
                    }
                    let can_fallback = allow_alpha_fallback
                        && split >= 3
                        && (split >= 4 || !prefix_eng.chars().all(|c| c.is_ascii_alphabetic()))
                        && !self.thai_filter.try_compose(suffix_thai);
                    let suffix_en_ok = if suffix_len == 2 {
                        if !suffix_eng.bytes().any(|b| b.is_ascii_uppercase()) {
                            COMMON_SHORT_EN.contains(&suffix_eng) || can_fallback
                        } else {
                            let low = suffix_eng.to_ascii_lowercase();
                            COMMON_SHORT_EN.contains(&low.as_str()) || can_fallback
                        }
                    } else {
                        self.eng_filter.contains_lower(suffix_eng) || can_fallback
                    };
                    if suffix_en_ok {
                        return Some(split);
                    }
                }
                Language::English => {
                    let prefix_ok = prefix_eng.chars().all(|c| c.is_ascii_alphabetic())
                        && self.eng_filter.contains_lower(prefix_eng);
                    if !prefix_ok {
                        continue;
                    }
                    if self.eng_filter.contains_lower(suffix_eng) {
                        continue;
                    }
                    let suffix_th_ok = has_valid_thai_sequence(suffix_thai)
                        && (self.thai_filter.contains_word(suffix_thai)
                            || (suffix_len >= 4 && self.thai_filter.try_compose(suffix_thai)));
                    if suffix_th_ok {
                        return Some(split);
                    }
                }
            }
        }
        None
    }

    pub fn process_keystroke(&mut self, raw_char: char) -> Option<PendingOsReplacement> {
        self.pending_os_replacement = None;
        self.can_undo = false;
        let eff_mode = self.effective_mode();
        if eff_mode == CorrectionMode::Disabled {
            if !self.eng_filter.buffer.is_empty() || !self.last_space_eng.is_empty() {
                self.reset_all_buffers();
            }
            return None;
        }

        if raw_char == ' ' || raw_char == '\n' || raw_char == '\t' {
            if self.eng_filter.buffer.is_empty() {
                if raw_char == ' ' && !self.last_space_eng.is_empty() {
                    let trailing_spaces = self
                        .last_space_eng
                        .chars()
                        .rev()
                        .take_while(|&c| c == ' ')
                        .count();
                    if trailing_spaces < 8 {
                        self.last_space_eng.push(' ');
                        self.last_space_thai.push(' ');
                        self.last_space_char_counts.push(1);
                    }
                } else {
                    self.clear_last_space();
                }
                self.just_auto_switched_midword = false;
                return None;
            }

            let len = self.eng_filter.buffer.chars().count();

            if eff_mode == CorrectionMode::Online
                && raw_char == ' '
                && len >= 2
                && !self.just_auto_switched_midword
            {
                let eng_lower = self.eng_filter.buffer.to_lowercase();
                let thai_buf = self.thai_filter.buffer.clone();
                let eng_core = strip_surrounding_punct(&eng_lower);
                let thai_core = strip_surrounding_punct(&thai_buf);
                let is_url_or_code = eng_lower.contains(":\x2F\x2F")
                    || eng_lower.contains('@')
                    || eng_lower.contains("www.");

                if self.active_language == Language::Thai {
                    let thai_stripped = strip_leading_open_bracket(&thai_buf);
                    let thai_is_valid = if len == 2 {
                        (self.thai_filter.contains_word(&thai_buf)
                            || (!thai_core.is_empty()
                                && self.thai_filter.contains_word(thai_core)))
                            && thai_buf != "กน"
                    } else {
                        self.thai_filter.contains_word(&thai_buf)
                            || (!thai_stripped.is_empty()
                                && self.thai_filter.contains_word(thai_stripped))
                            || (!thai_core.is_empty()
                                && (self.thai_filter.contains_word(thai_core)
                                    || (thai_core.chars().count() >= 4
                                        && self.thai_filter.try_compose(thai_core))))
                            || (len >= 4 && self.thai_filter.try_compose(&thai_buf))
                            || self.thai_filter.evaluate_mode(false).is_close_match
                    };

                    if !thai_is_valid {
                        let eng_is_valid = if len == 2 {
                            let mut eb = self.eng_filter.buffer.bytes();
                            let weird_case = match (eb.next(), eb.next(), eb.next()) {
                                (Some(a), Some(b), None) => {
                                    a.is_ascii_lowercase() && b.is_ascii_uppercase()
                                }
                                _ => false,
                            };
                            !weird_case && COMMON_SHORT_EN.contains(&eng_lower.as_str())
                        } else {
                            let eng_stripped = strip_leading_open_bracket(&eng_lower);
                            let en_sc = en_bigram_score(&eng_lower);
                            let th_sc = thai_bigram_score(&thai_buf);
                            let bigram_en = len >= 5
                                && eng_lower.bytes().all(|b| b.is_ascii_alphabetic())
                                && en_sc >= 16
                                && en_sc >= th_sc + 12;
                            self.eng_filter.contains_word(&eng_lower)
                                || (!eng_stripped.is_empty()
                                    && self.eng_filter.contains_word(eng_stripped))
                                || (len >= 4 && self.eng_filter.evaluate_mode(false).is_close_match)
                                || bigram_en
                        };

                        if eng_is_valid {
                            self.eng_filter.buffer.push(' ');
                            self.thai_filter.buffer.push(' ');
                            self.char_counts.push(1);
                            self.switch_buffer_to(
                                Language::English,
                                NotificationKind::AutoCorrection,
                            );
                            let rep = self.pending_os_replacement.take();
                            self.clear_current_word();
                            self.clear_last_space();
                            self.just_auto_switched_midword = false;
                            return rep;
                        }
                    }
                } else if self.active_language == Language::English && !is_url_or_code {
                    let max_diacritics = (len * 2) / 3 + 1;
                    let thai_candidate = if self.smart_caps_lock
                        && is_all_caps_ascii_word(&self.eng_filter.buffer)
                    {
                        convert_string_language_smart(&self.eng_filter.buffer, true)
                    } else {
                        thai_buf.clone()
                    };
                    let thai_stripped = strip_leading_open_bracket(&thai_candidate);
                    let cand_diacritics = thai_candidate
                        .chars()
                        .filter(|&c| is_thai_vowel_char(c) || is_thai_tone_char(c))
                        .count();
                    let thai_is_exact = cand_diacritics <= max_diacritics
                        && has_valid_thai_sequence(&thai_candidate)
                        && (self.thai_filter.contains_word(&thai_candidate)
                            || (len >= 4 && self.thai_filter.try_compose(&thai_candidate))
                            || (!thai_stripped.is_empty()
                                && (self.thai_filter.contains_word(thai_stripped)
                                    || (thai_stripped.chars().count() >= 4
                                        && self.thai_filter.try_compose(thai_stripped)))));

                    if thai_is_exact {
                        let eng_is_valid = self.eng_filter.contains_word(&eng_lower)
                            || (!eng_core.is_empty() && self.eng_filter.contains_word(eng_core))
                            || (len >= 4 && self.eng_filter.evaluate_mode(false).is_close_match);

                        if !eng_is_valid {
                            self.eng_filter.buffer.push(' ');
                            self.thai_filter.buffer.push(' ');
                            self.char_counts.push(1);
                            self.switch_buffer_to(Language::Thai, NotificationKind::AutoCorrection);
                            let rep = self.pending_os_replacement.take();
                            self.clear_current_word();
                            self.clear_last_space();
                            self.just_auto_switched_midword = false;
                            return rep;
                        }
                    }
                }

                if len >= 4 && !(self.active_language == Language::English && is_url_or_code) {
                    if let Some(split_idx) = self.find_mixed_suffix_split(2, false) {
                        let target = self.active_language.opposite();
                        self.eng_filter.buffer.push(' ');
                        self.thai_filter.buffer.push(' ');
                        self.char_counts.push(1);
                        self.switch_buffer_suffix_to(
                            split_idx,
                            target,
                            NotificationKind::AutoCorrection,
                        );
                        let rep = self.pending_os_replacement.take();
                        self.clear_current_word();
                        self.clear_last_space();
                        self.just_auto_switched_midword = false;
                        return rep;
                    }
                }
            }

            if eff_mode == CorrectionMode::Online && self.learn_new_word && self.learn_this {
                if !self.just_auto_switched_midword
                    && !self.eng_filter.evaluate_mode(false).is_close_match
                    && !self.thai_filter.try_compose(&self.thai_filter.buffer)
                {
                    self.learn_current_word();
                }
            }

            if raw_char == ' ' && !self.eng_filter.buffer.is_empty() {
                self.last_space_eng = format!("{} ", self.eng_filter.buffer);
                self.last_space_thai = format!("{} ", self.thai_filter.buffer);
                self.last_space_char_counts = self.char_counts.clone();
                self.last_space_char_counts.push(1);
                self.last_space_lang = self.active_language;
            } else {
                self.clear_last_space();
            }

            self.clear_current_word();
            self.just_auto_switched_midword = false;
            return None;
        }

        self.clear_last_space();

        if self.eng_filter.buffer.chars().count() >= 96 {
            let drop_chars = {
                let th_chars: Vec<char> = self.thai_filter.buffer.chars().collect();
                let mut d = 32usize;
                while d < 48 && d < th_chars.len() && is_thai_combining_mark(th_chars[d] as u32) {
                    d += 1;
                }
                d.min(th_chars.len())
            };
            self.eng_filter.buffer = self.eng_filter.buffer.chars().skip(drop_chars).collect();
            self.thai_filter.buffer = self.thai_filter.buffer.chars().skip(drop_chars).collect();
            if drop_chars <= self.char_counts.len() {
                self.char_counts.drain(0..drop_chars);
            } else {
                self.char_counts.clear();
            }
            self.recompute_thai_metrics();
        }

        let (eng_c, thai_c) = map_keystroke_to_both(raw_char, self.active_language);
        self.eng_filter.buffer.push(eng_c);
        self.thai_filter.buffer.push(thai_c);

        if is_thai_vowel_char(thai_c) {
            self.thai_vowels += 1;
        } else if is_thai_tone_char(thai_c) {
            self.thai_tone_marks += 1;
        }

        self.char_counts.push(1);

        if eff_mode != CorrectionMode::Online {
            return None;
        }

        let len = self.eng_filter.buffer.chars().count();
        if len < DEFAULT_MIN_MIDWORD_LEN {
            return None;
        }

        let eng_lower = self.eng_filter.buffer.to_lowercase();
        if self.active_language == Language::English
            && (eng_lower.contains(":\x2F\x2F")
                || eng_lower.contains('@')
                || eng_lower.contains("www."))
        {
            return None;
        }

        let max_t = DEFAULT_MAX_THRESHOLD;
        if self.just_auto_switched_midword {
            if len > max_t && self.active_language == Language::English {
                self.learn_this = true;
            }
            return None;
        }

        if self.active_language == Language::Thai {
            let is_en_alpha = self.eng_filter.buffer.chars().all(|c| c.is_ascii_alphabetic());
            let en_match = if !is_en_alpha {
                false
            } else if len != max_t {
                self.eng_filter.contains_lower(&self.eng_filter.buffer)
            } else {
                self.eng_filter.evaluate_mode(true).is_close_prefix_match
            };
            let check_th = en_match
                || (len >= 6
                    && tail_is_ascii_alpha(&self.eng_filter.buffer, DEFAULT_MIN_MIDWORD_LEN));
            if check_th {
                let th_close_pref = self.thai_filter.evaluate_mode(true).is_close_prefix_match;
                if !th_close_pref && en_match {
                    self.switch_buffer_to(Language::English, NotificationKind::AutoCorrection);
                    let rep = self.pending_os_replacement.take();
                    self.clear_current_word();
                    self.just_auto_switched_midword = true;
                    return rep;
                }
                if !th_close_pref && len >= 6 {
                    if let Some(split_idx) =
                        self.find_mixed_suffix_split(DEFAULT_MIN_MIDWORD_LEN, false)
                    {
                        self.switch_buffer_suffix_to(
                            split_idx,
                            Language::English,
                            NotificationKind::AutoCorrection,
                        );
                        let rep = self.pending_os_replacement.take();
                        self.clear_current_word();
                        self.just_auto_switched_midword = true;
                        return rep;
                    }
                }
            }
        } else {
            let smart_all_caps =
                self.smart_caps_lock && is_all_caps_ascii_word(&self.eng_filter.buffer);
            let th_cand = if smart_all_caps {
                convert_string_language_smart(&self.eng_filter.buffer, true)
            } else {
                self.thai_filter.buffer.clone()
            };
            let th_valid_seq = has_valid_thai_sequence(&th_cand);
            let th_match = if !th_valid_seq {
                false
            } else if len != max_t {
                self.thai_filter.contains_word(&th_cand) || self.thai_filter.try_compose(&th_cand)
            } else if smart_all_caps {
                self.thai_filter.contains_word(&th_cand)
                    || self.thai_filter.has_prefix(&th_cand)
                    || self.thai_filter.try_compose_prefix(&th_cand)
            } else {
                self.thai_filter.evaluate_mode(true).is_close_prefix_match
            };
            let max_diacritics = (len * 2) / 3 + 1;
            let cand_diacritics = if smart_all_caps {
                th_cand
                    .chars()
                    .filter(|&c| is_thai_vowel_char(c) || is_thai_tone_char(c))
                    .count()
            } else {
                self.thai_vowels + self.thai_tone_marks
            };
            let check_en = (th_match && cand_diacritics <= max_diacritics) || len >= 6;
            if check_en {
                let en_core = strip_surrounding_punct(&eng_lower);
                let en_close_pref = (!en_core.is_empty()
                    && self.eng_filter.contains_word(en_core))
                    || self.eng_filter.evaluate_mode(true).is_close_prefix_match;
                if !en_close_pref && th_match && cand_diacritics <= max_diacritics {
                    self.switch_buffer_to(Language::Thai, NotificationKind::AutoCorrection);
                    let rep = self.pending_os_replacement.take();
                    self.clear_current_word();
                    self.just_auto_switched_midword = true;
                    return rep;
                }
                if !en_close_pref && len >= 6 {
                    if let Some(split_idx) =
                        self.find_mixed_suffix_split(DEFAULT_MIN_MIDWORD_LEN, false)
                    {
                        self.switch_buffer_suffix_to(
                            split_idx,
                            Language::Thai,
                            NotificationKind::AutoCorrection,
                        );
                        let rep = self.pending_os_replacement.take();
                        self.clear_current_word();
                        self.just_auto_switched_midword = true;
                        return rep;
                    }
                }
            }
        }
        if len > max_t && self.active_language == Language::English {
            self.learn_this = true;
        }

        None
    }

    pub fn switch_buffer_to(&mut self, target_lang: Language, kind: NotificationKind) {
        let from_str = match target_lang {
            Language::English => self.thai_filter.buffer.clone(),
            Language::Thai => self.eng_filter.buffer.clone(),
        };
        let to_str = match target_lang {
            Language::English => self.eng_filter.buffer.clone(),
            Language::Thai => {
                if self.smart_caps_lock && is_all_caps_ascii_word(&self.eng_filter.buffer) {
                    convert_string_language_smart(&self.eng_filter.buffer, true)
                } else {
                    self.thai_filter.buffer.clone()
                }
            }
        };
        if from_str.is_empty() {
            return;
        }

        let backspace_count: usize = if target_lang == Language::English {
            let sum: i32 = self.char_counts.iter().sum();
            sum.max(1) as usize
        } else {
            self.eng_filter.buffer.chars().count()
        };

        self.last_uncorrected = from_str.clone();
        self.last_corrected = to_str.clone();
        self.last_undo_backspaces = to_str.chars().count().max(1);
        self.active_language = target_lang;
        self.can_undo = true;

        self.pending_os_replacement = Some(PendingOsReplacement {
            backspaces: backspace_count,
            target_lang,
            replacement_text: to_str.clone(),
        });

        if self.show_popup {
            let msg = format!("{} » {}", from_str.trim_end(), to_str.trim_end());
            self.notification = Some(NotificationBanner {
                kind,
                message: msg,
                opacity: NOTIFIER_DEFAULT_OPACITY,
                remaining_ms: NOTIFIER_DISPLAY_INTERVAL_MS,
            });
        }
    }

    pub fn switch_buffer_suffix_to(
        &mut self,
        split_idx: usize,
        target_lang: Language,
        kind: NotificationKind,
    ) {
        let eng_suffix: String = self.eng_filter.buffer.chars().skip(split_idx).collect();
        let thai_suffix: String = self.thai_filter.buffer.chars().skip(split_idx).collect();
        let (from_str, to_str) = match target_lang {
            Language::English => (thai_suffix, eng_suffix),
            Language::Thai => {
                let target_th = if self.smart_caps_lock && is_all_caps_ascii_word(&eng_suffix) {
                    convert_string_language_smart(&eng_suffix, true)
                } else {
                    thai_suffix
                };
                (eng_suffix, target_th)
            }
        };
        if from_str.is_empty() {
            return;
        }

        let backspace_count: usize = if target_lang == Language::English {
            let sum: i32 = self.char_counts.iter().skip(split_idx).sum();
            sum.max(1) as usize
        } else {
            from_str.chars().count().max(1)
        };

        self.last_uncorrected = from_str.clone();
        self.last_corrected = to_str.clone();
        self.last_undo_backspaces = to_str.chars().count().max(1);
        self.active_language = target_lang;
        self.can_undo = true;

        self.pending_os_replacement = Some(PendingOsReplacement {
            backspaces: backspace_count,
            target_lang,
            replacement_text: to_str.clone(),
        });

        if self.show_popup {
            let msg = format!("{} » {}", from_str.trim_end(), to_str.trim_end());
            self.notification = Some(NotificationBanner {
                kind,
                message: msg,
                opacity: NOTIFIER_DEFAULT_OPACITY,
                remaining_ms: NOTIFIER_DISPLAY_INTERVAL_MS,
            });
        }
    }

    pub fn trigger_shift_backspace(&mut self) -> Option<PendingOsReplacement> {
        self.pending_os_replacement = None;
        if self.effective_mode() == CorrectionMode::Disabled {
            return None;
        }
        if self.can_undo && !self.last_uncorrected.is_empty() {
            let prev = self.last_uncorrected.clone();
            let curr = self.last_corrected.clone();
            let target = self.active_language.opposite();
            let backspaces = self.last_undo_backspaces.max(1);
            self.active_language = target;
            self.can_undo = true;
            self.last_uncorrected = curr.clone();
            self.last_corrected = prev.clone();
            self.last_undo_backspaces = prev.chars().count().max(1);

            if self.show_popup {
                self.notification = Some(NotificationBanner {
                    kind: NotificationKind::ManualCorrection,
                    message: format!("{} » {}", curr.trim_end(), prev.trim_end()),
                    opacity: NOTIFIER_DEFAULT_OPACITY,
                    remaining_ms: NOTIFIER_DISPLAY_INTERVAL_MS,
                });
            }
            return Some(PendingOsReplacement {
                backspaces,
                target_lang: target,
                replacement_text: prev,
            });
        }

        if self.eng_filter.buffer.is_empty() && !self.last_space_eng.is_empty() {
            self.eng_filter.buffer = std::mem::take(&mut self.last_space_eng);
            self.thai_filter.buffer = std::mem::take(&mut self.last_space_thai);
            self.char_counts = std::mem::take(&mut self.last_space_char_counts);
            self.active_language = self.last_space_lang;
        }

        if !self.eng_filter.buffer.is_empty() {
            let target = self.active_language.opposite();
            if let Some(split_idx) = self.find_mixed_suffix_split(2, true) {
                self.switch_buffer_suffix_to(split_idx, target, NotificationKind::ManualCorrection);
            } else {
                self.switch_buffer_to(target, NotificationKind::ManualCorrection);
                if self.learn_new_word && !self.eng_filter.buffer.ends_with(' ') {
                    self.learn_current_word();
                }
            }
            let rep = self.pending_os_replacement.take();
            self.clear_current_word();
            self.clear_last_space();
            return rep;
        }
        None
    }

    pub fn toggle_online_offline_mode(&mut self) {
        self.mode = match self.mode {
            CorrectionMode::Online => CorrectionMode::Offline,
            _ => CorrectionMode::Online,
        };
        let mode_str = self.mode.label(self.thai_ui);
        if self.show_popup {
            self.notification = Some(NotificationBanner {
                kind: NotificationKind::ManualCorrection,
                message: format!("โหมด: {mode_str}"),
                opacity: NOTIFIER_DEFAULT_OPACITY,
                remaining_ms: 1800.0,
            });
        }
    }

    pub fn current_thai_word_for_learning(&self) -> String {
        let src = if self.smart_caps_lock && is_all_caps_ascii_word(&self.eng_filter.buffer) {
            convert_string_language_smart(&self.eng_filter.buffer, true)
        } else {
            self.thai_filter.buffer.clone()
        };
        let trimmed = src.trim_end_matches(THAI_TRIM_END);
        trimmed.chars().take(DEFAULT_MAX_THRESHOLD).collect()
    }

    fn learn_current_word(&mut self) {
        match self.active_language {
            Language::English => {
                let w = self
                    .eng_filter
                    .buffer
                    .trim_end_matches(ENG_TRIM_END)
                    .to_lowercase();
                if is_sane_user_word_en(&w) && self.eng_filter.add_user_word(&w) {
                    let _ = self.save_user_dicts_only();
                }
            }
            Language::Thai => {
                let w = self.current_thai_word_for_learning();
                if w.chars().count() >= DEFAULT_MIN_MIDWORD_LEN
                    && is_sane_user_word_th(&w)
                    && self.thai_filter.add_user_word(&w)
                {
                    let _ = self.save_user_dicts_only();
                }
            }
        }
    }

    pub fn load_config_str(&mut self, raw: &str) {
        let mut section = "";
        let mut seen_online = false;
        for line in raw.lines() {
            let t = line.trim();
            if t.is_empty() || t.starts_with('#') {
                continue;
            }
            if t.starts_with('[') && t.ends_with(']') {
                section = &t[1..t.len() - 1];
                if section == "online" && !seen_online {
                    seen_online = true;
                    self.learn_new_word = false;
                    self.show_popup = false;
                }
                continue;
            }
            match section {
                "online" => match t {
                    "learn" => self.learn_new_word = true,
                    "popup" => self.show_popup = true,
                    _ => {}
                },
                "offline" => {
                    if let Some(rest) = t.strip_prefix("switch-buffer ") {
                        let r = rest.trim();
                        self.switch_buffer_shortcut = if r.eq_ignore_ascii_case("Shift + Back") {
                            "Shift + Backspace".to_string()
                        } else {
                            r.to_string()
                        };
                    } else if let Some(rest) = t.strip_prefix("switch-select ") {
                        let r = rest.trim();
                        self.switch_select_shortcut = if r.eq_ignore_ascii_case("Shift + Capital") {
                            "Shift + Caps Lock".to_string()
                        } else {
                            r.to_string()
                        };
                    }
                }
                "misc" => {
                    if let Some(rest) = t.strip_prefix("ui-lang ") {
                        self.thai_ui = !rest.trim().eq_ignore_ascii_case("en");
                    } else if let Some(rest) = t.strip_prefix("mode ") {
                        let m = rest.trim();
                        self.mode = if m.eq_ignore_ascii_case("offline") {
                            CorrectionMode::Offline
                        } else if m.eq_ignore_ascii_case("disabled") {
                            CorrectionMode::Disabled
                        } else {
                            CorrectionMode::Online
                        };
                    } else if let Some(rest) = t.strip_prefix("smart-caps ") {
                        self.smart_caps_lock = !rest.trim().eq_ignore_ascii_case("off");
                    }
                }
                _ => {}
            }
        }
    }

    pub fn load_config_if_exists(&mut self) {
        let base = active_storage_dir();
        let cfg_path = base.join("data").join("config.txt");
        if let Ok(raw) = fs::read_to_string(&cfg_path) {
            self.load_config_str(&raw);
        }
    }

    pub fn format_config_str(&self) -> String {
        let mut cfg_lines = vec!["[online]".to_string()];
        if self.learn_new_word {
            cfg_lines.push("learn".to_string());
        }
        if self.show_popup {
            cfg_lines.push("popup".to_string());
        }
        cfg_lines.push("".to_string());
        cfg_lines.push("[offline]".to_string());
        cfg_lines.push(format!("switch-buffer {}", self.switch_buffer_shortcut));
        cfg_lines.push(format!("switch-select {}", self.switch_select_shortcut));
        cfg_lines.push("".to_string());
        cfg_lines.push("[misc]".to_string());
        cfg_lines.push(format!(
            "ui-lang {}",
            if self.thai_ui { "th" } else { "en" }
        ));
        let mode_val = match self.mode {
            CorrectionMode::Online => "online",
            CorrectionMode::Offline => "offline",
            CorrectionMode::Disabled => "disabled",
        };
        cfg_lines.push(format!("mode {mode_val}"));
        cfg_lines.push(format!(
            "smart-caps {}",
            if self.smart_caps_lock { "on" } else { "off" }
        ));
        cfg_lines.join("\r\n")
    }

    pub fn save_config_only(&self) -> Result<(), String> {
        let base = active_storage_dir();
        let data_dir = base.join("data");
        fs::create_dir_all(&data_dir).map_err(|e| e.to_string())?;
        write_file_atomic(&data_dir.join("config.txt"), &self.format_config_str())
    }

    pub fn save_user_dicts_only(&self) -> Result<(), String> {
        let base = active_storage_dir();
        let dict_dir = base.join("dict");
        fs::create_dir_all(&dict_dir).map_err(|e| e.to_string())?;
        let user_en: Vec<String> = self.eng_filter.user_words.iter().cloned().collect();
        let user_th: Vec<String> = self.thai_filter.user_words.iter().cloned().collect();
        write_file_atomic(&dict_dir.join("user.en.txt"), &user_en.join("\r\n"))?;
        write_file_atomic(&dict_dir.join("user.th.txt"), &user_th.join("\r\n"))
    }

    pub fn save_all_user_settings(&self) -> Result<(), String> {
        self.save_config_only()?;
        self.save_user_dicts_only()
    }
}

pub fn write_file_atomic(path: &Path, content: &str) -> Result<(), String> {
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(".tmp");
    let tmp_path = PathBuf::from(tmp);
    fs::write(&tmp_path, content).map_err(|e| e.to_string())?;
    fs::rename(&tmp_path, path).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        e.to_string()
    })
}

pub fn active_storage_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            if parent.join("data").exists() || parent.join("dict").exists() {
                return parent.to_path_buf();
            }
        }
    }
    let local_app_data =
        std::env::var("LOCALAPPDATA").unwrap_or_else(|_| r"C:\Users\Public".to_string());
    PathBuf::from(local_app_data)
        .join("Programs")
        .join("KeySwitch")
}

pub fn extract_embedded_data_to_dir(install_dir: &Path) -> Result<(), String> {
    let data_dir = install_dir.join("data");
    let dict_dir = install_dir.join("dict");
    fs::create_dir_all(&data_dir).map_err(|e| e.to_string())?;
    fs::create_dir_all(&dict_dir).map_err(|e| e.to_string())?;

    let files: &[(&Path, &str, &str)] = &[
        (&dict_dir, "eng.txt", EMBEDDED_ENG_DICT),
        (&dict_dir, "thai.txt", EMBEDDED_THAI_DICT),
        (&dict_dir, "user.en.txt", EMBEDDED_USER_EN),
        (&dict_dir, "user.th.txt", EMBEDDED_USER_TH),
    ];

    for &(dir, name, content) in files {
        let p = dir.join(name);
        if !p.exists() {
            fs::write(&p, content).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn parse_lines(raw: &str) -> Vec<String> {
    raw.lines()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn load_lines_or_embedded(rel_path: &str, embedded: &str) -> Vec<String> {
    let base = active_storage_dir();
    let full = base.join(rel_path);
    if let Ok(content) = fs::read_to_string(full) {
        let lines = parse_lines(&content);
        if !lines.is_empty() {
            return lines;
        }
    }
    parse_lines(embedded)
}

fn load_dictionaries_with_fallback() -> (Vec<String>, Vec<String>, Vec<String>, Vec<String>) {
    let eng_base = load_lines_or_embedded("dict/eng.txt", EMBEDDED_ENG_DICT);
    let thai_base = load_lines_or_embedded("dict/thai.txt", EMBEDDED_THAI_DICT);
    let eng_user = load_lines_or_embedded("dict/user.en.txt", EMBEDDED_USER_EN);
    let thai_user = load_lines_or_embedded("dict/user.th.txt", EMBEDDED_USER_TH);
    (eng_base, thai_base, eng_user, thai_user)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_test_engine() -> RightLangEngine {
        let mut eng = RightLangEngine::new();
        eng.learn_new_word = false;
        eng.mode = CorrectionMode::Online;
        eng
    }

    #[test]
    fn test_do_space_preserves_trailing_space() {
        let mut eng = make_test_engine();
        eng.active_language = Language::Thai;
        assert!(eng.process_keystroke('d').is_none());
        assert!(eng.process_keystroke('o').is_none());
        let rep = eng.process_keystroke(' ').expect("Expected switch on 'กน '");
        assert_eq!(rep.target_lang, Language::English);
        assert_eq!(rep.replacement_text, "do ");
        assert_eq!(rep.backspaces, 3);
    }

    #[test]
    fn test_sawasdee_midword_switch() {
        let mut eng = make_test_engine();
        eng.active_language = Language::English;
        let mut triggered = None;
        for c in "l;ylfu".chars() {
            if let Some(r) = eng.process_keystroke(c) {
                triggered = Some(r);
            }
        }
        let rep = triggered.expect("Expected mid-word switch on 'l;ylfu'");
        assert_eq!(rep.target_lang, Language::Thai);
        assert_eq!(rep.replacement_text, "สวัสดี");
    }

    #[test]
    fn test_no_false_switch_on_normal_thai_or_english() {
        let mut eng = make_test_engine();
        eng.active_language = Language::Thai;
        for c in "fo9iu ".chars() {
            assert!(eng.process_keystroke(c).is_none());
        }
        eng.active_language = Language::English;
        for c in "hello world ".chars() {
            assert!(eng.process_keystroke(c).is_none());
        }
    }

    #[test]
    fn test_long_compound_thai_word_auto_switch() {
        let mut eng = make_test_engine();
        eng.active_language = Language::English;
        let mut triggered = None;
        for c in "c]tg8]upiN".chars() {
            if let Some(r) = eng.process_keystroke(c) {
                triggered = Some(r);
                break;
            }
        }
        let rep = triggered.expect("Expected auto-switch on 'c]tg8]upiN'");
        assert_eq!(rep.target_lang, Language::Thai);
        assert_eq!(rep.replacement_text, "และเคลีย");
        assert_eq!(rep.backspaces, 8);
    }

    #[test]
    fn test_thai_word_with_equals_and_caret_not_truncated() {
        let mut eng = make_test_engine();
        eng.mode = CorrectionMode::Offline;
        eng.active_language = Language::English;
        for c in "=jv".chars() {
            assert!(eng.process_keystroke(c).is_none());
        }
        let rep = eng
            .trigger_shift_backspace()
            .expect("Expected Shift+Backspace to convert whole '=jv'");
        assert_eq!(rep.replacement_text, "ช่อ");
        assert_eq!(rep.backspaces, 3);

        eng.reset_all_buffers();
        eng.active_language = Language::English;
        for c in "r^f".chars() {
            assert!(eng.process_keystroke(c).is_none());
        }
        let rep2 = eng
            .trigger_shift_backspace()
            .expect("Expected Shift+Backspace to convert whole 'r^f'");
        assert_eq!(rep2.replacement_text, "พูด");
        assert_eq!(rep2.backspaces, 3);
    }

    #[test]
    fn test_shift_backspace_after_space_converts_whole_word() {
        let mut eng = make_test_engine();
        eng.mode = CorrectionMode::Offline;
        eng.active_language = Language::English;
        for c in "c]tg8]upiN ".chars() {
            assert!(eng.process_keystroke(c).is_none());
        }
        let rep = eng
            .trigger_shift_backspace()
            .expect("Expected Shift+Backspace after Space to convert whole word");
        assert_eq!(rep.target_lang, Language::Thai);
        assert_eq!(rep.replacement_text, "และเคลียร์ ");
        assert_eq!(rep.backspaces, 11);
    }

    #[test]
    fn test_shift_backspace_preserves_multiple_trailing_spaces() {
        let mut eng = make_test_engine();
        eng.mode = CorrectionMode::Offline;
        eng.active_language = Language::English;
        for c in "c]tg8]upiN   ".chars() {
            assert!(eng.process_keystroke(c).is_none());
        }
        let rep = eng
            .trigger_shift_backspace()
            .expect("Expected Shift+Backspace to keep all trailing spaces");
        assert_eq!(rep.target_lang, Language::Thai);
        assert_eq!(rep.replacement_text, "และเคลียร์   ");
        assert_eq!(rep.backspaces, 13);
    }

    #[test]
    fn test_mixed_thai_then_english_attached_auto_switch() {
        let mut eng = make_test_engine();
        eng.active_language = Language::Thai;
        let mut rep_world = None;
        for c in "l;ylfuworld".chars() {
            if let Some(r) = eng.process_keystroke(c) {
                rep_world = Some(r);
                break;
            }
        }
        let rw = rep_world.expect("Expected auto-switch on attached 'world'");
        assert_eq!(rw.target_lang, Language::English);
        assert_eq!(rw.replacement_text, "world");
        assert_eq!(rw.backspaces, 5);

        let mut eng2 = make_test_engine();
        eng2.active_language = Language::Thai;
        let mut rep_hello = None;
        for c in "สวัสดี้ำสสน".chars() {
            if let Some(r) = eng2.process_keystroke(c) {
                rep_hello = Some(r);
                break;
            }
        }
        let rh = rep_hello.expect("Expected auto-switch on 'สวัสดี' + '้ำสส'");
        assert_eq!(rh.target_lang, Language::English);
        assert_eq!(rh.replacement_text, "hell");
        assert_eq!(rh.backspaces, 4);
        assert!(eng2.process_keystroke('o').is_none());
    }

    #[test]
    fn test_mixed_english_then_thai_attached_auto_switch() {
        let mut eng = make_test_engine();
        eng.active_language = Language::English;
        let mut triggered = None;
        for c in "testl;ylfu".chars() {
            if let Some(r) = eng.process_keystroke(c) {
                triggered = Some(r);
                break;
            }
        }
        let rep = triggered.expect("Expected auto-switch on 'testl;ylfu'");
        assert_eq!(rep.target_lang, Language::Thai);
        assert_eq!(rep.replacement_text, "สวัสดี");
        assert_eq!(rep.backspaces, 6);
    }

    #[test]
    fn test_mixed_thai_then_english_shift_backspace_with_space() {
        let mut eng = make_test_engine();
        eng.mode = CorrectionMode::Offline;
        eng.active_language = Language::Thai;
        for c in "สวัสดี้ำสสน ".chars() {
            assert!(eng.process_keystroke(c).is_none());
        }
        let rep = eng
            .trigger_shift_backspace()
            .expect("Expected Shift+Backspace to replace only '้ำสสน '");
        assert_eq!(rep.target_lang, Language::English);
        assert_eq!(rep.replacement_text, "hello ");
        assert_eq!(rep.backspaces, 6);
    }

    #[test]
    fn test_mixed_english_then_thai_shift_backspace_with_space() {
        let mut eng = make_test_engine();
        eng.mode = CorrectionMode::Offline;
        eng.active_language = Language::English;
        for c in "testl;ylfu ".chars() {
            assert!(eng.process_keystroke(c).is_none());
        }
        let rep = eng
            .trigger_shift_backspace()
            .expect("Expected Shift+Backspace to replace only 'l;ylfu '");
        assert_eq!(rep.target_lang, Language::Thai);
        assert_eq!(rep.replacement_text, "สวัสดี ");
        assert_eq!(rep.backspaces, 7);
    }

    #[test]
    fn test_mixed_manual_os_switch_segment_isolation() {
        let mut eng = make_test_engine();
        eng.mode = CorrectionMode::Offline;
        eng.active_language = Language::Thai;
        for c in "สวัสดี".chars() {
            assert!(eng.process_keystroke(c).is_none());
        }
        eng.clear_current_word();
        eng.active_language = Language::English;
        for c in "hello".chars() {
            assert!(eng.process_keystroke(c).is_none());
        }
        let rep = eng
            .trigger_shift_backspace()
            .expect("Expected Shift+Backspace to convert only isolated EN segment");
        assert_eq!(rep.target_lang, Language::Thai);
        assert_eq!(rep.replacement_text, "้ำสสน");
        assert_eq!(rep.backspaces, 5);
    }

    #[test]
    fn test_long_thai_sentence_no_false_switch_to_english() {
        let mut eng = make_test_engine();
        eng.active_language = Language::Thai;
        for c in "ทำได้ให้เราไปดี".chars() {
            assert!(eng.process_keystroke(c).is_none());
        }
        eng.reset_all_buffers();
        eng.active_language = Language::Thai;
        let long_thai = "ฉันจะไปทำงานที่บ้านกับเพื่อนทุกคนเลยวันนี้ตอนเย็นและจะกลับมาทานข้าวด้วยกันนะ";
        assert!(long_thai.chars().count() >= 60);
        for c in long_thai.chars() {
            assert!(
                eng.process_keystroke(c).is_none(),
                "False switch during long Thai sentence"
            );
        }
        assert!(eng.process_keystroke(' ').is_none());
    }

    #[test]
    fn test_short_2_letter_thai_words_in_english_mode() {
        for (en_keys, expected_th) in [
            (",k ", "มา "),
            ("wx ", "ไป "),
            ("fu ", "ดี "),
            ("ot ", "นะ "),
        ] {
            let mut eng = make_test_engine();
            eng.active_language = Language::English;
            let mut rep = None;
            for c in en_keys.chars() {
                rep = eng.process_keystroke(c);
            }
            let r = rep.unwrap_or_else(|| panic!("Expected switch for '{en_keys}'"));
            assert_eq!(r.target_lang, Language::Thai);
            assert_eq!(r.replacement_text, expected_th);
            assert_eq!(r.backspaces, 3);
        }

        let mut eng_me = make_test_engine();
        eng_me.active_language = Language::English;
        for c in "me ".chars() {
            assert!(eng_me.process_keystroke(c).is_none());
        }
    }

    #[test]
    fn test_punctuation_and_urls_no_false_switch() {
        let mut eng = make_test_engine();
        for token in [
            "hello, ",
            "yes! ",
            "(test) ",
            "user@gmail.com ",
            "https:\x2F\x2Fgoogle.com ",
        ] {
            eng.reset_all_buffers();
            eng.active_language = Language::English;
            for c in token.chars() {
                assert!(
                    eng.process_keystroke(c).is_none(),
                    "False switch on '{token}'"
                );
            }
        }
    }

    #[test]
    fn test_backspace_into_word_after_space_and_shift_backspace() {
        let mut eng = make_test_engine();
        eng.mode = CorrectionMode::Offline;
        eng.active_language = Language::English;
        for c in "abc ".chars() {
            assert!(eng.process_keystroke(c).is_none());
        }
        eng.handle_backspace();
        let rep = eng
            .trigger_shift_backspace()
            .expect("Expected Shift+Backspace after backspacing space");
        assert_eq!(rep.target_lang, Language::Thai);
        assert_eq!(rep.replacement_text, "ฟิแ");
        assert_eq!(rep.backspaces, 3);
    }

    #[test]
    fn test_reset_all_buffers_prevents_stale_undo_or_last_space() {
        let mut eng = make_test_engine();
        eng.active_language = Language::English;
        for c in "l;ylfu".chars() {
            let _ = eng.process_keystroke(c);
        }
        assert!(eng.can_undo);
        eng.reset_all_buffers();
        assert!(eng.trigger_shift_backspace().is_none());

        eng.mode = CorrectionMode::Offline;
        eng.active_language = Language::English;
        for c in "c]tg8]upiN ".chars() {
            let _ = eng.process_keystroke(c);
        }
        assert!(!eng.last_space_eng.is_empty());
        eng.reset_all_buffers();
        assert!(eng.trigger_shift_backspace().is_none());
    }

    #[test]
    fn test_shift_backspace_undo_toggle_back_and_forth() {
        let mut eng = make_test_engine();
        eng.mode = CorrectionMode::Offline;
        eng.active_language = Language::English;
        for c in "test".chars() {
            assert!(eng.process_keystroke(c).is_none());
        }
        let r1 = eng.trigger_shift_backspace().expect("First switch");
        assert_eq!(r1.target_lang, Language::Thai);
        assert_eq!(r1.replacement_text, "ะำหะ");
        assert_eq!(r1.backspaces, 4);

        let r2 = eng.trigger_shift_backspace().expect("Undo switch");
        assert_eq!(r2.target_lang, Language::English);
        assert_eq!(r2.replacement_text, "test");
        assert_eq!(r2.backspaces, 4);

        let r3 = eng.trigger_shift_backspace().expect("Redo switch");
        assert_eq!(r3.target_lang, Language::Thai);
        assert_eq!(r3.replacement_text, "ะำหะ");
        assert_eq!(r3.backspaces, 4);
    }

    #[test]
    fn test_disabled_mode_does_nothing() {
        let mut eng = make_test_engine();
        eng.mode = CorrectionMode::Disabled;
        eng.active_language = Language::English;
        for c in "l;ylfu ".chars() {
            assert!(eng.process_keystroke(c).is_none());
        }
        assert!(eng.trigger_shift_backspace().is_none());

        eng.mode = CorrectionMode::Online;
        eng.set_active_process("WindowsTerminal.exe");
        for c in "l;ylfu ".chars() {
            assert!(eng.process_keystroke(c).is_none());
        }
        assert!(eng.trigger_shift_backspace().is_none());
    }

    #[test]
    fn test_lut_matches_pairs_100_percent() {
        for &(en, th) in US_TO_THAI_PAIRS {
            assert_eq!(us_to_thai_char(en), th);
            assert_eq!(thai_to_us_char(th), en);
        }
        for code in 0u32..128 {
            if let Some(c) = char::from_u32(code) {
                let expected_th = US_TO_THAI_PAIRS
                    .iter()
                    .find(|&&(e, _)| e == c)
                    .map(|&(_, t)| t)
                    .unwrap_or(c);
                assert_eq!(us_to_thai_char(c), expected_th);

                let expected_en = US_TO_THAI_PAIRS
                    .iter()
                    .find(|&&(_, t)| t == c)
                    .map(|&(e, _)| e)
                    .unwrap_or(c);
                assert_eq!(thai_to_us_char(c), expected_en);
            }
        }
        for code in 0x0E00u32..=0x0E7F {
            if let Some(c) = char::from_u32(code) {
                let expected_en = US_TO_THAI_PAIRS
                    .iter()
                    .find(|&&(_, t)| t == c)
                    .map(|&(e, _)| e)
                    .unwrap_or(c);
                assert_eq!(thai_to_us_char(c), expected_en);
            }
        }
    }

    fn simulate_app_typing(eng: &mut RightLangEngine, us_keys: &str) -> (String, usize) {
        let mut screen = String::new();
        let mut switch_count = 0usize;
        for c in us_keys.chars() {
            let shown = match eng.active_language {
                Language::English => c,
                Language::Thai => {
                    if c == ' ' || c == '\n' || c == '\t' {
                        c
                    } else {
                        us_to_thai_char(c)
                    }
                }
            };
            screen.push(shown);
            if let Some(rep) = eng.process_keystroke(c) {
                for _ in 0..rep.backspaces {
                    let _ = screen.pop();
                }
                screen.push_str(&rep.replacement_text);
                switch_count += 1;
            }
        }
        (screen, switch_count)
    }

    #[test]
    fn test_discord_online_offline_and_no_false_prefix_split() {
        let mut eng = make_test_engine();
        eng.active_language = Language::Thai;
        let (out, switches) = simulate_app_typing(&mut eng, "discord ");
        assert_eq!(out, "discord ");
        assert_eq!(switches, 1);

        let mut eng_dis = make_test_engine();
        eng_dis.active_language = Language::Thai;
        for c in "dis".chars() {
            assert!(
                eng_dis.process_keystroke(c).is_none(),
                "Should not mid-word switch on 'dis'"
            );
        }

        eng_dis.mode = CorrectionMode::Offline;
        let r_dis = eng_dis
            .trigger_shift_backspace()
            .expect("Expected Shift+Backspace on 'กรห'");
        assert_eq!(r_dis.target_lang, Language::English);
        assert_eq!(r_dis.replacement_text, "dis");
        assert_eq!(r_dis.backspaces, 3);

        let mut eng_off = make_test_engine();
        eng_off.mode = CorrectionMode::Offline;
        eng_off.active_language = Language::Thai;
        for c in "discord".chars() {
            assert!(eng_off.process_keystroke(c).is_none());
        }
        let r_discord = eng_off
            .trigger_shift_backspace()
            .expect("Expected Shift+Backspace on 'กรหแนพก'");
        assert_eq!(r_discord.target_lang, Language::English);
        assert_eq!(r_discord.replacement_text, "discord");
        assert_eq!(r_discord.backspaces, 7);

        let mut eng_func = make_test_engine();
        eng_func.mode = CorrectionMode::Offline;
        eng_func.active_language = Language::Thai;
        for c in "func".chars() {
            assert!(eng_func.process_keystroke(c).is_none());
        }
        let r_func = eng_func
            .trigger_shift_backspace()
            .expect("Expected Shift+Backspace on 'ดีืแ'");
        assert_eq!(r_func.replacement_text, "func");
        assert_eq!(r_func.backspaces, 4);

        let mut eng_diff = make_test_engine();
        eng_diff.mode = CorrectionMode::Offline;
        eng_diff.active_language = Language::Thai;
        for c in "diff".chars() {
            assert!(eng_diff.process_keystroke(c).is_none());
        }
        let r_diff = eng_diff
            .trigger_shift_backspace()
            .expect("Expected Shift+Backspace on 'กรดด'");
        assert_eq!(r_diff.replacement_text, "diff");
        assert_eq!(r_diff.backspaces, 4);

        let mut eng_sudo = make_test_engine();
        eng_sudo.active_language = Language::Thai;
        let (sudo_out, _) = simulate_app_typing(&mut eng_sudo, "sudo ");
        assert_eq!(sudo_out, "sudo ");
    }

    #[test]
    fn test_long_thai_midword_tail_in_not_reverted_at_space() {
        let mut eng = make_test_engine();
        eng.active_language = Language::English;
        let (out, switches) = simulate_app_typing(&mut eng, "c]tg8]upiN ");
        assert_eq!(out, "และเคลียร์ ");
        assert_eq!(switches, 1);
    }

    #[test]
    fn test_win11_notepad_and_word_leading_diacritic_backspaces() {
        for proc_name in ["notepad.exe", "winword.exe"] {
            let mut eng = make_test_engine();
            eng.set_active_process(proc_name);
            eng.active_language = Language::Thai;
            let mut rep_hell = None;
            for c in "hell".chars() {
                if let Some(r) = eng.process_keystroke(c) {
                    rep_hell = Some(r);
                    break;
                }
            }
            let r1 = rep_hell.expect("Expected switch on 'hell'");
            assert_eq!(r1.replacement_text, "hell");
            assert_eq!(r1.backspaces, 4);

            eng.reset_all_buffers();
            eng.active_language = Language::Thai;
            let mut rep_user = None;
            for c in "user".chars() {
                if let Some(r) = eng.process_keystroke(c) {
                    rep_user = Some(r);
                    break;
                }
            }
            let r2 = rep_user.expect("Expected switch on 'user'");
            assert_eq!(r2.replacement_text, "user");
            assert_eq!(r2.backspaces, 4);
        }
    }

    #[test]
    fn test_user_dict_garbage_filter_blocks_gaming_wasd_and_bad_thai() {
        assert!(!is_sane_user_word_en("aaaa"));
        assert!(!is_sane_user_word_en("wssssssssss"));
        assert!(!is_sane_user_word_en("wsdwdd"));
        assert!(!is_sane_user_word_en("daaaaaaaaaaaaaaaaaaawwraw"));
        assert!(is_sane_user_word_en("discord"));
        assert!(is_sane_user_word_en("chatgpt"));
        assert!(is_sane_user_word_en("keyswitch"));

        assert!(!is_sane_user_word_th("าำั"));
        assert!(!is_sane_user_word_th("ๅชุด"));
        assert!(!is_sane_user_word_th("ห๊าาาาาา"));
        assert!(is_sane_user_word_th("เคลีย"));
        assert!(is_sane_user_word_th("อัปเดต"));
        assert!(is_sane_user_word_th("ศุภกฤต"));
    }

    #[test]
    fn test_reconcile_replacement_queue_prevents_stranded_chars() {
        let rep = PendingOsReplacement {
            backspaces: 4,
            target_lang: Language::English,
            replacement_text: "disc".to_string(),
        };

        let p1 = reconcile_replacement_queue(&rep, &[DeferredKey::Printable('o')]);
        assert!(!p1.aborted);
        assert_eq!(p1.backspaces, 5);
        assert_eq!(p1.base_text, "disc");
        assert_eq!(p1.replay_keys, vec![DeferredKey::Printable('o')]);

        let p2 = reconcile_replacement_queue(&rep, &[DeferredKey::Backspace]);
        assert!(!p2.aborted);
        assert_eq!(p2.backspaces, 3);
        assert_eq!(p2.base_text, "dis");
        assert!(p2.replay_keys.is_empty());

        let p3 = reconcile_replacement_queue(
            &rep,
            &[DeferredKey::Printable('o'), DeferredKey::Backspace],
        );
        assert!(!p3.aborted);
        assert_eq!(p3.backspaces, 4);
        assert_eq!(p3.base_text, "disc");
        assert!(p3.replay_keys.is_empty());

        let p4 = reconcile_replacement_queue(&rep, &[DeferredKey::Boundary(' ')]);
        assert!(!p4.aborted);
        assert_eq!(p4.backspaces, 5);
        assert_eq!(p4.base_text, "disc");
        assert_eq!(p4.replay_keys, vec![DeferredKey::Boundary(' ')]);

        let p5 = reconcile_replacement_queue(&rep, &[DeferredKey::Boundary('\n')]);
        assert!(p5.aborted);
    }

    #[test]
    fn test_modern_english_words_and_fast_evaluation_latency() {
        for word in ["youtube ", "github ", "chatgpt ", "shopee ", "vscode "] {
            let mut eng = make_test_engine();
            eng.active_language = Language::Thai;
            let (out, switches) = simulate_app_typing(&mut eng, word);
            assert_eq!(out, word, "Failed auto-switch for '{word}'");
            assert!(switches >= 1, "Expected switch for '{word}'");
        }

        let mut eng = make_test_engine();
        let t0 = std::time::Instant::now();
        let mut total_keys = 0usize;

        eng.active_language = Language::Thai;
        for c in "discord ".chars() {
            let _ = eng.process_keystroke(c);
            total_keys += 1;
        }
        eng.reset_all_buffers();
        eng.active_language = Language::Thai;
        for c in "สวัสดีครับวันนี้สบายดีไหม ".chars() {
            let _ = eng.process_keystroke(c);
            total_keys += 1;
        }
        eng.reset_all_buffers();
        eng.active_language = Language::English;
        for c in "c]tg8]upiN ".chars() {
            let _ = eng.process_keystroke(c);
            total_keys += 1;
        }
        eng.reset_all_buffers();
        eng.active_language = Language::English;
        for c in "discord ".chars() {
            let _ = eng.process_keystroke(c);
            total_keys += 1;
        }

        let elapsed = t0.elapsed();
        let avg_ms = elapsed.as_secs_f64() * 1000.0 / (total_keys as f64);
        assert!(
            avg_ms < 5.0,
            "Evaluation too slow: {avg_ms:.3} ms/key ({elapsed:?} for {total_keys} keys)"
        );
    }

    #[test]
    fn test_chromium_extra_backspaces_first_word_only() {
        assert_eq!(chromium_extra_backspaces("chrome", true, 4), 1);
        assert_eq!(chromium_extra_backspaces("msedge", true, 2), 1);
        assert_eq!(chromium_extra_backspaces("brave", true, 4), 1);
        assert_eq!(chromium_extra_backspaces("chrome", false, 4), 0);
        assert_eq!(chromium_extra_backspaces("chrome", true, 1), 0);
        assert_eq!(chromium_extra_backspaces("notepad", true, 4), 0);
        assert_eq!(chromium_extra_backspaces("discord", true, 4), 0);
    }

    #[test]
    fn test_mode_persistence_roundtrip_and_atomic_write() {
        let mut eng = make_test_engine();
        eng.mode = CorrectionMode::Offline;
        eng.thai_ui = false;
        let serialized = eng.format_config_str();
        assert!(serialized.contains("mode offline"));
        assert!(serialized.contains("ui-lang en"));

        let mut eng2 = make_test_engine();
        eng2.load_config_str(&serialized);
        assert_eq!(eng2.mode, CorrectionMode::Offline);
        assert!(!eng2.thai_ui);

        eng2.mode = CorrectionMode::Disabled;
        let serialized2 = eng2.format_config_str();
        let mut eng3 = make_test_engine();
        eng3.load_config_str(&serialized2);
        assert_eq!(eng3.mode, CorrectionMode::Disabled);

        let tmp_file = std::env::temp_dir().join("keyswitch_atomic_test.txt");
        write_file_atomic(&tmp_file, &serialized).expect("initial atomic write should succeed");
        assert_eq!(fs::read_to_string(&tmp_file).expect("read initial"), serialized);
        write_file_atomic(&tmp_file, &serialized2).expect("overwrite atomic write should succeed");
        let read_back = fs::read_to_string(&tmp_file).expect("read back");
        assert_eq!(read_back, serialized2);
        let _ = fs::remove_file(&tmp_file);
    }

    #[test]
    fn test_compact_arena_exact_prefix_and_user_word() {
        let mut f = WordDictFilter::new(
            Language::Thai,
            vec!["สวัสดี".into(), "สบายดี".into(), "ทดสอบ".into()],
            vec![],
        );
        assert!(f.contains_word("สวัสดี"));
        assert!(!f.contains_word("สวัส"));
        assert!(f.has_prefix("สวัส"));
        assert!(!f.has_prefix("กขค"));
        assert!(f.add_user_word("คีย์สวิตช์"));
        assert!(f.contains_word("คีย์สวิตช์"));
        assert!(f.has_prefix("คีย์"));
        assert!(!f.add_user_word("คีย์สวิตช์"));
    }

    #[test]
    fn test_smart_caps_lock_hello_to_thai_and_shift_preserved() {
        assert!(is_all_caps_ascii_word("HELLO"));
        assert!(is_all_caps_ascii_word("DISCORD"));
        assert!(!is_all_caps_ascii_word("Hello"));
        assert!(!is_all_caps_ascii_word("E"));
        assert_eq!(convert_string_language_smart("HELLO", true), "้ำสสน");
        assert_eq!(convert_string_language_smart("E", true), "ฎ");
        assert_eq!(convert_string_language_smart("HELLO", false), "็ฎศศฯ");
        assert_eq!(
            vk_to_us_char_for_lang(0x48, false, true, Language::Thai, true),
            Some('h')
        );
        assert_eq!(
            vk_to_us_char_for_lang(0x45, true, false, Language::Thai, true),
            Some('E')
        );
        assert_eq!(
            vk_to_us_char_for_lang(0x48, false, true, Language::English, true),
            Some('H')
        );
        let mut eng = make_test_engine();
        eng.active_language = Language::English;
        for ch in "HELLO".chars() {
            let _ = eng.process_keystroke(ch);
        }
        let rep = eng
            .trigger_shift_backspace()
            .expect("Shift+Backspace should convert HELLO to unshifted Thai");
        assert_eq!(rep.target_lang, Language::Thai);
        assert_eq!(rep.replacement_text, "้ำสสน");
    }

    #[test]
    fn test_bigram_scorer_and_smart_caps_config_roundtrip() {
        assert!(en_bigram_score("discord") > en_bigram_score("rskdqpz"));
        assert!(thai_bigram_score("สวัสดี") > thai_bigram_score("็ฎศศฯ"));
        let mut eng = make_test_engine();
        assert!(eng.smart_caps_lock);
        eng.smart_caps_lock = false;
        let cfg = eng.format_config_str();
        assert!(cfg.contains("smart-caps off"));
        let mut eng2 = make_test_engine();
        eng2.load_config_str(&cfg);
        assert!(!eng2.smart_caps_lock);
    }

    #[test]
    fn test_all_caps_thai_auto_switch_and_bigram_unknown_en() {
        let mut eng = make_test_engine();
        eng.active_language = Language::English;
        let mut switched = None;
        for ch in "L;YLFU".chars() {
            if let Some(r) = eng.process_keystroke(ch) {
                switched = Some(r);
                break;
            }
        }
        let rep = switched.expect("L;YLFU with smart caps lock should auto-switch to Thai");
        assert_eq!(rep.target_lang, Language::Thai);
        assert_eq!(rep.replacement_text, "สวัสดี");

        let mut eng2 = make_test_engine();
        eng2.active_language = Language::Thai;
        let mut switched2 = None;
        for ch in "verstalon ".chars() {
            if let Some(r) = eng2.process_keystroke(ch) {
                switched2 = Some(r);
                break;
            }
        }
        let rep2 = switched2.expect("Unknown English word with strong EN bigrams should switch at space");
        assert_eq!(rep2.target_lang, Language::English);
        assert_eq!(rep2.replacement_text, "verstalon ");
    }

    #[test]
    fn test_smart_caps_learn_word_suffix_and_status_kind() {
        assert_eq!(NotificationKind::Status.title(true), "KeySwitch — สถานะ");
        assert_eq!(NotificationKind::Status.title(false), "KeySwitch — Status");

        let mut eng = make_test_engine();
        eng.active_language = Language::English;
        eng.eng_filter.buffer = "testL;YLFU".to_string();
        eng.thai_filter.buffer = convert_string_language("testL;YLFU");
        eng.char_counts = vec![1; 10];
        eng.switch_buffer_suffix_to(4, Language::Thai, NotificationKind::ManualCorrection);
        let rep = eng
            .pending_os_replacement
            .take()
            .expect("suffix switch should emit replacement");
        assert_eq!(rep.replacement_text, "สวัสดี");

        let mut eng2 = make_test_engine();
        eng2.active_language = Language::English;
        for ch in "ASDF".chars() {
            let _ = eng2.process_keystroke(ch);
        }
        eng2.switch_buffer_to(Language::Thai, NotificationKind::ManualCorrection);
        assert_eq!(eng2.active_language, Language::Thai);
        let learned_cand = eng2.current_thai_word_for_learning();
        assert_eq!(learned_cand, "ฟหกด");
    }
}
