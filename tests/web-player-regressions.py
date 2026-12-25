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

# Подменяет Rust: хранит очередь и шлёт те же события, что AppService.
NATIVE_BACKEND_MOCK = r"""
(() => {
  const PIXEL = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=';
  const listeners = {};
  const lyrics = {};
  const fake = window.__backend = {
    calls: [],
    state: {
      revision: 1, muted: false, tracks: [], currentId: null, playing: false, loading: false,
      positionMs: 0, durationMs: null, lyrics: null, findingLyrics: false, totalDurationMs: 0,
      settings: {
        version: 1, palette: 'mint', font: 'inter', lyricSize: 'normal', animations: true,
        volume: 0.6000000238418579, shuffle: false, repeat: 'off', speed: 1, offsets: {}, visualizerMode: 'bars',
        fx: {reverb: false, reverbMix: 0.41999998688697815, bass: false, bassGain: 6, lofi: false, pan8d: false},
      },
    },
    emit(name, payload) { listeners[name]?.({payload: structuredClone(payload)}); },
    push() {
      const state = fake.state;
      state.revision += 1;
      state.totalDurationMs = state.tracks.reduce((sum, track) => sum + track.durationMs, 0);
      fake.emit('player-state', state);
      return structuredClone(state);
    },
    progress(positionMs, activeLine = null) {
      const {revision, currentId, durationMs, playing, loading} = fake.state;
      fake.state.positionMs = positionMs;
      fake.emit('player-progress', {revision, currentId, durationMs, playing, loading, positionMs, activeLine});
    },
    add(title, artist = '', extra = {}) {
      const id = `track-${fake.state.tracks.length + 1}`;
      fake.state.tracks.push({
        id, path: `${title}${artist ? ` (${artist})` : ''}.wav`, title, artist, format: 'WAV',
        durationMs: 4000, error: false, lyricsSynced: null, lyricsSource: null,
        coverPath: null, coverModified: null, ...extra,
      });
      if (!fake.state.currentId) fake.select(id, false);
      return id;
    },
    select(id, playing) {
      Object.assign(fake.state, {currentId: id, playing, positionMs: 0, durationMs: 4000, lyrics: lyrics[id] || null});
    },
    setLyrics(id, lines) {
      lyrics[id] = {lines, synced: true, source: 'song.lrc', offsetMs: 0, activeLine: 0};
      if (fake.state.currentId === id) fake.state.lyrics = lyrics[id];
    },
  };
  const step = delta => {
    const index = fake.state.tracks.findIndex(track => track.id === fake.state.currentId);
    const count = fake.state.tracks.length;
    fake.select(fake.state.tracks[(index + delta + count) % count].id, true);
  };
  const commands = {
    player_get_state: () => structuredClone(fake.state),
    player_play: () => { fake.state.playing = true; return fake.push(); },
    player_pause: () => { fake.state.playing = false; return fake.push(); },
    player_select_track: ({id, play}) => { fake.select(id, play); return fake.push(); },
    player_next: () => { step(1); return fake.push(); },
    player_previous: () => { step(-1); return fake.push(); },
    player_seek_ms: ({positionMs}) => { fake.progress(positionMs); return structuredClone(fake.state); },
    player_remove_track: ({id}) => {
      fake.state.tracks = fake.state.tracks.filter(track => track.id !== id);
      if (fake.state.currentId === id) fake.select(fake.state.tracks[0]?.id ?? null, false);
      return fake.push();
    },
    player_clear_queue: () => { fake.state.tracks = []; fake.select(null, false); return fake.push(); },
    player_patch_settings: ({patch}) => {
      const {muted, ...settings} = patch;
      fake.state.muted = muted;
      Object.assign(fake.state.settings, settings);
      return fake.push();
    },
    player_attach_cover: ({trackId}) => {
      Object.assign(fake.state.tracks.find(track => track.id === trackId), {coverPath: 'picked.png', coverModified: 2});
      return fake.push();
    },
    player_inspect_paths: ({paths}) => paths.map(path => {
      const fileName = path.split('/').pop();
      return {sourcePath: path, fileName, title: fileName.replace('.wav', ''), artist: ''};
    }),
    player_import_tracks: ({tracks}) => {
      for (const track of tracks) fake.add(track.title, track.artist);
      return fake.push();
    },
    player_find_lyrics: () => {
      fake.setLyrics(fake.state.currentId, [{time: 0, text: 'Downloaded'}]);
      return fake.push();
    },
    library_read: () => Uint8Array.from(atob(PIXEL), char => char.charCodeAt(0)),
  };
  window.__audioContexts = 0;
  window.AudioContext = class { constructor() { window.__audioContexts += 1; } };
  window.__TAURI__ = {
    core: {
      isTauri: () => true,
      invoke: async (command, args = {}) => {
        fake.calls.push({command, args: structuredClone(args)});
        if (!commands[command]) throw new Error(command);
        return commands[command](args);
      },
    },
    dialog: {open: async options => options.directory ? 'C:/Music/D.wav' : options.multiple ? ['C:/input/C.wav'] : 'C:/input/C.png'},
    event: {listen: async (name, handler) => { listeners[name] = handler; }},
  };
})();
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

    def calls(self, command: str) -> list[dict]:
        return self.page.evaluate(
            "command => window.__backend.calls.filter(call => call.command === command).map(call => call.args)",
            command,
        )

    def test_native_playback_queue_and_cover_come_from_rust(self) -> None:
        self.open_player(NATIVE_BACKEND_MOCK + """
            window.__backend.add('A', 'Artist', {coverPath: 'A.png', coverModified: 1});
            window.__backend.add('B');
            window.__backend.setLyrics('track-1', [{time: 0, text: 'First'}, {time: 2000, text: 'Second'}]);
        """)
        self.page.wait_for_function("document.querySelectorAll('.track-item').length === 2")
        self.page.wait_for_function("document.querySelector('#mini-cover').naturalWidth === 1")
        self.assertEqual(self.page.locator("html").get_attribute("data-palette"), "mint")
        self.assertEqual(self.page.locator("#volume").input_value(), "0.6")
        self.assertEqual(self.page.locator("#duration").text_content(), "0:04")
        self.assertEqual(self.calls("player_patch_settings"), [])

        self.page.locator("#play").click()
        self.page.wait_for_function("document.body.classList.contains('is-playing')")
        self.page.evaluate("window.__backend.progress(2100, 1)")
        self.assertEqual(self.page.locator(".lyric-line.active").text_content(), "Second")
        self.assertEqual(self.page.locator("#current-time").text_content(), "0:02")
        self.page.keyboard.press("Home")
        self.page.wait_for_function("window.__backend.state.positionMs === 0")
        self.assertEqual(self.calls("player_seek_ms"), [{"positionMs": 0}])

        self.page.locator("#next").click()
        self.page.wait_for_function("document.querySelector('#mini-title').textContent === 'B'")
        self.assertEqual(self.calls("player_next"), [{"manual": True}])
        self.assertTrue(self.page.locator("#mini-cover").evaluate("image => image.hidden"))
        self.page.locator("#play").click()
        self.page.wait_for_function("!document.body.classList.contains('is-playing')")
        self.page.locator(".track-main").nth(0).click()
        self.page.wait_for_function("document.querySelector('#mini-title').textContent === 'A'")
        self.assertEqual(self.calls("player_select_track"), [{"id": "track-1", "play": True}])

        # A late snapshot must not roll the interface back.
        self.page.evaluate("window.__backend.emit('player-state', {...window.__backend.state, revision: 1, currentId: 'track-2'})")
        self.assertEqual(self.page.locator("#mini-title").inner_text(), "A")

        # WebView neither decodes audio nor reads audio files over IPC.
        self.assertEqual(self.calls("library_read"), [{"path": "A.png"}])
        self.assertEqual(self.page.evaluate("window.__audioContexts"), 0)
        self.assertFalse(self.page.locator("#audio").evaluate("audio => Boolean(audio.currentSrc)"))

        self.page.locator(".track-item").nth(0).hover()
        self.page.locator(".remove-track").nth(0).click()
        self.page.wait_for_function("document.querySelectorAll('.track-item').length === 1")
        self.page.locator("#clear-queue").click()
        self.page.wait_for_function("document.querySelectorAll('.track-item').length === 0")
        self.assertEqual(self.errors, [])

    def test_native_settings_migrate_once_and_slider_updates_are_coalesced(self) -> None:
        self.open_player(NATIVE_BACKEND_MOCK + """
            if (!localStorage.getItem('slmr-web-settings-in-rust')) {
                localStorage.setItem('slmr-web-settings-v1', JSON.stringify({
                    palette: 'sunset', volume: 0.3, speed: 0.8, offsets: {song: 200}, fx: {reverb: true, reverbMix: 0.5},
                }));
            }
            window.__backend.add('A');
        """)
        self.page.wait_for_function("window.__backend.calls.some(call => call.command === 'player_patch_settings')")
        patch = self.calls("player_patch_settings")[0]["patch"]
        self.assertEqual((patch["palette"], patch["volume"], patch["speed"]), ("sunset", 0.3, 0.8))
        self.assertEqual(patch["offsets"], {"song": 200})
        self.assertTrue(patch["fx"]["reverb"])

        self.page.evaluate("""
            () => {
                window.__backend.calls.length = 0;
                const volume = document.querySelector('#volume');
                for (let index = 1; index <= 50; index += 1) {
                    volume.value = String(index / 50);
                    volume.dispatchEvent(new Event('input', {bubbles: true}));
                }
            }
        """)
        self.page.wait_for_function("window.__backend.state.settings.volume === 1")
        self.assertLessEqual(len(self.calls("player_patch_settings")), 2)
        self.page.locator("#mute").click()
        self.page.wait_for_function("window.__backend.state.muted")
        self.page.locator("#fx-toggle").click()
        self.page.locator("#fx-bass").click()
        self.page.wait_for_function("window.__backend.state.settings.fx.bass")
        self.assertEqual(self.page.locator("#volume-icon").get_attribute("href"), "#i-mute")

        self.page.reload()
        self.page.wait_for_function("document.documentElement.dataset.palette === 'mint'")
        self.assertEqual(self.errors, [])

    def test_native_playback_transition_is_sent_to_rust(self) -> None:
        self.open_player(NATIVE_BACKEND_MOCK + "window.__backend.add('A');")
        self.page.wait_for_function("document.documentElement.dataset.palette === 'mint'")
        self.page.locator("#appearance-toggle").click()
        speed = self.page.get_by_role("button", name="speed var", exact=True)
        volume = self.page.get_by_role("button", name="volume var", exact=True)
        self.assertEqual(volume.get_attribute("aria-pressed"), "true")
        speed.click()
        self.page.wait_for_function("window.__backend.state.settings.playbackTransition === 'speedVar'")
        self.assertEqual(speed.get_attribute("aria-pressed"), "true")
        self.assertEqual(volume.get_attribute("aria-pressed"), "false")
        volume.click()
        self.page.wait_for_function("window.__backend.state.settings.playbackTransition === 'volumeVar'")
        self.assertEqual(self.errors, [])

    def test_native_visualizer_draws_frames_from_rust(self) -> None:
        self.open_player(NATIVE_BACKEND_MOCK + "window.__backend.add('A');")
        self.page.wait_for_function("document.querySelectorAll('.track-item').length === 1")
        self.page.locator("#play").click()
        self.page.wait_for_function("document.body.classList.contains('is-playing')")
        painted = """level => new Promise(resolve => {
            window.__backend.emit('player-visualizer', {
                spectrum: Array(128).fill(level), waveform: Array(256).fill(128),
            });
            setTimeout(() => {
                const canvas = document.querySelector('#visualizer-canvas');
                const pixels = canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height).data;
                let count = 0;
                for (let index = 3; index < pixels.length; index += 4) count += pixels[index] > 100;
                resolve(count);
            }, 400);
        })"""
        quiet = self.page.evaluate(painted, 0)
        loud = self.page.evaluate(painted, 240)
        self.assertGreater(loud, quiet * 3)
        self.assertEqual(self.errors, [])

    def test_native_import_cover_and_lyrics_commands(self) -> None:
        self.open_player(NATIVE_BACKEND_MOCK)
        self.page.locator("#add-files").click()
        self.page.locator("#metadata-dialog").wait_for(state="visible")
        self.page.locator('.metadata-row [data-field="title"]').fill("Edited C")
        self.page.locator('.metadata-row [data-field="artist"]').fill("Artist C")
        self.confirm_metadata()
        self.page.wait_for_function("document.querySelector('#mini-title').textContent === 'Edited C'")
        self.page.locator("#add-files").click()
        self.page.locator("#metadata-dialog").wait_for(state="visible")
        self.page.locator("#metadata-cancel").click()
        self.page.locator("#add-folder").click()
        self.confirm_metadata()
        self.page.evaluate("window.__backend.emit('tauri://drag-drop', {paths: ['C:/drop/E.wav']})")
        self.confirm_metadata()
        self.page.wait_for_function("document.querySelectorAll('.track-item').length === 3")
        self.assertEqual([call["tracks"] for call in self.calls("player_import_tracks")], [
            [{"sourcePath": "C:/input/C.wav", "title": "Edited C", "artist": "Artist C"}],
            [{"sourcePath": "C:/Music/D.wav", "title": "D", "artist": ""}],
            [{"sourcePath": "C:/drop/E.wav", "title": "E", "artist": ""}],
        ])
        self.page.locator("#mini-cover-button").click()
        self.page.wait_for_function("document.querySelector('#mini-cover').naturalWidth === 1")
        self.assertEqual(self.calls("player_attach_cover"), [{"trackId": "track-1", "sourcePath": "C:/input/C.png"}])
        self.page.locator("#find-lyrics").click()
        self.page.wait_for_function("document.querySelector('#lyrics-lines').textContent === 'Downloaded'")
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
