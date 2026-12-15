#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod soundcloud;
use tauri::Manager;

#[tauri::command]
fn save_lyrics(window: tauri::WebviewWindow, path: String, contents: String) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Недоступно в этом окне".into());
    }
    write_lyrics(path, contents)
}

fn write_lyrics(path: String, contents: String) -> Result<(), String> {
    std::fs::write(path, contents).map_err(|error| error.to_string())
}

fn main() {
    if let Err(error) = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .on_window_event(|window, event| {
            if window.label() == "main" && matches!(event, tauri::WindowEvent::Destroyed) {
                if let Some(view) = window.get_webview_window("soundcloud") {
                    let _ = view.destroy();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            save_lyrics,
            soundcloud::open_soundcloud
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
        write_lyrics(
            path.to_string_lossy().into_owned(),
            "[00:01.00]Тестовая строка\n".to_owned(),
        )
        .unwrap();
        let contents = fs::read_to_string(&path).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(contents, "[00:01.00]Тестовая строка\n");
    }
}
