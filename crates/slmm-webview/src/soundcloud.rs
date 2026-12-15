use std::path::Path;
use tauri::{
    Emitter, Manager, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    menu::MenuBuilder,
    webview::{DownloadEvent, NewWindowResponse},
};

const LABEL: &str = "soundcloud";

fn trusted_host(url: &Url, domain: &str) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str().is_some_and(|host| {
            host == domain
                || host
                    .strip_suffix(domain)
                    .is_some_and(|prefix| prefix.ends_with('.'))
        })
}

fn official(url: &Url) -> bool {
    trusted_host(url, "soundcloud.com")
}

// A download may navigate to the audio CDN before WebView2 classifies it as a file.
fn soundcloud_or_cdn(url: &Url) -> bool {
    official(url) || trusted_host(url, "sndcdn.com")
}

fn audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "mp3"
                    | "wav"
                    | "wave"
                    | "flac"
                    | "aif"
                    | "aiff"
                    | "m4a"
                    | "aac"
                    | "ogg"
                    | "opus"
                    | "alac"
                    | "amr"
                    | "wma"
                    | "mp2"
            )
        })
}

// Window creation must not block the WebView2 UI thread.
#[tauri::command]
pub async fn open_soundcloud(window: WebviewWindow, url: String) -> Result<(), String> {
    let url = Url::parse(&url).map_err(|e| e.to_string())?;
    if window.label() != "main"
        || !official(&url)
        || !matches!(url.host_str(), Some("soundcloud.com" | "on.soundcloud.com"))
    {
        return Err("Недопустимый адрес SoundCloud".into());
    }
    open(&window, url).map_err(|e| e.to_string())
}

fn open(main: &WebviewWindow, url: Url) -> tauri::Result<()> {
    if let Some(view) = main.get_webview_window(LABEL) {
        view.navigate(url)?;
        view.unminimize()?;
        view.show()?;
        return view.set_focus();
    }
    // No remote capabilities. Transfer only the public page path on explicit request,
    // never the page's JS, query parameters or account state.
    let menu = MenuBuilder::new(main)
        .text("return-to-slmr", "Вернуться в slmr")
        .text("save-in-slmr", "Сохранить в slmr")
        .build()?;
    WebviewWindowBuilder::new(main, LABEL, WebviewUrl::External(url))
        .title("SoundCloud · slmr")
        .inner_size(1120., 760.)
        .min_inner_size(720., 500.)
        .center()
        .prevent_overflow()
        .menu(menu)
        .on_menu_event(|window, event| {
            let save = event.id().as_ref() == "save-in-slmr";
            if !save && event.id().as_ref() != "return-to-slmr" {
                return;
            }
            let (Some(view), Some(main)) = (
                window.get_webview_window(LABEL),
                window.get_webview_window("main"),
            ) else {
                return;
            };
            let path = view
                .url()
                .ok()
                .filter(|url| official(url) && url.host_str() == Some("soundcloud.com"))
                .map(|url| url.path().to_owned());
            if save {
                let _ = main.emit_to("main", "soundcloud-save", path);
                let _ = main.unminimize();
                let _ = main.set_focus();
                return;
            }
            let _ = view.close();
            let _ = main.unminimize();
            let _ = main.set_focus();
            let _ = main.emit_to("main", "soundcloud-return", path);
        })
        .on_navigation(soundcloud_or_cdn)
        .on_new_window(|url, _| {
            if official(&url) {
                NewWindowResponse::Allow
            } else {
                NewWindowResponse::Deny
            }
        })
        .on_download(|view, event| match event {
            DownloadEvent::Requested { url, destination } => {
                // Keep WebView2's suggested downloads directory; never replace an existing file.
                let allowed =
                    soundcloud_or_cdn(&url) && audio_file(destination) && !destination.exists();
                if allowed {
                    let _ = view.window().set_title("SoundCloud · Загрузка трека…");
                }
                allowed
            }
            DownloadEvent::Finished { success, .. } => {
                let message = if success {
                    "Трек сохранён в загрузках"
                } else {
                    "Не удалось скачать трек"
                };
                let _ = view.window().set_title(&format!("SoundCloud · {message}"));
                let _ = view.emit_to("main", "soundcloud-download", message);
                true
            }
            _ => false,
        })
        .build()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_official_https_pages() {
        for url in [
            "https://soundcloud.com/search/sounds?q=test",
            "https://on.soundcloud.com/abc",
            "https://secure.soundcloud.com/",
        ] {
            assert!(official(&Url::parse(url).unwrap()));
        }
        for url in [
            "https://soundcloud.com.example.org",
            "http://soundcloud.com/",
            "https://x@soundcloud.com",
            "https://soundcloud.com:444/",
            "file:///test",
            "tauri://localhost/",
        ] {
            assert!(!official(&Url::parse(url).unwrap()));
        }
        assert!(soundcloud_or_cdn(
            &Url::parse("https://cf-media.sndcdn.com/audio").unwrap()
        ));
        assert!(!soundcloud_or_cdn(
            &Url::parse("https://fakesndcdn.com/audio").unwrap()
        ));
        assert!(audio_file(Path::new("Трек.FLAC")));
        assert!(!audio_file(Path::new("track.mp3.exe")));
    }
}
