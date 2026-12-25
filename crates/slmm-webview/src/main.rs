#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

// SoundCloud backend intentionally not compiled while streaming is in development.
// Keep soundcloud.rs isolated for future work; no native command is registered.

mod app;
mod audio;
mod covers;
mod dsp;
mod library;
mod lyrics;
mod opus;
mod settings;

use app::AppService;
use tauri::Manager;

#[tauri::command]
fn save_lyrics(window: tauri::WebviewWindow, path: String, contents: String) -> Result<(), String> {
    if window.label() != "main" {
        return Err(
            "\u{041d}\u{0435}\u{0434}\u{043e}\u{0441}\u{0442}\u{0443}\u{043f}\u{043d}\u{043e} \u{0432} \u{044d}\u{0442}\u{043e}\u{043c} \u{043e}\u{043a}\u{043d}\u{0435}"
                .into(),
        );
    }
    write_lyrics(path, contents)
}

fn write_lyrics(path: String, contents: String) -> Result<(), String> {
    std::fs::write(path, contents).map_err(|error| error.to_string())
}

fn main() {
    if let Err(error) = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(library::CoverState::default())
        .setup(|tauri_app| {
            let service = AppService::managed(tauri_app.handle().clone())?;
            service.start_background_loop();
            tauri_app.manage(service);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            save_lyrics,
            library::library_snapshot,
            library::library_inspect,
            library::library_import,
            library::library_read,
            library::library_write_lyrics,
            library::library_attach_lyrics,
            library::library_attach_cover,
            library::library_fetch_cover,
            app::player_get_state,
            app::player_refresh_library,
            app::player_inspect_paths,
            app::player_import_tracks,
            app::player_select_track,
            app::player_play,
            app::player_pause,
            app::player_toggle_play,
            app::player_next,
            app::player_previous,
            app::player_remove_track,
            app::player_clear_queue,
            app::player_seek_ms,
            app::player_seek_by,
            app::player_seek_lyric,
            app::player_set_volume,
            app::player_toggle_mute,
            app::player_patch_settings,
            app::player_toggle_fx,
            app::player_reset_fx,
            app::player_toggle_slowed_reverb,
            app::player_toggle_speed,
            app::player_toggle_shuffle,
            app::player_cycle_repeat,
            app::player_set_visualizer_mode,
            app::player_adjust_lyric_offset,
            app::player_reset_lyric_offset,
            app::player_find_lyrics,
            app::player_attach_cover,
            app::player_attach_lyrics,
            app::player_visualizer_data
        ])
        .run(tauri::generate_context!())
    {
        eprintln!("slmr web failed: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::write_lyrics;
    use std::fs;
    use std::path::Path;

    #[test]
    fn embedded_frontend_is_complete() {
        let dist = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../dist");
        for file in ["index.html", "app.css", "data.js", "app.js"] {
            let path = dist.join(file);
            assert!(path.is_file(), "missing embedded asset: {}", path.display());
            assert!(fs::metadata(path).unwrap().len() > 0, "empty asset: {file}");
        }
    }

    #[test]
    fn save_lyrics_writes_unicode_text() {
        let path = std::env::temp_dir().join(format!("slmr-lyrics-{}.lrc", std::process::id()));
        let contents = "[00:01.00]Тестовая строка\n";
        write_lyrics(path.to_string_lossy().into_owned(), contents.to_owned()).unwrap();
        let written = fs::read_to_string(&path).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(written, contents);
    }
}
