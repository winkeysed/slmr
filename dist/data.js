/* Чистая логика локального плеера: имена треков, LRC и форматирование. */
(function attachCore(root, factory) {
  const api = factory();
  if (typeof module === "object" && module.exports) module.exports = api;
  else root.SlmrCore = api;
})(typeof globalThis !== "undefined" ? globalThis : this, function createCore() {
  "use strict";

  const AUDIO_EXTENSIONS = new Set(["mp3", "wav", "m4a", "aac", "ogg", "opus", "flac"]);

  function baseName(path) {
    return String(path || "").split(/[\\/]/).pop() || "";
  }

  function extension(path) {
    const name = baseName(path);
    const dot = name.lastIndexOf(".");
    return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
  }

  function withoutExtension(path) {
    const name = baseName(path);
    const dot = name.lastIndexOf(".");
    return dot > 0 ? name.slice(0, dot) : name;
  }

  function hasAudioExtension(path) {
    return AUDIO_EXTENSIONS.has(extension(path));
  }

  function trackInfoFromPath(path) {
    const name = withoutExtension(path);
    const close = name.lastIndexOf(")");
    const open = close < 0 ? -1 : name.lastIndexOf("(", close);
    if (open < 0 || open + 1 >= close) {
      return { title: name.trim(), artist: "" };
    }
    return {
      title: name.slice(0, open).trim(),
      artist: name.slice(open + 1, close).trim(),
    };
  }

  function normalizedPath(path) {
    return String(path || "").replace(/\\/g, "/").replace(/^\.\//, "").toLowerCase();
  }

  function pathStem(path) {
    const normalized = normalizedPath(path);
    const dot = normalized.lastIndexOf(".");
    const slash = normalized.lastIndexOf("/");
    return dot > slash + 1 ? normalized.slice(0, dot) : normalized;
  }

  function nameStem(path) {
    return withoutExtension(path).toLowerCase();
  }

  function timestampMilliseconds(minutes, seconds, fraction) {
    let milliseconds = 0;
    if (fraction) {
      milliseconds = Number(fraction.padEnd(3, "0"));
    }
    return Number(minutes) * 60_000 + Number(seconds) * 1000 + milliseconds;
  }

  function parseLyrics(source) {
    const text = String(source || "").replace(/^\uFEFF/, "");
    const raw = [];
    let offset = 0;
    let hasOffset = false;

    for (const line of text.split("\n")) {
      const clean = line.endsWith("\r") ? line.slice(0, -1) : line;
      const offsetTags = clean.matchAll(/\[offset:\s*([+-]?\d+)\s*\]/gi);
      for (const match of offsetTags) {
        offset = Number(match[1]);
        hasOffset = true;
      }

      const times = [];
      let textStart = 0;
      const timestamp = /\[(\d{1,3}):([0-5]?\d)(?:[.:](\d{1,3}))?\]/g;
      let match;
      while ((match = timestamp.exec(clean)) !== null) {
        times.push(timestampMilliseconds(match[1], match[2], match[3]));
        textStart = timestamp.lastIndex;
      }
      if (times.length) raw.push({ times, text: clean.slice(textStart) });
    }

    const lines = raw.flatMap((line) =>
      line.times.map((time) => ({ time: Math.max(0, time + offset), text: line.text })),
    );
    lines.sort((a, b) => a.time - b.time);

    if (lines.length) return { lines, offset, hasOffset, synced: true };
    return {
      lines: text.split("\n").map((line) => ({ time: null, text: line.replace(/\r$/, "") })),
      offset: 0,
      hasOffset: false,
      synced: false,
    };
  }

  function activeLyricIndex(lines, positionMs, userOffsetMs = 0) {
    if (!lines.length || lines[0].time === null) return -1;
    let low = 0;
    let high = lines.length - 1;
    let active = 0;
    while (low <= high) {
      const middle = (low + high) >> 1;
      const effectiveTime = Math.max(0, lines[middle].time + userOffsetMs);
      if (effectiveTime <= positionMs) {
        active = middle;
        low = middle + 1;
      } else {
        high = middle - 1;
      }
    }
    return active;
  }

  function formatTime(seconds) {
    if (!Number.isFinite(seconds) || seconds < 0) return "--:--";
    const total = Math.floor(seconds);
    const hours = Math.floor(total / 3600);
    const minutes = Math.floor((total % 3600) / 60);
    const rest = String(total % 60).padStart(2, "0");
    return hours ? `${hours}:${String(minutes).padStart(2, "0")}:${rest}` : `${minutes}:${rest}`;
  }

  function trackCountLabel(count) {
    const mod100 = count % 100;
    const mod10 = count % 10;
    if (mod100 >= 11 && mod100 <= 14) return `${count} треков`;
    if (mod10 === 1) return `${count} трек`;
    if (mod10 >= 2 && mod10 <= 4) return `${count} трека`;
    return `${count} треков`;
  }

  function formatTotalDuration(totalSeconds) {
    if (!Number.isFinite(totalSeconds) || totalSeconds <= 0) return "";
    return formatTime(totalSeconds);
  }

  return {
    activeLyricIndex,
    baseName,
    extension,
    formatTime,
    formatTotalDuration,
    hasAudioExtension,
    nameStem,
    parseLyrics,
    pathStem,
    trackCountLabel,
    trackInfoFromPath,
    withoutExtension,
  };
});
