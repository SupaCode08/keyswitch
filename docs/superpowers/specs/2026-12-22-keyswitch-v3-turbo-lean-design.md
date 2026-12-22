# KeySwitch v3 — Turbo, Lean & Smart Caps Lock Design

## 1. Intent & Why
Make KeySwitch feel instantaneous, ultra-lightweight, and far more accurate in daily Windows 11 typing, while cutting ~50% of codebase bloat (~6,440 lines -> ~3,200 lines) so every remaining line is essential, fast, and maintainable. Fix the Windows Thai Caps Lock annoyance so switching to Thai or converting ALL-CAPS words like `HELLO` never gets stuck in shifted Thai characters (`็ฎศศฯ`), producing unshifted Thai (`้ำสสน`) cleanly.

## 2. Goals, Non-Goals & Anti-Goals
- **Goals**:
  1. **Smart Caps Lock**:
     - Auto-release OS Caps Lock (`VK_CAPITAL`) whenever switching to Thai layout (via KeySwitch auto-switch, `Shift+Backspace`, `Shift+CapsLock`, or manual Windows language switch while Caps Lock is ON).
     - Ignore Caps Lock as Shift when mapping Thai keystrokes, and lowercase ALL-CAPS English words before Thai mapping when converting (`HELLO` -> `้ำสสน`), while still honoring physical `Shift` for shifted Thai characters (`ฎ`, `ฑ`, `ธ`, `ฆ`, etc.).
  2. **100x Smoother & Faster**:
     - Lock-free keyboard hook hot path (`AtomicUsize` for `MAIN_HWND`, `OnceLock<mpsc::Sender<HookEvent>>` instead of `Mutex` on every keystroke).
     - Batched `SendInput` for non-Chromium apps (0ms inter-backspace sleep) and tightened safe timing for Chromium browsers (`chrome`, `msedge`, `brave`, `opera`, `vivaldi`), preserving 100% immunity to `กdisc` / `กรหcord`.
     - Zero-allocation hot path in `WordDictFilter` evaluation.
  3. **Lighter RAM & Startup**:
     - Replace triple-stored dictionary (`HashSet<String>` + `Vec<char>` + per-node `Vec<u32>` `FlatTrieNode`) with a single flat UTF-8 string arena + sorted offset table (binary search for exact & prefix lookup) + compact `u64` FNV-1a hash set.
  4. **Higher Accuracy**:
     - Add Thai phonotactic validator (rejects impossible Thai consonant/vowel/tone sequences) + lightweight Thai/English character bigram scorer as a tie-breaker for unknown/slang/modern words.
     - Preserve all 28 existing regression behaviors (Chrome Omnibox, Discord, Win11 Notepad, mixed Thai-English splits, URL/code safety, Shift+Backspace undo).
  5. **Cut ~50% of Codebase Bloat**:
     - Remove ~1,200 lines of custom GDI `InstallerWizard` (`--setup`) and `ConfigForm` (`ConfigDraft`, `ClickRegion`, `show_dropdown_popup`, `draw_wizard_button`, `render_installer_wizard_dc`, `render_config_dc`).
     - Move all essential settings directly into the native **System Tray right-click menu** (Mode: Online/Offline/Disabled, Smart Caps Lock, Show Toast, Auto-Start, UI Language: ไทย/EN, Exit).
     - Double-clicking `KeySwitch.lnk` when already running shows a brief status Toast (`KeySwitch กำลังทำงานอยู่`) + opens the Tray menu instead of a giant custom GDI window.
     - Remove ~650 lines of unused/slow fuzzy Levenshtein DP (`DistanceConfig`, `CharDistanceKind`, `build_distance_map`, `compute_dp_step`, `get_change_distance`).
- **Non-Goals**:
  - Adding external GUI frameworks or third-party Rust crates (stay pure Rust + `winapi`).
  - Changing install location (`%LOCALAPPDATA%\Programs\KeySwitch`), Uninstall registry (Revo Uninstaller support), or single-binary distribution.
- **Anti-Goals**:
  - Regressing Chrome Omnibox / NTP Search Box (`กdisc`, `กรหcord`) or breaking physical `Shift` in Thai.
  - Leaving any `//` or `///` comments in `build.rs`, `src/engine.rs`, or `src/main.rs`.

## 3. Constraints
- Windows 11 native Win32 (`winapi`), offline Cargo build (`--offline`), zero warnings, zero `//` comments.
- Window/tray title strictly `"KeySwitch"`.
- Full `--install` / `--uninstall` / `--autostart` support with Revo Uninstaller registry metadata (`InstallLocation`, `EstimatedSize`, `NoModify`, `NoRepair`).

## 4. Approaches Considered
1. **Approach 1 (Selected): Core Turbo + Smart Caps Lock + Aggressive Pruning (~50% code cut)**
   - Keep proven Rust + Win32 hook/defer architecture, replace bloated `WordDictFilter` + fuzzy DP with flat UTF-8 arena + Thai phonotactics + bigram scorer, add Smart Caps Lock, make hook lock-free, batch `SendInput`, and replace 1,200 lines of custom GDI forms with native Tray menu + Toast.
   - *Trade-off*: No separate Settings window (all settings live in the instant native Tray menu); cuts ~50% of lines while maximizing speed, RAM savings, and accuracy.
2. **Approach 2: Full V3 Statistical DAWG/FST Rewrite**
   - *Rejected*: High risk of regressing subtle Windows/Chromium edge cases already solved and tested.
3. **Approach 3: Minimal Caps Lock + Sleep Patch Only**
   - *Rejected*: Does not cut codebase bloat or significantly improve RAM and accuracy.

## 5. Architecture Decisions & Key Components
- **`src/engine.rs` (~1,400–1,550 lines incl. unit tests)**:
  - `CompactWordDict`: single contiguous `String` arena + sorted `Vec<(u32, u16)>` offsets for O(log N) exact + prefix lookup (zero per-word heap allocs).
  - `thai_bigram_score` / `en_bigram_score` + `has_valid_thai_sequence` phonotactic rules for fast, accurate unknown-word & ALL-CAPS disambiguation.
  - `us_to_thai_char_unshifted` / `convert_string_language_smart`: strips Caps Lock uppercase when converting ALL-CAPS English (`HELLO` -> `้ำสสน`), preserves physical Shift when mixed-case.
  - `RightLangEngine`: preserves all existing state transitions, `chromium_extra_backspaces`, `reconcile_replacement_queue`, `save_config_only`, `save_user_dicts_only`, `write_file_atomic`, plus `smart_caps_lock` config toggle (default `true`).
- **`src/main.rs` (~1,350–1,500 lines)**:
  - Lock-free keyboard hook: `MAIN_HWND_ATOM: AtomicUsize`, `HOOK_TX: OnceLock<Sender<HookEvent>>`.
  - Smart Caps Lock in hook + `switch_windows_input_language`: auto-releases `VK_CAPITAL` when switching to Thai, ignores `caps_on` when mapping Thai keystrokes.
  - Fast `execute_os_replacement`: single batched `SendInput` for non-Chromium apps; tightened safe per-key sequence for Chromium browsers.
  - Native Tray Menu with all controls (Mode, Smart Caps Lock, Show Toast, Auto-Start, UI Language, Exit) + Toast Undo window (`KeySwitchToast`).
  - Re-launching `KeySwitch.exe` while already running posts `CMD_SHOW_STATUS` to show a quick status Toast.
  - Clean `--install`, `--uninstall`, `--autostart` with Revo Uninstaller metadata and embedded `OUT_DIR/keyswitch.ico`.

## 6. Verification Plan
- `Select-String -Path build.rs, src\engine.rs, src\main.rs -Pattern "//"` == `0`.
- `cargo check --offline --all-targets` == `0` errors, `0` warnings.
- `cargo test --offline` passes all existing 28 tests + new tests for:
  - Smart Caps Lock (`HELLO` -> `้ำสสน`, mixed-case physical Shift preserved, Thai typing with Caps Lock ON).
  - `CompactWordDict` exact/prefix/compound lookup & latency benchmark.
  - Bigram/phonotactic disambiguation.
- Line count check confirming ~45–55% reduction across `src/engine.rs` + `src/main.rs`.
- Release build + clean reinstall + SHA256 + Revo Registry verification + stop isolated process.
