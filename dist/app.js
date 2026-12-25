/* Интерфейс плеера. В приложении звук, очередь, эффекты и анализ считает Rust,
   а WebView показывает его состояние. В обычном браузере работает Web Audio. */
(() => {
  "use strict";

  const {
    activeLyricIndex, extension, formatTime, formatTotalDuration,
    hasAudioExtension, nameStem, parseLyrics, pathStem, trackCountLabel, trackInfoFromPath,
  } = window.SlmrCore;

  const $ = (selector) => document.querySelector(selector);
  const native = window.__TAURI__?.core?.isTauri?.() ? window.__TAURI__ : null;
  const audio = native ? createNativeAudio() : $("#audio");
  const elements = {
    appearance: $("#appearance"), appearanceToggle: $("#appearance-toggle"), motion: $("#motion"),
    cinemaBackdrop: $("#cinema-backdrop"), cinemaBg: $("#cinema-bg"),
    vizPreview: $("#viz-preview"),
    addFiles: $("#add-files"), addFolder: $("#add-folder"),
    clearQueue: $("#clear-queue"), clearSearch: $("#clear-search"), currentTime: $("#current-time"),
    dropOverlay: $("#drop-overlay"), duration: $("#duration"),
    emptyAdd: $("#empty-add"), fileInput: $("#file-input"),
    findLyrics: $("#find-lyrics"), folderInput: $("#folder-input"), fullscreenExit: $("#fullscreen-exit"),
    fullscreenIcon: $("#fullscreen-icon"), fullscreenToggle: $("#fullscreen-toggle"),
    fxBass: $("#fx-bass"), fxBassGain: $("#fx-bass-gain"), fxBassValue: $("#fx-bass-value"),
    fxClose: $("#fx-close"), fxCount: $("#fx-count"), fxLofi: $("#fx-lofi"), fxPan8d: $("#fx-pan8d"),
    fxPopover: $("#fx-popover"), fxPresetSlowed: $("#fx-preset-slowed"), fxPresetState: $("#fx-preset-state"),
    fxReset: $("#fx-reset"), fxReverb: $("#fx-reverb"), fxReverbMix: $("#fx-reverb-mix"),
    fxReverbValue: $("#fx-reverb-value"), fxToggle: $("#fx-toggle"),
    libraryEmpty: $("#library-empty"), lyricLines: $("#lyrics-lines"), lyricsArtist: $("#lyrics-track-artist"),
    lyricsEmpty: $("#lyrics-empty"), lyricsScroll: $("#lyrics-scroll"),
    lyricsSourceBadge: $("#lyrics-source-badge"), lyricsTitle: $("#lyrics-track-title"),
    metadataCancel: $("#metadata-cancel"), metadataClose: $("#metadata-close"),
    metadataConfirm: $("#metadata-confirm"), metadataDialog: $("#metadata-dialog"),
    metadataError: $("#metadata-error"), metadataForm: $("#metadata-form"),
    metadataHeading: $("#metadata-heading"), metadataList: $("#metadata-list"),
    miniArtist: $("#mini-artist"), miniTitle: $("#mini-title"), mute: $("#mute"), next: $("#next"),
    noResults: $("#no-results"), nowFormatBadge: $("#now-format-badge"), nowFxBadge: $("#now-fx-badge"),
    nowLyricsBadge: $("#now-lyrics-badge"), nowMeta: $("#now-meta"), nowRateBadge: $("#now-rate-badge"),
    offsetControl: $("#offset-control"), offsetDown: $("#offset-down"), offsetDownBig: $("#offset-down-big"),
    offsetReset: $("#offset-reset"), offsetUp: $("#offset-up"), offsetUpBig: $("#offset-up-big"),
    pitch: $("#pitch"), play: $("#play"), playIcon: $("#play-icon"), previous: $("#previous"),
    queueDuration: $("#queue-duration"), repeat: $("#repeat"), repeatBadge: $("#repeat-badge"),
    search: $("#search-input"),

    seek: $("#seek"), seekPreview: $("#seek-preview"), seekWrap: $("#seek-wrap"),
    shuffle: $("#shuffle"), slowDown: $("#slow-down"), speedUp: $("#speed-up"),
    toast: $("#toast"), trackCount: $("#track-count"), trackList: $("#track-list"),
    visualizerCanvas: $("#visualizer-canvas"), visualizerStrip: $("#visualizer-strip"),
    volume: $("#volume"), volumeIcon: $("#volume-icon"),
  };

  const coverButtons = [...document.querySelectorAll(".cover-button")];
  const coverImages = [...document.querySelectorAll(".cover-image")];
  const coverInput = $("#cover-input");
  const STORAGE_KEY = "slmr-web-settings-v1";
  const NATIVE_SETTINGS_KEY = "slmr-web-settings-in-rust";
  const droppedPaths = new WeakMap();
  const queueRows = new Map();
  const SPEED_UP = 1.25;
  const SLOW_DOWN = 0.8;
  let trackSequence = 0;
  let totalDurationSeconds = 0;
  let toastTimer = 0;
  let progressFrame = 0;
  let visualizerFrame = 0;
  let dragDepth = 0;
  let lyricRequest = 0;
  let cinemaTransition = Promise.resolve();
  let cinemaReturnTimer = 0;
  let coverPaletteToken = 0;
  let metadataDialog = null;
  const COVER_PALETTE_VARS = [
    "--bg", "--panel", "--panel-hover", "--panel-active",
    "--border", "--border-strong", "--text", "--muted", "--faint",
    "--accent", "--accent-text", "--danger",
  ];
  const coverPaletteCache = new Map();
  const coverPaletteRequests = new Map();

  function readPreferences() {
    try {
      const value = JSON.parse(localStorage.getItem(STORAGE_KEY) || "{}");
      return value && typeof value === "object" ? value : {};
    } catch {
      return {};
    }
  }

  const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)");
  const palettes = [...elements.appearance.querySelectorAll("[data-palette]")];
  const fonts = [...elements.appearance.querySelectorAll("[data-font]")];
  const sizes = [...elements.appearance.querySelectorAll("[data-size]")];
  let signalColor;
  let trackMotion;
  const preferences = readPreferences();
  const savedFx = preferences.fx && typeof preferences.fx === "object" ? preferences.fx : {};
  const state = {
    palette: palettes.some(button => button.dataset.palette === preferences.palette) ? preferences.palette : "mono",
    font: fonts.some(button => button.dataset.font === preferences.font) ? preferences.font : "medeo",
    lyricSize: sizes.some(button => button.dataset.size === preferences.lyricSize) ? preferences.lyricSize : "normal",
    animations: preferences.animations !== false,
    playbackTransition: preferences.playbackTransition === "speedVar" ? "speedVar" : "volumeVar",
    tracks: [],
    trackKeys: new Set(),
    tracksById: new Map(),
    currentId: null,
    lyricsByPath: new Map(),
    lyricsByName: new Map(),
    activeLyric: -2,
    shuffle: Boolean(preferences.shuffle),
    repeat: ["off", "all", "one"].includes(preferences.repeat) ? preferences.repeat : "off",
    speed: [1, SPEED_UP, SLOW_DOWN].includes(preferences.speed) ? preferences.speed : 1,
    offsets: preferences.offsets && typeof preferences.offsets === "object" ? preferences.offsets : {},
    visualizerMode: ["bars", "wave", "off"].includes(preferences.visualizerMode) ? preferences.visualizerMode : "bars",
    cinemaMode: false,
    fxOpen: false,
    fx: {
      reverb: Boolean(savedFx.reverb),
      reverbMix: Number.isFinite(Number(savedFx.reverbMix)) ? Math.max(0.1, Math.min(0.8, Number(savedFx.reverbMix))) : 0.25,
      bass: Boolean(savedFx.bass),
      bassGain: Number.isFinite(Number(savedFx.bassGain)) ? Math.max(2, Math.min(12, Number(savedFx.bassGain))) : 6,
      lofi: Boolean(savedFx.lofi),
      pan8d: Boolean(savedFx.pan8d),
    },
    seeking: false,
    findingLyrics: false,
  };

  function savePreferences() {
    if (native) saveNativeSettings();
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify({
        palette: state.palette,
        font: state.font,
        lyricSize: state.lyricSize,
        animations: state.animations,
        playbackTransition: state.playbackTransition,
        volume: audio.volume,
        shuffle: state.shuffle,
        repeat: state.repeat,
        speed: state.speed,
        offsets: state.offsets,
        visualizerMode: state.visualizerMode,
        fx: state.fx,
      }));
    } catch {
      // Плеер работает и без localStorage (например, в приватном режиме).
    }
  }

  function currentTrack() {
    return state.tracksById.get(state.currentId) || null;
  }

  function filePath(file) {
    return droppedPaths.get(file) || file.webkitRelativePath || file.name;
  }

  function notify(message, isError = false) {
    window.clearTimeout(toastTimer);
    elements.toast.textContent = message;
    elements.toast.classList.toggle("error", isError);
    elements.toast.hidden = false;
    toastTimer = window.setTimeout(() => { elements.toast.hidden = true; }, 4200);
  }

  function setRangeProgress(input, ratio) {
    const percent = Math.max(0, Math.min(1, ratio || 0)) * 100;
    input.style.setProperty("--range-progress", `${percent}%`);
  }

  /* ---- Rust backend bridge ---- */
  const nativeSlots = new Map();
  let nativeReady = false;
  let nativeRevision = -1;
  let nativeTracksKey = "";
  let nativeLyricsKey = "";

  function createNativeAudio() {
    // Нужная интерфейсу часть HTMLMediaElement поверх состояния из Rust.
    // Между событиями позиция досчитывается по часам.
    class NativeAudio extends EventTarget {
      #position = 0;
      #at = 0;
      #rate = 1;
      #playing = false;
      #loading = false;
      duration = Number.NaN;
      ended = false;
      volume = 0.8;
      muted = false;
      activeLine = -1;

      get paused() { return !this.#playing; }
      get currentTime() {
        const elapsed = this.#playing && !this.#loading ? (performance.now() - this.#at) / 1000 * this.#rate : 0;
        const value = this.#position + elapsed;
        return Number.isFinite(this.duration) ? Math.min(this.duration, value) : value;
      }
      set currentTime(value) {
        this.#move(Math.max(0, value));
        void nativeLatest("player_seek_ms", { positionMs: Math.round(this.#position * 1000) });
      }
      get playbackRate() { return this.#rate; }
      set playbackRate(value) {
        this.#move(this.currentTime);
        this.#rate = value;
      }
      play() { return nativeCall("player_play"); }
      pause() { if (this.#playing) void nativeCall("player_pause"); }
      sync({ playing, loading, positionMs, durationMs, activeLine }) {
        const changed = playing !== this.#playing;
        const seeking = nativeSlots.has("player_seek_ms");
        this.#move(seeking ? this.currentTime : positionMs / 1000);
        this.#playing = playing;
        this.#loading = loading;
        this.duration = durationMs == null ? Number.NaN : durationMs / 1000;
        if (!seeking) this.activeLine = activeLine ?? -1;
        if (changed) this.dispatchEvent(new Event(playing ? "play" : "pause"));
      }
      #move(value) {
        this.#position = value;
        this.#at = performance.now();
      }
    }
    return new NativeAudio();
  }

  async function nativeCall(command, args = {}) {
    try {
      return await native.core.invoke(command, args);
    } catch (error) {
      nativeError(error);
      return null;
    }
  }

  // Ползунки шлют только последнее значение, пока предыдущая команда выполняется.
  async function nativeLatest(command, args) {
    if (nativeSlots.has(command)) {
      nativeSlots.set(command, args);
      return;
    }
    nativeSlots.set(command, null);
    for (let next = args; next; next = nativeSlots.get(command)) {
      nativeSlots.set(command, null);
      await nativeCall(command, next);
    }
    nativeSlots.delete(command);
  }

  // Один вид для локальных и пришедших настроек: f32 из Rust округляются.
  function nativeSettings(source, volume, muted) {
    const tidy = (value) => Math.round(Number(value) * 10_000) / 10_000;
    const offsets = Object.entries(source.offsets)
      .map(([key, value]) => [key, Math.round(Number(value))])
      .filter(([, value]) => Number.isFinite(value) && value !== 0)
      .sort(([left], [right]) => (left < right ? -1 : 1));
    return {
      palette: source.palette,
      font: source.font,
      lyricSize: source.lyricSize,
      animations: source.animations,
      playbackTransition: source.playbackTransition === "speedVar" ? "speedVar" : "volumeVar",
      volume: tidy(volume),
      muted,
      shuffle: source.shuffle,
      repeat: source.repeat,
      speed: tidy(source.speed),
      offsets: Object.fromEntries(offsets),
      visualizerMode: source.visualizerMode,
      fx: {
        reverb: source.fx.reverb,
        reverbMix: tidy(source.fx.reverbMix),
        bass: source.fx.bass,
        bassGain: tidy(source.fx.bassGain),
        lofi: source.fx.lofi,
        pan8d: source.fx.pan8d,
      },
    };
  }

  function saveNativeSettings() {
    // До первого снимка нельзя затирать настройки, сохранённые в Rust.
    if (!nativeReady) return;
    void nativeLatest("player_patch_settings", { patch: nativeSettings(state, audio.volume, audio.muted) });
  }

  function applyNativeSettings(snapshot) {
    const next = nativeSettings(snapshot.settings, snapshot.settings.volume, snapshot.muted);
    if (JSON.stringify(next) === JSON.stringify(nativeSettings(state, audio.volume, audio.muted))) return;
    const { volume, muted, visualizerMode, ...rest } = next;
    Object.assign(state, rest);
    audio.volume = volume;
    audio.muted = muted;
    applyAppearance();
    applyPlaybackRate();
    updateVolumeUI();
    if (state.visualizerMode !== visualizerMode) setVisualizerMode(visualizerMode);
  }

  function mergeNativeTracks(snapshot) {
    const previous = state.tracksById;
    state.tracks = snapshot.tracks.map((view) => {
      const track = previous.get(view.id) || { id: view.id, coverUrl: null, coverKey: "", lyrics: null };
      return Object.assign(track, {
        path: view.path,
        title: view.title,
        artist: view.artist,
        source: view.format,
        duration: view.durationMs == null ? Number.NaN : view.durationMs / 1000,
        error: view.error,
        coverPath: view.coverPath,
        coverModified: view.coverModified,
      });
    });
    state.tracksById = new Map(state.tracks.map((track) => [track.id, track]));
    for (const [id, track] of previous) {
      if (!state.tracksById.has(id) && track.coverUrl) URL.revokeObjectURL(track.coverUrl);
    }
    totalDurationSeconds = snapshot.totalDurationMs / 1000;
    syncQueueDurationDisplay();
  }

  function applyNativeState(snapshot) {
    if (!snapshot || snapshot.revision < nativeRevision) return;
    nativeRevision = snapshot.revision;
    if (!nativeReady) {
      nativeReady = true;
      let migrated = true;
      try {
        migrated = !Object.keys(preferences).length || localStorage.getItem(NATIVE_SETTINGS_KEY) === "1";
        localStorage.setItem(NATIVE_SETTINGS_KEY, "1");
      } catch {
        // Без localStorage переносить нечего.
      }
      if (migrated) applyNativeSettings(snapshot);
      else saveNativeSettings();
    } else if (!nativeSlots.has("player_patch_settings")) {
      applyNativeSettings(snapshot);
    }

    const previousId = state.currentId;
    const failedBefore = Boolean(currentTrack()?.error);
    const tracksKey = JSON.stringify(snapshot.tracks);
    const tracksChanged = tracksKey !== nativeTracksKey;
    if (tracksChanged) mergeNativeTracks(snapshot);
    nativeTracksKey = tracksKey;
    state.currentId = snapshot.currentId;
    const track = currentTrack();
    const trackChanged = previousId !== state.currentId;

    const lyricsKey = JSON.stringify([snapshot.currentId, snapshot.lyrics?.source, snapshot.lyrics?.lines]);
    const lyricsChanged = lyricsKey !== nativeLyricsKey;
    nativeLyricsKey = lyricsKey;
    if (track && lyricsChanged) track.lyrics = snapshot.lyrics;

    state.findingLyrics = snapshot.findingLyrics;
    elements.findLyrics.disabled = !track || state.findingLyrics;
    elements.findLyrics.querySelector("span").textContent = state.findingLyrics ? "Ищем…" : "Найти и скачать LRC";

    if (trackChanged) audio.dispatchEvent(new Event("emptied"));
    audio.sync({ ...snapshot, activeLine: snapshot.lyrics?.activeLine });
    if (trackChanged) {
      renderCurrent();
      if (track) {
        updateMediaSession(track);
        animateTrackChange();
      }
    } else {
      if (tracksChanged) renderLibrary();
      if (lyricsChanged) renderLyrics(true);
      renderNowMeta();
      renderOffset();
      updateProgress();
      updatePlaybackUI();
    }
    if (track?.error && (trackChanged || !failedBefore)) {
      notify(`Не удалось открыть «${track.title}». Возможно, формат не поддерживается.`, true);
    }
    if (track) void loadNativeCover(track);
  }

  function applyNativeProgress(progress) {
    if (!nativeReady || progress.revision < nativeRevision || progress.currentId !== state.currentId) return;
    audio.sync(progress);
    updateProgress();
  }

  function applyNativeVisualizer(frame) {
    audioEngine.freqTarget.set(frame.spectrum);
    audioEngine.timeData.set(frame.waveform);
  }

  // Через IPC идёт только обложка текущего трека, а сами аудиофайлы остаются в Rust.
  async function loadNativeCover(track) {
    const key = track.coverPath ? `${track.coverPath}:${track.coverModified}` : "";
    if (!key || track.coverKey === key) return;
    track.coverKey = key;
    try {
      const file = await nativeFile({ path: track.coverPath, name: track.coverPath, lastModified: track.coverModified });
      if (track.coverKey === key && state.tracksById.get(track.id) === track) setTrackCover(track, file);
    } catch {
      // Без обложки трек играет как обычно; её можно выбрать вручную.
    }
  }

  async function connectNativePlayer() {
    try {
      await native.event.listen("tauri://drag-drop", ({ payload }) => {
        if (payload?.paths?.length) void importNativePaths(payload.paths);
      });
      await native.event.listen("player-state", ({ payload }) => applyNativeState(payload));
      await native.event.listen("player-progress", ({ payload }) => applyNativeProgress(payload));
      await native.event.listen("player-visualizer", ({ payload }) => applyNativeVisualizer(payload));
      applyNativeState(await native.core.invoke("player_get_state"));
    } catch (error) {
      nativeError(error);
    }
  }

  /* ---- Web Audio FX Engine & Live Visualizer ---- */
  const audioEngine = {
    initialized: false,
    failed: false,
    ctx: null,
    source: null,
    bassFilter: null,
    lofiFilter: null,
    lofiWarmth: null,
    dryGain: null,
    wetGain: null,
    convolver: null,
    panner: null,
    panOsc: null,
    panDepth: null,
    analyser: null,
    freqData: null,
    timeData: null,
    peaks: new Float32Array(64),
  };

  if (native) {
    // Спектр и волна приходят из Rust; между кадрами столбики сглаживаются.
    Object.assign(audioEngine, {
      initialized: true,
      freqTarget: new Uint8Array(128),
      freqData: new Uint8Array(128),
      timeData: new Uint8Array(256).fill(128),
      analyser: {
        getByteFrequencyData(output) {
          for (let index = 0; index < output.length; index += 1) {
            output[index] = Math.round((output[index] + audioEngine.freqTarget[index]) / 2);
          }
        },
        getByteTimeDomainData() {},
      },
    });
  }

  function createReverbImpulse(ctx, seconds = 1.35, decay = 2.8) {
    const rate = ctx.sampleRate;
    const length = Math.max(1, Math.floor(rate * seconds));
    const buffer = ctx.createBuffer(2, length, rate);
    for (let channel = 0; channel < 2; channel += 1) {
      const data = buffer.getChannelData(channel);
      for (let index = 0; index < length; index += 1) {
        const envelope = Math.pow(1 - index / length, decay);
        data[index] = (Math.random() * 2 - 1) * envelope;
      }
    }
    return buffer;
  }

  function ensureAudioEngine() {
    if (audioEngine.initialized || audioEngine.failed) return audioEngine.initialized;
    const AudioCtx = window.AudioContext || window.webkitAudioContext;
    if (!AudioCtx) {
      audioEngine.failed = true;
      return false;
    }
    try {
      const ctx = new AudioCtx();
      const source = ctx.createMediaElementSource(audio);
      const bassFilter = ctx.createBiquadFilter();
      bassFilter.type = "lowshelf";
      bassFilter.frequency.value = 85;
      bassFilter.gain.value = 0;

      const lofiFilter = ctx.createBiquadFilter();
      lofiFilter.type = "lowpass";
      lofiFilter.frequency.value = 22000;
      lofiFilter.Q.value = 0.7;

      const lofiWarmth = ctx.createBiquadFilter();
      lofiWarmth.type = "peaking";
      lofiWarmth.frequency.value = 900;
      lofiWarmth.Q.value = 0.85;
      lofiWarmth.gain.value = 0;

      const dryGain = ctx.createGain();
      dryGain.gain.value = 1;

      const wetGain = ctx.createGain();
      wetGain.gain.value = 0;

      const convolver = ctx.createConvolver();
      convolver.buffer = createReverbImpulse(ctx);

      const panner = typeof ctx.createStereoPanner === "function" ? ctx.createStereoPanner() : null;
      const panOsc = panner ? ctx.createOscillator() : null;
      const panDepth = panner ? ctx.createGain() : null;
      if (panner && panOsc && panDepth) {
        panOsc.type = "sine";
        panOsc.frequency.value = 0.18;
        panDepth.gain.value = 0;
        panOsc.connect(panDepth);
        panDepth.connect(panner.pan);
        panOsc.start();
      }

      const analyser = ctx.createAnalyser();
      analyser.fftSize = 256;
      analyser.smoothingTimeConstant = 0.82;

      source.connect(bassFilter);
      bassFilter.connect(lofiFilter);
      lofiFilter.connect(lofiWarmth);

      lofiWarmth.connect(dryGain);
      lofiWarmth.connect(convolver);
      convolver.connect(wetGain);

      const outputTarget = panner || analyser;
      dryGain.connect(outputTarget);
      wetGain.connect(outputTarget);
      if (panner) panner.connect(analyser);
      analyser.connect(ctx.destination);

      Object.assign(audioEngine, {
        initialized: true,
        ctx,
        source,
        bassFilter,
        lofiFilter,
        lofiWarmth,
        dryGain,
        wetGain,
        convolver,
        panner,
        panOsc,
        panDepth,
        analyser,
        freqData: new Uint8Array(analyser.frequencyBinCount),
        timeData: new Uint8Array(analyser.fftSize),
      });
      applyAudioEffects();
      return true;
    } catch {
      audioEngine.failed = true;
      return false;
    }
  }

  function requireAudioEngine() {
    if (ensureAudioEngine()) return true;
    notify("Web Audio недоступен в этом окружении", true);
    return false;
  }

  function toggleAudioEffect(key) {
    if (!state.fx[key] && !requireAudioEngine()) return;
    state.fx[key] = !state.fx[key];
    applyAudioEffects();
    savePreferences();
  }

  function activeFxCount() {
    const fx = state.fx;
    return Number(fx.reverb) + Number(fx.bass) + Number(fx.lofi) + Number(fx.pan8d);
  }

  function applyAudioEffects() {
    if (audioEngine.initialized && audioEngine.ctx) {
      const now = audioEngine.ctx.currentTime;
      const fx = state.fx;
      audioEngine.bassFilter.gain.setTargetAtTime(fx.bass ? fx.bassGain : 0, now, 0.03);
      audioEngine.lofiFilter.frequency.setTargetAtTime(fx.lofi ? 3600 : 22000, now, 0.04);
      audioEngine.lofiWarmth.gain.setTargetAtTime(fx.lofi ? 3.5 : 0, now, 0.04);
      audioEngine.dryGain.gain.setTargetAtTime(fx.reverb ? (1 - fx.reverbMix * 0.20) : 1, now, 0.04);
      audioEngine.wetGain.gain.setTargetAtTime(fx.reverb ? fx.reverbMix * 0.55 : 0, now, 0.04);
      if (audioEngine.panDepth) {
        audioEngine.panDepth.gain.setTargetAtTime(fx.pan8d ? 0.72 : 0, now, 0.08);
      }
    }
    updateFxUI();
  }

  function updateFxUI() {
    const fx = state.fx;
    const count = activeFxCount();
    const slowedReverb = state.speed === SLOW_DOWN && fx.reverb;
    elements.fxToggle.classList.toggle("active", count > 0);
    elements.fxCount.hidden = count === 0;
    elements.fxCount.textContent = String(count);

    elements.fxReverb.classList.toggle("active", fx.reverb);
    elements.fxReverb.setAttribute("aria-pressed", String(fx.reverb));
    elements.fxReverbMix.value = String(fx.reverbMix);
    elements.fxReverbValue.textContent = `${Math.round(fx.reverbMix * 100)}%`;
    setRangeProgress(elements.fxReverbMix, (fx.reverbMix - 0.1) / 0.7);

    elements.fxBass.classList.toggle("active", fx.bass);
    elements.fxBass.setAttribute("aria-pressed", String(fx.bass));
    elements.fxBassGain.value = String(fx.bassGain);
    elements.fxBassValue.textContent = `+${Math.round(fx.bassGain)} dB`;
    setRangeProgress(elements.fxBassGain, (fx.bassGain - 2) / 10);

    elements.fxLofi.classList.toggle("active", fx.lofi);
    elements.fxLofi.setAttribute("aria-pressed", String(fx.lofi));

    elements.fxPan8d.classList.toggle("active", fx.pan8d);
    elements.fxPan8d.setAttribute("aria-pressed", String(fx.pan8d));

    elements.fxPresetSlowed.classList.toggle("active", slowedReverb);
    elements.fxPresetSlowed.setAttribute("aria-pressed", String(slowedReverb));
    elements.fxPresetState.textContent = slowedReverb ? "Вкл" : "Выкл";
    renderNowMeta();
  }

  function setFxOpen(open) {
    state.fxOpen = Boolean(open);
    elements.fxPopover.hidden = !state.fxOpen;
    elements.fxToggle.setAttribute("aria-expanded", String(state.fxOpen));
  }

  function resetFx() {
    state.fx.reverb = false;
    state.fx.bass = false;
    state.fx.lofi = false;
    state.fx.pan8d = false;
    applyAudioEffects();
    savePreferences();
  }

  function prefersReducedMotion() {
    return !state.animations || reducedMotion.matches;
  }

  function readSignalColor() {
    return getComputedStyle(document.documentElement).getPropertyValue("--accent").trim();
  }

  function clampUnit(value) {
    return Math.min(1, Math.max(0, value));
  }

  function rgbToHsl(red, green, blue) {
    const maximum = Math.max(red, green, blue);
    const minimum = Math.min(red, green, blue);
    const lightness = (maximum + minimum) / 2;
    if (maximum === minimum) return { h: 0, s: 0, l: lightness };
    const delta = maximum - minimum;
    const saturation = lightness > 0.5 ? delta / (2 - maximum - minimum) : delta / (maximum + minimum);
    let hue;
    if (maximum === red) hue = (green - blue) / delta + (green < blue ? 6 : 0);
    else if (maximum === green) hue = (blue - red) / delta + 2;
    else hue = (red - green) / delta + 4;
    return { h: hue * 60, s: saturation, l: lightness };
  }

  function hslToHex(hue, saturation, lightness) {
    const sector = ((((hue % 360) + 360) % 360) / 60);
    const s = clampUnit(saturation);
    const l = clampUnit(lightness);
    const chroma = (1 - Math.abs(2 * l - 1)) * s;
    const secondary = chroma * (1 - Math.abs((sector % 2) - 1));
    const match = l - chroma / 2;
    let rgb;
    if (sector < 1) rgb = [chroma, secondary, 0];
    else if (sector < 2) rgb = [secondary, chroma, 0];
    else if (sector < 3) rgb = [0, chroma, secondary];
    else if (sector < 4) rgb = [0, secondary, chroma];
    else if (sector < 5) rgb = [secondary, 0, chroma];
    else rgb = [chroma, 0, secondary];
    return `#${rgb.map((value) => Math.round((value + match) * 255).toString(16).padStart(2, "0")).join("")}`;
  }

  function analyzeCoverPalette(image) {
    const size = 32;
    const canvas = document.createElement("canvas");
    canvas.width = size;
    canvas.height = size;
    const context = canvas.getContext("2d", { willReadFrequently: true });
    if (!context) throw new Error("Canvas unavailable");
    const width = image.naturalWidth || image.width;
    const height = image.naturalHeight || image.height;
    if (!width || !height) throw new Error("Cover has no dimensions");
    const side = Math.min(width, height);
    context.drawImage(image, (width - side) / 2, (height - side) / 2, side, side, 0, 0, size, size);
    const pixels = context.getImageData(0, 0, size, size).data;
    const bins = Array.from({ length: 24 }, () => ({ weight: 0, hue: 0, saturation: 0, lightness: 0 }));
    let red = 0;
    let green = 0;
    let blue = 0;
    let count = 0;
    for (let index = 0; index < pixels.length; index += 4) {
      if (pixels[index + 3] < 128) continue;
      const r = pixels[index] / 255;
      const g = pixels[index + 1] / 255;
      const b = pixels[index + 2] / 255;
      red += r;
      green += g;
      blue += b;
      count += 1;
      const hsl = rgbToHsl(r, g, b);
      if (hsl.l < 0.07 || hsl.l > 0.95) continue;
      const weight = hsl.s * hsl.s * (1 - Math.abs(hsl.l - 0.5) * 0.9);
      if (weight <= 0.003) continue;
      const bin = bins[Math.min(23, Math.floor(hsl.h / 15))];
      bin.weight += weight;
      bin.hue += hsl.h * weight;
      bin.saturation += hsl.s * weight;
      bin.lightness += hsl.l * weight;
    }
    if (!count) throw new Error("Cover has no visible pixels");
    const strongest = bins.reduce((best, bin) => (bin.weight > best.weight ? bin : best), bins[0]);
    let hue;
    let saturation;
    let lightness;
    if (strongest.weight > 0.25) {
      hue = strongest.hue / strongest.weight;
      saturation = strongest.saturation / strongest.weight;
      lightness = strongest.lightness / strongest.weight;
    } else {
      ({ h: hue, s: saturation, l: lightness } = rgbToHsl(red / count, green / count, blue / count));
    }
    const colorful = saturation > 0.18 && lightness > 0.12 && lightness < 0.88;
    const backgroundSaturation = Math.min(0.32, Math.max(0.07, 0.07 + saturation * 0.24));
    const backgroundLightness = Math.min(0.115, Math.max(0.065, 0.085 + (lightness - 0.5) * 0.03));
    const accentSaturation = colorful
      ? Math.min(0.88, Math.max(0.5, 0.48 + saturation * 0.42))
      : Math.min(0.16, 0.04 + saturation * 0.25);
    const accentLightness = colorful
      ? Math.min(0.76, Math.max(0.6, 0.66 + (lightness - 0.5) * 0.1))
      : 0.86;
    return {
      "--bg": hslToHex(hue, backgroundSaturation, backgroundLightness),
      "--panel": hslToHex(hue, backgroundSaturation * 0.95, backgroundLightness + 0.045),
      "--panel-hover": hslToHex(hue, backgroundSaturation * 0.9, backgroundLightness + 0.09),
      "--panel-active": hslToHex(hue, backgroundSaturation * 0.85, backgroundLightness + 0.135),
      "--border": hslToHex(hue, backgroundSaturation * 0.82, backgroundLightness + 0.1),
      "--border-strong": hslToHex(hue, backgroundSaturation * 0.78, backgroundLightness + 0.24),
      "--text": hslToHex(hue, Math.min(0.24, backgroundSaturation * 0.7), 0.95),
      "--muted": hslToHex(hue, Math.min(0.2, backgroundSaturation * 0.62), 0.78),
      "--faint": hslToHex(hue, Math.min(0.16, backgroundSaturation * 0.52), 0.64),
      "--accent": hslToHex(hue, accentSaturation, accentLightness),
      "--accent-text": hslToHex(hue, Math.min(0.4, accentSaturation * 0.62), 0.085),
      "--danger": hslToHex(354, 0.74, 0.77),
    };
  }

  function loadCoverImage(url) {
    return new Promise((resolve, reject) => {
      const image = new Image();
      image.decoding = "async";
      image.onload = () => resolve(image);
      image.onerror = () => reject(new Error("Cover image failed to load"));
      image.src = url;
    });
  }

  function requestCoverPalette(url) {
    if (coverPaletteCache.has(url)) return Promise.resolve(coverPaletteCache.get(url));
    if (coverPaletteRequests.has(url)) return coverPaletteRequests.get(url);
    const request = (async () => {
      try {
        const palette = analyzeCoverPalette(await loadCoverImage(url));
        coverPaletteCache.set(url, palette);
        return palette;
      } finally {
        coverPaletteRequests.delete(url);
      }
    })();
    coverPaletteRequests.set(url, request);
    return request;
  }

  function applyCoverPaletteVars(palette) {
    const style = document.documentElement.style;
    for (const name of COVER_PALETTE_VARS) {
      if (palette[name]) style.setProperty(name, palette[name]);
    }
    signalColor = readSignalColor();
    const meta = $('meta[name="theme-color"]');
    if (meta && palette["--bg"]) meta.content = palette["--bg"];
    startVisualizerLoop();
  }

  function clearCoverPaletteVars() {
    const style = document.documentElement.style;
    for (const name of COVER_PALETTE_VARS) style.removeProperty(name);
  }

  async function syncCoverPalette(url = currentTrack()?.coverUrl || "") {
    const token = ++coverPaletteToken;
    if (state.palette !== "cover" || !url) {
      clearCoverPaletteVars();
      return;
    }
    const cached = coverPaletteCache.get(url);
    if (cached) {
      applyCoverPaletteVars(cached);
      return;
    }
    clearCoverPaletteVars();
    try {
      const palette = await requestCoverPalette(url);
      if (token !== coverPaletteToken || state.palette !== "cover" || (currentTrack()?.coverUrl || "") !== url) return;
      applyCoverPaletteVars(palette);
    } catch {
      // Keep the shipped cover-theme fallback when the image cannot be sampled.
    }
  }

  function applyAppearance() {
    const root = document.documentElement;
    root.dataset.palette = state.palette;
    root.dataset.font = state.font;
    root.dataset.lyrics = state.lyricSize;
    root.classList.toggle("still", !state.animations);
    for (const button of palettes) {
      button.setAttribute("aria-pressed", String(button.dataset.palette === state.palette));
    }
    for (const button of fonts) {
      button.setAttribute("aria-pressed", String(button.dataset.font === state.font));
    }
    for (const button of sizes) {
      button.setAttribute("aria-pressed", String(button.dataset.size === state.lyricSize));
    }
    for (const button of document.querySelectorAll("[data-playback-transition]")) {
      button.setAttribute("aria-pressed", String(button.dataset.playbackTransition === state.playbackTransition));
    }
    elements.motion.disabled = reducedMotion.matches;
    elements.motion.textContent = reducedMotion.matches ? "Анимации отключены в системе" : "Анимации";
    elements.motion.setAttribute("aria-checked", String(!prefersReducedMotion()));
    if (prefersReducedMotion()) trackMotion?.cancel();
    void syncCoverPalette();
    const styles = getComputedStyle(root);
    signalColor = readSignalColor();
    $('meta[name="theme-color"]').content = styles.getPropertyValue("--bg").trim();
    startVisualizerLoop();
    centerActiveLyric();
  }

  function setAppearanceOpen(open, restoreFocus = false) {
    elements.appearance.hidden = !open;
    elements.appearanceToggle.setAttribute("aria-expanded", String(open));
    if (open) {
      setFxOpen(false);
      palettes.find(button => button.dataset.palette === state.palette).focus();
    } else if (restoreFocus) {
      elements.appearanceToggle.focus();
    }
  }

  function bindAppearance() {
    const { appearance, appearanceToggle, motion } = elements;
    $("#playback-transition").hidden = !native;
    appearanceToggle.addEventListener("click", () => setAppearanceOpen(appearance.hidden));
    $("#appearance-close").addEventListener("click", () => setAppearanceOpen(false, true));
    appearance.addEventListener("click", (event) => {
      const button = event.target.closest("button");
      if (button === motion) state.animations = !state.animations;
      else if (button?.dataset.palette) state.palette = button.dataset.palette;
      else if (button?.dataset.font) state.font = button.dataset.font;
      else if (button?.dataset.size) state.lyricSize = button.dataset.size;
      else if (native && button?.dataset.playbackTransition) {
        state.playbackTransition = button.dataset.playbackTransition;
      }
      else return;
      applyAppearance();
      savePreferences();
    });
    function dismiss(event) {
      if (!appearance.hidden && !appearance.contains(event.target) && !appearanceToggle.contains(event.target)) {
        setAppearanceOpen(false);
      }
    }
    document.addEventListener("pointerdown", dismiss);
    document.addEventListener("focusin", dismiss);
    reducedMotion.addEventListener("change", applyAppearance);
    applyAppearance();
  }

  function resizeVisualizer() {
    const canvas = elements.visualizerCanvas;
    if (!canvas || state.visualizerMode === "off") return;
    const rect = canvas.getBoundingClientRect();
    if (!rect.width || !rect.height) return;
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const width = Math.max(1, Math.round(rect.width * dpr));
    const height = Math.max(1, Math.round(rect.height * dpr));
    if (canvas.width !== width || canvas.height !== height) {
      canvas.width = width;
      canvas.height = height;
    }
    drawVisualizerFrame();
  }

  function setVisualizerMode(mode) {
    state.visualizerMode = ["bars", "wave", "off"].includes(mode) ? mode : "bars";
    elements.vizPreview.hidden = true;
    updateVisualizerPosition(currentTrack(), audio.currentTime);
    elements.visualizerStrip.dataset.viz = state.visualizerMode;
    document.querySelectorAll("[data-viz-mode]").forEach((button) => {
      button.setAttribute("aria-pressed", String(button.dataset.vizMode === state.visualizerMode));
      button.classList.toggle("active", button.dataset.vizMode === state.visualizerMode);
    });
    savePreferences();
    if (state.visualizerMode === "off") {
      cancelAnimationFrame(visualizerFrame);
    } else {
      resizeVisualizer();
      if (!audio.paused && !audio.ended) startVisualizerLoop();
    }
    centerActiveLyric();
  }

  function drawVisualizerFrame() {
    const canvas = elements.visualizerCanvas;
    if (!canvas || state.visualizerMode === "off") return;
    const ctx = canvas.getContext("2d");
    if (!ctx || !canvas.width || !canvas.height) return;
    const width = canvas.width;
    const height = canvas.height;
    const playing = !audio.paused && !audio.ended;
    const reduced = prefersReducedMotion();
    const cinema = state.cinemaMode;

    ctx.clearRect(0, 0, width, height);

    if (state.visualizerMode === "bars") {
      const barCount = Math.min(48, Math.max(1, Math.floor(width / 4)), audioEngine.peaks.length);
      const gap = Math.max(2, Math.round(width * (cinema ? 0.006 : 0.004)));
      const barWidth = Math.max(2, (width - gap * (barCount - 1)) / barCount);
      const baseline = cinema ? height - 1 : height - 3;

      if (playing && !reduced && audioEngine.initialized && audioEngine.analyser) {
        audioEngine.analyser.getByteFrequencyData(audioEngine.freqData);
      }

      ctx.fillStyle = signalColor;
      if (!cinema) {
        ctx.globalAlpha = 0.12;
        ctx.fillRect(0, baseline, width, 1);
      }

      const now = performance.now() / 1000;
      const maxBarH = Math.max(4, cinema ? height - 5 : baseline - 5);
      for (let index = 0; index < barCount; index += 1) {
        let level = cinema
          ? 0.12 + 0.13 * Math.abs(Math.sin(index * 0.37)) + 0.07 * Math.abs(Math.sin(index * 0.13 + 1.1))
          : 0.04;
        if (playing && !reduced) {
          if (audioEngine.initialized && audioEngine.freqData) {
            const bin = Math.min(audioEngine.freqData.length - 1, Math.floor(index * (audioEngine.freqData.length * 0.72 / barCount)));
            const measured = (audioEngine.freqData[bin] || 0) / 255;
            const subtleIdle = cinema
              ? 0.16 + 0.08 * Math.abs(Math.sin(now * 2.2 + index * 0.35))
              : 0.05 + 0.04 * Math.abs(Math.sin(now * 2.2 + index * 0.35));
            level = Math.max(measured, subtleIdle);
          } else {
            level = 0.08 + 0.22 * Math.abs(Math.sin(now * 3.1 + index * 0.42));
          }
        }

        const prevPeak = audioEngine.peaks[index] || 0;
        const peak = level > prevPeak ? level : Math.max(level, prevPeak - 0.014);
        audioEngine.peaks[index] = peak;

        const barH = Math.max(2, Math.round(level * maxBarH));
        const x = Math.round(index * (barWidth + gap));
        const y = Math.max(0, baseline - barH);

        if (cinema) {
          const barW = Math.max(2, Math.floor(barWidth));
          ctx.globalAlpha = 0.68 + Math.min(1, level * 1.4) * 0.32;
          ctx.fillRect(x, y, barW, barH);
          continue;
        }

        ctx.globalAlpha = 0.55 + level * 0.45;
        ctx.fillRect(x, y, Math.max(2, Math.floor(barWidth)), barH);

        if (playing && !reduced && peak > 0.07) {
          const peakY = Math.max(1, baseline - Math.round(peak * maxBarH) - 3);
          ctx.globalAlpha = 0.85;
          ctx.fillRect(x, peakY, Math.max(2, Math.floor(barWidth)), 2);
        }
      }
      return;
    }

    /* Wave / Oscilloscope mode */
    const midY = height / 2;
    ctx.strokeStyle = signalColor;
    ctx.globalAlpha = 0.35;
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(0, midY);
    ctx.lineTo(width, midY);
    ctx.stroke();

    if (playing && !reduced && audioEngine.initialized && audioEngine.analyser) {
      audioEngine.analyser.getByteTimeDomainData(audioEngine.timeData);
      const samples = audioEngine.timeData;
      let energy = 0;
      for (let index = 0; index < samples.length; index += 1) {
        energy += Math.abs((samples[index] - 128) / 128);
      }
      const avgEnergy = energy / samples.length;

      const drawRibbon = (opacity, lineWidth, scaleY) => {
        ctx.globalAlpha = opacity;
        ctx.lineWidth = lineWidth;
        ctx.beginPath();
        const step = width / (samples.length - 1);
        const now = performance.now() / 1000;
        for (let index = 0; index < samples.length; index += 1) {
          const raw = (samples[index] - 128) / 128;
          const fallback = avgEnergy < 0.002 ? Math.sin(now * 4 + index * 0.18) * 0.08 : 0;
          const amplitude = (raw + fallback) * (height * 0.42) * scaleY;
          const x = index * step;
          const y = midY + amplitude;
          if (index === 0) ctx.moveTo(x, y);
          else ctx.lineTo(x, y);
        }
        ctx.stroke();
      };
      drawRibbon(0.22, 3.5, 1.04);
      drawRibbon(0.94, 1.6, 1);
    }
  }

  function visualizerLoop() {
    drawVisualizerFrame();
    if (!audio.paused && !audio.ended && state.visualizerMode !== "off" && !prefersReducedMotion()) {
      visualizerFrame = requestAnimationFrame(visualizerLoop);
    }
  }

  function startVisualizerLoop() {
    cancelAnimationFrame(visualizerFrame);
    if (state.visualizerMode === "off") return;
    drawVisualizerFrame();
    if (!audio.paused && !audio.ended && !prefersReducedMotion()) {
      visualizerFrame = requestAnimationFrame(visualizerLoop);
    }
  }

  /* ---- Cinema Fullscreen ---- */
  function setCinemaUi(enabled) {
    document.body.classList.toggle("cinema-mode", enabled);
    if (enabled) {
      window.clearTimeout(cinemaReturnTimer);
      document.body.classList.remove("cinema-returning");
    } else if (prefersReducedMotion()) {
      window.clearTimeout(cinemaReturnTimer);
      document.body.classList.remove("cinema-returning");
    } else {
      window.clearTimeout(cinemaReturnTimer);
      document.body.classList.remove("cinema-returning");
      void document.body.offsetWidth;
      document.body.classList.add("cinema-returning");
      cinemaReturnTimer = window.setTimeout(() => {
        document.body.classList.remove("cinema-returning");
      }, 480);
    }
    elements.fullscreenExit.hidden = !enabled;
    elements.fullscreenToggle.classList.toggle("active", enabled);
    elements.fullscreenToggle.setAttribute("aria-pressed", String(enabled));
    elements.fullscreenToggle.title = enabled ? "Выйти из полноэкранного режима" : "Полноэкранный режим";
    elements.fullscreenIcon.setAttribute("href", enabled ? "#i-fullscreen-exit" : "#i-fullscreen");
    signalColor = readSignalColor();
  }

  async function setCinemaMode(enabled) {
    const next = Boolean(enabled);
    if (state.cinemaMode === next) return;
    state.cinemaMode = next;
    if (next) {
      setAppearanceOpen(false);
      setFxOpen(false);
    }
    setCinemaUi(next);
    window.requestAnimationFrame(() => {
      resizeVisualizer();
      centerActiveLyric();
    });

    cinemaTransition = cinemaTransition.then(async () => {
      const desired = state.cinemaMode;
      try {
        const appWindow = window.__TAURI__?.window?.getCurrentWindow?.();
        if (appWindow && typeof appWindow.setFullscreen === "function") {
          await appWindow.setFullscreen(desired);
        } else if (desired && document.documentElement.requestFullscreen && !document.fullscreenElement) {
          await document.documentElement.requestFullscreen();
        } else if (!desired && document.fullscreenElement && document.exitFullscreen) {
          await document.exitFullscreen();
        }
      } catch (error) {
        if (state.cinemaMode === desired) {
          notify(`Полноэкранный режим: ${error.message || error}`, true);
        }
      }
    });
    await cinemaTransition;

    if (state.cinemaMode === next) {
      window.requestAnimationFrame(() => {
        resizeVisualizer();
        centerActiveLyric();
      });
    }
  }

  /* ---- Playback Rate & Queue ---- */
  function applyPlaybackRate() {
    audio.preservesPitch = false;
    audio.mozPreservesPitch = false;
    audio.webkitPreservesPitch = false;
    audio.defaultPlaybackRate = state.speed;
    audio.playbackRate = state.speed;
    const semitones = 12 * Math.log2(state.speed);
    const label = `${semitones > 0 ? "+" : ""}${semitones.toFixed(1)} st`;
    elements.pitch.textContent = `pitch ${label}`;
    elements.pitch.classList.toggle("changed", semitones !== 0);
    const spedUp = state.speed === SPEED_UP;
    const slowedDown = state.speed === SLOW_DOWN;
    elements.speedUp.classList.toggle("active", spedUp);
    elements.slowDown.classList.toggle("active", slowedDown);
    elements.speedUp.setAttribute("aria-pressed", String(spedUp));
    elements.slowDown.setAttribute("aria-pressed", String(slowedDown));
    updateFxUI();
  }

  function setSpeedMode(mode) {
    state.speed = state.speed === mode ? 1 : mode;
    applyPlaybackRate();
    savePreferences();
  }

  function findStoredLyrics(path) {
    return state.lyricsByPath.get(pathStem(path)) || state.lyricsByName.get(nameStem(path)) || null;
  }

  function cancelLyricRequest() {
    lyricRequest += 1;
    state.findingLyrics = false;
    elements.findLyrics.querySelector("span").textContent = "Найти и скачать LRC";
  }

  async function registerLyricsFile(file, isCurrent = () => true) {
    const path = filePath(file);
    const raw = await file.text();
    if (!isCurrent()) return null;
    const lyricsDocument = {
      ...parseLyrics(raw),
      raw,
      source: file.name,
    };
    state.lyricsByPath.set(pathStem(path), lyricsDocument);
    state.lyricsByName.set(nameStem(path), lyricsDocument);
    for (const track of state.tracks) {
      const exact = state.lyricsByPath.get(pathStem(track.path));
      const byName = state.lyricsByName.get(nameStem(track.path));
      if (exact === lyricsDocument || (!exact && byName === lyricsDocument)) {
        track.lyrics = lyricsDocument;
      }
    }
    return lyricsDocument;
  }

  function syncQueueDurationDisplay() {
    const formatted = formatTotalDuration(totalDurationSeconds);
    elements.queueDuration.hidden = !formatted;
    if (formatted) elements.queueDuration.textContent = `Общее время · ${formatted}`;
  }

  function recordTrackDuration(track, seconds) {
    const valid = Number.isFinite(seconds) && seconds > 0 ? seconds : 0;
    const previous = track.countedDuration || 0;
    if (valid !== previous) {
      totalDurationSeconds = Math.max(0, totalDurationSeconds - previous + valid);
      track.countedDuration = valid;
      syncQueueDurationDisplay();
    }
  }

  function probeDuration(track) {
    if (!track.url || track.remote) return;
    const probe = new Audio();
    const releaseProbe = () => {
      probe.removeAttribute("src");
      probe.load();
    };
    probe.preload = "metadata";
    probe.addEventListener("loadedmetadata", () => {
      if (state.tracksById.get(track.id) === track) {
        track.duration = probe.duration;
        recordTrackDuration(track, probe.duration);
        updateTrackDuration(track);
        if (track.id === state.currentId) updateProgress();
      }
      releaseProbe();
    }, { once: true });
    probe.addEventListener("error", releaseProbe, { once: true });
    probe.src = track.url;
  }

  /* Remember only a browser-granted handle, never paths or file contents. */
  const DIRECTORY_FORGOTTEN = "slmr-music-directory-forgotten";
  let musicDirectory = null;

  function directoryForgotten(value) {
    try {
      if (value !== undefined) localStorage.setItem(DIRECTORY_FORGOTTEN, value ? "1" : "0");
      return localStorage.getItem(DIRECTORY_FORGOTTEN) === "1";
    } catch {
      return false;
    }
  }
  let directoryRevision = 0;

  function directoryUI(needsPermission = false) {
    $("#remembered-folder").hidden = !musicDirectory;
    $("#restore-folder").hidden = !needsPermission;
    $("#folder-name").textContent = musicDirectory?.name || "";
    $("#folder-name").title = musicDirectory?.name || "";
  }

  async function directoryStore(action, handle) {
    const db = await new Promise((resolve, reject) => {
      const request = indexedDB.open("slmr-music-directory", 1);
      request.onupgradeneeded = () => request.result.createObjectStore("directory");
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
    try {
      return await new Promise((resolve, reject) => {
        const tx = db.transaction("directory", action === "get" ? "readonly" : "readwrite");
        const store = tx.objectStore("directory");
        const request = action === "get" ? store.get("last")
          : action === "put" ? store.put(handle, "last") : store.delete("last");
        tx.oncomplete = () => resolve(request.result);
        tx.onerror = tx.onabort = () => reject(tx.error);
      });
    } finally {
      db.close();
    }
  }

  function forgetDirectory() {
    directoryRevision += 1;
    // Synchronous tombstone also survives closing/reloading before IDB commits.
    directoryForgotten(true);
    musicDirectory = null;
    directoryUI();
    void directoryStore("delete").catch(() => {
      notify("Не удалось забыть папку в хранилище браузера", true);
    });
  }

  async function directoryFiles(handle, prefix = handle.name) {
    const files = [];
    for await (const entry of handle.values()) {
      const path = `${prefix}/${entry.name}`;
      if (entry.kind === "directory") {
        files.push(...await directoryFiles(entry, path));
      } else if (hasAudioExtension(entry.name) || ["lrc", "txt"].includes(extension(entry.name))) {
        const file = await entry.getFile();
        droppedPaths.set(file, path);
        files.push(file);
      }
    }
    return files;
  }

  async function loadDirectory(handle, revision, promptMetadata = true) {
    try {
      const files = await directoryFiles(handle);
      if (revision !== directoryRevision) return;
      directoryUI();
      await addFiles(files, () => revision === directoryRevision, { promptMetadata });
    } catch (error) {
      if (revision !== directoryRevision) return;
      directoryUI(true);
      notify(error.name === "NotFoundError"
        ? "Папка недоступна. Выберите другую папку или забудьте её."
        : "Нет доступа к папке. Нажмите «Восстановить» или выберите другую.", true);
    }
  }

  async function restoreDirectory(requestPermission = false) {
    const revision = directoryRevision;
    if (!musicDirectory && directoryForgotten()) return;
    try {
      const handle = musicDirectory || await directoryStore("get");
      if (!handle || revision !== directoryRevision) return;
      musicDirectory = handle;
      // requestPermission must run directly from a click, never during startup.
      const permission = requestPermission
        ? await handle.requestPermission({ mode: "read" })
        : await handle.queryPermission({ mode: "read" });
      if (revision !== directoryRevision) return;
      directoryUI(permission !== "granted");
      if (permission === "granted") await loadDirectory(handle, revision, false);
      else if (requestPermission) notify("Доступ к папке не предоставлен", true);
    } catch {
      if (revision !== directoryRevision) return;
      directoryUI(Boolean(musicDirectory));
      if (musicDirectory) notify("Не удалось восстановить папку. Выберите её заново.", true);
    }
  }

  async function rememberDirectory(handle) {
    const revision = ++directoryRevision;
    musicDirectory = handle;
    directoryUI();
    // Start the write before traversal, so a subsequent Forget deletes it last.
    try {
      directoryForgotten(true);
      await directoryStore("put", handle);
      if (revision === directoryRevision) directoryForgotten(false);
    } catch {
      notify("Папка открыта, но браузер не разрешил запомнить её", true);
    }
    if (revision === directoryRevision) await loadDirectory(handle, revision);
  }

  async function nativeFile(entry) {
    const bytes = await native.core.invoke("library_read", { path: entry.path });
    const data = bytes instanceof ArrayBuffer ? new Uint8Array(bytes) : Uint8Array.from(bytes);
    const file = new File([data], entry.name, { lastModified: entry.lastModified });
    droppedPaths.set(file, entry.path);
    return file;
  }

  /* ---- Track metadata dialog ---- */
  let metadataQueue = Promise.resolve();

  function createMetadataField(labelText, value, placeholder, field) {
    const label = document.createElement("label");
    label.className = "metadata-field";
    const caption = document.createElement("span");
    caption.textContent = labelText;
    const input = document.createElement("input");
    input.className = "metadata-input";
    input.type = "text";
    input.autocomplete = "off";
    input.spellcheck = false;
    input.dataset.field = field;
    input.placeholder = placeholder;
    input.value = value || "";
    label.append(caption, input);
    return label;
  }

  function createMetadataRow(item, index) {
    const row = document.createElement("div");
    row.className = "metadata-row";
    row.dataset.index = String(index);
    const file = document.createElement("div");
    file.className = "metadata-file";
    const name = document.createElement("span");
    name.className = "metadata-file-name";
    name.textContent = item.fileName || "Аудиофайл";
    name.title = name.textContent;
    file.append(name);
    const title = createMetadataField("Название", item.title, "Название трека", "title");
    const artist = createMetadataField("Исполнитель", item.artist, "Необязательно", "artist");
    row.append(file, title, artist);
    return row;
  }

  function setMetadataBusy(busy) {
    elements.metadataForm.classList.toggle("busy", busy);
    elements.metadataConfirm.disabled = busy;
    elements.metadataCancel.disabled = busy;
    elements.metadataClose.disabled = busy;
    elements.metadataConfirm.textContent = busy ? "Добавляем…" : "Добавить";
    for (const input of elements.metadataList.querySelectorAll("input")) input.disabled = busy;
  }

  function closeMetadataDialog(confirmed) {
    const dialog = metadataDialog;
    if (!dialog) return;
    metadataDialog = null;
    elements.metadataDialog.hidden = true;
    elements.metadataList.replaceChildren();
    document.body.classList.remove("metadata-open");
    if (dialog.previousFocus?.isConnected) dialog.previousFocus.focus({ preventScroll: true });
    dialog.resolve(confirmed);
  }

  function cancelMetadataDialog() {
    if (!metadataDialog || metadataDialog.busy) return;
    closeMetadataDialog(false);
  }

  function collectMetadataEdits() {
    const dialog = metadataDialog;
    if (!dialog) return [];
    return dialog.items.map((item, index) => {
      const row = elements.metadataList.querySelector(`.metadata-row[data-index="${index}"]`);
      const titleInput = row?.querySelector('[data-field="title"]');
      const artistInput = row?.querySelector('[data-field="artist"]');
      const parsed = trackInfoFromPath(item.fileName || "");
      const title = titleInput?.value.trim() || item.title?.trim() || parsed.title.trim()
        || (item.fileName || "").replace(/\.[^.]+$/, "") || "track";
      const artist = artistInput?.value.trim() || "";
      return { ...item, title, artist };
    });
  }

  async function confirmMetadataDialog() {
    const dialog = metadataDialog;
    if (!dialog || dialog.busy) return;
    const edited = collectMetadataEdits();
    dialog.busy = true;
    elements.metadataError.hidden = true;
    elements.metadataError.textContent = "";
    setMetadataBusy(true);
    try {
      await dialog.onConfirm(edited);
      dialog.busy = false;
      closeMetadataDialog(true);
    } catch (error) {
      dialog.busy = false;
      setMetadataBusy(false);
      elements.metadataError.textContent = error?.message || String(error);
      elements.metadataError.hidden = false;
    }
  }

  function promptTrackMetadata(items, onConfirm) {
    const task = metadataQueue.then(() => new Promise((resolve) => {
      const previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      elements.metadataList.replaceChildren(...items.map(createMetadataRow));
      elements.metadataError.hidden = true;
      elements.metadataError.textContent = "";
      setMetadataBusy(false);
      elements.metadataDialog.hidden = false;
      document.body.classList.add("metadata-open");
      metadataDialog = { items, onConfirm, previousFocus, busy: false, resolve };
      const first = elements.metadataList.querySelector("input");
      (first || elements.metadataConfirm).focus({ preventScroll: true });
    }));
    metadataQueue = task.catch(() => {});
    return task;
  }

  function trapMetadataFocus(event) {
    const focusable = [...elements.metadataForm.querySelectorAll("input:not(:disabled), button:not(:disabled)")]
      .filter((element) => element.getClientRects().length > 0);
    if (!focusable.length) return;
    const first = focusable[0];
    const last = focusable[focusable.length - 1];
    if (!elements.metadataForm.contains(document.activeElement)) {
      event.preventDefault();
      first.focus();
    } else if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  }

  function nativeError(error) {
    notify(error?.message || String(error), true);
  }

  async function importNativePaths(paths) {
    if (!native || !paths?.length) return;
    try {
      const candidates = await native.core.invoke("player_inspect_paths", { paths });
      if (!Array.isArray(candidates) || !candidates.length) {
        notify("Поддерживаемые аудиофайлы не найдены", true);
        return;
      }
      await promptTrackMetadata(candidates, async (edited) => {
        const tracks = edited.map((track) => ({
          sourcePath: track.sourcePath,
          title: track.title,
          artist: track.artist,
        }));
        const before = state.tracks.length;
        const snapshot = await native.core.invoke("player_import_tracks", { tracks });
        applyNativeState(snapshot);
        const added = snapshot.tracks.length - before;
        notify(added > 0 ? `Добавлено треков: ${added}` : "Эти треки уже есть в очереди");
      });
    } catch (error) {
      nativeError(error);
    }
  }

  async function importNativeDialog(directory = false) {
    try {
      const selected = await native.dialog.open(directory ? { directory: true } : {
        multiple: true,
        filters: [{ name: "Music and lyrics", extensions: ["mp3", "wav", "m4a", "aac", "ogg", "opus", "flac", "lrc", "txt", "jpg", "jpeg", "png", "webp"] }],
      });
      const paths = Array.isArray(selected) ? selected : selected ? [selected] : [];
      if (paths.length) await importNativePaths(paths);
    } catch (error) {
      nativeError(error);
    }
  }

  async function chooseDirectory() {
    if (native) { await importNativeDialog(true); return; }
    if (typeof window.showDirectoryPicker !== "function") {
      elements.folderInput.click();
      return;
    }
    try {
      const handle = await window.showDirectoryPicker({ mode: "read", id: "slmr-music" });
      await rememberDirectory(handle);
    } catch (error) {
      // Cancelling must preserve the previous remembered directory and queue.
      if (error.name !== "AbortError") {
        elements.folderInput.click();
        notify("Выберите папку. В этом режиме её нельзя запомнить.", true);
      }
    }
  }

  async function registerIncomingLyrics(lyricFiles, isCurrent) {
    let addedLyrics = 0;
    for (const file of lyricFiles) {
      try {
        await registerLyricsFile(file, isCurrent);
        if (!isCurrent()) return { addedLyrics, current: false };
        addedLyrics += 1;
      } catch {
        notify(`Не удалось прочитать текст: ${file.name}`, true);
      }
    }
    return { addedLyrics, current: isCurrent() };
  }

  async function commitAudioImport(lyricFiles, audioFiles, edited, isCurrent) {
    const { addedLyrics, current } = await registerIncomingLyrics(lyricFiles, isCurrent);
    if (!current) return;
    let addedTracks = 0;
    let duplicates = 0;

    audioFiles.forEach((file, index) => {
      const info = edited?.[index] || trackInfoFromPath(file.name);
      const title = info.title || file.name;
      const artist = info.artist || "";
      const path = filePath(file);
      const identity = `${path.toLowerCase()}:${file.size}:${file.lastModified}`;
      const duplicate = state.tracks.some((track) => !track.remote && track.file?.size === file.size
        && track.title === title && track.artist === artist);
      if (state.trackKeys.has(identity) || duplicate) {
        duplicates += 1;
        return;
      }
      const track = {
        id: `track-${Date.now()}-${trackSequence += 1}`,
        identity,
        file,
        path,
        coverUrl: null,
        url: URL.createObjectURL(file),
        title: title || file.name,
        artist,
        duration: Number.NaN,
        countedDuration: 0,
        lyrics: findStoredLyrics(path),
        error: false,
        remote: false,
        source: extension(file.name).toUpperCase() || "AUDIO",
      };
      state.trackKeys.add(identity);
      state.tracks.push(track);
      state.tracksById.set(track.id, track);
      addedTracks += 1;
      probeDuration(track);
    });

    if (!state.currentId && state.tracks.length) {
      await selectTrack(state.tracks[0].id, false, false);
    } else {
      renderLibrary();
      renderLyrics();
    }

    if (addedTracks) notify(`Добавлено треков: ${addedTracks}${addedLyrics ? ` · текстов: ${addedLyrics}` : ""}`);
    else if (addedLyrics) notify(addedLyrics === 1 ? "Текст добавлен" : `Добавлено текстов: ${addedLyrics}`);
    else if (duplicates) notify("Эти треки уже есть в очереди");
    else if (audioFiles.length || lyricFiles.length) notify("Поддерживаемые аудиофайлы не найдены", true);
  }

  async function addFiles(fileList, isCurrent = () => true, { promptMetadata = true } = {}) {
    const files = Array.from(fileList || []);
    if (!files.length) return;
    const lyricFiles = files.filter((file) => ["lrc", "txt"].includes(extension(file.name)));
    const audioFiles = files.filter((file) => hasAudioExtension(file.name));

    if (!audioFiles.length) {
      const { addedLyrics, current } = await registerIncomingLyrics(lyricFiles, isCurrent);
      if (!current) return;
      if (addedLyrics) notify(addedLyrics === 1 ? "Текст добавлен" : `Добавлено текстов: ${addedLyrics}`);
      else notify("Поддерживаемые аудиофайлы не найдены", true);
      return;
    }

    if (!promptMetadata) {
      await commitAudioImport(lyricFiles, audioFiles, null, isCurrent);
      return;
    }

    const candidates = audioFiles.map((file) => {
      const info = trackInfoFromPath(file.name);
      return { file, fileName: file.name, title: info.title, artist: info.artist };
    });
    await promptTrackMetadata(candidates, async (edited) => {
      if (!isCurrent()) return;
      await commitAudioImport(lyricFiles, audioFiles, edited, isCurrent);
    });
  }

  function animateTrackChange() {
    trackMotion?.cancel();
    if (!prefersReducedMotion()) {
      trackMotion = $(".now-copy").animate([
        { opacity: 0.3, transform: "translateY(6px)" },
        { opacity: 1, transform: "none" },
      ], { duration: 220, easing: "ease-out" });
    }
  }

  async function selectTrack(id, shouldPlay = true, switchMobileView = true) {
    const track = state.tracksById.get(id);
    if (!track) return;
    if (native) {
      if (state.currentId !== id && switchMobileView && shouldPlay) setMobileView("lyrics", false);
      await nativeCall("player_select_track", { id, play: shouldPlay });
      return;
    }
    if (state.currentId === id) {
      if (shouldPlay) await playAudio();
      return;
    }

    cancelLyricRequest();
    audio.pause();
    state.currentId = id;
    state.activeLyric = -2;
    track.error = false;
    audio.src = track.url;
    applyPlaybackRate();
    audio.load();
    renderCurrent();
    animateTrackChange();
    updateMediaSession(track);
    if (switchMobileView && shouldPlay) setMobileView("lyrics", false);
    if (shouldPlay) await playAudio();
  }

  async function playAudio() {
    if (!state.tracks.length) {
      notify("Сначала добавьте музыку");
      return;
    }
    if (native) {
      await audio.play();
      return;
    }
    if (!currentTrack()) {
      await selectTrack(state.tracks[0].id, true);
      return;
    }
    if (ensureAudioEngine() && audioEngine.ctx && audioEngine.ctx.state === "suspended") {
      try {
        await audioEngine.ctx.resume();
      } catch (error) {
        notify(`Не удалось возобновить аудио: ${error.message}`, true);
        return;
      }
    }
    try {
      await audio.play();
    } catch (error) {
      if (error.name !== "AbortError") {
        notify("Браузер не смог воспроизвести этот файл. Проверьте формат.", true);
      }
    }
  }

  function togglePlayback() {
    if (audio.paused) void playAudio();
    else audio.pause();
  }

  async function nextTrack(manual = true) {
    if (!state.tracks.length) return;
    if (native) {
      await nativeCall("player_next", { manual });
      return;
    }
    const currentIndex = Math.max(0, state.tracks.findIndex((track) => track.id === state.currentId));
    let nextIndex;
    if (state.shuffle && state.tracks.length > 1) {
      do {
        nextIndex = Math.floor(Math.random() * state.tracks.length);
      } while (nextIndex === currentIndex);
    } else {
      nextIndex = currentIndex + 1;
    }

    if (nextIndex >= state.tracks.length) {
      if (state.repeat === "all" || manual) nextIndex = 0;
      else {
        updatePlaybackUI();
        return;
      }
    }
    await selectTrack(state.tracks[nextIndex].id, true);
  }

  async function previousTrack() {
    if (!state.tracks.length) return;
    if (native) {
      await nativeCall("player_previous");
      return;
    }
    if (audio.currentTime > 3) {
      audio.currentTime = 0;
      return;
    }
    const currentIndex = Math.max(0, state.tracks.findIndex((track) => track.id === state.currentId));
    const previousIndex = (currentIndex - 1 + state.tracks.length) % state.tracks.length;
    await selectTrack(state.tracks[previousIndex].id, true);
  }

  function removeTrack(id) {
    if (native) {
      void nativeCall("player_remove_track", { id });
      return;
    }
    const index = state.tracks.findIndex((track) => track.id === id);
    if (index < 0) return;
    const [removed] = state.tracks.splice(index, 1);
    recordTrackDuration(removed, 0);
    state.trackKeys.delete(removed.identity);
    state.tracksById.delete(removed.id);
    const wasCurrent = removed.id === state.currentId;
    if (wasCurrent) {
      cancelLyricRequest();
      audio.pause();
      audio.removeAttribute("src");
      audio.load();
      state.currentId = null;
    }
    if (!removed.remote && removed.url) URL.revokeObjectURL(removed.url);
    if (removed.coverUrl) URL.revokeObjectURL(removed.coverUrl);

    if (wasCurrent && state.tracks.length) {
      const next = state.tracks[Math.min(index, state.tracks.length - 1)];
      void selectTrack(next.id, false, false);
    } else {
      renderCurrent();
    }
  }

  async function clearQueue() {
    if (native) {
      if (!await nativeCall("player_clear_queue")) return;
      elements.search.value = "";
      renderLibrary();
      notify("Очередь очищена. Файлы на диске не изменены.");
      return;
    }
    forgetDirectory();
    cancelLyricRequest();
    audio.pause();
    audio.removeAttribute("src");
    audio.load();
    for (const track of state.tracks) {
      if (!track.remote && track.url) URL.revokeObjectURL(track.url);
      if (track.coverUrl) URL.revokeObjectURL(track.coverUrl);
    }
    state.tracks = [];
    totalDurationSeconds = 0;
    syncQueueDurationDisplay();
    state.trackKeys.clear();
    state.tracksById.clear();
    state.lyricsByPath.clear();
    state.lyricsByName.clear();
    state.currentId = null;
    state.activeLyric = -2;
    elements.search.value = "";
    elements.clearSearch.hidden = true;
    renderCurrent();
    notify("Очередь очищена. Файлы на диске не изменены.");
  }

  function createTrackRow(track, index) {
    const item = document.createElement("li");
    item.className = "track-item";
    item.dataset.trackId = track.id;
    item.classList.toggle("active", track.id === state.currentId);
    item.classList.toggle("error", track.error);

    const main = document.createElement("button");
    main.type = "button";
    main.className = "track-main";
    main.setAttribute("aria-label", `Играть ${track.title}`);
    if (track.id === state.currentId) main.setAttribute("aria-current", "true");

    const number = document.createElement("span");
    number.className = "track-number";
    number.textContent = track.id === state.currentId && !audio.paused ? "▶" : String(index + 1).padStart(2, "0");

    const copy = document.createElement("span");
    copy.className = "track-copy";
    const title = document.createElement("span");
    title.className = "track-title";
    title.textContent = track.title;
    const artist = document.createElement("span");
    artist.className = "track-artist";
    const artistName = document.createElement("span");
    artistName.className = "track-artist-name";
    artistName.textContent = track.artist || "Неизвестный исполнитель";
    artist.append(artistName);
    if (track.lyrics) {
      const mark = document.createElement("span");
      mark.className = "lyrics-mark";
      mark.textContent = track.lyrics.synced ? "LRC" : "TXT";
      artist.append(mark);
    }
    copy.append(title, artist);

    const duration = document.createElement("span");
    duration.className = "track-duration";
    duration.textContent = track.error ? "ошибка" : formatTime(track.duration);
    main.append(number, copy, duration);

    const remove = document.createElement("button");
    remove.type = "button";
    remove.className = "icon-button remove-track";
    remove.title = "Убрать из очереди";
    remove.setAttribute("aria-label", `Убрать ${track.title} из очереди`);
    remove.innerHTML = "<svg><use href=\"#i-x\"/></svg>";

    item.append(main, remove);
    return item;
  }

  function updateTrackDuration(track) {
    const row = queueRows.get(track.id);
    if (row) row.duration.textContent = track.error ? "ошибка" : formatTime(track.duration);
  }

  function renderLibrary() {
    const rawQuery = elements.search.value;
    const query = rawQuery.trim().toLocaleLowerCase("ru");
    elements.clearSearch.hidden = !rawQuery.length;
    const visible = [];
    state.tracks.forEach((track, index) => {
      const haystack = `${track.title} ${track.artist} ${track.path}`.toLocaleLowerCase("ru");
      if (haystack.includes(query)) visible.push({ track, index });
    });
    elements.trackCount.textContent = trackCountLabel(state.tracks.length);
    elements.clearQueue.disabled = !state.tracks.length;
    elements.libraryEmpty.hidden = state.tracks.length > 0;
    elements.trackList.hidden = !state.tracks.length || !visible.length;
    elements.noResults.hidden = !state.tracks.length || visible.length > 0;
    const fragment = document.createDocumentFragment();
    queueRows.clear();
    for (const { track, index } of visible) {
      const item = createTrackRow(track, index);
      queueRows.set(track.id, {
        item,
        index,
        main: item.querySelector(".track-main"),
        number: item.querySelector(".track-number"),
        duration: item.querySelector(".track-duration"),
      });
      fragment.append(item);
    }
    elements.trackList.replaceChildren(fragment);
  }

  function renderNowMeta() {
    const track = currentTrack();
    if (!track) {
      elements.nowMeta.hidden = true;
      return;
    }
    elements.nowMeta.hidden = false;
    elements.nowFormatBadge.textContent = track.source || "AUDIO";
    elements.nowFormatBadge.hidden = false;

    if (track.lyrics) {
      elements.nowLyricsBadge.textContent = track.lyrics.synced ? "LRC SYNC" : "TXT";
      elements.nowLyricsBadge.hidden = false;
    } else {
      elements.nowLyricsBadge.hidden = true;
    }

    if (state.speed !== 1) {
      elements.nowRateBadge.textContent = state.speed === SPEED_UP ? "1.25× SPEED UP" : "0.8× SLOW DOWN";
      elements.nowRateBadge.hidden = false;
    } else {
      elements.nowRateBadge.hidden = true;
    }

    const activeEffects = [];
    if (state.fx.reverb) activeEffects.push("REVERB");
    if (state.fx.bass) activeEffects.push(`BASS +${Math.round(state.fx.bassGain)}`);
    if (state.fx.lofi) activeEffects.push("LO-FI");
    if (state.fx.pan8d) activeEffects.push("8D");
    if (activeEffects.length) {
      elements.nowFxBadge.textContent = activeEffects.join(" · ");
      elements.nowFxBadge.hidden = false;
    } else {
      elements.nowFxBadge.hidden = true;
    }
  }

  function renderCover(track = currentTrack()) {
    const url = track?.coverUrl || "";
    for (const button of coverButtons) {
      button.disabled = !track;
      button.classList.toggle("has-cover", Boolean(url));
    }
    for (const image of coverImages) {
      if (url && image.src !== url) image.src = url;
      if (!url) image.removeAttribute("src");
      image.hidden = !url;
    }
    elements.cinemaBackdrop?.classList.toggle("has-cover", Boolean(url));
    if (elements.cinemaBg) {
      if (url && elements.cinemaBg.src !== url) elements.cinemaBg.src = url;
      if (!url) elements.cinemaBg.removeAttribute("src");
    }
    void syncCoverPalette(url);
  }

  function setTrackCover(track, file) {
    if (track.coverUrl) URL.revokeObjectURL(track.coverUrl);
    track.coverUrl = URL.createObjectURL(file);
    if (track.id === state.currentId) renderCover(track);
  }

  function findAutomaticCover(track, files) {
    const directory = track.path.split("/").slice(0, -1).join("/").toLowerCase();
    return files.find((file) => pathStem(filePath(file)) === pathStem(track.path)) || files.find((file) => {
      const parts = filePath(file).replace(/\\/g, "/").split("/");
      const name = parts.pop().toLowerCase();
      return parts.join("/").toLowerCase() === directory && /^(cover|folder|front)[.]/.test(name);
    });
  }

  async function chooseCover() {
    const track = currentTrack();
    if (!track) return;
    if (!native) { coverInput.click(); return; }
    try {
      const selected = await native.dialog.open({
        multiple: false,
        filters: [{ name: "Cover image", extensions: ["jpg", "jpeg", "png", "webp"] }],
      });
      const sourcePath = Array.isArray(selected) ? selected[0] : selected;
      if (!sourcePath) return;
      await native.core.invoke("player_attach_cover", { trackId: track.id, sourcePath });
    } catch (error) {
      nativeError(error);
    }
  }

  function renderCurrent() {
    const track = currentTrack();
    const title = track ? track.title : "Ничего не играет";
    const artist = track ? (track.artist || "Неизвестный исполнитель") : "Добавьте музыку, чтобы начать";
    elements.miniTitle.textContent = title;
    elements.miniArtist.textContent = track ? artist : "Выберите музыку";
    elements.lyricsTitle.textContent = title;
    elements.lyricsArtist.textContent = artist;
    elements.findLyrics.disabled = !track || state.findingLyrics;
    elements.visualizerStrip.classList.toggle("is-empty", !track);
    document.title = track ? `${track.title} — slmr` : "slmr — веб-плеер";
    renderNowMeta();
    renderCover(track);
    renderLibrary();
    renderLyrics(true);
    updateProgress();
    updatePlaybackUI();
  }

  /* ---- Lyrics rendering ---- */
  function lyricOffset(track = currentTrack()) {
    if (!track) return 0;
    const value = Number(state.offsets[pathStem(track.path)]);
    return Number.isFinite(value) ? Math.max(-60_000, Math.min(60_000, value)) : 0;
  }

  function formatOffset(milliseconds) {
    const sign = milliseconds > 0 ? "+" : milliseconds < 0 ? "−" : "";
    const value = Math.abs(milliseconds / 1000).toLocaleString("ru-RU", {
      minimumFractionDigits: 1,
      maximumFractionDigits: 1,
    });
    return `${sign}${value} с`;
  }

  function renderOffset() {
    const track = currentTrack();
    const synced = Boolean(track?.lyrics?.synced);
    elements.offsetControl.hidden = !synced;
    if (synced) {
      elements.offsetReset.textContent = formatOffset(lyricOffset(track));
      elements.lyricsSourceBadge.textContent = track.lyrics.source || "LRC";
      elements.lyricsSourceBadge.hidden = false;
    }
  }

  function updateLyricsPadding() {
    const first = elements.lyricLines.firstElementChild;
    const last = elements.lyricLines.lastElementChild;
    if (!first || !last || elements.lyricLines.hidden) return;
    const height = elements.lyricsScroll.clientHeight;
    elements.lyricLines.style.paddingTop = `${Math.max(0, (height - first.clientHeight) / 2)}px`;
    elements.lyricLines.style.paddingBottom = `${Math.max(0, (height - last.clientHeight) / 2)}px`;
  }

  function centerLyricRow(row, behavior = "smooth") {
    const container = elements.lyricsScroll;
    if (!row || !container.clientHeight) return;
    updateLyricsPadding();
    const rowRect = row.getBoundingClientRect();
    const containerRect = container.getBoundingClientRect();
    const delta = rowRect.top + rowRect.height / 2 - containerRect.top - containerRect.height / 2;
    const maximum = Math.max(0, container.scrollHeight - container.clientHeight);
    const top = Math.max(0, Math.min(maximum, container.scrollTop + delta));
    container.scrollTo({ top, behavior: prefersReducedMotion() ? "instant" : behavior });
  }

  function centerActiveLyric() {
    centerLyricRow(elements.lyricLines.querySelector(".lyric-line.active"), "instant");
  }

  function renderLyrics(resetScroll = false) {
    const track = currentTrack();
    const lyrics = track?.lyrics;
    state.activeLyric = -2;
    elements.lyricLines.replaceChildren();
    elements.lyricsEmpty.hidden = Boolean(lyrics);
    elements.lyricLines.hidden = !lyrics;
    renderOffset();

    if (!lyrics) {
      const heading = elements.lyricsEmpty.querySelector("p");
      const hint = elements.lyricsEmpty.querySelector("span");
      heading.textContent = track ? "Текст пока не добавлен" : "Здесь появится текст песни";
      hint.textContent = track
        ? "Нажмите «Найти и скачать LRC» — плеер поищет синхронный текст в LRCLIB."
        : "Добавьте музыку: тексты .lrc подхватятся автоматически или нажмите «Найти и скачать LRC».";
      return;
    }

    const fragment = document.createDocumentFragment();
    lyrics.lines.forEach((line, index) => {
      const row = document.createElement(lyrics.synced ? "button" : "div");
      row.className = `lyric-line${lyrics.synced ? "" : " plain"}`;
      row.textContent = line.text || "♪";
      if (!line.text) row.classList.add("empty-line");
      if (lyrics.synced) {
        row.type = "button";
        row.dataset.lineIndex = String(index);
        row.title = `Перейти к ${formatTime(line.time / 1000)}`;
      }
      fragment.append(row);
    });
    elements.lyricLines.append(fragment);
    if (resetScroll) elements.lyricsScroll.scrollTop = 0;
    updateLyrics(true);
  }

  function updateLyrics(force = false) {
    const track = currentTrack();
    if (!track?.lyrics?.synced) return;
    const index = native
      ? audio.activeLine
      : activeLyricIndex(track.lyrics.lines, audio.currentTime * 1000, lyricOffset(track));
    if (!force && index === state.activeLyric) return;
    state.activeLyric = index;
    const rows = elements.lyricLines.querySelectorAll(".lyric-line");
    rows.forEach((row, rowIndex) => {
      row.classList.toggle("active", rowIndex === index);
      row.classList.toggle("past", rowIndex < index);
      if (rowIndex === index) row.setAttribute("aria-current", "true");
      else row.removeAttribute("aria-current");
    });
    if (rows[index]) centerLyricRow(rows[index], force ? "instant" : "smooth");
  }

  function changeLyricOffset(delta) {
    const track = currentTrack();
    if (!track?.lyrics?.synced) return;
    const key = pathStem(track.path);
    state.offsets[key] = Math.max(-60_000, Math.min(60_000, lyricOffset(track) + delta));
    renderOffset();
    updateLyrics(true);
    savePreferences();
  }

  /* ---- Progress, Volume, Media Session, Mobile Views ---- */
  function updateVisualizerPosition(track, current) {
    const canvas = elements.visualizerCanvas;
    const canSeek = Boolean(track) && Number.isFinite(audio.duration) && audio.duration > 0;
    const disabled = String(!canSeek);
    if (canvas.getAttribute("aria-disabled") !== disabled) {
      canvas.setAttribute("aria-disabled", disabled);
      canvas.tabIndex = canSeek ? 0 : -1;
      if (!canSeek) elements.vizPreview.hidden = true;
    }
    const percentage = canSeek ? Math.min(100, current / audio.duration * 100) : 0;
    const percentLabel = String(Math.round(percentage));
    if (canvas.getAttribute("aria-valuenow") !== percentLabel) {
      canvas.setAttribute("aria-valuenow", percentLabel);
    }
  }

  function updateProgress() {
    const track = currentTrack();
    const duration = Number.isFinite(audio.duration) ? audio.duration : track?.duration;
    const current = Number.isFinite(audio.currentTime) ? audio.currentTime : 0;
    elements.currentTime.textContent = formatTime(current);
    elements.duration.textContent = formatTime(duration);
    elements.seek.disabled = !track || !Number.isFinite(duration);
    if (!state.seeking) elements.seek.value = duration ? String(Math.round(current / duration * 1000)) : "0";
    updateVisualizerPosition(track, current);
    setRangeProgress(elements.seek, duration ? current / duration : 0);
    updateLyrics();
  }

  function progressLoop() {
    updateProgress();
    // В приложении прогресс и активную строку присылает Rust.
    if (!native && !audio.paused && !audio.ended) progressFrame = requestAnimationFrame(progressLoop);
  }

  function updatePlaybackUI() {
    const playing = !audio.paused && !audio.ended;
    document.body.classList.toggle("is-playing", playing);
    elements.playIcon.setAttribute("href", playing ? "#i-pause" : "#i-play");
    elements.play.setAttribute("aria-label", playing ? "Пауза" : "Играть");
    elements.shuffle.classList.toggle("active", state.shuffle);
    elements.shuffle.setAttribute("aria-pressed", String(state.shuffle));
    elements.repeat.classList.toggle("active", state.repeat !== "off");
    elements.repeat.setAttribute("aria-pressed", String(state.repeat !== "off"));
    elements.repeatBadge.hidden = state.repeat !== "one";
    const repeatNames = { off: "выключен", all: "вся очередь", one: "один трек" };
    elements.repeat.title = `Повтор: ${repeatNames[state.repeat]} (L)`;
    for (const [id, row] of queueRows) {
      const active = id === state.currentId;
      row.item.classList.toggle("active", active);
      row.number.textContent = active && playing ? "▶" : String(row.index + 1).padStart(2, "0");
      if (active) row.main.setAttribute("aria-current", "true");
      else row.main.removeAttribute("aria-current");
    }
    if ("mediaSession" in navigator) navigator.mediaSession.playbackState = playing ? "playing" : "paused";
  }

  function updateVolumeUI() {
    elements.volume.value = String(audio.volume);
    setRangeProgress(elements.volume, audio.volume);
    const muted = audio.muted || audio.volume === 0;
    elements.volumeIcon.setAttribute("href", muted ? "#i-mute" : "#i-volume");
    elements.mute.setAttribute("aria-label", muted ? "Включить звук" : "Выключить звук");
  }

  function setVolume(value) {
    audio.volume = Math.max(0, Math.min(1, value));
    audio.muted = audio.volume === 0;
    updateVolumeUI();
    savePreferences();
  }

  function seekBy(seconds) {
    if (!currentTrack() || !Number.isFinite(audio.duration)) return;
    audio.currentTime = Math.max(0, Math.min(audio.duration, audio.currentTime + seconds));
    updateProgress();
  }

  function updateMediaSession(track) {
    if (!("mediaSession" in navigator) || typeof MediaMetadata === "undefined") return;
    navigator.mediaSession.metadata = new MediaMetadata({
      title: track.title,
      artist: track.artist || "Неизвестный исполнитель",
      album: "slmr",
    });
  }

  function setMobileView(view, exitCinema = true) {
    const next = view === "lyrics" ? "lyrics" : "queue";
    document.body.dataset.mobileView = next;
    document.querySelectorAll("[data-view]").forEach((button) => {
      button.classList.toggle("active", button.dataset.view === next);
    });
    if (exitCinema && state.cinemaMode) void setCinemaMode(false);
    resizeVisualizer();
    centerActiveLyric();
  }

  async function fetchLyrics(track) {
    const controller = new AbortController();
    const timeout = window.setTimeout(() => controller.abort(), 12_000);
    try {
      const query = new URLSearchParams({ track_name: track.title, limit: "5" });
      if (track.artist) query.set("artist_name", track.artist);
      const response = await fetch(`https://lrclib.net/api/search?${query}`, { signal: controller.signal });
      if (!response.ok) throw new Error(`LRCLIB: ${response.status}`);
      const results = await response.json();
      const match = Array.isArray(results) && (results.find((item) => item.syncedLyrics) || results.find((item) => item.plainLyrics));
      if (!match) throw new Error("LRCLIB: no match");
      const raw = match.syncedLyrics || match.plainLyrics;
      return { raw, lyricsDocument: parseLyrics(raw) };
    } finally {
      window.clearTimeout(timeout);
    }
  }

  async function findLyricsOnline() {
    const track = currentTrack();
    if (!track || state.findingLyrics) return;
    if (native) {
      try {
        const snapshot = await native.core.invoke("player_find_lyrics");
        if (snapshot.currentId !== track.id || !snapshot.lyrics) return;
        notify(snapshot.lyrics.synced ? "Синхронный текст найден в LRCLIB" : "Найден текст без таймингов");
      } catch (error) {
        notify(`Текст не найден: ${error?.message || error}`, true);
      }
      return;
    }
    const requestId = ++lyricRequest;
    state.findingLyrics = true;
    elements.findLyrics.disabled = true;
    const label = elements.findLyrics.querySelector("span");
    label.textContent = "Ищем…";
    try {
      const { raw, lyricsDocument } = await fetchLyrics(track);
      const stillCurrent = currentTrack()?.id === track.id;
      if (requestId !== lyricRequest || !stillCurrent) return;
      track.lyrics = { ...lyricsDocument, raw, source: "LRCLIB" };
      renderLibrary();
      renderLyrics(true);
      renderNowMeta();
      notify(lyricsDocument.synced ? "Синхронный текст найден в LRCLIB" : "Найден текст без таймингов");
    } catch (error) {
      if (requestId === lyricRequest) {
        notify(error.name === "AbortError" ? "LRCLIB не ответил вовремя" : `Текст не найден: ${error.message}`, true);
      }
    } finally {
      if (requestId === lyricRequest) {
        state.findingLyrics = false;
        elements.findLyrics.disabled = !currentTrack();
        label.textContent = "Найти и скачать LRC";
      }
    }
  }

  /* ---- File drag and drop ---- */
  function readEntry(entry) {
    return new Promise((resolve, reject) => entry.file((file) => {
      droppedPaths.set(file, entry.fullPath.replace(/^\//, ""));
      resolve(file);
    }, reject));
  }

  async function readDirectory(entry) {
    const reader = entry.createReader();
    const entries = [];
    while (true) {
      const batch = await new Promise((resolve, reject) => reader.readEntries(resolve, reject));
      if (!batch.length) break;
      entries.push(...batch);
    }
    const files = await Promise.all(entries.map(readDroppedEntry));
    return files.flat();
  }

  async function readDroppedEntry(entry) {
    if (entry.isFile) return [await readEntry(entry)];
    if (entry.isDirectory) return readDirectory(entry);
    return [];
  }

  async function droppedFiles(dataTransfer) {
    const items = Array.from(dataTransfer.items || []);
    const entries = items
      .map((item) => item.webkitGetAsEntry?.())
      .filter(Boolean);
    if (!entries.length) return Array.from(dataTransfer.files || []);
    if (items.length === 1 && entries[0].isDirectory && items[0].getAsFileSystemHandle) {
      // Capture both APIs during the drop event; the data store is cleared afterwards.
      const handle = await items[0].getAsFileSystemHandle().catch(() => null);
      if (handle?.kind === "directory") {
        await rememberDirectory(handle);
        return null;
      }
    }
    const files = await Promise.all(entries.map(readDroppedEntry));
    return files.flat();
  }

  function bindVisualizerSeek() {
    const { visualizerCanvas: canvas, vizPreview: preview } = elements;
    let drag = null;
    function point(event) {
      const track = currentTrack();
      if (!event.isPrimary || !track || !Number.isFinite(audio.duration) || audio.duration <= 0) return;
      const rect = canvas.getBoundingClientRect();
      if (!rect.width) return;
      const x = Math.max(0, Math.min(rect.width, event.clientX - rect.left));
      const time = x / rect.width * audio.duration;
      const lines = track.lyrics?.synced ? track.lyrics.lines : null;
      const lyric = lines?.[activeLyricIndex(lines, time * 1000, lyricOffset(track))]?.text;
      preview.textContent = lyric ? `${formatTime(time)} · ${lyric}` : formatTime(time);
      preview.hidden = false;
      const half = preview.offsetWidth / 2;
      preview.style.left = `${Math.max(half, Math.min(rect.width - half, x))}px`;
      if (drag?.pointer === event.pointerId && drag.track === track) {
        audio.currentTime = time;
        updateProgress();
      }
    }
    canvas.addEventListener("pointerdown", (event) => {
      if (!event.isPrimary || event.button !== 0 || canvas.getAttribute("aria-disabled") !== "false") return;
      canvas.setPointerCapture(event.pointerId);
      drag = { pointer: event.pointerId, track: currentTrack() };
      point(event);
    });
    canvas.addEventListener("pointermove", point);
    canvas.addEventListener("pointerleave", () => { preview.hidden = true; });
    canvas.addEventListener("lostpointercapture", (event) => {
      if (drag?.pointer === event.pointerId) {
        drag = null;
        preview.hidden = true;
      }
    });
    audio.addEventListener("emptied", () => {
      drag = null;
      preview.hidden = true;
    });
    canvas.addEventListener("keydown", (event) => {
      // Left/right, Home and End already belong to the player's global shortcuts.
      if (!["ArrowUp", "ArrowDown"].includes(event.code)) return;
      event.preventDefault();
      event.stopPropagation();
      seekBy(event.code === "ArrowUp" ? 5 : -5);
    });
  }

  function updateSeekPreview(event) {
    if (!Number.isFinite(audio.duration)) {
      elements.seekPreview.hidden = true;
      return;
    }
    const rect = elements.seek.getBoundingClientRect();
    if (!rect.width) return;
    const ratio = Math.max(0, Math.min(1, (event.clientX - rect.left) / rect.width));
    elements.seekPreview.textContent = formatTime(ratio * audio.duration);
    const halfTooltip = 22;
    const x = Math.max(halfTooltip, Math.min(rect.width - halfTooltip, event.clientX - rect.left));
    elements.seekPreview.style.left = `${x}px`;
    elements.seekPreview.hidden = false;
  }

  function bindEvents() {
    const openFiles = () => native ? void importNativeDialog() : elements.fileInput.click();
    elements.addFiles.addEventListener("click", openFiles);
    elements.emptyAdd.addEventListener("click", openFiles);
    for (const button of coverButtons) button.addEventListener("click", () => void chooseCover());
    coverInput.addEventListener("change", () => {
      const track = currentTrack();
      if (track && coverInput.files[0]) setTrackCover(track, coverInput.files[0]);
      coverInput.value = "";
    });
    elements.addFolder.addEventListener("click", () => void chooseDirectory());
    $("#restore-folder").addEventListener("click", () => void restoreDirectory(true));
    $("#forget-folder").addEventListener("click", forgetDirectory);
    elements.fileInput.addEventListener("change", async () => {
      const files = Array.from(elements.fileInput.files || []);
      elements.fileInput.value = "";
      await addFiles(files);
    });
    elements.folderInput.addEventListener("change", async () => {
      const files = Array.from(elements.folderInput.files || []);
      elements.folderInput.value = "";
      await addFiles(files);
    });
    elements.metadataForm.addEventListener("submit", (event) => {
      event.preventDefault();
      void confirmMetadataDialog();
    });
    elements.metadataCancel.addEventListener("click", cancelMetadataDialog);
    elements.metadataClose.addEventListener("click", cancelMetadataDialog);
    elements.metadataDialog.addEventListener("click", (event) => {
      if (event.target === elements.metadataDialog) cancelMetadataDialog();
    });

    elements.play.addEventListener("click", togglePlayback);
    elements.next.addEventListener("click", () => void nextTrack(true));
    elements.previous.addEventListener("click", () => void previousTrack());
    elements.clearQueue.addEventListener("click", () => void clearQueue());
    elements.search.addEventListener("input", renderLibrary);
    elements.clearSearch.addEventListener("click", () => {
      elements.search.value = "";
      renderLibrary();
      elements.search.focus();
    });
    elements.trackList.addEventListener("click", (event) => {
      const target = event.target;
      const button = target instanceof Element ? target.closest("button") : null;
      const item = button?.closest(".track-item");
      if (!item || !elements.trackList.contains(item)) return;
      if (button.classList.contains("remove-track")) removeTrack(item.dataset.trackId);
      else if (button.classList.contains("track-main")) void selectTrack(item.dataset.trackId, true);
    });
    elements.findLyrics.addEventListener("click", () => void findLyricsOnline());
    elements.shuffle.addEventListener("click", () => {
      state.shuffle = !state.shuffle;
      updatePlaybackUI();
      savePreferences();
    });
    elements.repeat.addEventListener("click", () => {
      const modes = ["off", "all", "one"];
      state.repeat = modes[(modes.indexOf(state.repeat) + 1) % modes.length];
      audio.loop = state.repeat === "one";
      updatePlaybackUI();
      savePreferences();
    });
    elements.speedUp.addEventListener("click", () => setSpeedMode(SPEED_UP));
    elements.slowDown.addEventListener("click", () => setSpeedMode(SLOW_DOWN));
    elements.mute.addEventListener("click", () => {
      if (audio.volume === 0) setVolume(0.8);
      else audio.muted = !audio.muted;
      updateVolumeUI();
      savePreferences();
    });
    elements.volume.addEventListener("input", () => setVolume(Number(elements.volume.value)));
    elements.seek.addEventListener("input", () => {
      if (!Number.isFinite(audio.duration)) return;
      state.seeking = true;
      audio.currentTime = Number(elements.seek.value) / 1000 * audio.duration;
      updateProgress();
    });
    elements.seek.addEventListener("change", () => { state.seeking = false; });
    elements.seek.addEventListener("pointermove", updateSeekPreview);
    elements.seek.addEventListener("pointerleave", () => { elements.seekPreview.hidden = true; });
    elements.seek.addEventListener("blur", () => { elements.seekPreview.hidden = true; });

    elements.offsetDown.addEventListener("click", () => changeLyricOffset(-100));
    elements.offsetUp.addEventListener("click", () => changeLyricOffset(100));
    elements.offsetDownBig.addEventListener("click", () => changeLyricOffset(-1000));
    elements.offsetUpBig.addEventListener("click", () => changeLyricOffset(1000));
    elements.offsetReset.addEventListener("click", () => changeLyricOffset(-lyricOffset()));
    elements.lyricLines.addEventListener("click", (event) => {
      const row = event.target.closest("[data-line-index]");
      const track = currentTrack();
      if (!row || !track?.lyrics?.synced) return;
      const line = track.lyrics.lines[Number(row.dataset.lineIndex)];
      audio.currentTime = Math.max(0, (line.time + lyricOffset(track)) / 1000);
      updateProgress();
    });

    document.querySelectorAll("[data-view]").forEach((button) => {
      button.addEventListener("click", () => setMobileView(button.dataset.view));
    });
    document.querySelectorAll("[data-viz-mode]").forEach((button) => {
      button.addEventListener("click", () => setVisualizerMode(button.dataset.vizMode));
    });

    elements.fullscreenToggle.addEventListener("click", () => void setCinemaMode(!state.cinemaMode));
    elements.fullscreenExit.addEventListener("click", () => void setCinemaMode(false));
    document.addEventListener("fullscreenchange", () => {
      if (!document.fullscreenElement && state.cinemaMode) {
        state.cinemaMode = false;
        setCinemaUi(false);
        window.requestAnimationFrame(() => { resizeVisualizer(); centerActiveLyric(); });
      }
    });

    elements.fxToggle.addEventListener("click", () => setFxOpen(!state.fxOpen));
    elements.fxClose.addEventListener("click", () => setFxOpen(false));
    elements.fxReset.addEventListener("click", () => { resetFx(); notify("Аудио-эффекты сброшены"); });
    elements.fxReverb.addEventListener("click", () => toggleAudioEffect("reverb"));
    elements.fxReverbMix.addEventListener("input", () => {
      state.fx.reverbMix = Number(elements.fxReverbMix.value);
      applyAudioEffects();
      savePreferences();
    });
    elements.fxBass.addEventListener("click", () => toggleAudioEffect("bass"));
    elements.fxBassGain.addEventListener("input", () => {
      state.fx.bassGain = Number(elements.fxBassGain.value);
      applyAudioEffects();
      savePreferences();
    });
    elements.fxLofi.addEventListener("click", () => toggleAudioEffect("lofi"));
    elements.fxPan8d.addEventListener("click", () => toggleAudioEffect("pan8d"));
    elements.fxPresetSlowed.addEventListener("click", () => {
      const active = state.speed === SLOW_DOWN && state.fx.reverb;
      if (!active && !requireAudioEngine()) return;
      state.fx.reverb = !active;
      state.speed = active ? 1 : SLOW_DOWN;
      applyPlaybackRate();
      applyAudioEffects();
      savePreferences();
    });

    window.addEventListener("resize", () => { resizeVisualizer(); centerActiveLyric(); });

    audio.addEventListener("loadedmetadata", () => {
      const track = currentTrack();
      if (track) {
        track.duration = audio.duration;
        recordTrackDuration(track, audio.duration);
        updateTrackDuration(track);
      }
      updateProgress();
    });
    audio.addEventListener("timeupdate", updateProgress);
    audio.addEventListener("play", () => {
      updatePlaybackUI();
      cancelAnimationFrame(progressFrame);
      progressFrame = requestAnimationFrame(progressLoop);
      startVisualizerLoop();
    });
    audio.addEventListener("pause", () => {
      cancelAnimationFrame(progressFrame);
      cancelAnimationFrame(visualizerFrame);
      updatePlaybackUI();
      updateProgress();
      drawVisualizerFrame();
    });
    audio.addEventListener("ended", () => {
      if (state.repeat === "one") {
        audio.currentTime = 0;
        void playAudio();
      } else {
        void nextTrack(false);
      }
    });
    audio.addEventListener("error", () => {
      const track = currentTrack();
      if (!track) return;
      track.error = true;
      renderLibrary();
      notify(`Не удалось открыть «${track.title}». Возможно, формат не поддерживается браузером.`, true);
    });

    document.addEventListener("dragenter", (event) => {
      if (!Array.from(event.dataTransfer?.types || []).includes("Files")) return;
      event.preventDefault();
      dragDepth += 1;
      elements.dropOverlay.hidden = false;
    });
    document.addEventListener("dragover", (event) => {
      if (Array.from(event.dataTransfer?.types || []).includes("Files")) event.preventDefault();
    });
    document.addEventListener("dragleave", (event) => {
      if (!Array.from(event.dataTransfer?.types || []).includes("Files")) return;
      dragDepth = Math.max(0, dragDepth - 1);
      if (!dragDepth) elements.dropOverlay.hidden = true;
    });
    document.addEventListener("drop", async (event) => {
      if (!Array.from(event.dataTransfer?.types || []).includes("Files")) return;
      event.preventDefault();
      dragDepth = 0;
      elements.dropOverlay.hidden = true;
      if (native || metadataDialog) return;
      try {
        const files = await droppedFiles(event.dataTransfer);
        if (files) await addFiles(files);
      } catch {
        notify("Не удалось прочитать перетащенные файлы", true);
      }
    });

    document.addEventListener("keydown", (event) => {
      const target = event.target;
      if (metadataDialog) {
        if (event.key === "Escape") {
          event.preventDefault();
          cancelMetadataDialog();
        } else if (event.key === "Tab") {
          trapMetadataFocus(event);
        }
        return;
      }
      if (!elements.appearance.hidden) {
        if (event.key === "Escape") {
          event.preventDefault();
          setAppearanceOpen(false, true);
        }
        return;
      }
      const editing = target instanceof HTMLElement && (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName));
      if (editing) {
        if (event.key === "Escape") {
          if (target === elements.search) {
            elements.search.value = "";
            renderLibrary();
          }
          target.blur();
        }
        return;
      }
      if (event.key === "Escape") {
        if (state.cinemaMode) { event.preventDefault(); void setCinemaMode(false); return; }
        if (state.fxOpen) { setFxOpen(false); return; }
      }
      if (event.code === "Space" && target.closest("button")) return;
      const actions = {
        Space: togglePlayback,
        KeyN: () => void nextTrack(true),
        KeyP: () => void previousTrack(),
        KeyM: () => elements.mute.click(),
        KeyL: () => elements.repeat.click(),
        KeyR: () => { if (currentTrack()) audio.currentTime = 0; },
        KeyF: () => void setCinemaMode(!state.cinemaMode),
        KeyE: () => setFxOpen(!state.fxOpen),
        ArrowLeft: () => seekBy(-5),
        ArrowRight: () => seekBy(5),
        ArrowUp: () => setVolume(audio.volume + 0.05),
        ArrowDown: () => setVolume(audio.volume - 0.05),
        Home: () => { if (currentTrack()) audio.currentTime = 0; },
        End: () => { if (Number.isFinite(audio.duration)) audio.currentTime = audio.duration; },
        Comma: () => changeLyricOffset(event.shiftKey ? -1000 : -100),
        Period: () => changeLyricOffset(event.shiftKey ? 1000 : 100),
      };
      if (/^Digit[1-9]$/.test(event.code)) {
        event.preventDefault();
        if (Number.isFinite(audio.duration)) audio.currentTime = audio.duration * Number(event.code.slice(-1)) / 10;
      } else if (event.key === "/") {
        event.preventDefault();
        setMobileView("queue");
        elements.search.focus();
      } else if (actions[event.code]) {
        event.preventDefault();
        actions[event.code]();
      }
    });

    window.addEventListener("beforeunload", () => {
      for (const track of state.tracks) {
        if (!track.remote && track.url) URL.revokeObjectURL(track.url);
        if (track.coverUrl) URL.revokeObjectURL(track.coverUrl);
      }
    });
  }

  /* ---- Custom window chrome and media session ---- */
  function bindWindowControls() {
    const appWindow = window.__TAURI__?.window?.getCurrentWindow?.();
    if (!appWindow) return;
    document.body.classList.add("desktop-window");
    $("#window-controls").hidden = false;
    $("#window-minimize").addEventListener("click", () => void appWindow.minimize());
    $("#window-maximize").addEventListener("click", () => void appWindow.toggleMaximize());
    $("#window-close").addEventListener("click", () => void appWindow.close());

    $("#topbar").addEventListener("mousedown", (event) => {
      if (event.buttons !== 1 || event.target.closest("button, input")) return;
      event.preventDefault();
      if (event.detail === 2) void appWindow.toggleMaximize();
      else void appWindow.startDragging();
    });

    async function syncWindowState() {
      const maximized = await appWindow.isMaximized();
      document.body.classList.toggle("maximized", maximized);
      $("#window-maximize-icon").setAttribute("href", maximized ? "#i-restore" : "#i-maximize");
    }
    window.addEventListener("resize", () => void syncWindowState());
    void syncWindowState();

    document.querySelectorAll("[data-resize-direction]").forEach((handle) => {
      handle.addEventListener("mousedown", (event) => {
        if (event.buttons !== 1) return;
        event.preventDefault();
        void appWindow.startResizeDragging(handle.dataset.resizeDirection);
      });
    });
  }

  function bindMediaSession() {
    if (!("mediaSession" in navigator)) return;
    const handlers = {
      play: () => void playAudio(),
      pause: () => audio.pause(),
      previoustrack: () => void previousTrack(),
      nexttrack: () => void nextTrack(true),
      seekbackward: (details) => seekBy(-(details.seekOffset || 10)),
      seekforward: (details) => seekBy(details.seekOffset || 10),
      seekto: (details) => {
        if (details.seekTime != null && Number.isFinite(audio.duration)) {
          audio.currentTime = Math.max(0, Math.min(audio.duration, details.seekTime));
        }
      },
    };
    for (const [action, handler] of Object.entries(handlers)) {
      try {
        navigator.mediaSession.setActionHandler(action, handler);
      } catch {
        // Некоторые браузеры поддерживают не все системные действия.
      }
    }
  }

  function bindLaunchMotion() {
    // Clear the startup styles before tabs or fullscreen can show a panel again.
    const events = ["keydown", "click", "dragenter", "change"];
    function finish() {
      document.body.classList.remove("launching");
      for (const type of events) document.removeEventListener(type, finish, true);
    }
    const launch = document.getAnimations().filter((animation) => animation.animationName?.startsWith("launch-"));
    if (!launch.length) return finish();
    for (const type of events) document.addEventListener(type, finish, true);
    Promise.allSettled(launch.map((animation) => animation.finished)).then(finish);
  }

  const savedVolume = Number(preferences.volume);
  audio.volume = Number.isFinite(savedVolume) ? Math.max(0, Math.min(1, savedVolume)) : 0.8;
  applyPlaybackRate();
  audio.loop = state.repeat === "one";
  updateVolumeUI();
  bindAppearance();
  bindVisualizerSeek();
  bindEvents();
  bindWindowControls();
  bindMediaSession();
  setVisualizerMode(state.visualizerMode);
  renderCurrent();
  bindLaunchMotion();
  if (native) {
    void connectNativePlayer();
  } else if (typeof window.showDirectoryPicker === "function") {
    void restoreDirectory();
  }
})();
