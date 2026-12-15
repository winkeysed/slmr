/* Чистая логика веб-плеера: имена треков, LRC, форматирование и SoundCloud. */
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

  function formatCompactCount(count) {
    if (!Number.isFinite(count) || count < 0) return "0";
    if (count >= 1_000_000) return `${(count / 1_000_000).toFixed(1).replace(/\.0$/, "")}M`;
    if (count >= 1_000) return `${(count / 1_000).toFixed(1).replace(/\.0$/, "")}K`;
    return String(Math.round(count));
  }

  function humanizeSlug(slug) {
    return String(slug || "")
      .replace(/[-_]+/g, " ")
      .replace(/\s+/g, " ")
      .trim()
      .replace(/(^|\s)\S/g, (letter) => letter.toUpperCase());
  }

  function parseSoundCloudUrl(input) {
    const raw = String(input || "").trim();
    if (!raw) return null;
    const candidate = /^(?:https?:\/\/)?(?:(?:www|m|on)\.)?soundcloud\.com\//i.test(raw)
      ? (/^https?:\/\//i.test(raw) ? raw : `https://${raw}`)
      : null;
    if (!candidate) return null;

    let parsed;
    try {
      parsed = new URL(candidate);
    } catch {
      return null;
    }

    const host = parsed.hostname.toLowerCase();
    const segments = parsed.pathname.split("/").filter(Boolean).map((segment) => {
      try {
        return decodeURIComponent(segment);
      } catch {
        return segment;
      }
    });
    if (!segments.length) return null;

    if (host === "on.soundcloud.com") {
      return {
        kind: "shortlink",
        artistSlug: "",
        slug: segments[0],
        artistGuess: "SoundCloud",
        titleGuess: `Короткая ссылка (${segments[0]})`,
        normalizedUrl: `https://on.soundcloud.com/${segments[0]}`,
      };
    }

    const reserved = new Set(["discover", "stream", "search", "you", "charts", "upload", "stations", "feed"]);
    if (reserved.has(segments[0].toLowerCase())) return null;

    const artistSlug = segments[0];
    const artistGuess = humanizeSlug(artistSlug);

    if (segments.length === 1) {
      return {
        kind: "artist",
        artistSlug,
        slug: artistSlug,
        artistGuess,
        titleGuess: artistGuess,
        normalizedUrl: `https://soundcloud.com/${artistSlug}`,
      };
    }

    if (segments[1].toLowerCase() === "sets" && segments[2]) {
      return {
        kind: "playlist",
        artistSlug,
        slug: segments[2],
        artistGuess,
        titleGuess: humanizeSlug(segments[2]),
        normalizedUrl: `https://soundcloud.com/${artistSlug}/sets/${segments[2]}`,
      };
    }

    return {
      kind: "track",
      artistSlug,
      slug: segments[1],
      artistGuess,
      titleGuess: humanizeSlug(segments[1]),
      normalizedUrl: `https://soundcloud.com/${artistSlug}/${segments[1]}`,
    };
  }

  function normalizeSoundCloudFilters(filters = {}) {
    const kind = ["all", "tracks", "playlists", "artists"].includes(filters.kind) ? filters.kind : "all";
    const sort = ["relevance", "popular", "recent"].includes(filters.sort) ? filters.sort : "relevance";
    const duration = ["any", "short", "medium", "long"].includes(filters.duration) ? filters.duration : "any";
    return { kind, sort, duration };
  }

  function hashSeed(text) {
    let hash = 2166136261;
    const source = String(text || "");
    for (let index = 0; index < source.length; index += 1) {
      hash ^= source.charCodeAt(index);
      hash = Math.imul(hash, 16777619);
    }
    return hash >>> 0;
  }

  function buildWaveformBars(seedText, count = 28) {
    let seed = hashSeed(seedText) || 1;
    const bars = [];
    for (let index = 0; index < count; index += 1) {
      seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
      const envelope = 0.45 + 0.55 * Math.sin(((index + 0.5) / count) * Math.PI);
      const value = 0.18 + ((seed % 1000) / 1000) * 0.82 * envelope;
      bars.push(Number(value.toFixed(2)));
    }
    return bars;
  }

  function filterSoundCloudResults(items, rawFilters = {}) {
    const filters = normalizeSoundCloudFilters(rawFilters);
    const kindMap = { tracks: "track", playlists: "playlist", artists: "artist" };
    const filtered = (Array.isArray(items) ? items : []).filter((item) => {
      if (filters.kind !== "all" && item.kind !== kindMap[filters.kind]) return false;
      if (filters.duration !== "any" && item.kind === "track") {
        const seconds = Number(item.duration);
        if (!Number.isFinite(seconds)) return false;
        if (filters.duration === "short" && seconds >= 180) return false;
        if (filters.duration === "medium" && (seconds < 180 || seconds > 600)) return false;
        if (filters.duration === "long" && seconds <= 600) return false;
      }
      return true;
    });

    const sorted = filtered.slice();
    if (filters.sort === "popular") {
      sorted.sort((a, b) => (b.plays || 0) - (a.plays || 0));
    } else if (filters.sort === "recent") {
      sorted.sort((a, b) => (b.year || 0) - (a.year || 0));
    }
    return sorted;
  }

  function buildSoundCloudPreviewResults(query, rawFilters = {}) {
    const trimmed = String(query || "").trim();
    if (!trimmed) return [];
    const filters = normalizeSoundCloudFilters(rawFilters);
    const parsedUrl = parseSoundCloudUrl(trimmed);
    const baseTitle = parsedUrl ? parsedUrl.titleGuess : trimmed;
    const baseArtist = parsedUrl
      ? parsedUrl.artistGuess
      : `${humanizeSlug(trimmed.split(/\s+/)[0] || "sound")} archive`;
    const seed = hashSeed(trimmed.toLowerCase());
    const safeHandle = trimmed.toLowerCase().replace(/[^a-z0-9а-яё]+/gi, "").slice(0, 14) || "artist";
    const safeSlug = encodeURIComponent(trimmed.toLowerCase().replace(/\s+/g, "-"));

    const templates = parsedUrl
      ? [
          {
            id: `sc-preview-url-${seed}`,
            kind: parsedUrl.kind === "shortlink" ? "track" : parsedUrl.kind,
            title: parsedUrl.titleGuess,
            artist: parsedUrl.artistGuess,
            handle: parsedUrl.artistSlug ? `@${parsedUrl.artistSlug}` : "@soundcloud",
            duration: parsedUrl.kind === "playlist" ? 1640 : (parsedUrl.kind === "artist" ? Number.NaN : 214),
            plays: 42_800 + (seed % 90_000),
            year: 2026,
            tag: parsedUrl.kind === "playlist"
              ? "Плейлист · URL"
              : (parsedUrl.kind === "artist" ? "Профиль · URL" : "Прямая ссылка"),
            permalinkUrl: parsedUrl.normalizedUrl,
            waveform: buildWaveformBars(`${trimmed}:0`),
            streamUrl: null,
            preview: true,
          },
        ]
      : [
          {
            id: `sc-preview-1-${seed}`,
            kind: "track",
            title: `${baseTitle} (Original Mix)`,
            artist: baseArtist,
            handle: `@${safeHandle}`,
            duration: 152 + (seed % 24),
            plays: 184_000 + (seed % 320_000),
            year: 2025,
            tag: "Electronic",
            permalinkUrl: `https://soundcloud.com/preview/${safeSlug}`,
            waveform: buildWaveformBars(`${trimmed}:1`),
            streamUrl: null,
            preview: true,
          },
          {
            id: `sc-preview-2-${seed}`,
            kind: "track",
            title: `${baseTitle} — Late Night Tape`,
            artist: `${baseArtist} · mono`,
            handle: "@monotapes",
            duration: 248 + (seed % 140),
            plays: 58_400 + (seed % 110_000),
            year: 2026,
            tag: "Lo-Fi",
            permalinkUrl: `https://soundcloud.com/monotapes/${safeSlug}`,
            waveform: buildWaveformBars(`${trimmed}:2`),
            streamUrl: null,
            preview: true,
          },
          {
            id: `sc-preview-3-${seed}`,
            kind: "track",
            title: `${baseTitle} (Extended Live Session)`,
            artist: "Studio Room 04",
            handle: "@studioroom04",
            duration: 695 + (seed % 260),
            plays: 19_200 + (seed % 45_000),
            year: 2024,
            tag: "Live Set",
            permalinkUrl: `https://soundcloud.com/studioroom04/${safeSlug}-live`,
            waveform: buildWaveformBars(`${trimmed}:3`),
            streamUrl: null,
            preview: true,
          },
          {
            id: `sc-preview-4-${seed}`,
            kind: "playlist",
            title: `${baseTitle} · Selection`,
            artist: "Curated Monochrome",
            handle: "@curatedmono",
            duration: 1980 + (seed % 900),
            plays: 94_500 + (seed % 80_000),
            year: 2026,
            tag: "12 треков",
            permalinkUrl: `https://soundcloud.com/curatedmono/sets/${safeSlug}`,
            waveform: buildWaveformBars(`${trimmed}:4`),
            streamUrl: null,
            preview: true,
          },
          {
            id: `sc-preview-5-${seed}`,
            kind: "artist",
            title: baseArtist,
            artist: `Профиль исполнителя · ${baseTitle}`,
            handle: `@${safeHandle}`,
            duration: Number.NaN,
            plays: 312_000 + (seed % 200_000),
            year: 2026,
            tag: "Исполнитель",
            permalinkUrl: `https://soundcloud.com/${safeSlug}`,
            waveform: buildWaveformBars(`${trimmed}:5`),
            streamUrl: null,
            preview: true,
          },
        ];

    return filterSoundCloudResults(templates, filters);
  }

  return {
    activeLyricIndex,
    baseName,
    buildSoundCloudPreviewResults,
    buildWaveformBars,
    extension,
    filterSoundCloudResults,
    formatCompactCount,
    formatTime,
    formatTotalDuration,
    hasAudioExtension,
    nameStem,
    normalizeSoundCloudFilters,
    parseLyrics,
    parseSoundCloudUrl,
    pathStem,
    trackCountLabel,
    trackInfoFromPath,
    withoutExtension,
  };
});
