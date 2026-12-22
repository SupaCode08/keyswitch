# KeySwitch v3 Turbo & Lean Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Cut KeySwitch's codebase roughly in half (~6,440 -> ~3,200 lines) while making it faster, lighter in RAM, more accurate, and equipped with Smart Caps Lock (`HELLO` -> `้ำสสน` and auto-release Caps Lock when switching to Thai).

**Architecture:** Replace the triple-stored dictionary and 650-line fuzzy Levenshtein DP in `src/engine.rs` with a single flat UTF-8 arena (`O(log N)` binary search) plus Thai phonotactics, lightweight EN/TH bigram scoring, and Smart Caps Lock conversion. In `src/main.rs`, delete ~1,200 lines of custom GDI installer/config forms, move all controls into the native Tray menu + Toast, make the keyboard hook lock-free (`AtomicUsize` + `OnceLock`), auto-release `VK_CAPITAL` on Thai switch, and batch `SendInput` on non-Chromium apps.

**Tech Stack:** Rust (stable GNU toolchain, `--offline`), Native Win32 API (`winapi`), zero external GUI/runtime crates.

**Spec:** `docs/superpowers/specs/2026-12-22-keyswitch-v3-turbo-lean-design.md`

## Global Constraints

- Zero `//` or `///` comments in `build.rs`, `src/engine.rs`, `src/main.rs`.
- `cargo check --offline --all-targets` and `cargo test --offline` must pass with 0 warnings and 0 errors.
- Window / tray / taskbar title strictly `"KeySwitch"`.
- Full `--install` / `--uninstall` / `--autostart` support with `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\KeySwitch` (`InstallLocation`, `EstimatedSize`, `NoModify=1`, `NoRepair=1`, `UninstallString`).
- Preserve all 28 existing regression behaviors (Chrome Omnibox `กdisc`, `กรหcord`, Win11 Notepad, Discord, Shift+Backspace undo, atomic config/dict writes).

## Review Focus

- **ALL-CAPS English to Thai (`HELLO` -> `้ำสสน`) vs physical Shift (`E` -> `ฎ`)**: ALL-CAPS words (>=2 uppercase ASCII letters, 0 lowercase) must un-shift when converting to Thai, while single shifted letters or mixed-case (`Hello`) must still preserve physical Shift.
- **Thai typing while Caps Lock is physically ON**: Typing Thai with Caps Lock ON must not produce shifted Thai (`็ฎศศฯ`), and switching to Thai must auto-release Caps Lock when `smart_caps_lock` is enabled.
- **Non-ASCII / Thai UTF-8 prefix & exact lookup in Flat Arena**: Binary search over UTF-8 byte slices must handle multi-byte Thai words, compound Thai splits (`try_compose` / `try_compose_prefix`), and newly added user words without corruption or panics.
- **Chromium vs Non-Chromium `SendInput` batching**: Non-Chromium apps use single batched `SendInput` for `VK_BACK`, while Chromium browsers (`chrome`, `msedge`, `brave`, `opera`, `vivaldi`) retain per-key scan-code sequencing and `+1 VK_BACK` first-word guard.
- **Re-launching `KeySwitch.exe` from Desktop while already running**: Must send `CMD_SHOW_STATUS` to the existing instance and display a brief status Toast instead of crashing or silently doing nothing.

---

### Task 1: Replace `WordDictFilter` with Flat UTF-8 Arena & Remove Fuzzy DP

**Files:**
- Modify: `src/engine.rs` (lines ~460–1125 and tests)

**Interfaces:**
- Consumes: `COMMON_SHORT_EN`, `COMMON_MODERN_EN`, `is_sane_user_word_en`, `is_sane_user_word_th`, `Language`
- Produces:
  - `pub struct WordDictFilter { pub language: Language, pub user_words: BTreeSet<String>, arena: String, entries: Vec<(u32, u16)>, pub buffer: String }`
  - `pub fn new(language: Language, base_words: Vec<String>, user_words: Vec<String>) -> Self`
  - `pub fn rebuild(&mut self, base_words: Vec<String>, user_words: Vec<String>)`
  - `pub fn contains_word(&self, w: &str) -> bool`
  - `pub fn has_prefix(&self, prefix: &str) -> bool`
  - `pub fn add_user_word(&mut self, word: &str) -> bool`
  - `pub fn evaluate_mode(&self, s: &str, prefix_only: bool) -> FilterEval`
  - `pub fn evaluate(&self, s: &str) -> FilterEval`

- [ ] **Step 1: Add unit test `test_compact_arena_exact_prefix_and_user_word` in `src/engine.rs`**

```rust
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
}
```

- [ ] **Step 2: Run test to verify it fails (`contains_word` not defined)**

Run: `cargo test --offline test_compact_arena_exact_prefix_and_user_word`
Expected: FAIL (compile error: no method `contains_word`).

- [ ] **Step 3: Refactor `WordDictFilter` in `src/engine.rs`**

Delete `CharDistanceKind`, `DistanceConfig`, `WordSlice`, `FlatTrieNode`, `INVALID_NODE`, `collect_char_offsets`, `compute_dp_step`, `get_change_distance`, and `build_distance_map`. Implement `WordDictFilter` backed by a single `arena: String` and sorted `entries: Vec<(u32, u16)>` (byte offset + byte len), with binary search for `contains_word` and `has_prefix`, sorted insertion on `add_user_word`, and zero-allocation `evaluate_mode` using `contains_word`, `has_prefix`, `try_compose`, and `try_compose_prefix`.

- [ ] **Step 4: Run all tests**

Run: `cargo test --offline`
Expected: PASS (29 passed, 0 failed, 0 warnings).

- [ ] **Step 5: Commit**

```bash
git add src/engine.rs
git commit -m "perf(engine): replace triple-stored dict and fuzzy DP with flat UTF-8 arena"
```

---

### Task 2: Add Smart Caps Lock & Thai/English Bigram Scorer in `src/engine.rs`

**Files:**
- Modify: `src/engine.rs`

**Interfaces:**
- Consumes: `WordDictFilter`, `us_to_thai_char`, `thai_to_us_char`, `has_valid_thai_sequence`, `Language`
- Produces:
  - `pub fn is_all_caps_ascii_word(s: &str) -> bool`
  - `pub fn convert_string_language_smart(s: &str, smart_caps: bool) -> String`
  - `pub fn vk_to_us_char_for_lang(vk: u32, shift: bool, caps_lock: bool, active_lang: Language, smart_caps: bool) -> Option<char>`
  - `pub fn thai_bigram_score(s: &str) -> i32`
  - `pub fn en_bigram_score(s: &str) -> i32`
  - `RightLangEngine.smart_caps_lock: bool` (default `true`, persisted as `smart-caps on|off` in `[misc]` of `config.txt`)

- [ ] **Step 1: Add unit tests `test_smart_caps_lock_hello_to_thai_and_shift_preserved` and `test_bigram_scorer_tiebreaker` in `src/engine.rs`**

```rust
#[test]
fn test_smart_caps_lock_hello_to_thai_and_shift_preserved() {
    assert!(is_all_caps_ascii_word("HELLO"));
    assert!(!is_all_caps_ascii_word("Hello"));
    assert!(!is_all_caps_ascii_word("E"));
    assert_eq!(convert_string_language_smart("HELLO", true), "้ำสสน");
    assert_eq!(convert_string_language_smart("E", true), "ฎ");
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
}

#[test]
fn test_bigram_scorer_tiebreaker() {
    assert!(en_bigram_score("discord") > en_bigram_score("rskdqpz"));
    assert!(thai_bigram_score("สวัสดี") > thai_bigram_score("็ฎศศฯ"));
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test --offline test_smart_caps_lock_hello_to_thai_and_shift_preserved`
Expected: FAIL (functions not defined).

- [ ] **Step 3: Implement Smart Caps Lock helpers, config persistence, and bigram tie-breaker in `src/engine.rs`**

Implement `is_all_caps_ascii_word`, `convert_string_language_smart`, `vk_to_us_char_for_lang`, `thai_bigram_score`, `en_bigram_score`, add `smart_caps_lock: bool` (default `true`) to `RightLangEngine` + `load_config_str` / `format_config_str`, and use `convert_string_language_smart` in `trigger_shift_backspace` / auto-switch when `smart_caps_lock` is true.

- [ ] **Step 4: Run all tests**

Run: `cargo test --offline`
Expected: PASS (31 passed, 0 failed, 0 warnings).

- [ ] **Step 5: Commit**

```bash
git add src/engine.rs
git commit -m "feat(engine): add Smart Caps Lock (HELLO -> ้ำสสน) and EN/TH bigram scorer"
```

---

### Task 3: Prune GDI Forms (~1,200 Lines), Lock-Free Hook, Fast SendInput & Smart Caps Lock OS Integration (`src/main.rs`)

**Files:**
- Modify: `src/main.rs`

**Interfaces:**
- Consumes from `src/engine.rs`:
  - `vk_to_us_char_for_lang`, `convert_string_language_smart`, `chromium_extra_backspaces`, `reconcile_replacement_queue`, `RightLangEngine` (`smart_caps_lock`, `save_config_only`, `save_user_dicts_only`)
- Produces:
  - Lean `src/main.rs` (~1,350–1,550 lines) with lock-free `MAIN_HWND_ATOM: AtomicUsize` and `HOOK_TX: OnceLock<Sender<HookEvent>>`
  - `unsafe fn release_caps_lock_if_on()` called on Thai layout switch when `smart_caps_lock` is enabled
  - Batched `SendInput` for non-Chromium apps; safe tightened sequence for Chromium browsers
  - Native Tray right-click menu with `Online`, `Offline`, `Disabled`, `Smart Caps Lock`, `Show Toast`, `Auto-Start`, `UI Language (ไทย/EN)`, `Exit`
  - `CMD_SHOW_STATUS` on single-instance re-launch showing status Toast

- [ ] **Step 1: Refactor `src/main.rs` cleanly**

Delete `ActiveView`, `ConfigDraft`, `ClickRegion`, `render_installer_wizard_dc`, `render_config_dc`, `draw_wizard_button`, `draw_checkbox_row`, `draw_button`, `draw_keyswitch_badge`, `show_dropdown_popup`, `handle_dialog_action_safe`, `open_dialog_view_safe`, `close_dialog_to_tray_safe`, and `--setup` wizard. Replace `MAIN_HWND`/`HOOK_SENDER` mutexes with `AtomicUsize` + `OnceLock`. Wire `release_caps_lock_if_on()`, `vk_to_us_char_for_lang`, `convert_string_language_smart`, batched `SendInput`, expanded Tray menu, and `CMD_SHOW_STATUS`. Keep `0` `//` comments.

- [ ] **Step 2: Verify zero comments, compile check, and all unit tests**

Run:
```powershell
Select-String -Path build.rs, src\engine.rs, src\main.rs -Pattern '//'
cargo check --offline --all-targets
cargo test --offline
```
Expected: `0` matches, `0` errors, `0` warnings, `31 passed; 0 failed`.

- [ ] **Step 3: Commit**

```bash
git add src/main.rs
git commit -m "refactor(main): prune GDI forms, lock-free hook, batched SendInput, Smart Caps Lock"
```

---

### Task 4: Release Build, Clean Reinstall, Line-Count Audit, Push & Docs

**Files:**
- Modify: `C:\Users\supak\Documents\Obsidian Restored\05 Projects\KeySwitch.md`
- Modify: `C:\Users\supak\.gemini\antigravity\memory\core\CURRENT_CONTEXT.md`

- [ ] **Step 1: Verify line count reduction & build release**

Run:
```powershell
(Get-Content build.rs, src\engine.rs, src\main.rs | Measure-Object -Line).Lines
cargo build --release --offline
```
Expected: Total lines ~3,000–3,500 (~45–55% reduction), release build succeeds with `0` warnings.

- [ ] **Step 2: Clean uninstall & reinstall, verify SHA256 + Revo registry, stop isolated process**

Run `--uninstall`, delete `%LOCALAPPDATA%\Programs\KeySwitch`, run `target\release\rightlang.exe --install` (`WaitForExit(15000)`), confirm SHA256 match + `HKCU\...\Uninstall\KeySwitch` (`InstallLocation`, `EstimatedSize`, `NoModify=1`, `NoRepair=1`), and stop isolated `KeySwitch.exe` so Desktop launch works cleanly.

- [ ] **Step 3: Commit spec/plan, push to `origin/main`, remove temp clone, update Obsidian & memory**

Push `main`, remove `C:\Users\supak\.gemini\antigravity\scratch\keyswitch`, update `KeySwitch.md` and `CURRENT_CONTEXT.md` with new commit hash, SHA256, line count, and test results.
