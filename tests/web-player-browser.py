"""End-to-end checks for dist/index.html with local WAV/LRC fixtures."""
from pathlib import Path
import io
import wave

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
ARTIFACTS = ROOT / "artifacts"
ARTIFACTS.mkdir(exist_ok=True)

FIRST_SONG = "\u041f\u0435\u0440\u0432\u0430\u044f \u043f\u0435\u0441\u043d\u044f"
SECOND_SONG = "\u0412\u0442\u043e\u0440\u0430\u044f \u043f\u0435\u0441\u043d\u044f"
FIRST_ARTIST = "\u0422\u0435\u0441\u0442\u043e\u0432\u044b\u0439 \u0438\u0441\u043f\u043e\u043b\u043d\u0438\u0442\u0435\u043b\u044c"
SECOND_ARTIST = "\u0414\u0440\u0443\u0433\u043e\u0439 \u0438\u0441\u043f\u043e\u043b\u043d\u0438\u0442\u0435\u043b\u044c"
FIRST_LINE = "\u041f\u0435\u0440\u0432\u0430\u044f \u0441\u0442\u0440\u043e\u043a\u0430"
SECOND_LINE = "\u0412\u0442\u043e\u0440\u0430\u044f \u0441\u0442\u0440\u043e\u043a\u0430"
THIRD_LINE = "\u0422\u0440\u0435\u0442\u044c\u044f \u0441\u0442\u0440\u043e\u043a\u0430"


def wav_seconds(seconds: int) -> bytes:
    buffer = io.BytesIO()
    with wave.open(buffer, "wb") as output:
        output.setnchannels(1)
        output.setsampwidth(2)
        output.setframerate(8000)
        output.writeframes(b"\x00\x00" * 8000 * seconds)
    return buffer.getvalue()


def wait_for_active_lyric_centered(page) -> None:
    page.wait_for_function(
        """
        () => {
          const row = document.querySelector('.lyric-line.active');
          const container = document.querySelector('#lyrics-scroll');
          if (!row || !container.clientHeight) return false;
          const rowRect = row.getBoundingClientRect();
          const containerRect = container.getBoundingClientRect();
          const rowCenter = rowRect.top + rowRect.height / 2;
          const containerCenter = containerRect.top + containerRect.height / 2;
          return Math.abs(rowCenter - containerCenter) < 2;
        }
        """,
        timeout=5000,
    )


def wait_for_track_title(page, title: str) -> None:
    page.wait_for_function(
        "(expected) => document.querySelector('#lyrics-track-title').textContent === expected",
        arg=title,
    )


def main() -> None:
    errors: list[str] = []
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(headless=True)
        page = browser.new_page(viewport={"width": 1440, "height": 900})
        page.on("pageerror", lambda error: errors.append(str(error)))
        page.goto((ROOT / "dist" / "index.html").as_uri())
        page.wait_for_load_state("load")

        page.wait_for_function("!document.body.classList.contains('launching')", timeout=3000)
        assert page.title() == "slmr \u2014 \u0432\u0435\u0431-\u043f\u043b\u0435\u0435\u0440"
        assert page.locator("#library-empty").is_visible()
        assert page.locator("#add-files").evaluate("el => getComputedStyle(el).backgroundColor") == "rgb(243, 243, 243)"
        assert page.locator("#audio").evaluate("audio => audio.paused")
        page.screenshot(path=ARTIFACTS / "slmr-web-empty.png", full_page=True)
        print("PASS: standalone file:// page and empty state")

        wav = wav_seconds(4)
        lrc = f"[00:00.00]{FIRST_LINE}\n[00:01.00]{SECOND_LINE}\n[00:02.00]{THIRD_LINE}\n".encode()
        page.locator("#file-input").set_input_files([
            {"name": f"{FIRST_SONG} ({FIRST_ARTIST}).wav", "mimeType": "audio/wav", "buffer": wav},
            {"name": f"{SECOND_SONG} ({SECOND_ARTIST}).wav", "mimeType": "audio/wav", "buffer": wav},
            {"name": f"{FIRST_SONG} ({FIRST_ARTIST}).lrc", "mimeType": "text/plain", "buffer": lrc},
        ])
        page.wait_for_function("document.querySelectorAll('.track-item').length === 2")
        page.wait_for_function("document.querySelector('#duration').textContent !== '--:--'")
        assert page.locator("#lyrics-track-title").inner_text() == FIRST_SONG
        assert page.locator("#lyrics-track-artist").inner_text() == FIRST_ARTIST
        assert page.locator(".lyric-line").count() == 3
        assert page.locator(".lyric-line.active").inner_text() == FIRST_LINE
        assert page.locator("#audio").evaluate("audio => audio.paused")
        wait_for_active_lyric_centered(page)

        page.locator(".track-main", has_text=SECOND_SONG).click()
        wait_for_track_title(page, SECOND_SONG)
        page.wait_for_function("!document.querySelector('#audio').paused")
        page.locator("#play").click()
        page.wait_for_function("document.querySelector('#audio').paused")
        page.locator(".track-main", has_text=FIRST_SONG).click()
        wait_for_track_title(page, FIRST_SONG)
        page.wait_for_function("!document.querySelector('#audio').paused")
        page.locator("#play").click()
        page.wait_for_function("document.querySelector('#audio').paused")
        wait_for_active_lyric_centered(page)
        print("PASS: delegated queue row selection")

        assert page.locator("#download-lyrics").is_enabled()
        with page.expect_download() as download_info:
            page.locator("#download-lyrics").click()
        download = download_info.value
        assert download.suggested_filename == f"{FIRST_SONG} ({FIRST_ARTIST}).lrc"
        assert download.path().read_text(encoding="utf-8") == lrc.decode("utf-8")
        print("PASS: local WAV import, centered LRC and byte-exact LRC download")

        page.locator("#play").click()
        page.wait_for_function("!document.querySelector('#audio').paused")
        page.wait_for_function("document.body.classList.contains('is-playing')")
        assert "is-playing" in page.locator("body").get_attribute("class")
        assert page.locator(".brand-cursor").evaluate("el => getComputedStyle(el).animationName") == "cursor-blink"
        page.emulate_media(reduced_motion="reduce")
        assert page.locator(".brand-cursor").evaluate("el => getComputedStyle(el).animationName") == "none"
        page.emulate_media(reduced_motion="no-preference")
        page.wait_for_function(
            "(expected) => document.querySelector('.lyric-line.active')?.textContent === expected",
            arg=SECOND_LINE,
            timeout=5000,
        )
        wait_for_active_lyric_centered(page)
        page.locator("#play").click()
        page.wait_for_function("document.querySelector('#audio').paused")
        page.wait_for_function("!document.body.classList.contains('is-playing')")
        paused_at = page.locator("#audio").evaluate("audio => audio.currentTime")
        page.wait_for_timeout(250)
        assert abs(page.locator("#audio").evaluate("audio => audio.currentTime") - paused_at) < 0.05
        print("PASS: play/pause and time-synchronized lyric highlighting")

        page.locator("[data-line-index='2']").click()
        assert page.locator("#audio").evaluate("audio => audio.currentTime") >= 1.95
        wait_for_active_lyric_centered(page)
        page.locator("#offset-up").click()
        assert "+0,1 \u0441" in page.locator("#offset-reset").inner_text()
        wait_for_active_lyric_centered(page)
        page.locator("#offset-reset").click()
        assert "0,0 \u0441" in page.locator("#offset-reset").inner_text()
        wait_for_active_lyric_centered(page)
        page.locator("#volume").evaluate("input => { input.value = '0.35'; input.dispatchEvent(new Event('input', {bubbles: true})); }")
        assert abs(page.locator("#audio").evaluate("audio => audio.volume") - 0.35) < 0.001
        page.locator("#mute").click()
        assert page.locator("#audio").evaluate("audio => audio.muted")
        page.locator("#mute").click()
        assert not page.locator("#audio").evaluate("audio => audio.muted")
        assert not page.locator("#audio").evaluate("audio => audio.preservesPitch")
        page.locator("#speed-up").click()
        assert page.locator("#audio").evaluate("audio => audio.playbackRate") == 1.25
        assert page.locator("#pitch").inner_text() == "pitch +3.9 st"
        assert page.locator("#speed-up").get_attribute("aria-pressed") == "true"
        assert page.locator("#slow-down").get_attribute("aria-pressed") == "false"
        page.locator("#slow-down").click()
        assert page.locator("#audio").evaluate("audio => audio.playbackRate") == 0.8
        assert page.locator("#pitch").inner_text() == "pitch -3.9 st"
        assert page.locator("#speed-up").get_attribute("aria-pressed") == "false"
        assert page.locator("#slow-down").get_attribute("aria-pressed") == "true"
        page.locator("#slow-down").click()
        assert page.locator("#audio").evaluate("audio => audio.playbackRate") == 1
        assert page.locator("#pitch").inner_text() == "pitch 0.0 st"
        assert page.locator("#slow-down").get_attribute("aria-pressed") == "false"
        page.locator("#speed-up").click()
        page.locator("#speed-up").click()
        assert page.locator("#audio").evaluate("audio => audio.playbackRate") == 1
        assert page.locator("#speed-up").get_attribute("aria-pressed") == "false"
        page.locator("#repeat").click()
        page.locator("#repeat").click()
        assert page.locator("#repeat-badge").is_visible()
        assert page.locator("#audio").evaluate("audio => audio.loop")
        page.locator("#repeat").click()
        assert not page.locator("#audio").evaluate("audio => audio.loop")
        page.locator("#shuffle").click()
        assert page.locator("#shuffle").get_attribute("aria-pressed") == "true"
        page.locator("#shuffle").click()
        print("PASS: seeking, lyric offset, volume, mute, speed-up/slow-down pitch, repeat and shuffle")

        page.wait_for_function("document.querySelector('#toast').hidden", timeout=6000)
        page.screenshot(path=ARTIFACTS / "slmr-web-playing.png", full_page=True)
        page.locator("#next").click()
        wait_for_track_title(page, SECOND_SONG)
        page.wait_for_function("!document.querySelector('#audio').paused")
        assert page.locator("#lyrics-empty").is_visible()
        page.locator("#search-input").fill(FIRST_SONG.split()[0])
        assert page.locator(".track-item:visible").count() == 1
        page.locator("#search-input").press("Escape")
        assert page.locator(".track-item:visible").count() == 2
        first_row = page.locator(".track-item").filter(has_text=FIRST_SONG)
        first_row.hover()
        first_row.locator(".remove-track").click()
        assert page.locator(".track-item").count() == 1
        assert page.locator("#lyrics-track-title").inner_text() == SECOND_SONG
        assert not page.locator("#audio").evaluate("audio => audio.paused")
        print("PASS: next track, filtering and delegated non-current removal")

        page.set_viewport_size({"width": 390, "height": 844})
        page.locator("[data-view='queue']").click()
        assert page.locator("#library-panel").is_visible()
        assert not page.locator("#lyrics-panel").is_visible()
        page.wait_for_timeout(250)
        page.screenshot(path=ARTIFACTS / "slmr-web-mobile.png", full_page=True)
        page.locator("[data-view='lyrics']").click()
        assert page.locator("#lyrics-panel").is_visible()
        assert not page.locator("#library-panel").is_visible()
        assert page.evaluate("document.documentElement.scrollWidth <= window.innerWidth")
        print("PASS: mobile queue/lyrics views without horizontal overflow")

        page.set_viewport_size({"width": 1440, "height": 900})
        page.locator("#clear-queue").click()
        assert page.locator("#library-empty").is_visible()
        assert page.locator(".track-item").count() == 0
        assert page.locator("#audio").evaluate("audio => audio.paused")
        print("PASS: queue cleanup")

        chrome_page = browser.new_page(viewport={"width": 1200, "height": 800})
        chrome_page.on("pageerror", lambda error: errors.append(str(error)))
        chrome_page.add_init_script(
            """
            window.__slmrWindowCalls = [];
            window.__slmrMaximized = false;
            const recordWindowCall = (name) => (...args) => {
              window.__slmrWindowCalls.push([name, ...args]);
              return Promise.resolve();
            };
            window.__TAURI__ = {
              core: { invoke: recordWindowCall("invoke") },
              dialog: { save: (options) => {
                window.__slmrWindowCalls.push(["save", options.defaultPath]);
                return Promise.resolve("C:/Temp/" + options.defaultPath);
              } },
              window: { getCurrentWindow: () => ({
                close: recordWindowCall("close"),
                minimize: recordWindowCall("minimize"),
                startDragging: recordWindowCall("startDragging"),
                startResizeDragging: recordWindowCall("startResizeDragging"),
                isMaximized: () => Promise.resolve(window.__slmrMaximized),
                toggleMaximize: () => {
                  window.__slmrWindowCalls.push(["toggleMaximize"]);
                  window.__slmrMaximized = !window.__slmrMaximized;
                  return Promise.resolve();
                },
              }) },
            };
            """
        )
        chrome_page.goto((ROOT / "dist" / "index.html").as_uri())
        chrome_page.wait_for_load_state("load")
        chrome_page.wait_for_function("document.body.classList.contains('desktop-window')")
        chrome_page.locator("#window-controls").wait_for(state="visible")
        assert chrome_page.locator("body").evaluate("body => getComputedStyle(body).borderRadius") == "14px"
        chrome_page.locator("#window-minimize").click()
        chrome_page.locator("#window-maximize").click()
        chrome_page.evaluate("window.dispatchEvent(new Event('resize'))")
        chrome_page.wait_for_function("document.body.classList.contains('maximized')")
        assert chrome_page.locator("body").evaluate("body => getComputedStyle(body).borderRadius") == "0px"
        assert chrome_page.locator("#window-maximize-icon").get_attribute("href") == "#i-restore"
        chrome_page.locator("#window-maximize").click()
        chrome_page.evaluate("window.dispatchEvent(new Event('resize'))")
        chrome_page.wait_for_function("!document.body.classList.contains('maximized')")
        chrome_page.locator("#window-close").click()
        chrome_page.locator("#topbar").dblclick(position={"x": 220, "y": 20})
        chrome_page.locator(".resize-e").dispatch_event("mousedown", {"buttons": 1})
        calls = chrome_page.evaluate("window.__slmrWindowCalls.flat()")
        for expected in ["minimize", "toggleMaximize", "close", "startResizeDragging", "East"]:
            assert expected in calls

        chrome_page.locator("#file-input").set_input_files([
            {"name": f"{FIRST_SONG} ({FIRST_ARTIST}).wav", "mimeType": "audio/wav", "buffer": wav},
            {"name": f"{FIRST_SONG} ({FIRST_ARTIST}).lrc", "mimeType": "text/plain", "buffer": lrc},
        ])
        chrome_page.wait_for_function("!document.querySelector('#download-lyrics').disabled")
        chrome_page.locator("#download-lyrics").click()
        chrome_page.wait_for_function("window.__slmrWindowCalls.some(call => call[0] === 'invoke')")
        invoke_call = chrome_page.evaluate("window.__slmrWindowCalls.find(call => call[0] === 'invoke')")
        assert invoke_call[1] == "save_lyrics"
        assert invoke_call[2]["path"].endswith(f"{FIRST_SONG} ({FIRST_ARTIST}).lrc")
        assert invoke_call[2]["contents"] == lrc.decode("utf-8")
        chrome_page.screenshot(path=ARTIFACTS / "slmr-web-custom-chrome.png", full_page=True)
        chrome_page.close()
        print("PASS: custom titlebar, rounded corners and native LRC save payload")

        browser.close()

    assert not errors, "JavaScript errors: " + "; ".join(errors)
    print("BROWSER TESTS PASSED")


if __name__ == "__main__":
    main()
