"use strict";

const test = require("node:test");
const assert = require("node:assert/strict");
const {
  activeLyricIndex,
  soundCloudSearchUrl,
  buildWaveformBars,
  filterSoundCloudResults,
  formatCompactCount,
  formatTotalDuration,
  normalizeSoundCloudFilters,
  parseSoundCloudUrl,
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


test("SoundCloud URLs distinguish tracks, playlists, artists and short links", () => {
  assert.deepEqual(parseSoundCloudUrl("soundcloud.com/mono-tapes/midnight-echo?si=abc"), {
    kind: "track",
    artistSlug: "mono-tapes",
    slug: "midnight-echo",
    artistGuess: "Mono Tapes",
    titleGuess: "Midnight Echo",
    normalizedUrl: "https://soundcloud.com/mono-tapes/midnight-echo",
  });
  assert.equal(parseSoundCloudUrl("https://soundcloud.com/mono/sets/night-drive").kind, "playlist");
  assert.equal(parseSoundCloudUrl("https://soundcloud.com/mono").kind, "artist");
  assert.equal(parseSoundCloudUrl("https://on.soundcloud.com/AbCd123").kind, "shortlink");
  assert.equal(parseSoundCloudUrl("https://soundcloud.com/search?q=test"), null);
  assert.equal(parseSoundCloudUrl("ordinary search"), null);
});

test("SoundCloud filters are validated and applied by type and duration", () => {
  assert.deepEqual(normalizeSoundCloudFilters({ kind: "bad", sort: "popular", duration: "bad" }), {
    kind: "all", sort: "popular", duration: "any",
  });
  const items = [
    { kind: "track", duration: 90, plays: 5 },
    { kind: "track", duration: 255, plays: 7 },
    { kind: "track", duration: 740, plays: 2 },
    { kind: "playlist", plays: 9 },
    { kind: "artist", plays: 4 },
  ];
  assert.equal(items.length, 5);
  assert.equal(filterSoundCloudResults(items, { kind: "tracks" }).length, 3);
  assert.equal(filterSoundCloudResults(items, { kind: "tracks", duration: "long" }).length, 1);
  assert.equal(filterSoundCloudResults(items, { kind: "playlists" }).length, 1);
  assert.equal(filterSoundCloudResults(items, { kind: "artists" }).length, 1);
  const popular = filterSoundCloudResults(items, { sort: "popular" });
  assert.ok(popular[0].plays >= popular[popular.length - 1].plays);
});

test("SoundCloud search targets the official pages and encodes one query", () => {
  for (const [kind, suffix] of Object.entries({ all: "", tracks: "/sounds", playlists: "/sets", artists: "/people", unknown: "" })) {
    const url = new URL(soundCloudSearchUrl("  Лето & + #1?  ", kind));
    assert.equal(url.origin, "https://soundcloud.com");
    assert.equal(url.pathname, `/search${suffix}`);
    assert.deepEqual([...url.searchParams], [["q", "Лето & + #1?"]]);
  }
  assert.equal(parseSoundCloudUrl("https://soundcloud.com.example.com/a/b"), null);
  assert.equal(parseSoundCloudUrl("https://soundcloud.com/a/b/s-private"), null);
  assert.equal(parseSoundCloudUrl("https://soundcloud.com/a/%2fsecret"), null);
});

test("Monochrome waveform generation is deterministic and bounded", () => {
  const first = buildWaveformBars("same-seed");
  const second = buildWaveformBars("same-seed");
  assert.deepEqual(first, second);
  assert.equal(first.length, 28);
  assert.ok(first.every((value) => value >= 0 && value <= 1));
  assert.notDeepEqual(first, buildWaveformBars("other-seed"));
});

test("duration and compact count formatting support SoundCloud metadata", () => {
  assert.equal(formatTotalDuration(3661), "1:01:01");
  assert.equal(formatTotalDuration(0), "");
  assert.equal(formatCompactCount(950), "950");
  assert.equal(formatCompactCount(12500), "12.5K");
  assert.equal(formatCompactCount(1200000), "1.2M");
});


test("SoundCloud is isolated from the shipped native commands and network policy", () => {
  const fs = require("node:fs");
  const path = require("node:path");
  const read = (file) => fs.readFileSync(path.join(__dirname, "..", file), "utf8");
  const app = read("dist/app.js");
  const native = read("crates/slmm-webview/src/main.rs");
  const config = JSON.parse(read("crates/slmm-webview/tauri.conf.json"));
  // Pure SoundCloud parsing helpers remain tested above for future development,
  // but neither legacy settings nor an injected provider can enable this build.
  assert.match(app, /const SOUNDCLOUD_ENABLED = false;/);
  assert.doesNotMatch(native, /^\s*mod soundcloud;/m);
  assert.doesNotMatch(native, /soundcloud::open_soundcloud/);
  assert.match(native, /generate_handler!\[save_lyrics\]/);
  const policy = config.app.security.csp;
  assert.match(policy, /frame-src 'none'/);
  assert.match(policy, /media-src 'self' blob:;/);
  assert.match(policy, /connect-src 'self' https:\/\/lrclib\.net;/);
  assert.doesNotMatch(policy, /soundcloud|localhost|127\.0\.0\.1/);
});
