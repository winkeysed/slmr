"""End-to-end checks for local playback, FX, visualizer and fullscreen."""
from __future__ import annotations

import io
from pathlib import Path
import io
import struct
import wave
import zlib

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


def cover_png(width: int = 32, height: int = 32) -> bytes:
    rows = bytearray()
    for y in range(height):
        rows.append(0)
        for x in range(width):
            rows.extend((
                40 + (180 * x) // (width - 1),
                90 + (40 * y) // (height - 1),
                220 - (170 * x) // (width - 1),
            ))

    def chunk(tag: bytes, data: bytes) -> bytes:
        return (
            struct.pack(">I", len(data)) + tag + data
            + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
        )

    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(bytes(rows)))
        + chunk(b"IEND", b"")
    )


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

        page.locator("#cover-input").set_input_files({
            "name": "cover.png", "mimeType": "image/png", "buffer": cover_png(),
        })
        page.wait_for_function("document.querySelector('#now-cover').getAttribute('src')?.startsWith('blob:')")
        page.locator("#appearance-toggle").click()
        page.locator("[data-palette=cover]").click()
        page.wait_for_function("document.documentElement.style.getPropertyValue('--bg') !== ''")
        page.locator("[data-font=onest]").click()
        page.keyboard.press("Escape")
        assert not page.locator("#appearance").is_visible()
        page.wait_for_timeout(250)

        page.locator("#fullscreen-toggle").click()
        page.wait_for_function("document.body.classList.contains('cinema-mode')")
        assert page.locator("#fullscreen-exit").is_visible()
        assert not page.locator("#library-panel").is_visible()
        assert page.locator("#lyrics-scroll").is_visible()
        assert page.locator(".lyric-line.active").is_visible()
        assert page.locator("#seek").is_visible()
        assert page.locator("#visualizer-strip").is_visible()
        page.wait_for_function(
            "parseFloat(getComputedStyle(document.querySelector('#cinema-bg')).opacity) > .8"
        )
        theme = page.evaluate("""() => {
          const root = document.documentElement;
          const styles = getComputedStyle(root);
          const probe = document.createElement('span');
          probe.style.color = styles.getPropertyValue('--bg').trim();
          document.body.append(probe);
          const bg = getComputedStyle(probe).color;
          probe.remove();
          return {
            palette: root.dataset.palette,
            fontKey: root.dataset.font,
            bg,
            bodyBg: getComputedStyle(document.body).backgroundColor,
            bodyFont: getComputedStyle(document.body).fontFamily,
            cover: document.querySelector('#cinema-backdrop').classList.contains('has-cover'),
            coverSrc: document.querySelector('#cinema-bg').getAttribute('src') || '',
            backdrop: getComputedStyle(document.querySelector('#cinema-backdrop')).display,
          };
        }""")
        assert theme["palette"] == "cover"
        assert theme["fontKey"] == "onest"
        assert theme["bg"] == theme["bodyBg"]
        assert "Onest" in theme["bodyFont"]
        assert theme["cover"] and theme["coverSrc"].startswith("blob:")
        assert theme["backdrop"] == "block"
        font = page.locator("#lyrics-track-title").evaluate("el => getComputedStyle(el).fontFamily")
        assert "Onest" in font
        assert "Pixelify Sans" not in font
        assert page.locator(".lyric-line.active").evaluate("el => getComputedStyle(el).fontFamily") == font
        page.wait_for_timeout(650)
        page.screenshot(path=ARTIFACTS / "slmr-web-fullscreen.png", full_page=True)
        page.locator("#fullscreen-exit").click()
        assert page.locator("body").evaluate(
            "body => !body.classList.contains('cinema-mode') && body.classList.contains('cinema-returning')"
        )
        page.wait_for_function("!document.body.classList.contains('cinema-returning')", timeout=2000)
        assert page.locator("#fullscreen-exit").is_hidden()
        assert page.locator("#library-panel").is_visible()
        print("PASS: fullscreen cinema mode inherits theme/font and animates its exit")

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
