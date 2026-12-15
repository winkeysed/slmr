//! `slmm-core` — платформонезависимое ядро плеера: текст, LRC, оформление,
//! компоновка, обложка, настройки, очередь, коды клавиш. Ядро не знает ни про
//! `windows`, ни про сеть, ни про звук: так логику можно тестировать без
//! консоли и устройства.
//!
//! Порт `src/core/*.h` из C++-версии. Порядок переноса — `reRust.md` §5.2.

#![forbid(unsafe_code)]

pub mod appearance;
pub mod art;
pub mod cache;
pub mod config;
pub mod frame;
pub mod keys;
pub mod layout;
pub mod lyrics;
pub mod music_source;
pub mod net_config;
pub mod options;
pub mod playback;
pub mod proxy_config;
pub mod queue;
pub mod source_link;
pub mod text;
pub mod tracks;

mod json;

pub use appearance::{
    ART_SCALE_STEP, ART_SPEED_STEP, BAR_STYLE_COUNT, BarStyle, COLOR_NAMES, COLOR_ROLE_COUNT,
    ColorRole, LAYOUT_MODE_COUNT, LayoutMode, MAX_ART_SCALE, MAX_ART_SPEED, MIN_ART_SCALE,
    MIN_ART_SPEED, Palette, RoleColor, THEME_BG_NORMAL, THEME_BG_SELECTED, THEME_COUNT, THEMES,
    ThemeDef, VGA_RGB, apply_color_override, art_frame_ms, bar_empty_glyph, bar_fill_glyph,
    bar_volume_fill_glyph, clamp_art_scale, clamp_art_speed, color_index_by_name, is_rgb_theme,
    make_palette, nearest_vga_color, next_art_scale, next_art_speed, next_theme_index,
    parse_color_value, role_by_name, scaled_art_size, theme_index_by_name, theme_name, theme_title,
};
pub use art::{AsciiArt, art_luminance, art_shade};
pub use cache::{
    CacheEntry, cache_extension_from_content_type, cache_extension_from_url, cache_file_name,
    cache_hash, cache_safe_name, cache_source_folder, cache_total_bytes, plan_cache_eviction,
};
pub use config::{
    CONFIG_VERSION, Config, ConfigError, LrcLibConfig, MAX_STORED_LYRIC_OFFSETS,
    MAX_STORED_THEME_COLORS, RESUME_TAIL_MS, parse_config, resume_position, write_config,
};
pub use frame::{Rect, diff_rect, diff_rect_by};
pub use keys::{
    KEY_DOWN, KEY_END, KEY_HOME, KEY_LEFT, KEY_PAGE_DOWN, KEY_PAGE_UP, KEY_RIGHT, KEY_UP, VK_BACK,
    VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_NUMPAD_ADD, VK_NUMPAD_DECIMAL, VK_NUMPAD_DIVIDE,
    VK_NUMPAD_MULTIPLY, VK_NUMPAD_SUBTRACT, VK_NUMPAD0, VK_NUMPAD9, VK_OEM_1, VK_OEM_2, VK_OEM_3,
    VK_OEM_4, VK_OEM_5, VK_OEM_6, VK_OEM_7, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD, VK_OEM_PLUS,
    VK_PAGE_DOWN, VK_PAGE_UP, VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB, VK_UP, normalize_key,
};
pub use layout::{
    Area, Bar, LEFT_MIN_WIDTH, LYRICS_MIN_WIDTH, Layout, LayoutInput, LineGrid, ListWindow,
    MIN_LAYOUT_HEIGHT, MIN_LAYOUT_WIDTH, inside, layout_lines, list_window, make_layout,
    progress_bar, volume_bar,
};
pub use lyrics::{
    LYRIC_OFFSET_FAST_STEP_MS, LYRIC_OFFSET_LIMIT_MS, LYRIC_OFFSET_STEP_MS, LyricLine, LyricRange,
    Lyrics, LyricsMode, MAX_VISIBLE_LYRIC_LINES, MIN_VISIBLE_LYRIC_LINES, active_lyric_index,
    bake_lyric_offset, clamp_lyric_offset, clamp_visible_lyric_lines, effective_lyric_time,
    format_lrc_timestamp, format_lyric_offset, lyrics_mode_label, lyrics_mode_name,
    next_lyrics_mode, parse_lyrics, parse_lyrics_mode, set_lyric_time, shift_lyric_offset,
    visible_lyric_range, write_lyrics,
};
pub use music_source::{
    DownloadState, SourceRegistration, SourceRegistry, SourceSearchOptions, SourceSearchResult,
    SourceTrack, make_default_source_registry,
};
pub use net_config::NetConfig;
pub use options::{Options, OptionsError, parse_options};
pub use playback::{DemoTimer, Fader, SEEK_STEPS_MS, next_seek_step, percent_position};
pub use proxy_config::{
    ProxyError, ProxyMode, ProxySpec, WARP_PROXY_PORT, parse_proxy, proxy_bypass_matches,
    proxy_endpoint, proxy_label, warp_local_proxy,
};
pub use queue::{
    Queue, QueueItem, add_missing_local_files, local_queue_item, queue_badge, read_queue_json,
    track_queue_item, write_queue_json,
};
pub use source_link::{SourceKind, SourceLink, parse_source_link};
pub use text::{
    Rune, append_rune, center_cells, clip, cut_index, decode_rune, encode_rune, format_clock,
    format_time, glyph_run, pad_cells, rune_width, text_width, to_upper_ascii, utf8_prefix, wrap,
};
pub use tracks::{
    TrackInfo, advance_index, has_audio_extension, safe_file_part, sort_tracks_by_file_name,
    track_info_from_path,
};
