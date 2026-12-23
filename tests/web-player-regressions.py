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

NATIVE_FULLSCREEN_MOCK = r"""
window.__fullscreenCalls = [];
window.__tauriFullscreen = false;
window.__TAURI__ = {
  window: {
    getCurrentWindow: () => ({
      setFullscreen: (value) => {
        window.__fullscreenCalls.push(value);
        window.__tauriFullscreen = value;
        return Promise.resolve();
      },
      isMaximized: () => Promise.resolve(false),
      close: () => Promise.resolve(),
      minimize: () => Promise.resolve(),
      toggleMaximize: () => Promise.resolve(),
      startDragging: () => Promise.resolve(),
      startResizeDragging: () => Promise.resolve(),
    }),
  },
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

    def confirm_metadata(self) -> None:
        self.page.locator("#metadata-dialog").wait_for(state="visible")
        self.page.locator("#metadata-confirm").click()
        self.page.wait_for_function("document.querySelector('#metadata-dialog').hidden")

    def import_files(self, files) -> None:
        self.page.locator("#file-input").set_input_files(files)
        self.confirm_metadata()

    def import_placeholder_tracks(self, count: int = 2) -> None:
        files = [
            {"name": f"Track {index} (Test).wav", "mimeType": "audio/wav", "buffer": b"invalid"}
            for index in range(count)
        ]
        self.import_files(files)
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
                if width != 1200:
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

    def test_fullscreen_survives_track_switch(self) -> None:
        self.open_player(FULLSCREEN_MOCK)
        self.import_files([
            {"name": "First (Artist).wav", "mimeType": "audio/wav", "buffer": wav_bytes()},
            {"name": "First (Artist).lrc", "mimeType": "text/plain", "buffer": b"[00:00.00]First line\n"},
            {"name": "Second (Artist).wav", "mimeType": "audio/wav", "buffer": wav_bytes()},
            {"name": "Second (Artist).lrc", "mimeType": "text/plain", "buffer": b"[00:00.00]Second line\n"},
        ])
        self.page.wait_for_function("document.querySelectorAll('.track-item').length === 2")
        self.page.locator("#fullscreen-toggle").click()
        self.page.wait_for_function("typeof window.__resolveFullscreenEnter === 'function'")
        self.page.evaluate("window.__resolveFullscreenEnter()")
        self.page.wait_for_function("document.body.classList.contains('cinema-mode')")
        self.page.wait_for_function("document.fullscreenElement !== null")
        self.page.locator("#next").click()
        self.page.wait_for_function("document.querySelector('#lyrics-track-title').textContent === 'Second'")
        self.assertTrue(self.page.locator("body").evaluate("body => body.classList.contains('cinema-mode')"))
        self.assertIsNotNone(self.page.evaluate("document.fullscreenElement"))
        self.assertTrue(self.page.locator("#fullscreen-exit").is_visible())
        self.assertTrue(self.page.locator("#lyrics-scroll").is_visible())
        self.assertEqual(self.page.locator("#lyrics-track-artist").inner_text(), "Artist")
        self.assertEqual(self.page.evaluate("window.__fullscreenExitCalls"), 0)
        self.assertEqual(self.errors, [])

    def test_native_fullscreen_survives_track_switch(self) -> None:
        self.open_player(NATIVE_FULLSCREEN_MOCK)
        self.import_files([
            {"name": "First (Artist).wav", "mimeType": "audio/wav", "buffer": wav_bytes()},
            {"name": "Second (Artist).wav", "mimeType": "audio/wav", "buffer": wav_bytes()},
        ])
        self.page.wait_for_function("document.querySelectorAll('.track-item').length === 2")
        self.page.locator("#fullscreen-toggle").click()
        self.page.wait_for_function("document.body.classList.contains('cinema-mode')")
        self.page.wait_for_function("window.__tauriFullscreen === true")
        self.page.locator("#next").click()
        self.page.wait_for_function("document.querySelector('#lyrics-track-title').textContent === 'Second'")
        self.assertTrue(self.page.locator("body").evaluate("body => body.classList.contains('cinema-mode')"))
        self.assertTrue(self.page.locator("#fullscreen-exit").is_visible())
        self.assertTrue(self.page.evaluate("window.__tauriFullscreen"))
        self.assertEqual(self.page.evaluate("window.__fullscreenCalls"), [True])
        self.page.locator("#fullscreen-exit").click()
        self.page.wait_for_function("window.__tauriFullscreen === false")
        self.assertFalse(self.page.locator("body").evaluate("body => body.classList.contains('cinema-mode')"))
        self.assertEqual(self.errors, [])

    def test_fullscreen_reduced_motion_skips_return_animation(self) -> None:
        self.page.emulate_media(reduced_motion="reduce")
        self.open_player(FULLSCREEN_MOCK)
        self.page.locator("#fullscreen-toggle").click()
        self.page.wait_for_function("typeof window.__resolveFullscreenEnter === 'function'")
        self.page.evaluate("window.__resolveFullscreenEnter()")
        self.page.wait_for_function("document.body.classList.contains('cinema-mode')")
        self.page.locator("#fullscreen-exit").click()
        self.assertFalse(self.page.locator("body").evaluate(
            "body => body.classList.contains('cinema-mode') || body.classList.contains('cinema-returning')"
        ))
        self.page.wait_for_function("!document.fullscreenElement")
        self.assertTrue(self.page.locator("#fullscreen-exit").is_hidden())
        self.assertEqual(self.page.evaluate("window.__fullscreenExitCalls"), 1)
        self.assertEqual(self.errors, [])

    def test_invalid_saved_appearance_falls_back(self) -> None:
        self.open_player("""
            localStorage.setItem('slmr-web-settings-v1', JSON.stringify({
                palette: 'unknown', font: 'unknown',
            }));
        """)
        self.assertEqual(self.page.locator("html").get_attribute("data-palette"), "mono")
        self.assertEqual(self.page.locator("html").get_attribute("data-font"), "medeo")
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
        self.import_files({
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

    def test_import_skips_duplicate_content(self) -> None:
        self.open_player()
        track = {"name": "same.wav", "mimeType": "audio/wav", "buffer": wav_bytes()}
        self.import_files(track)
        self.page.wait_for_function("document.querySelectorAll('.track-item').length === 1")
        self.page.evaluate("document.querySelector('#toast').textContent = ''")
        self.page.locator("#file-input").set_input_files(track)
        self.confirm_metadata()
        self.page.wait_for_function("document.querySelector('#toast').textContent.length > 0")
        self.assertEqual(self.page.locator(".track-item").count(), 1)
        self.assertEqual(self.errors, [])

    def test_local_playback_ignores_legacy_streaming_configuration(self) -> None:
        import json
        settings = {"scEndpoint": "https://proxy.example.test/search", "scRecent": ["old query"]}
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
        """.replace("SETTINGS", json.dumps(json.dumps(settings))))
        self.assertEqual(self.page.locator("#soundcloud-panel").count(), 0)
        self.assertEqual(self.page.locator("iframe").count(), 0)
        self.page.locator("#file-input").set_input_files([
            {"name": "Local (Artist).wav", "mimeType": "audio/wav", "buffer": wav_bytes()},
            {"name": "Next (Artist).wav", "mimeType": "audio/wav", "buffer": wav_bytes()},
        ])
        self.confirm_metadata()
        self.page.locator("#play").click()
        self.page.wait_for_function("!document.querySelector('#audio').paused")
        self.page.locator("#next").click()
        self.assertEqual(self.page.locator("#mini-title").inner_text(), "Next")
        self.page.locator("#play").click()
        self.assertEqual(self.page.evaluate("window.__scCalls"), [])
        self.assertEqual(self.errors, [])

    def test_browser_metadata_dialog_edits_and_cancels(self) -> None:
        self.open_player()
        self.assertEqual(self.page.locator("#add-lyrics").count(), 0)
        self.assertEqual(self.page.locator("#download-lyrics").count(), 0)
        self.assertEqual(self.page.locator("#find-lyrics").text_content().strip(), "Найти и скачать LRC")
        self.page.locator("#file-input").set_input_files([
            {"name": "First (Old).wav", "mimeType": "audio/wav", "buffer": wav_bytes()},
            {"name": "Second.wav", "mimeType": "audio/wav", "buffer": wav_bytes()},
        ])
        self.page.locator("#metadata-dialog").wait_for(state="visible")
        rows = self.page.locator(".metadata-row")
        self.assertEqual(rows.count(), 2)
        self.assertEqual(rows.nth(0).locator('[data-field="title"]').input_value(), "First")
        self.assertEqual(rows.nth(0).locator('[data-field="artist"]').input_value(), "Old")
        self.assertEqual(rows.nth(1).locator('[data-field="title"]').input_value(), "Second")
        rows.nth(0).locator('[data-field="title"]').fill("Новое название")
        rows.nth(0).locator('[data-field="artist"]').fill("Новый исполнитель")
        self.page.locator("#metadata-confirm").click()
        self.page.wait_for_function("document.querySelectorAll('.track-item').length === 2")
        self.assertEqual(self.page.locator("#mini-title").inner_text(), "Новое название")
        self.assertEqual(self.page.locator("#mini-artist").inner_text(), "Новый исполнитель")

        self.page.locator("#file-input").set_input_files(
            {"name": "Cancelled.wav", "mimeType": "audio/wav", "buffer": wav_bytes()}
        )
        self.page.locator("#metadata-dialog").wait_for(state="visible")
        self.page.locator("#metadata-cancel").click()
        self.page.wait_for_function("document.querySelector('#metadata-dialog').hidden")
        self.assertEqual(self.page.locator(".track-item").count(), 2)

        self.page.locator("#file-input").set_input_files(
            {"name": "Escaped.wav", "mimeType": "audio/wav", "buffer": wav_bytes()}
        )
        self.page.locator("#metadata-dialog").wait_for(state="visible")
        self.page.keyboard.press("Escape")
        self.page.wait_for_function("document.querySelector('#metadata-dialog').hidden")
        self.assertEqual(self.page.locator(".track-item").count(), 2)
        self.assertEqual(self.errors, [])

    def test_native_library_restores_and_saves_automatic_lyrics(self) -> None:
        import base64
        import json
        pixel = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=")
        files = {
            "A.wav": wav_bytes(),
            "synced/A.lrc": b"[00:00.00]Sidecar",
            "A.png": pixel,
            "cover.png": pixel,
            "B.wav": wav_bytes(),
        }
        encoded = {name: base64.b64encode(contents).decode() for name, contents in files.items()}
        self.open_player("""
            window.__nativeCalls = [];
            window.__libraryWrites = [];
            const FILES = PAYLOAD;
            const bytes = path => Uint8Array.from(atob(FILES[path]), char => char.charCodeAt(0));
            const entries = Object.keys(FILES).map(path => ({
                path, name: path.split('/').pop(), size: 1, lastModified: 1,
                kind: path.endsWith('.wav') ? 'audio' : path.endsWith('.lrc') ? 'lyrics' : 'image',
            }));
            window.fetch = async () => ({
                ok: true,
                json: async () => [{syncedLyrics: '[00:00.00]Downloaded'}],
            });
            window.__TAURI__ = {
                core: {
                    isTauri: () => true,
                    invoke: async (command, args = {}) => {
                        window.__nativeCalls.push({command, args});
                        if (command === 'library_snapshot') return {root: 'managed', files: entries};
                        if (command === 'library_read') return Array.from(bytes(args.path));
                        if (command === 'library_write_lyrics') {
                            window.__libraryWrites.push(args);
                            const name = args.trackPath.replace(/[.][^.]+$/, args.synced ? '.lrc' : '.txt');
                            const path = `synced/${name}`;
                            return {path, name, size: 1, lastModified: 2, kind: 'lyrics'};
                        }
                        throw new Error(command);
                    },
                },
                dialog: {open: async () => null},
                event: {listen: async () => {}},
            };
        """.replace("PAYLOAD", json.dumps(encoded)))
        self.page.wait_for_function("document.querySelectorAll('.track-item').length === 2")
        self.page.wait_for_function("window.__libraryWrites.length === 1")
        self.assertEqual(self.page.locator("#lyrics-lines").text_content(), "Sidecar")
        self.page.wait_for_function("document.querySelector('#mini-cover').naturalWidth === 1")
        self.assertFalse(self.page.locator("#now-cover").evaluate("image => image.hidden"))
        write = self.page.evaluate("window.__libraryWrites[0]")
        self.assertEqual(write["trackPath"], "B.wav")
        self.assertTrue(write["synced"])
        self.assertIn("Downloaded", write["contents"])
        self.page.locator(".track-main").nth(1).click()
        self.page.wait_for_function("document.querySelector('#mini-title').textContent === 'B'")
        self.assertEqual(self.page.locator("#lyrics-lines").text_content(), "Downloaded")
        self.page.wait_for_function("document.querySelector('#mini-cover').naturalWidth === 1")
        self.assertFalse(self.page.locator("#now-cover").evaluate("image => image.hidden"))
        self.assertEqual(self.errors, [])

    def test_native_dialog_drop_imports_and_lyrics_attachment(self) -> None:
        import base64
        import json
        pixel = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=")
        encoded = {
            "audio": base64.b64encode(wav_bytes()).decode(),
            "cover": base64.b64encode(pixel).decode(),
        }
        self.open_player("""
            window.__entries = [];
            window.__imports = [];
            window.__inspects = [];
            window.__nativeCalls = [];
            window.__lyricsWrites = [];
            const DATA = PAYLOAD;
            const bytes = kind => Uint8Array.from(atob(DATA[kind]), char => char.charCodeAt(0));
            const entry = path => ({
                path, name: path.split('/').pop(), size: 1, lastModified: 1,
                kind: path.endsWith('.wav') ? 'audio' : path.endsWith('.lrc') ? 'lyrics' : 'image',
            });
            const candidatesFor = paths => {
                window.__inspects.push(paths);
                if (paths.includes('C:/Music')) {
                    return [{sourcePath: 'C:/Music/D.wav', fileName: 'D.wav', title: 'D', artist: ''}];
                }
                if (paths.some(path => path.includes('drop'))) {
                    return [{sourcePath: 'C:/drop/E.wav', fileName: 'E.wav', title: 'E', artist: 'Drop Artist'}];
                }
                return [{sourcePath: 'C:/input/C.wav', fileName: 'C.wav', title: 'C', artist: ''}];
            };
            window.fetch = async () => ({
                ok: true,
                json: async () => [{syncedLyrics: '[00:00.00]Downloaded'}],
            });
            window.__TAURI__ = {
                core: {
                    isTauri: () => true,
                    invoke: async (command, args = {}) => {
                        window.__nativeCalls.push({command, args});
                        if (command === 'library_snapshot') return {root: 'managed', files: window.__entries};
                        if (command === 'library_inspect') return candidatesFor(args.paths);
                        if (command === 'library_import') {
                            window.__imports.push(args.tracks);
                            for (const track of args.tracks) {
                                const stem = `${track.title}${track.artist ? ` (${track.artist})` : ''}`;
                                window.__entries.push(entry(`${stem}.wav`));
                            }
                            return {root: 'managed', files: window.__entries};
                        }
                        if (command === 'library_read') return bytes(args.path.endsWith('.png') ? 'cover' : 'audio');
                        if (command === 'library_write_lyrics') {
                            window.__lyricsWrites.push(args);
                            return entry(`synced/${args.trackPath.replace(/[.][^.]+$/, '.lrc')}`);
                        }
                        if (command === 'library_attach_cover') return entry('Edited C (Artist C).png');
                        if (command === 'library_fetch_cover') throw new Error('offline');
                        throw new Error(command);
                    },
                },
                dialog: {open: async options => {
                    if (options.directory) return 'C:/Music';
                    if (options.multiple === false && options.filters?.[0]?.extensions?.includes('png')) return 'C:/input/C.png';
                    return ['C:/input/C.wav'];
                }},
                event: {listen: async (name, handler) => { window.__dropHandler = handler; }},
            };
        """.replace("PAYLOAD", json.dumps(encoded)))
        self.page.locator("#add-files").click()
        self.page.locator("#metadata-dialog").wait_for(state="visible")
        title = self.page.locator('.metadata-row [data-field="title"]')
        artist = self.page.locator('.metadata-row [data-field="artist"]')
        self.assertEqual(title.input_value(), "C")
        self.assertEqual(artist.input_value(), "")
        title.fill("Edited C")
        artist.fill("Artist C")
        self.page.locator("#metadata-confirm").click()
        self.page.wait_for_function("document.querySelectorAll('.track-item').length === 1")
        self.page.wait_for_function("document.querySelector('#metadata-dialog').hidden")
        self.page.wait_for_function("document.querySelector('#mini-title').textContent === 'Edited C'")
        self.assertEqual(self.page.locator("#mini-artist").inner_text(), "Artist C")
        self.page.wait_for_function(
            "window.__lyricsWrites.some(write => write.trackPath === 'Edited C (Artist C).wav' && write.synced)"
        )
        self.page.wait_for_function(
            "window.__nativeCalls.some(call => call.command === 'library_fetch_cover'"
            " && call.args.trackPath === 'Edited C (Artist C).wav'"
            " && call.args.title === 'Edited C' && call.args.artist === 'Artist C')"
        )

        # Cancelling the dialog must not import anything.
        self.page.locator("#add-files").click()
        self.page.locator("#metadata-dialog").wait_for(state="visible")
        self.page.locator("#metadata-cancel").click()
        self.page.wait_for_function("document.querySelector('#metadata-dialog').hidden")
        self.assertEqual(self.page.locator(".track-item").count(), 1)
        self.assertEqual(len(self.page.evaluate("window.__imports")), 1)

        self.page.locator("#add-folder").click()
        self.page.locator("#metadata-dialog").wait_for(state="visible")
        self.assertEqual(self.page.locator('.metadata-row [data-field="title"]').input_value(), "D")
        self.page.locator("#metadata-confirm").click()
        self.page.wait_for_function("document.querySelectorAll('.track-item').length === 2")
        self.page.wait_for_function("document.querySelector('#metadata-dialog').hidden")

        self.page.evaluate("window.__dropHandler({payload: {paths: ['C:/drop/E.wav']}})")
        self.page.locator("#metadata-dialog").wait_for(state="visible")
        self.assertEqual(self.page.locator('.metadata-row [data-field="title"]').input_value(), "E")
        self.assertEqual(self.page.locator('.metadata-row [data-field="artist"]').input_value(), "Drop Artist")
        self.page.locator("#metadata-confirm").click()
        self.page.wait_for_function("document.querySelectorAll('.track-item').length === 3")
        self.page.wait_for_function("document.querySelector('#metadata-dialog').hidden")

        imports = self.page.evaluate("window.__imports")
        self.assertEqual(imports, [
            [{"sourcePath": "C:/input/C.wav", "title": "Edited C", "artist": "Artist C"}],
            [{"sourcePath": "C:/Music/D.wav", "title": "D", "artist": ""}],
            [{"sourcePath": "C:/drop/E.wav", "title": "E", "artist": "Drop Artist"}],
        ])
        self.assertEqual(
            self.page.evaluate("window.__inspects"),
            [["C:/input/C.wav"], ["C:/input/C.wav"], ["C:/Music"], ["C:/drop/E.wav"]],
        )

        self.page.locator(".track-main").nth(0).click()
        self.page.wait_for_function("document.querySelector('#mini-title').textContent === 'Edited C'")
        self.page.locator("#mini-cover-button").click()
        self.page.wait_for_function("document.querySelector('#mini-cover').naturalWidth === 1")
        cover = self.page.evaluate("window.__nativeCalls.find(call => call.command === 'library_attach_cover')")
        self.assertEqual(cover["args"], {"sourcePath": "C:/input/C.png", "trackPath": "Edited C (Artist C).wav"})
        self.assertEqual(self.errors, [])


    def test_native_downloads_missing_cover_by_track_title(self) -> None:
        import base64
        import json
        pixel = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=")
        encoded = {
            "audio": base64.b64encode(wav_bytes()).decode(),
            "cover": base64.b64encode(pixel).decode(),
        }
        self.open_player("""
            window.__nativeCalls = [];
            const DATA = PAYLOAD;
            const bytes = kind => Array.from(atob(DATA[kind]), char => char.charCodeAt(0));
            const entries = [
                {path: 'One More Time (Daft Punk).wav', name: 'One More Time (Daft Punk).wav', size: 1, lastModified: 1, kind: 'audio'},
                {path: 'Covered Song.wav', name: 'Covered Song.wav', size: 1, lastModified: 1, kind: 'audio'},
                {path: 'Covered Song.jpg', name: 'Covered Song.jpg', size: 1, lastModified: 1, kind: 'image'},
            ];
            window.fetch = async () => { throw new Error('offline'); };
            window.__TAURI__ = {
                core: {
                    isTauri: () => true,
                    invoke: async (command, args = {}) => {
                        window.__nativeCalls.push({command, args});
                        if (command === 'library_snapshot') return {root: 'managed', files: entries};
                        if (command === 'library_read') {
                            const image = args.path.endsWith('.png') || args.path.endsWith('.jpg');
                            return bytes(image ? 'cover' : 'audio');
                        }
                        if (command === 'library_fetch_cover') {
                            return {
                                path: 'One More Time (Daft Punk).png',
                                name: 'One More Time (Daft Punk).png',
                                size: 1,
                                lastModified: 2,
                                kind: 'image',
                            };
                        }
                        throw new Error(command);
                    },
                },
                dialog: {open: async () => null},
                event: {listen: async () => {}},
            };
        """.replace("PAYLOAD", json.dumps(encoded)))
        self.page.wait_for_function("window.__nativeCalls.some(call => call.command === 'library_fetch_cover')")
        self.page.wait_for_function("document.querySelector('#mini-cover').naturalWidth === 1")
        self.assertFalse(self.page.locator("#now-cover").evaluate("image => image.hidden"))
        calls = [
            call for call in self.page.evaluate("window.__nativeCalls")
            if call["command"] == "library_fetch_cover"
        ]
        self.assertEqual(calls, [{
            "command": "library_fetch_cover",
            "args": {
                "trackPath": "One More Time (Daft Punk).wav",
                "title": "One More Time",
                "artist": "Daft Punk",
            },
        }])
        self.assertEqual(self.errors, [])


    def test_browser_cover_picker(self) -> None:
        import base64
        pixel = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=")
        self.open_player()
        self.import_files({
            "name": "track.wav", "mimeType": "audio/wav", "buffer": wav_bytes(),
        })
        self.page.wait_for_selector(".track-item")
        self.page.locator("#cover-input").set_input_files({
            "name": "cover.png", "mimeType": "image/png", "buffer": pixel,
        })
        self.page.wait_for_function("document.querySelector('#mini-cover').naturalWidth === 1")
        self.assertFalse(self.page.locator("#now-cover").evaluate("image => image.hidden"))
        self.assertEqual(self.errors, [])


if __name__ == "__main__":
    unittest.main(verbosity=2)
