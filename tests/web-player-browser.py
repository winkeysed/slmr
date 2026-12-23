"""End-to-end checks for dist/index.html with local WAV/LRC fixtures."""
from pathlib import Path
import io
import struct
import wave
import zlib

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


def confirm_metadata(page) -> None:
    page.locator("#metadata-dialog").wait_for(state="visible")
    page.locator("#metadata-confirm").click()
    page.wait_for_function("document.querySelector('#metadata-dialog').hidden")


def check_remembered_directory(browser, errors) -> None:
    """Sandbox and synthetic handles only: no device paths, uploads or native picker."""
    page = browser.new_page(viewport={"width": 1200, "height": 800})
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.add_init_script(
        "window.__folderWav = " + str(list(wav_seconds(1))) + ";\n" + r"""
        (() => {
          const put = IDBObjectStore.prototype.put;
          const get = IDBObjectStore.prototype.get;
          // Fake handles cannot be structured-cloned. Persist their identity in
          // real IndexedDB, and reconstruct the fake on read, across reloads.
          function directory(name = "Music", nested = false) {
            return {
              __fakeDirectory: name, name, kind: "directory",
              queryPermission: async () => sessionStorage.permission || "granted",
              requestPermission: async () => {
                sessionStorage.requests = Number(sessionStorage.requests || 0) + 1;
                return sessionStorage.permission = sessionStorage.answer || "granted";
              },
              async *values() {
                if (sessionStorage.missing) throw new DOMException("Gone", "NotFoundError");
                const title = sessionStorage.song || "Remembered";
                if (!nested) { yield directory("Album", true); return; }
                yield { kind: "file", name: `${title}.wav`, getFile: async () =>
                  new File([new Uint8Array(window.__folderWav)], `${title}.wav`, { type: "audio/wav" }) };
                yield { kind: "file", name: `${title}.lrc`, getFile: async () => {
                  const file = new File(["[00:00.00]Restored lyric"], `${title}.lrc`);
                  if (sessionStorage.delayLyrics) file.text = () => new Promise(resolve => {
                    window.__resumeLyrics = () => resolve("[00:00.00]Restored lyric");
                  });
                  return file;
                } };
                yield { kind: "file", name: "ignored.bin", getFile: async () => {
                  throw Error("Unsupported files must not be read");
                } };
              }
            };
          }
          IDBObjectStore.prototype.put = function(value, key) {
            return put.call(this, value?.__fakeDirectory ? { __fakeDirectory: value.name } : value, key);
          };
          IDBObjectStore.prototype.get = function(key) {
            const request = get.call(this, key);
            request.addEventListener("success", () => {
              if (request.result?.__fakeDirectory) Object.defineProperty(request, "result",
                { value: directory(request.result.__fakeDirectory) });
            });
            return request;
          };
          window.showDirectoryPicker = async (options) => {
            if (options.mode !== "read") throw Error("Read-only access required");
            if (sessionStorage.cancel) throw new DOMException("Cancel", "AbortError");
            return directory();
          };
        })();
        """
    )
    page.goto((ROOT / "dist" / "index.html").as_uri())
    page.locator("#add-folder").click()
    confirm_metadata(page)
    page.wait_for_function("document.querySelectorAll('.track-item').length === 1")
    assert page.locator("#lyrics-track-title").inner_text() == "Remembered"
    assert page.locator(".lyric-line").text_content() == "Restored lyric"
    assert page.locator("#audio").evaluate("el => el.paused")
    page.screenshot(path=ARTIFACTS / "slmr-folder-remembered.png", full_page=True)
    # Reload re-enumerates the current folder, not cached files or queue state.
    page.evaluate("sessionStorage.song = 'Changed'")
    page.reload()
    wait_for_track_title(page, "Changed")
    assert page.locator(".track-item").count() == 1
    assert page.locator(".lyric-line").text_content() == "Restored lyric"
    assert page.locator("#audio").evaluate("el => el.paused")
    page.evaluate("sessionStorage.cancel = 'yes'")
    page.locator("#add-folder").click()
    page.reload()
    wait_for_track_title(page, "Changed")
    assert page.locator("#audio").evaluate("el => el.paused")
    print("PASS: remembered recursive folder, current WAV/LRC, cancelled picker and no autoplay")

    page.evaluate("sessionStorage.permission = 'prompt'")
    page.reload()
    page.locator("#restore-folder").wait_for(state="visible")
    assert page.locator(".track-item").count() == 0
    assert page.evaluate("Number(sessionStorage.requests || 0)") == 0
    page.evaluate("sessionStorage.answer = 'denied'")
    page.locator("#restore-folder").click()
    page.wait_for_function("sessionStorage.requests === '1'")
    assert page.locator(".track-item").count() == 0
    page.evaluate("sessionStorage.answer = 'granted'")
    page.locator("#restore-folder").click()
    wait_for_track_title(page, "Changed")
    assert page.locator("#audio").evaluate("el => el.paused")
    print("PASS: no startup permission prompt; denied permission and one-click restore")

    page.evaluate("sessionStorage.missing = 'yes'")
    page.reload()
    page.locator("#restore-folder").wait_for(state="visible")
    assert page.locator(".track-item").count() == 0
    assert page.locator("#forget-folder").is_visible()
    page.locator("#forget-folder").click()
    page.locator("#remembered-folder").wait_for(state="hidden")
    # The read transaction waits behind Forget's delete transaction.
    assert page.evaluate("""async () => {
      const db = await new Promise(resolve => {
        const r = indexedDB.open('slmr-music-directory', 1);
        r.onsuccess = () => resolve(r.result);
      });
      return new Promise(resolve => {
        const tx = db.transaction('directory');
        const r = tx.objectStore('directory').get('last');
        tx.oncomplete = () => { db.close(); resolve(!r.result); };
      });
    }""")
    page.reload()
    assert page.locator(".track-item").count() == 0
    assert page.locator("#remembered-folder").is_hidden()
    page.evaluate("delete sessionStorage.missing; delete sessionStorage.cancel")
    page.locator("#add-folder").click()
    confirm_metadata(page)
    page.wait_for_function("document.querySelectorAll('.track-item').length === 1")
    page.locator("#clear-queue").click()
    page.reload()
    assert page.locator(".track-item").count() == 0
    assert page.locator("#remembered-folder").is_hidden()
    print("PASS: missing folder, explicit Forget and clear queue prevent restoration")
    page.evaluate("sessionStorage.delayLyrics = 'yes'")
    page.locator("#add-folder").click()
    page.locator("#metadata-dialog").wait_for(state="visible")
    page.locator("#metadata-confirm").click()
    page.wait_for_function("typeof window.__resumeLyrics === 'function'")
    page.evaluate("document.querySelector('#forget-folder').click()")
    page.evaluate("window.__resumeLyrics()")
    page.wait_for_function("document.querySelector('#metadata-dialog').hidden")
    page.evaluate("async () => { await Promise.resolve(); await Promise.resolve(); }")
    assert page.locator(".track-item").count() == 0
    assert page.locator("#remembered-folder").is_hidden()
    print("PASS: Forget invalidates a pending LRC import")
    page.close()

    # A real Chromium directory in the browser sandbox exercises structured
    # cloning of handles, without a native picker or access to user files.
    stored = browser.new_page()
    # OPFS needs a secure origin, not file://. Mirror the Windows app origin.
    for asset in ("index.html", "data.js", "app.js", "app.css"):
        stored.route(f"http://tauri.localhost/{asset}",
                     lambda route, *, name=asset: route.fulfill(path=ROOT / "dist" / name))
    stored.goto("http://tauri.localhost/index.html")
    stored.evaluate("""async bytes => {
        const root = await navigator.storage.getDirectory();
        const dir = await root.getDirectoryHandle('Music', {create: true});
        const file = await dir.getFileHandle('Persisted.wav', {create: true});
        const writer = await file.createWritable();
        await writer.write(new Uint8Array(bytes));
        await writer.close();
        const drop = new Event('drop', {bubbles: true});
        Object.defineProperty(drop, 'dataTransfer', {value: {
          types: ['Files'], items: [{webkitGetAsEntry: () => ({isDirectory: true}),
            getAsFileSystemHandle: async () => dir}]
        }});
        document.dispatchEvent(drop);
    }""", list(wav_seconds(1)))
    stored.locator("#metadata-dialog").wait_for(state="visible")
    stored.locator("#metadata-confirm").click()
    stored.wait_for_function("document.querySelector('#metadata-dialog').hidden")
    wait_for_track_title(stored, "Persisted")
    stored.reload()
    wait_for_track_title(stored, "Persisted")
    stored.locator("#folder-name").wait_for(state="visible")
    assert stored.locator("#folder-name").inner_text() == "Music"
    assert stored.locator("#audio").evaluate("audio => audio.paused")
    stored.close()
    print("PASS: real Chromium directory handle saved on drop and reopened from IndexedDB")

    fallback = browser.new_page()
    fallback.add_init_script("window.showDirectoryPicker = undefined")
    fallback.goto((ROOT / "dist" / "index.html").as_uri())
    with fallback.expect_file_chooser() as chooser:
        fallback.locator("#add-folder").click()
    assert chooser.value.element.get_attribute("id") == "folder-input"
    fallback.close()
    print("PASS: unsupported browsers retain the directory input")


def check_appearance_and_seek(browser, errors) -> None:
    page = browser.new_page(viewport={"width": 1200, "height": 800})
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.set_default_timeout(5000)
    page.goto((ROOT / "dist" / "index.html").as_uri())
    canvas = page.locator("#visualizer-canvas")
    audio = page.locator("#audio")
    panel = page.locator("#appearance")
    toggle = page.locator("#appearance-toggle")
    page.wait_for_function("!document.body.classList.contains('launching')")
    canvas.click(force=True)  # Deliberately click the disabled surface.
    assert canvas.get_attribute("aria-disabled") == "true"
    assert audio.evaluate("a => a.paused && !a.currentSrc")
    page.locator("#file-input").set_input_files([
        {"name": "Test.wav", "mimeType": "audio/wav", "buffer": wav_seconds(40)},
        {"name": "Test.lrc", "mimeType": "text/plain", "buffer": b"[00:00.00]Intro\n[00:20.00]Verse"},
        {"name": "Next.wav", "mimeType": "audio/wav", "buffer": wav_seconds(40)},
    ])
    confirm_metadata(page)
    page.wait_for_function("document.querySelector('#audio').duration === 40")
    page.evaluate("""() => {
      window.plays = 0;
      document.querySelector('#audio').addEventListener('play', () => window.plays++);
    }""")

    def assert_time(seconds):
        page.wait_for_function(
            """seconds => {
              const a = document.querySelector('#audio');
              return !a.seeking && Math.abs(a.currentTime - seconds) < 0.1;
            }""", arg=seconds)
        assert audio.evaluate("a => a.paused && !window.plays")

    for mode in ("bars", "wave"):
        page.locator(f"[data-viz-mode={mode}]").click()
        assert page.locator(".viz-position").count() == 0
        box = canvas.bounding_box()
        x, width, y = box["x"], box["width"], box["y"] + box["height"] / 2
        page.mouse.move(x + width * 0.51, y)
        assert "Verse" in page.locator("#viz-preview").inner_text()
        page.locator("#offset-up-big").click()
        page.mouse.move(x + width * 0.51, y)
        assert "Intro" in page.locator("#viz-preview").inner_text()
        page.locator("#offset-reset").click()
        page.mouse.click(x + width / 4, y)
        assert_time(10)
        canvas.focus()
        page.keyboard.press("ArrowRight")
        assert_time(15)
        for end, expected in [(x + width + 5, 40), (x - 5, 0)]:
            page.mouse.move(x + width / 2, y)
            page.mouse.down()
            page.mouse.move(end, y, steps=5)
            assert_time(expected)
            page.mouse.up()
            page.mouse.move(x + width / 2, y)
            assert_time(expected)
    print("PASS: canvas seek, pointer capture, keyboard, LRC preview with offset, no autoplay")

    page.locator("#play").click()
    page.wait_for_function("window.plays === 1")
    toggle.click()
    assert panel.locator("[data-palette=mono]").get_attribute("aria-pressed") == "true"
    assert page.locator("html").get_attribute("data-font") == "medeo"
    assert panel.locator("[data-font=medeo]").get_attribute("aria-pressed") == "true"

    def root_var(name: str) -> str:
        return page.evaluate(
            "name => getComputedStyle(document.documentElement).getPropertyValue(name).trim()",
            name,
        )

    panel.locator("[data-palette=cover]").click()
    assert page.locator("html").get_attribute("data-palette") == "cover"
    assert page.evaluate("document.documentElement.style.getPropertyValue('--bg')") == ""
    assert root_var("--bg") == "#101116"

    page.locator("#cover-input").set_input_files({
        "name": "cover.png", "mimeType": "image/png", "buffer": cover_png(),
    })
    page.wait_for_function("document.documentElement.style.getPropertyValue('--bg') !== ''")
    sampled = page.evaluate("""() => {
      const style = document.documentElement.style;
      const computed = getComputedStyle(document.documentElement);
      return {
        inlineBg: style.getPropertyValue('--bg').trim(),
        bg: computed.getPropertyValue('--bg').trim(),
        accent: computed.getPropertyValue('--accent').trim(),
        meta: document.querySelector('meta[name="theme-color"]').content,
        cover: document.querySelector('#now-cover').getAttribute('src') || '',
      };
    }""")
    assert sampled["cover"].startswith("blob:")
    assert sampled["inlineBg"].startswith("#") and len(sampled["inlineBg"]) == 7
    assert sampled["inlineBg"] != "#101116"
    assert sampled["bg"] == sampled["inlineBg"]
    assert sampled["meta"] == sampled["inlineBg"]
    for name in ("--panel", "--text", "--muted", "--accent", "--accent-text"):
        assert page.evaluate(
            "name => document.documentElement.style.getPropertyValue(name).trim()",
            name,
        ).startswith("#")

    colors = set()
    for key in ("mono", "paper", "sunset", "mint"):
        panel.locator(f"[data-palette={key}]").click()
        assert page.locator("html").get_attribute("data-palette") == key
        assert page.evaluate("document.documentElement.style.getPropertyValue('--bg')") == ""
        colors.add(root_var("--accent"))
    assert len(colors) == 4

    panel.locator("[data-palette=cover]").click()
    page.wait_for_function("document.documentElement.style.getPropertyValue('--bg') !== ''")
    assert root_var("--bg") == sampled["inlineBg"]

    fonts = {
        "medeo": "Medeo Sans",
        "inter": "Inter",
        "onest": "Onest",
        "unbounded": "Unbounded",
        "golos": "Golos Text",
        "playfair": "Playfair Display",
        "caveat": "Caveat",
        "jetbrains": "JetBrains Mono",
        "pixel": "Pixelify Sans",
    }
    for key, family in fonts.items():
        panel.locator(f"[data-font={key}]").click()
        assert page.locator("html").get_attribute("data-font") == key
        assert panel.locator(f"[data-font={key}]").get_attribute("aria-pressed") == "true"
        assert panel.locator("[data-font][aria-pressed=true]").count() == 1
        assert page.evaluate(
            """async (family) => {
              await document.fonts.load(`16px "${family}"`, "Aa");
              return document.fonts.check(`16px "${family}"`);
            }""",
            family,
        )
        title_font = page.locator("#lyrics-track-title").evaluate("el => getComputedStyle(el).fontFamily")
        assert family in title_font, (key, title_font)
    panel.locator("[data-font=onest]").click()
    assert page.evaluate("JSON.parse(localStorage.getItem('slmr-web-settings-v1')).font") == "onest"
    panel.locator("[data-palette=mint]").click()
    assert page.evaluate("document.documentElement.style.getPropertyValue('--bg')") == ""

    size = "el => parseFloat(getComputedStyle(el).fontSize)"
    row = page.locator(".lyric-line.active")
    initial = row.evaluate(size)
    panel.locator("[data-size=small]").click()
    assert row.evaluate(size) < initial
    panel.locator("[data-size=large]").click()
    assert row.evaluate(size) > initial
    wait_for_active_lyric_centered(page)
    assert audio.evaluate("a => !a.paused && window.plays === 1")
    page.keyboard.press("Escape")
    assert panel.is_hidden() and toggle.evaluate("el => document.activeElement === el")
    page.locator("#next").click()
    assert page.evaluate("document.querySelector('.now-copy').getAnimations().length > 0")
    toggle.click()
    page.locator("#motion").click()
    assert page.evaluate("document.getAnimations().length === 0")
    page.reload()
    assert page.locator(".launch-mark").is_hidden()
    assert page.locator("html").get_attribute("data-palette") == "mint"
    assert page.locator("html").get_attribute("data-lyrics") == "large"
    assert page.locator("html").get_attribute("data-font") == "onest"
    assert "Onest" in page.locator("#lyrics-track-title").evaluate("el => getComputedStyle(el).fontFamily")
    page.set_viewport_size({"width": 320, "height": 640})
    toggle.click()
    assert panel.evaluate("p => p.getBoundingClientRect().left >= 0 && p.scrollWidth <= p.clientWidth")
    assert panel.locator("[data-font=onest]").get_attribute("aria-pressed") == "true"
    motion = page.locator("#motion")
    assert motion.get_attribute("aria-checked") == "false"
    motion.click()
    page.emulate_media(reduced_motion="reduce")
    page.wait_for_function("document.querySelector('#motion').disabled")
    assert motion.get_attribute("aria-checked") == "false"
    page.emulate_media(reduced_motion="no-preference")
    page.wait_for_function("document.querySelector('#motion').getAttribute('aria-checked') === 'true'")
    page.mouse.click(10, 450)
    assert panel.is_hidden()
    page.close()
    print("PASS: five themes, cover palette, offline fonts, lyric sizes, motion controls and persistence")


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
        confirm_metadata(page)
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

        assert page.locator("#add-lyrics").count() == 0
        assert page.locator("#download-lyrics").count() == 0
        assert page.locator("#find-lyrics").inner_text().strip() == "Найти и скачать LRC"
        print("PASS: local WAV import, centered LRC and single lyrics action")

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
            window.__listeners = {};
            window.__TAURI__ = {
              event: { listen: async (name, handler) => { window.__listeners[name] = handler; } },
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
        confirm_metadata(chrome_page)
        chrome_page.wait_for_selector(".track-item")
        assert chrome_page.locator("#find-lyrics").inner_text().strip() == "Найти и скачать LRC"
        chrome_page.screenshot(path=ARTIFACTS / "slmr-web-custom-chrome.png", full_page=True)
        chrome_page.close()
        print("PASS: custom titlebar, rounded corners and metadata import")

        check_appearance_and_seek(browser, errors)
        check_remembered_directory(browser, errors)
        browser.close()

    assert not errors, "JavaScript errors: " + "; ".join(errors)
    print("BROWSER TESTS PASSED")


if __name__ == "__main__":
    main()
