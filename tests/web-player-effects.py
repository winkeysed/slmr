"""End-to-end checks for local playback, FX, visualizer and fullscreen."""
from __future__ import annotations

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
        page.locator("#metadata-dialog").wait_for(state="visible")
        page.locator("#metadata-confirm").click()
        page.wait_for_function("document.querySelector('#metadata-dialog').hidden")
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

        page.set_viewport_size({"width": 390, "height": 844})
        page.locator("[data-view='lyrics']").click()
        assert page.locator("#lyrics-panel").is_visible()
        assert page.evaluate("document.documentElement.scrollWidth <= window.innerWidth")
        page.screenshot(path=ARTIFACTS / "slmr-web-local-mobile.png", full_page=True)
        browser.close()

    assert not errors, "JavaScript errors: " + "; ".join(errors)
    print("EFFECTS AND LOCAL PLAYBACK TESTS PASSED")


if __name__ == "__main__":
    main()
