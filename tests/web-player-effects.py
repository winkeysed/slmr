"""End-to-end checks for FX, visualizer, fullscreen and SoundCloud foundations."""
from __future__ import annotations

import base64
import io
from pathlib import Path
import wave

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
ARTIFACTS = ROOT / "artifacts"
ARTIFACTS.mkdir(exist_ok=True)


def wav_bytes(seconds: int = 4) -> bytes:
    buffer = io.BytesIO()
    with wave.open(buffer, "wb") as output:
        output.setnchannels(1)
        output.setsampwidth(2)
        output.setframerate(8000)
        output.writeframes(b"\x00\x00" * 8000 * seconds)
    return buffer.getvalue()


def check_saved(browser, errors):
    import json
    from urllib.parse import parse_qs, urlsplit

    page = browser.new_page()
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.set_default_timeout(5000)
    page.set_default_navigation_timeout(5000)
    key = "slmr.soundcloud.saved.v1"
    track = "https://soundcloud.com/forss/flickermood"
    playlist = "https://soundcloud.com/forss/sets/soulhack"
    requests = []
    page.route("https://soundcloud.com/oembed**", lambda route: route.fulfill(status=404))
    page.route("https://w.soundcloud.com/**", lambda route: (
        requests.append(route.request.url),
        route.fulfill(status=200, content_type="text/html", body="<!doctype html><title>Offline widget</title>")))
    page.add_init_script("window.__savedOpens=0; window.open=()=>{window.__savedOpens++; return null;}")

    def saved():
        return page.evaluate("(k) => JSON.parse(localStorage.getItem(k) || '[]')", key)

    def submit(url):
        page.locator("#sc-search-input").fill(url)
        page.locator("#sc-search-submit").click()
        page.wait_for_function("() => document.querySelector('#sc-save')?.getAttribute('aria-pressed') === 'false'")

    def save(expected):
        page.locator("#sc-save").click()
        page.wait_for_function("() => document.querySelector('#sc-save')?.getAttribute('aria-pressed') === 'true'")
        assert sorted(saved()) == sorted(expected), f"saved URLs: {saved()!r}"

    def reload_idle():
        requests.clear()
        page.reload(wait_until="domcontentloaded")
        page.locator("#tab-soundcloud").click()
        page.wait_for_function("!document.body.classList.contains('launching')")
        assert not requests, f"widget loaded before user play: {requests!r}"
        assert page.locator("#sc-embed iframe").count() == 0

    try:
        page.goto((ROOT / "dist/index.html").as_uri(), wait_until="domcontentloaded")
        page.locator("#tab-soundcloud").click()
        submit(track + "?si=tracking&utm_source=test")
        save([track])
        page.locator("#sc-save").click()
        page.wait_for_function("() => document.querySelector('#sc-save')?.getAttribute('aria-pressed') === 'false'")
        assert saved() == [], "save toggle did not unsave"
        save([track])
        page.locator("#sc-close-player").click()
        page.locator("#sc-search-input").fill("https://m.soundcloud.com/forss/flickermood?si=mobile")
        page.locator("#sc-search-submit").click()
        page.wait_for_function("() => document.querySelector('#sc-save')?.getAttribute('aria-pressed') === 'true'")
        assert saved() == [track], "mobile variant duplicated the saved track"
        assert page.locator("#sc-saved-list .sc-saved-play").count() == 1
        submit(playlist + "?si=tracking")
        save([track, playlist])
        page.locator("#sc-close-player").click()
        reload_idle()
        assert sorted(saved()) == sorted([track, playlist])
        page.locator("#sc-saved-list .sc-saved-play").first.click()
        page.wait_for_function("() => (document.querySelector('#sc-embed iframe')?.src || '').includes('auto_play=true')")
        params = parse_qs(urlsplit(page.locator("#sc-embed iframe").get_attribute("src")).query)
        played = params.get("url", [None])[0]
        assert played in (track, playlist) and params.get("auto_play") == ["true"]
        assert page.evaluate("window.__savedOpens") == 0, "saved play called window.open"
        page.frame_locator("#sc-embed iframe").locator("body").wait_for(state="attached")
        assert requests, "saved play did not load the mocked widget"
        page.locator("#sc-next").click()
        assert page.locator("#sc-search-input").input_value() == playlist
        page.locator("#sc-prev").click()
        assert page.locator("#sc-search-input").input_value() == track
        page.locator("#search-input").fill("flicker")
        assert page.locator(".sc-saved-play").count() == 1
        page.locator("#search-input").fill("")
        page.locator("#sc-close-player").click()
        page.locator("#sc-saved-list .sc-saved-remove").first.click()
        reload_idle()
        assert saved() == [url for url in (track, playlist) if url != played]
        assert page.locator("#sc-saved-list .sc-saved-play").count() == 1
        tampered = [playlist, None, 42, {}, "javascript:alert(1)", "https://soundcloud.com.evil.test/a/b"]
        page.evaluate("([k,v]) => localStorage.setItem(k,v)", [key, json.dumps(tampered)])
        reload_idle()
        assert page.locator("#sc-saved-list .sc-saved-play").count() == 1, "unsafe stored entries rendered"
        page.route("https://soundcloud.com/oembed**", lambda route: route.fulfill(
            json={"title": "Ночь by Artist", "author_name": "Artist"},
            headers={"Access-Control-Allow-Origin": "*"}))
        submit(track)
        page.wait_for_function("document.querySelector('#sc-stream-title').textContent === 'Ночь'")
        page.locator("#sc-save").click()
        reload_idle()
        page.locator("#search-input").fill("ночь")
        assert page.locator(".sc-saved-play").count() == 1
        assert "Ночь" in page.locator(".sc-saved-play").inner_text()
        print("PASS: saved streams, metadata, filtering, one-click replay, next/previous and removal")
    finally:
        page.close()


def main() -> None:
    errors: list[str] = []
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(headless=True)
        page = browser.new_page(viewport={"width": 1440, "height": 900})
        page.on("pageerror", lambda error: errors.append(str(error)))
        page.goto((ROOT / "dist" / "index.html").as_uri())
        page.wait_for_load_state("load")

        page.locator("#file-input").set_input_files([
            {"name": "Effect One (Studio).wav", "mimeType": "audio/wav", "buffer": wav_bytes()},
            {"name": "Effect Two (Studio).wav", "mimeType": "audio/wav", "buffer": wav_bytes()},
            {"name": "Effect One (Studio).lrc", "mimeType": "text/plain", "buffer": b"[00:00.00]First line\n[00:01.00]Second line\n"},
        ])
        page.wait_for_function("document.querySelectorAll('.track-item').length === 2")
        page.wait_for_function("document.querySelector('#duration').textContent !== '--:--'")
        assert page.locator("#visualizer-strip").get_attribute("data-viz") == "bars"
        page.locator("[data-viz-mode='wave']").click()
        assert page.locator("#visualizer-strip").get_attribute("data-viz") == "wave"
        page.locator("[data-viz-mode='bars']").click()
        page.locator("[data-viz-mode='off']").click()
        assert page.locator("#visualizer-strip").get_attribute("data-viz") == "off"
        page.locator("[data-viz-mode='bars']").click()
        print("PASS: visualizer modes")

        page.locator("#fx-toggle").click()
        assert page.locator("#fx-popover").is_visible()
        page.locator("#fx-reverb").click()
        page.locator("#fx-bass").click()
        page.locator("#fx-lofi").click()
        page.locator("#fx-pan8d").click()
        assert page.locator("#fx-count").inner_text() == "4"
        assert page.locator("#fx-reverb").get_attribute("aria-pressed") == "true"
        assert page.locator("#fx-bass").get_attribute("aria-pressed") == "true"
        page.locator("#fx-bass-gain").evaluate(
            "input => { input.value = '8'; input.dispatchEvent(new Event('input', {bubbles: true})); }"
        )
        assert page.locator("#fx-bass-value").inner_text() == "+8 dB"
        page.locator("#fx-preset-slowed").click()
        assert page.locator("#audio").evaluate("audio => audio.playbackRate") == 0.8
        assert page.locator("#fx-preset-slowed").get_attribute("aria-pressed") == "true"
        assert "REVERB" in page.locator("#now-fx-badge").inner_text()
        page.wait_for_function("document.querySelector('#toast').hidden", timeout=6000)
        page.screenshot(path=ARTIFACTS / "slmr-web-fx.png", full_page=True)
        page.locator("#fx-close").click()
        assert not page.locator("#fx-popover").is_visible()
        print("PASS: Web Audio FX controls and slowed + reverb preset")

        page.locator("#fullscreen-toggle").click()
        page.wait_for_function("document.body.classList.contains('cinema-mode')")
        assert page.locator("#fullscreen-exit").is_visible()
        assert not page.locator("#library-panel").is_visible()
        page.screenshot(path=ARTIFACTS / "slmr-web-fullscreen.png", full_page=True)
        page.locator("#fullscreen-exit").click()
        page.wait_for_function("!document.body.classList.contains('cinema-mode')")
        assert page.locator("#library-panel").is_visible()
        print("PASS: fullscreen cinema mode and exit")

        page.locator("#tab-soundcloud").click()
        assert page.locator("#soundcloud-panel").is_visible()
        assert not page.locator("#lyrics-panel").is_visible()
        assert page.locator("#library-panel").is_visible()
        # Exercise the real widget URL without depending on the network in CI.
        page.route("https://soundcloud.com/oembed**", lambda route: route.fulfill(status=404))
        page.route("https://w.soundcloud.com/**", lambda route: route.fulfill(body="widget"))
        page.evaluate("window.open = (...args) => { window.opened = args; }")
        page.locator("[data-sc-kind='tracks']").click()
        page.locator("[data-sc-preset='night drive']").click()
        assert page.evaluate("window.opened") == [
            "https://soundcloud.com/search/sounds?q=night+drive", "_blank", "noopener,noreferrer"
        ]
        assert page.locator(".sc-card").count() == 0
        assert page.locator("[data-sc-duration='long']").is_hidden()
        page.evaluate("window.__TAURI__ = {core: {invoke: async (...args) => { window.called = args; }}}")
        page.locator("[data-sc-kind='artists']").click()
        page.locator("[data-sc-recent='night drive']").click()
        assert page.evaluate("window.called") == [
            "open_soundcloud", {"url": "https://soundcloud.com/search/people?q=night+drive"}
        ]
        page.locator("#sc-search-input").fill("soundcloud.com/forss/flickermood?si=example")
        assert page.locator("#sc-url-hint").is_visible()
        page.locator("#sc-search-submit").click()
        frame = page.locator("#sc-player iframe")
        assert frame.is_visible()
        assert frame.evaluate("f => new URL(f.src).origin") == "https://w.soundcloud.com"
        assert frame.evaluate("f => new URL(f.src).searchParams.get('url')") == "https://soundcloud.com/forss/flickermood"
        assert page.locator("#sc-download-tip").is_visible()
        assert page.locator("#audio").evaluate("a => a.paused")
        assert page.locator("[data-sc-recent]").count() == 1
        page.locator("#sc-open-track").click()
        assert page.evaluate("window.called") == ["open_soundcloud", {"url": "https://soundcloud.com/forss/flickermood"}]
        assert frame.count() == 0
        page.locator("#sc-search-input").fill("soundcloud.com/artist/sets/album")
        page.locator("#sc-search-submit").click()
        assert frame.is_visible()
        assert page.locator("#sc-download-tip").is_hidden()
        page.locator("#sc-close-player").click()
        assert frame.count() == 0
        page.locator("[data-sc-kind=all]").click()
        page.evaluate("delete window.__TAURI__")
        page.locator("#sc-config-toggle").click()
        page.locator("#sc-endpoint-input").fill("http://localhost:8787/api/soundcloud/search")
        page.locator("#sc-endpoint-save").click()
        assert page.locator("#sc-status-pill").inner_text() == "\u041f\u0440\u043e\u043a\u0441\u0438 API"
        page.locator("#sc-endpoint-reset").click()
        assert page.locator("#sc-status-pill").is_hidden()
        page.locator("#sc-config-toggle").click()
        print("PASS: official SoundCloud routes, widget, track download page and source settings")

        encoded_wav = base64.b64encode(wav_bytes()).decode("ascii")
        page.evaluate(
            """({ encoded }) => {
              const binary = atob(encoded);
              const bytes = new Uint8Array(binary.length);
              for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index);
              window.__adapterWavUrl = URL.createObjectURL(new Blob([bytes], {type: 'audio/wav'}));
              window.slmrRegisterSoundCloudProvider({
                search: async () => [{
                  id: 'live-adapter-track', kind: 'track', title: 'Live Adapter Track',
                  artist: 'Tauri Ready', handle: '@adapter', duration: 4, plays: 42,
                  year: 2026, tag: 'Live', waveform: [0.2, 0.5, 0.8, 0.4],
                  permalinkUrl: 'https://soundcloud.com/adapter/live-track',
                  streamUrl: window.__adapterWavUrl, preview: false,
                }],
              });
            }""",
            {"encoded": encoded_wav},
        )
        assert page.locator("#sc-status-pill").inner_text() == "\u0410\u0434\u0430\u043f\u0442\u0435\u0440 \u043f\u043e\u0434\u043a\u043b\u044e\u0447\u0451\u043d"
        page.locator("#sc-search-input").fill("adapter query")
        page.locator("#sc-search-submit").click()
        page.wait_for_function("document.querySelectorAll('.sc-card').length === 1")
        assert not page.locator("#sc-player").is_visible()
        page.locator(".sc-action-add").click()
        page.wait_for_function("document.querySelectorAll('.track-item').length === 3")
        page.locator(".sc-action-play").click()
        page.wait_for_function("document.querySelector('#lyrics-track-title').textContent === 'Live Adapter Track'")
        page.wait_for_function("!document.querySelector('#audio').paused")
        assert page.locator("#now-format-badge").inner_text() == "SOUNDCLOUD"
        print("PASS: pluggable SoundCloud adapter and remote queue playback")

        page.set_viewport_size({"width": 390, "height": 844})
        page.locator("[data-view='soundcloud']").click()
        page.wait_for_function("document.querySelector('#toast').hidden", timeout=6000)
        assert page.locator("#soundcloud-panel").is_visible()
        assert not page.locator("#library-panel").is_visible()
        offenders = page.evaluate(
            """() => Array.from(document.querySelectorAll('body *')).map((el) => {
              const rect = el.getBoundingClientRect();
              return {tag: el.tagName, id: el.id, cls: el.className, left: rect.left, right: rect.right, width: rect.width};
            }).filter((item) => item.width && (item.right > window.innerWidth + 1 || item.left < -1)).slice(0, 12)"""
        )
        details = page.evaluate(
            """() => ['.sc-title-block', '.sc-config-panel', '.sc-config-top', '.sc-endpoint-row', '#sc-endpoint-input', '.sc-toolbar', '.sc-toolbar-right'].map((selector) => {
              const el = document.querySelector(selector); const rect = el.getBoundingClientRect();
              return {selector, left: rect.left, right: rect.right, width: rect.width, text: el.innerText.slice(0, 100)};
            })"""
        )
        assert page.evaluate("document.documentElement.scrollWidth <= window.innerWidth"), (offenders, details)
        page.screenshot(path=ARTIFACTS / "slmr-web-soundcloud-mobile.png", full_page=True)
        check_saved(browser, errors)
        browser.close()

    assert not errors, "JavaScript errors: " + "; ".join(errors)
    print("EFFECTS AND SOUNDCLOUD TESTS PASSED")


if __name__ == "__main__":
    main()
