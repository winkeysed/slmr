"use strict";

const test = require("node:test");
const assert = require("node:assert/strict");
const {
  activeLyricIndex,
  formatTotalDuration,
  formatTime,
  hasAudioExtension,
  nameStem,
  parseLyrics,
  pathStem,
  trackCountLabel,
  trackInfoFromPath,
} = require("../dist/data.js");

test("track names follow the original slmr convention", () => {
  assert.deepEqual(trackInfoFromPath("first light (demo artist).mp3"), {
    title: "first light",
    artist: "demo artist",
  });
  assert.deepEqual(trackInfoFromPath("C:\\Music\\song (2020 Remaster) (live).wav"), {
    title: "song (2020 Remaster)",
    artist: "live",
  });
  assert.deepEqual(trackInfoFromPath("just a title.mp3"), { title: "just a title", artist: "" });
  assert.deepEqual(trackInfoFromPath("title ().mp3"), { title: "title ()", artist: "" });
  assert.deepEqual(trackInfoFromPath("(artist).mp3"), { title: "", artist: "artist" });
});

test("audio extensions include browser formats and reject lookalikes", () => {
  for (const name of ["a.mp3", "a.WAV", "a.m4a", "a.aac", "a.ogg", "a.opus", "a.flac"]) {
    assert.equal(hasAudioExtension(name), true, name);
  }
  for (const name of ["mp3", ".mp3", "a.mp3.txt", "a.jpg", ""]) {
    assert.equal(hasAudioExtension(name), false, name);
  }
});

test("lyrics matching keys ignore extension, case and path separators", () => {
  assert.equal(pathStem("Music\\Song.MP3"), "music/song");
  assert.equal(nameStem("Music\\Song.MP3"), "song");
});

test("LRC parser handles BOM, repeated tags, fractions and global offset", () => {
  const parsed = parseLyrics("\uFEFF[00:01.5][00:02.250]again\r\n[offset:+500]\n[00:03]third");
  assert.equal(parsed.synced, true);
  assert.equal(parsed.hasOffset, true);
  assert.equal(parsed.offset, 500);
  assert.deepEqual(parsed.lines, [
    { time: 2000, text: "again" },
    { time: 2750, text: "again" },
    { time: 3500, text: "third" },
  ]);
});

test("LRC parser keeps plain text as unsynced lines", () => {
  const parsed = parseLyrics("first\r\nsecond");
  assert.equal(parsed.synced, false);
  assert.deepEqual(parsed.lines, [
    { time: null, text: "first" },
    { time: null, text: "second" },
  ]);
});

test("active lyric uses per-track offset and clamps shifted times to zero", () => {
  const lines = [{ time: 1000, text: "a" }, { time: 2000, text: "b" }];
  assert.equal(activeLyricIndex(lines, 0), 0);
  assert.equal(activeLyricIndex(lines, 1500), 0);
  assert.equal(activeLyricIndex(lines, 2000), 1);
  assert.equal(activeLyricIndex(lines, 1599, 600), 0);
  assert.equal(activeLyricIndex(lines, 1600, 600), 0);
  assert.equal(activeLyricIndex(lines, 2600, 600), 1);
  assert.equal(activeLyricIndex(lines, 0, -2000), 1);
  assert.equal(activeLyricIndex([], 1000), -1);
});

test("time and queue labels cover empty, long and plural forms", () => {
  assert.equal(formatTime(Number.NaN), "--:--");
  assert.equal(formatTime(65.9), "1:05");
  assert.equal(formatTime(3661), "1:01:01");
  assert.equal(trackCountLabel(1), "1 трек");
  assert.equal(trackCountLabel(2), "2 трека");
  assert.equal(trackCountLabel(5), "5 треков");
  assert.equal(trackCountLabel(11), "11 треков");
  assert.equal(trackCountLabel(21), "21 трек");
});


test("total duration formatting handles hours and empty queues", () => {
  assert.equal(formatTotalDuration(3661), "1:01:01");
  assert.equal(formatTotalDuration(0), "");
});


test("the shipped frontend contains no dormant streaming implementation", () => {
  const fs = require("node:fs");
  const path = require("node:path");
  for (const file of ["dist/app.js", "dist/index.html", "dist/app.css", "dist/data.js"]) {
    const contents = fs.readFileSync(path.join(__dirname, "..", file), "utf8");
    assert.doesNotMatch(contents, /soundcloud/i, file);
  }
});

test("lyrics UI exposes a single search action and metadata dialog", () => {
  const fs = require("node:fs");
  const path = require("node:path");
  const html = fs.readFileSync(path.join(__dirname, "..", "dist/index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "..", "dist/app.js"), "utf8");
  assert.match(html, /id="metadata-dialog"/);
  assert.match(html, /id="metadata-form"/);
  assert.match(html, /id="metadata-confirm"/);
  assert.match(html, />Найти и скачать LRC</);
  for (const [name, contents] of [["index.html", html], ["app.js", app]]) {
    assert.doesNotMatch(contents, /id="add-lyrics"|addLyrics/, name);
    assert.doesNotMatch(contents, /id="download-lyrics"|downloadLyrics/, name);
    assert.doesNotMatch(contents, /id="lyrics-input"|lyricsInput/, name);
    assert.doesNotMatch(contents, /id="i-download"/, name);
  }
});

test("native CSP allows Tauri IPC and LRCLIB", () => {
  const fs = require("node:fs");
  const path = require("node:path");
  const config = JSON.parse(fs.readFileSync(path.join(__dirname, "..", "crates/slmm-webview/tauri.conf.json"), "utf8"));
  const csp = config.app.security.csp;
  assert.ok(csp.includes("ipc:"));
  assert.ok(csp.includes("http://ipc.localhost"));
  assert.ok(csp.includes("https://lrclib.net"));
});


test("appearance fonts are bundled locally for offline use", () => {
  const fs = require("node:fs");
  const path = require("node:path");
  const dist = path.join(__dirname, "..", "dist");
  const html = fs.readFileSync(path.join(dist, "index.html"), "utf8");
  const css = fs.readFileSync(path.join(dist, "app.css"), "utf8");
  const keys = [...html.matchAll(/data-font="([^"]+)"/g)].map((match) => match[1]);
  assert.deepEqual(keys, [
    "medeo", "inter", "onest", "unbounded", "golos",
    "playfair", "caveat", "jetbrains", "pixel",
  ]);
  for (const key of keys) {
    assert.match(css, new RegExp(`html\\[data-font="${key}"\\]`));
  }
  const files = [...css.matchAll(/url\("(assets\/fonts\/[^"]+\.woff2)"\)/g)]
    .map((match) => match[1]);
  assert.ok(files.length >= 19);
  for (const file of files) {
    assert.ok(fs.existsSync(path.join(dist, file)), file);
  }
  assert.doesNotMatch(css, /url\(["']?https?:\/\//i);
});
