"""Focused regression checks for asynchronous and failure-path player behavior."""
from __future__ import annotations

import io
import unittest
import wave
from pathlib import Path

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
PLAYER_URL = (ROOT / "dist" / "index.html").as_uri()


def wav_bytes(seconds: int = 4) -> bytes:
    buffer = io.BytesIO()
    with wave.open(buffer, "wb") as output:
        output.setnchannels(1)
        output.setsampwidth(2)
        output.setframerate(8000)
        output.writeframes(b"\x00\x00" * 8000 * seconds)
    return buffer.getvalue()

METADATA_PROBE_MOCK = r"""
window.__metadataProbes = [];
window.Audio = class MetadataProbe {
  constructor() {
    this.duration = Number.NaN;
    this.preload = "";
    this._src = "";
    this.listeners = new Map();
    window.__metadataProbes.push(this);
  }
  addEventListener(type, listener) { this.listeners.set(type, listener); }
  removeAttribute(name) { if (name === "src") this._src = ""; }
  load() {}
  set src(value) { this._src = value; }
  get src() { return this._src; }
  emit(type) { this.listeners.get(type)?.(); }
};
"""

FULLSCREEN_MOCK = r"""
window.__fakeFullscreenElement = null;
window.__fullscreenExitCalls = 0;
Object.defineProperty(document, "fullscreenElement", {
  configurable: true,
  get: () => window.__fakeFullscreenElement,
});
Element.prototype.requestFullscreen = function requestFullscreen() {
  return new Promise((resolve) => {
    window.__resolveFullscreenEnter = () => {
      window.__fakeFullscreenElement = this;
      document.dispatchEvent(new Event("fullscreenchange"));
      resolve();
    };
  });
};
Document.prototype.exitFullscreen = function exitFullscreen() {
  window.__fullscreenExitCalls += 1;
  window.__fakeFullscreenElement = null;
  document.dispatchEvent(new Event("fullscreenchange"));
  return Promise.resolve();
};
"""

class PlayerRegressions(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.playwright = sync_playwright().start()
        cls.browser = cls.playwright.chromium.launch(headless=True)

    @classmethod
    def tearDownClass(cls) -> None:
        cls.browser.close()
        cls.playwright.stop()

    def setUp(self) -> None:
        self.context = self.browser.new_context(viewport={"width": 1440, "height": 900})
        self.page = self.context.new_page()
        self.errors: list[str] = []
        self.page.on("pageerror", lambda error: self.errors.append(str(error)))

    def tearDown(self) -> None:
        self.context.close()

    def open_player(self, init_script: str | None = None) -> None:
        if init_script:
            self.page.add_init_script(init_script)
        self.page.goto(PLAYER_URL)
        self.page.wait_for_load_state("load")

    def import_placeholder_tracks(self, count: int = 2) -> None:
        files = [
            {"name": f"Track {index} (Test).wav", "mimeType": "audio/wav", "buffer": b"invalid"}
            for index in range(count)
        ]
        self.page.locator("#file-input").set_input_files(files)
        self.page.wait_for_function(f"document.querySelectorAll('.track-item').length === {count}")
        self.page.wait_for_function(f"window.__metadataProbes.length === {count}")

    def emit_metadata(self, index: int, seconds: int) -> None:
        self.page.evaluate(
            "({ index, seconds }) => {"
            " const probe = window.__metadataProbes[index];"
            " probe.duration = seconds; probe.emit('loadedmetadata');"
            "}",
            {"index": index, "seconds": seconds},
        )

    def test_launch_animates_visible_panels_only_once(self) -> None:
        self.page.add_init_script("""
            window.launchTargets = [];
            document.addEventListener('animationstart', event => {
                if (['launch-mark', 'launch-panel'].includes(event.animationName)) {
                    window.launchTargets.push(event.target.classList[0]);
                }
            });
        """)
        for width, stage in [(1200, "lyrics-panel"), (390, "mobile-view")]:
            with self.subTest(width=width):
                self.page.set_viewport_size({"width": width, "height": 800})
                self.open_player()
                self.page.wait_for_function("!document.body.classList.contains('launching')", timeout=3000)
                targets = self.page.evaluate("window.launchTargets")
                self.assertEqual(targets[0], "launch-mark")
                self.assertCountEqual(targets[1:], ["topbar", "library", stage, "playerbar"])
                self.assertTrue(self.page.locator(".launch-mark").is_hidden())
                if width == 1200:
                    self.assertTrue(self.page.locator("#tab-soundcloud").is_disabled())
                    self.page.locator("#tab-lyrics").click()
                else:
                    self.page.locator("[data-view=lyrics]").click()
                self.assertTrue(self.page.locator("#lyrics-panel").is_visible())
                self.assertEqual(self.page.locator("#lyrics-panel").evaluate("el => getComputedStyle(el).animationName"), "none")

    def test_launch_can_be_skipped_with_a_shortcut(self) -> None:
        self.open_player("""
            document.addEventListener('DOMContentLoaded', () => {
                for (const animation of document.getAnimations()) animation.pause();
            });
        """)
        self.assertTrue(self.page.locator(".launch-mark").is_visible())
        self.page.keyboard.press("/")
        self.assertTrue(self.page.locator(".launch-mark").is_hidden())
        self.assertTrue(self.page.locator("#search-input").evaluate("el => document.activeElement === el"))

    def test_launch_respects_reduced_motion(self) -> None:
        self.page.emulate_media(reduced_motion="reduce")
        self.open_player()
        self.assertTrue(self.page.locator(".launch-mark").is_hidden())
        self.assertTrue(self.page.locator("#library-panel").is_visible())
        self.assertEqual(self.page.evaluate("document.getAnimations().length"), 0)
        self.page.emulate_media(reduced_motion="no-preference")
        self.assertTrue(self.page.locator(".launch-mark").is_hidden())

    def test_removed_track_metadata_does_not_reenter_total(self) -> None:
        self.open_player(METADATA_PROBE_MOCK)
        self.import_placeholder_tracks()
        self.emit_metadata(0, 120)
        self.assertIn("2:00", self.page.locator("#queue-duration").inner_text())

        self.page.locator(".remove-track").nth(1).evaluate("button => button.click()")
        self.emit_metadata(1, 60)

        self.assertEqual(self.page.locator(".track-item").count(), 1)
        self.assertIn("2:00", self.page.locator("#queue-duration").inner_text())
        self.assertNotIn("3:00", self.page.locator("#queue-duration").inner_text())
        self.assertEqual(self.errors, [])

    def test_cleared_track_metadata_does_not_restore_total(self) -> None:
        self.open_player(METADATA_PROBE_MOCK)
        self.import_placeholder_tracks()
        self.emit_metadata(0, 120)
        self.page.locator("#clear-queue").click()
        self.emit_metadata(1, 60)

        self.assertEqual(self.page.locator(".track-item").count(), 0)
        self.assertTrue(self.page.locator("#queue-duration").is_hidden())
        self.assertEqual(self.errors, [])

    def test_unavailable_web_audio_does_not_activate_fx(self) -> None:
        self.open_player(
            "Object.defineProperty(window, 'AudioContext', {value: undefined});"
            "Object.defineProperty(window, 'webkitAudioContext', {value: undefined});"
        )
        self.page.locator("#fx-toggle").click()
        for selector in ["#fx-reverb", "#fx-bass", "#fx-lofi", "#fx-pan8d"]:
            self.page.locator(selector).click()
            self.assertEqual(self.page.locator(selector).get_attribute("aria-pressed"), "false")

        self.assertTrue(self.page.locator("#fx-count").is_hidden())
        self.page.locator("#fx-preset-slowed").click()
        self.assertEqual(self.page.locator("#fx-preset-slowed").get_attribute("aria-pressed"), "false")
        self.assertEqual(self.page.locator("#audio").evaluate("audio => audio.playbackRate"), 1)
        saved_fx = self.page.evaluate(
            "JSON.parse(localStorage.getItem('slmr-web-settings-v1')).fx"
        )
        self.assertFalse(any(saved_fx[key] for key in ["reverb", "bass", "lofi", "pan8d"]))
        self.assertEqual(self.errors, [])

    def test_fullscreen_exit_wins_over_pending_enter(self) -> None:
        self.open_player(FULLSCREEN_MOCK)
        self.page.locator("#fullscreen-toggle").click()
        self.page.wait_for_function("typeof window.__resolveFullscreenEnter === 'function'")
        self.page.locator("#fullscreen-toggle").click()
        self.page.evaluate("window.__resolveFullscreenEnter()")
        self.page.wait_for_timeout(100)

        self.assertFalse(self.page.locator("body").evaluate("body => body.classList.contains('cinema-mode')"))
        self.assertIsNone(self.page.evaluate("document.fullscreenElement"))
        self.assertEqual(self.page.evaluate("window.__fullscreenExitCalls"), 1)
        self.assertEqual(self.errors, [])

    def test_audio_resume_failure_does_not_report_playback(self) -> None:
        self.open_player("""
            const NativeAudioContext = window.AudioContext;
            window.AudioContext = class extends NativeAudioContext {
                get state() { return 'suspended'; }
                resume() { return Promise.reject(new Error('resume denied')); }
            };
            window.__audioPlayCalls = 0;
            const nativePlay = HTMLMediaElement.prototype.play;
            HTMLMediaElement.prototype.play = function () {
                window.__audioPlayCalls += 1;
                return nativePlay.call(this);
            };
        """)
        self.page.locator("#file-input").set_input_files({
            "name": "resume.wav",
            "mimeType": "audio/wav",
            "buffer": wav_bytes(),
        })
        self.page.wait_for_selector(".track-item")
        self.page.locator("#play").click()
        self.page.wait_for_function(
            "document.querySelector('#toast').textContent.includes('resume denied')"
        )
        self.assertEqual(self.page.evaluate("window.__audioPlayCalls"), 0)
        self.assertTrue(self.page.locator("#audio").evaluate("audio => audio.paused"))
        self.assertIn("resume denied", self.page.locator("#toast").inner_text())
        self.assertEqual(self.page.locator("#play-icon").get_attribute("href"), "#i-play")
        self.assertEqual(self.errors, [])

    def test_soundcloud_is_disabled_even_with_legacy_configuration(self) -> None:
        import json
        settings = {"scEndpoint": "https://proxy.example.test/search", "scRecent": ["old query"]}
        saved = [{"url": "https://soundcloud.com/forss/flickermood", "title": "Saved", "artist": "Artist"}]
        self.open_player("""
            window.__scCalls = [];
            window.__SLMR_SC_TAURI_ENABLED__ = true;
            window.SlmrSoundCloud = {search: () => {window.__scCalls.push('adapter'); return [];}};
            window.open = () => {window.__scCalls.push('open');};
            window.fetch = (...args) => {window.__scCalls.push('fetch'); return Promise.reject(new Error('unexpected network'));};
            window.__TAURI__ = {
                core: {invoke: async (...args) => {window.__scCalls.push(args);}},
                event: {listen: async (...args) => {window.__scCalls.push(args[0]);}},
            };
            localStorage.setItem('slmr-web-settings-v1', SETTINGS);
            localStorage.setItem('slmr.soundcloud.saved.v1', SAVED);
        """.replace("SETTINGS", json.dumps(json.dumps(settings))).replace("SAVED", json.dumps(json.dumps(saved))))
        self.assertTrue(self.page.locator("#tab-soundcloud").is_disabled())
        self.assertTrue(self.page.locator("#soundcloud-panel").is_hidden())
        self.assertTrue(self.page.locator("#sc-saved").is_hidden())
        self.assertTrue(self.page.locator("#sc-streambar").is_hidden())
        self.page.locator("#library-empty").wait_for(state="visible")
        self.assertTrue(self.page.evaluate("typeof window.slmrRegisterSoundCloudProvider === 'undefined'"))
        for selector in ["#empty-soundcloud", "#search-in-soundcloud", "#tab-soundcloud", "[data-view=soundcloud]", "#sc-search-submit"]:
            self.page.locator(selector).evaluate("el => el.dispatchEvent(new MouseEvent('click', {bubbles:true}))")
        self.page.locator("#sc-search-form").evaluate("el => el.dispatchEvent(new Event('submit', {cancelable:true}))")
        self.assertEqual(self.page.evaluate("window.__scCalls"), [])
        self.assertEqual(self.page.locator("iframe").count(), 0)
        for width in [1200, 390]:
            self.page.set_viewport_size({"width": width, "height": 800})
            self.assertTrue(self.page.locator("#soundcloud-panel").is_hidden())
            self.assertTrue(self.page.locator("[data-view=soundcloud]").is_disabled())
        self.page.locator("#file-input").set_input_files([
            {"name": "Local (Artist).wav", "mimeType": "audio/wav", "buffer": wav_bytes()},
            {"name": "Next (Artist).wav", "mimeType": "audio/wav", "buffer": wav_bytes()},
        ])
        self.page.locator("#play").click()
        self.page.wait_for_function("!document.querySelector('#audio').paused")
        self.page.locator("#next").click()
        self.assertEqual(self.page.locator("#mini-title").inner_text(), "Next")
        self.page.locator("#play").click()
        self.assertEqual(self.page.evaluate("window.__scCalls"), [])
        self.assertEqual(self.page.evaluate("JSON.parse(localStorage.getItem('slmr.soundcloud.saved.v1'))"), saved)
        self.assertEqual(self.page.evaluate("JSON.parse(localStorage.getItem('slmr-web-settings-v1')).scEndpoint"), settings["scEndpoint"])
        self.assertEqual(self.errors, [])


if __name__ == "__main__":
    unittest.main(verbosity=2)
