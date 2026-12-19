/* Автономный браузерный плеер. Локальные файлы, Web Audio FX, визуализатор и SoundCloud. */
(() => {
  "use strict";

  const {
    activeLyricIndex, soundCloudSearchUrl, extension,
    filterSoundCloudResults, formatCompactCount, formatTime, formatTotalDuration,
    hasAudioExtension, nameStem, normalizeSoundCloudFilters, parseLyrics,
    parseSoundCloudUrl, pathStem, trackCountLabel, trackInfoFromPath,
  } = window.SlmrCore;

  const $ = (selector) => document.querySelector(selector);
  const audio = $("#audio");
  const elements = {
    appearance: $("#appearance"), appearanceToggle: $("#appearance-toggle"), motion: $("#motion"),
    vizPosition: $(".viz-position"), vizPreview: $("#viz-preview"),
    addFiles: $("#add-files"), addFolder: $("#add-folder"), addLyrics: $("#add-lyrics"),
    clearQueue: $("#clear-queue"), clearSearch: $("#clear-search"), currentTime: $("#current-time"),
    downloadLyrics: $("#download-lyrics"), dropOverlay: $("#drop-overlay"), duration: $("#duration"),
    emptyAdd: $("#empty-add"), emptySoundCloud: $("#empty-soundcloud"), fileInput: $("#file-input"),
    findLyrics: $("#find-lyrics"), folderInput: $("#folder-input"), fullscreenExit: $("#fullscreen-exit"),
    fullscreenIcon: $("#fullscreen-icon"), fullscreenToggle: $("#fullscreen-toggle"),
    fxBass: $("#fx-bass"), fxBassGain: $("#fx-bass-gain"), fxBassValue: $("#fx-bass-value"),
    fxClose: $("#fx-close"), fxCount: $("#fx-count"), fxLofi: $("#fx-lofi"), fxPan8d: $("#fx-pan8d"),
    fxPopover: $("#fx-popover"), fxPresetSlowed: $("#fx-preset-slowed"), fxPresetState: $("#fx-preset-state"),
    fxReset: $("#fx-reset"), fxReverb: $("#fx-reverb"), fxReverbMix: $("#fx-reverb-mix"),
    fxReverbValue: $("#fx-reverb-value"), fxToggle: $("#fx-toggle"),
    libraryEmpty: $("#library-empty"), lyricLines: $("#lyrics-lines"), lyricsArtist: $("#lyrics-track-artist"),
    lyricsEmpty: $("#lyrics-empty"), lyricsInput: $("#lyrics-input"), lyricsScroll: $("#lyrics-scroll"),
    lyricsSourceBadge: $("#lyrics-source-badge"), lyricsTitle: $("#lyrics-track-title"),
    miniArtist: $("#mini-artist"), miniTitle: $("#mini-title"), mute: $("#mute"), next: $("#next"),
    noResults: $("#no-results"), nowFormatBadge: $("#now-format-badge"), nowFxBadge: $("#now-fx-badge"),
    nowLyricsBadge: $("#now-lyrics-badge"), nowMeta: $("#now-meta"), nowRateBadge: $("#now-rate-badge"),
    offsetControl: $("#offset-control"), offsetDown: $("#offset-down"), offsetDownBig: $("#offset-down-big"),
    offsetReset: $("#offset-reset"), offsetUp: $("#offset-up"), offsetUpBig: $("#offset-up-big"),
    pitch: $("#pitch"), play: $("#play"), playIcon: $("#play-icon"), previous: $("#previous"),
    queueDuration: $("#queue-duration"), repeat: $("#repeat"), repeatBadge: $("#repeat-badge"),
    scBackDiscover: $("#sc-back-discover"), scClearRecent: $("#sc-clear-recent"),
    scConfigPanel: $("#sc-config-panel"), scConfigToggle: $("#sc-config-toggle"),
    scDiscover: $("#sc-discover"), scEmptyResults: $("#sc-empty-results"),
    scEndpointInput: $("#sc-endpoint-input"), scEndpointReset: $("#sc-endpoint-reset"),
    scEndpointSave: $("#sc-endpoint-save"), scLoading: $("#sc-loading"), scModeLabel: $("#sc-mode-label"),
    scPresets: $("#sc-presets"), scPlayer: $("#sc-player"), scEmbed: $("#sc-embed"),
    scRecentBlock: $("#sc-recent-block"), scRecentList: $("#sc-recent-list"),
    scResetFilters: $("#sc-reset-filters"), scResultsList: $("#sc-results-list"),
    scResultsMeta: $("#sc-results-meta"), scResultsWrap: $("#sc-results-wrap"),
    scSearchClear: $("#sc-search-clear"), scSearchForm: $("#sc-search-form"),
    scSearchInput: $("#sc-search-input"), scStatusPill: $("#sc-status-pill"),
    scUrlHint: $("#sc-url-hint"), scUrlHintText: $("#sc-url-hint-text"),
    search: $("#search-input"), searchInSoundCloud: $("#search-in-soundcloud"),
    seek: $("#seek"), seekPreview: $("#seek-preview"), seekWrap: $("#seek-wrap"),
    shuffle: $("#shuffle"), slowDown: $("#slow-down"), speedUp: $("#speed-up"),
    tabLyrics: $("#tab-lyrics"), tabSoundCloud: $("#tab-soundcloud"),
    toast: $("#toast"), trackCount: $("#track-count"), trackList: $("#track-list"),
    visualizerCanvas: $("#visualizer-canvas"), visualizerStrip: $("#visualizer-strip"),
    volume: $("#volume"), volumeIcon: $("#volume-icon"),
  };

  // Deliberate build-time off switch, not a preference or an injected provider flag.
  // Keep the implementation dormant while SoundCloud streaming is in development.
  const SOUNDCLOUD_ENABLED = false;
  const STORAGE_KEY = "slmr-web-settings-v1";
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
  let scRequest = 0;
  let scController = null;
  let scCustomAdapter = null;
  let cinemaTransition = Promise.resolve();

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
  const sizes = [...elements.appearance.querySelectorAll("[data-size]")];
  let signalColor;
  let trackMotion;
  const preferences = readPreferences();
  const savedFx = preferences.fx && typeof preferences.fx === "object" ? preferences.fx : {};
  const state = {
    palette: palettes.some(button => button.dataset.palette === preferences.palette) ? preferences.palette : "mono",
    lyricSize: sizes.some(button => button.dataset.size === preferences.lyricSize) ? preferences.lyricSize : "normal",
    animations: preferences.animations !== false,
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
    stage: "lyrics",
    cinemaMode: false,
    fxOpen: false,
    fx: {
      reverb: Boolean(savedFx.reverb),
      reverbMix: Number.isFinite(Number(savedFx.reverbMix)) ? Math.max(0.1, Math.min(0.8, Number(savedFx.reverbMix))) : 0.42,
      bass: Boolean(savedFx.bass),
      bassGain: Number.isFinite(Number(savedFx.bassGain)) ? Math.max(2, Math.min(12, Number(savedFx.bassGain))) : 6,
      lofi: Boolean(savedFx.lofi),
      pan8d: Boolean(savedFx.pan8d),
    },
    scEndpoint: SOUNDCLOUD_ENABLED && typeof preferences.scEndpoint === "string" ? preferences.scEndpoint.trim() : "",
    scRecent: SOUNDCLOUD_ENABLED && Array.isArray(preferences.scRecent)
      ? preferences.scRecent.filter((item) => typeof item === "string" && item.trim()).slice(0, 8)
      : [],
    scFilters: normalizeSoundCloudFilters({}),
    scQuery: "",
    scRawResults: [],
    scVisibleResults: [],
    scSearched: false,
    seeking: false,
    findingLyrics: false,
  };

  function savePreferences() {
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify({
        palette: state.palette,
        lyricSize: state.lyricSize,
        animations: state.animations,
        volume: audio.volume,
        shuffle: state.shuffle,
        repeat: state.repeat,
        speed: state.speed,
        offsets: state.offsets,
        visualizerMode: state.visualizerMode,
        fx: state.fx,
        scEndpoint: SOUNDCLOUD_ENABLED ? state.scEndpoint : preferences.scEndpoint,
        scRecent: SOUNDCLOUD_ENABLED ? state.scRecent : preferences.scRecent,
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

  function createReverbImpulse(ctx, seconds = 2.4, decay = 2.8) {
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
      audioEngine.dryGain.gain.setTargetAtTime(fx.reverb ? (1 - fx.reverbMix * 0.42) : 1, now, 0.04);
      audioEngine.wetGain.gain.setTargetAtTime(fx.reverb ? fx.reverbMix : 0, now, 0.04);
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

  function applyAppearance() {
    const root = document.documentElement;
    root.dataset.palette = state.palette;
    root.dataset.lyrics = state.lyricSize;
    root.classList.toggle("still", !state.animations);
    for (const button of palettes) {
      button.setAttribute("aria-pressed", String(button.dataset.palette === state.palette));
    }
    for (const button of sizes) {
      button.setAttribute("aria-pressed", String(button.dataset.size === state.lyricSize));
    }
    elements.motion.disabled = reducedMotion.matches;
    elements.motion.textContent = reducedMotion.matches ? "Анимации отключены в системе" : "Анимации";
    elements.motion.setAttribute("aria-checked", String(!prefersReducedMotion()));
    if (prefersReducedMotion()) trackMotion?.cancel();
    const styles = getComputedStyle(root);
    signalColor = styles.getPropertyValue("--accent").trim();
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
    appearanceToggle.addEventListener("click", () => setAppearanceOpen(appearance.hidden));
    $("#appearance-close").addEventListener("click", () => setAppearanceOpen(false, true));
    appearance.addEventListener("click", (event) => {
      const button = event.target.closest("button");
      if (button === motion) state.animations = !state.animations;
      else if (button?.dataset.palette) state.palette = button.dataset.palette;
      else if (button?.dataset.size) state.lyricSize = button.dataset.size;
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
      const barCount = Math.min(cinema ? 64 : 48, Math.max(1, Math.floor(width / 4)), audioEngine.peaks.length);
      const gap = Math.max(2, Math.round(width * 0.004));
      const barWidth = Math.max(2, (width - gap * (barCount - 1)) / barCount);
      const baseline = cinema ? Math.round(height * 0.7) : height - 3;

      if (playing && !reduced && audioEngine.initialized && audioEngine.analyser) {
        audioEngine.analyser.getByteFrequencyData(audioEngine.freqData);
      }

      ctx.fillStyle = signalColor;
      ctx.globalAlpha = 0.12;
      ctx.fillRect(0, baseline, width, 1);

      const now = performance.now() / 1000;
      for (let index = 0; index < barCount; index += 1) {
        let level = 0.04;
        if (playing && !reduced) {
          if (audioEngine.initialized && audioEngine.freqData) {
            const bin = Math.min(audioEngine.freqData.length - 1, Math.floor(index * (audioEngine.freqData.length * 0.72 / barCount)));
            const measured = (audioEngine.freqData[bin] || 0) / 255;
            const subtleIdle = 0.05 + 0.04 * Math.abs(Math.sin(now * 2.2 + index * 0.35));
            level = Math.max(measured, subtleIdle);
          } else {
            level = 0.08 + 0.22 * Math.abs(Math.sin(now * 3.1 + index * 0.42));
          }
        }

        const prevPeak = audioEngine.peaks[index] || 0;
        const peak = level > prevPeak ? level : Math.max(level, prevPeak - 0.014);
        audioEngine.peaks[index] = peak;

        const maxBarH = Math.max(4, baseline - 5);
        const barH = Math.max(2, Math.round(level * maxBarH));
        const x = Math.round(index * (barWidth + gap));
        const y = baseline - barH;

        ctx.globalAlpha = 0.55 + level * 0.45;
        ctx.fillRect(x, y, Math.max(2, Math.floor(barWidth)), barH);

        if (playing && !reduced && peak > 0.07) {
          const peakY = Math.max(1, baseline - Math.round(peak * maxBarH) - 3);
          ctx.globalAlpha = 0.85;
          ctx.fillRect(x, peakY, Math.max(2, Math.floor(barWidth)), 2);
        }

        if (cinema) {
          const mirrorH = Math.max(1, Math.round(barH * 0.32));
          ctx.globalAlpha = 0.16;
          ctx.fillRect(x, baseline + 2, Math.max(2, Math.floor(barWidth)), mirrorH);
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

  /* ---- Stage & Cinema Fullscreen ---- */
  function setStage(stage) {
    state.stage = SOUNDCLOUD_ENABLED && stage === "soundcloud" ? "soundcloud" : "lyrics";
    document.body.dataset.stage = state.stage;
    elements.tabLyrics.classList.toggle("active", state.stage === "lyrics");
    elements.tabLyrics.setAttribute("aria-selected", String(state.stage === "lyrics"));
    elements.tabSoundCloud.classList.toggle("active", state.stage === "soundcloud");
    elements.tabSoundCloud.setAttribute("aria-selected", String(state.stage === "soundcloud"));
    if (state.stage === "lyrics") {
      resizeVisualizer();
      centerActiveLyric();
    } else if (state.cinemaMode) {
      void setCinemaMode(false);
    }
  }

  async function setCinemaMode(enabled) {
    const next = Boolean(enabled);
    if (state.cinemaMode === next) return;
    state.cinemaMode = next;
    if (next && state.stage !== "lyrics") setStage("lyrics");
    document.body.classList.toggle("cinema-mode", next);
    elements.fullscreenExit.hidden = !next;
    elements.fullscreenToggle.classList.toggle("active", next);
    elements.fullscreenToggle.setAttribute("aria-pressed", String(next));
    elements.fullscreenToggle.title = next ? "Выйти из полноэкранного режима" : "Полноэкранный режим";
    elements.fullscreenIcon.setAttribute("href", next ? "#i-fullscreen-exit" : "#i-fullscreen");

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
    elements.findLyrics.querySelector("span").textContent = "Найти текст";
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

  async function loadDirectory(handle, revision) {
    try {
      const files = await directoryFiles(handle);
      if (revision !== directoryRevision) return;
      directoryUI();
      await addFiles(files, () => revision === directoryRevision);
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
      if (permission === "granted") await loadDirectory(handle, revision);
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

  async function chooseDirectory() {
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

  async function addFiles(fileList, isCurrent = () => true) {
    const files = Array.from(fileList || []);
    const lyricFiles = files.filter((file) => ["lrc", "txt"].includes(extension(file.name)));
    const audioFiles = files.filter((file) => hasAudioExtension(file.name));
    let addedLyrics = 0;
    let addedTracks = 0;
    let duplicates = 0;

    for (const file of lyricFiles) {
      try {
        await registerLyricsFile(file, isCurrent);
        if (!isCurrent()) return;
        addedLyrics += 1;
      } catch {
        notify(`Не удалось прочитать текст: ${file.name}`, true);
      }
    }

    if (!isCurrent()) return;
    for (const file of audioFiles) {
      const path = filePath(file);
      const identity = `${path.toLowerCase()}:${file.size}:${file.lastModified}`;
      if (state.trackKeys.has(identity)) {
        duplicates += 1;
        continue;
      }
      const info = trackInfoFromPath(file.name);
      const track = {
        id: `track-${Date.now()}-${trackSequence += 1}`,
        identity,
        file,
        path,
        url: URL.createObjectURL(file),
        title: info.title || file.name,
        artist: info.artist,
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
    }

    if (!state.currentId && state.tracks.length) {
      await selectTrack(state.tracks[0].id, false, false);
    } else {
      renderLibrary();
      renderLyrics();
    }

    if (addedTracks) notify(`Добавлено треков: ${addedTracks}${addedLyrics ? ` · текстов: ${addedLyrics}` : ""}`);
    else if (addedLyrics) notify(addedLyrics === 1 ? "Текст добавлен" : `Добавлено текстов: ${addedLyrics}`);
    else if (duplicates) notify("Эти треки уже есть в очереди");
    else if (files.length) notify("Поддерживаемые аудиофайлы не найдены", true);
  }

  async function addRemoteSoundCloudTrack(item, shouldPlay = false) {
    if (!SOUNDCLOUD_ENABLED) return;
    if (!item || !item.streamUrl) return;
    const identity = `sc:${item.permalinkUrl || item.id}`;
    const existing = state.tracks.find((track) => track.identity === identity);
    if (existing) {
      if (shouldPlay) await selectTrack(existing.id, true);
      else notify("Этот трек уже в очереди");
      return;
    }
    const track = {
      id: `track-${Date.now()}-${trackSequence += 1}`,
      identity,
      file: null,
      path: `${item.title} (${item.artist}).mp3`,
      url: item.streamUrl,
      title: item.title,
      artist: item.artist,
      duration: Number.isFinite(Number(item.duration)) ? Number(item.duration) : Number.NaN,
      countedDuration: 0,
      lyrics: null,
      error: false,
      remote: true,
      source: "SOUNDCLOUD",
      permalinkUrl: item.permalinkUrl || "",
    };
    state.trackKeys.add(identity);
    state.tracks.push(track);
    state.tracksById.set(track.id, track);
    recordTrackDuration(track, track.duration);
    if (shouldPlay || !state.currentId) {
      setStage("lyrics");
      await selectTrack(track.id, shouldPlay);
    } else {
      renderLibrary();
    }
    notify(`Добавлено из SoundCloud: «${track.title}»`);
  }

  async function selectTrack(id, shouldPlay = true, switchMobileView = true) {
    const track = state.tracksById.get(id);
    if (!track) return;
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
    trackMotion?.cancel();
    if (!prefersReducedMotion()) {
      trackMotion = $(".now-copy").animate([
        { opacity: 0.3, transform: "translateY(6px)" },
        { opacity: 1, transform: "none" },
      ], { duration: 220, easing: "ease-out" });
    }
    updateMediaSession(track);
    if (switchMobileView && shouldPlay) setMobileView("lyrics");
    if (shouldPlay) await playAudio();
  }

  async function playAudio() {
    if (!state.tracks.length) {
      notify("Сначала добавьте музыку");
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
    if (audio.currentTime > 3) {
      audio.currentTime = 0;
      return;
    }
    const currentIndex = Math.max(0, state.tracks.findIndex((track) => track.id === state.currentId));
    const previousIndex = (currentIndex - 1 + state.tracks.length) % state.tracks.length;
    await selectTrack(state.tracks[previousIndex].id, true);
  }

  function removeTrack(id) {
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

    if (wasCurrent && state.tracks.length) {
      const next = state.tracks[Math.min(index, state.tracks.length - 1)];
      void selectTrack(next.id, false, false);
    } else {
      renderCurrent();
    }
  }

  function clearQueue() {
    forgetDirectory();
    cancelLyricRequest();
    audio.pause();
    audio.removeAttribute("src");
    audio.load();
    for (const track of state.tracks) {
      if (!track.remote && track.url) URL.revokeObjectURL(track.url);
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
    const savedVisible = SOUNDCLOUD_ENABLED && renderSavedStreams(query);
    elements.libraryEmpty.hidden = state.tracks.length > 0 || savedStreams.length > 0;
    elements.trackList.hidden = !state.tracks.length || !visible.length;
    elements.noResults.hidden = (!state.tracks.length && !savedStreams.length) || visible.length > 0 || savedVisible;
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

  function renderCurrent() {
    const track = currentTrack();
    const title = track ? track.title : "Ничего не играет";
    const artist = track ? (track.artist || "Неизвестный исполнитель") : "Добавьте музыку, чтобы начать";
    elements.miniTitle.textContent = title;
    elements.miniArtist.textContent = track ? artist : "Выберите музыку";
    elements.lyricsTitle.textContent = title;
    elements.lyricsArtist.textContent = artist;
    elements.findLyrics.disabled = !track || state.findingLyrics;
    elements.addLyrics.disabled = !track;
    document.title = track ? `${track.title} — slmr` : "slmr — веб-плеер";
    renderNowMeta();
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
    elements.downloadLyrics.disabled = !lyrics;
    elements.downloadLyrics.querySelector("span").textContent = lyrics && !lyrics.synced ? "Скачать TXT" : "Скачать LRC";
    renderOffset();

    if (!lyrics) {
      const heading = elements.lyricsEmpty.querySelector("p");
      const hint = elements.lyricsEmpty.querySelector("span");
      heading.textContent = track ? "Текст пока не добавлен" : "Здесь появится текст песни";
      hint.textContent = track
        ? "Выберите .lrc или .txt с тем же именем, что у трека, либо найдите текст в LRCLIB."
        : "Добавьте .lrc вместе с музыкой или найдите текст в LRCLIB.";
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
    const index = activeLyricIndex(track.lyrics.lines, audio.currentTime * 1000, lyricOffset(track));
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
    const position = elements.vizPosition;
    if (position.hidden !== !canSeek) {
      position.hidden = !canSeek;
      canvas.setAttribute("aria-disabled", String(!canSeek));
      canvas.tabIndex = canSeek ? 0 : -1;
      if (!canSeek) elements.vizPreview.hidden = true;
    }
    const percentage = canSeek ? Math.min(100, current / audio.duration * 100) : 0;
    if (canSeek && state.visualizerMode !== "off") position.style.left = `${percentage}%`;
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
    if (!audio.paused && !audio.ended) progressFrame = requestAnimationFrame(progressLoop);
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

  function setMobileView(view) {
    if (!SOUNDCLOUD_ENABLED && view === "soundcloud") return;
    document.body.dataset.mobileView = view;
    document.querySelectorAll("[data-view]").forEach((button) => {
      button.classList.toggle("active", button.dataset.view === view);
    });
    if (view === "soundcloud") setStage("soundcloud");
    else if (view === "lyrics") setStage("lyrics");
    if (state.cinemaMode) void setCinemaMode(false);
    resizeVisualizer();
    centerActiveLyric();
  }

  function openSoundCloudSearch(query = "") {
    if (!SOUNDCLOUD_ENABLED) return;
    setStage("soundcloud");
    if (window.matchMedia && window.matchMedia("(max-width: 720px)").matches) {
      document.body.dataset.mobileView = "soundcloud";
      document.querySelectorAll("[data-view]").forEach((button) => {
        button.classList.toggle("active", button.dataset.view === "soundcloud");
      });
    }
    if (query.trim()) {
      elements.scSearchInput.value = query.trim();
      updateScUrlHint();
      void runSoundCloudSearch();
    } else {
      elements.scSearchInput.focus();
    }
  }

  async function attachExplicitLyrics(file) {
    const track = currentTrack();
    if (!track || !file) return;
    cancelLyricRequest();
    try {
      const lyricsDocument = await registerLyricsFile(file);
      track.lyrics = lyricsDocument;
      state.activeLyric = -2;
      renderLibrary();
      renderLyrics(true);
      renderNowMeta();
      notify(`Текст привязан к «${track.title}»`);
    } catch {
      notify("Не удалось прочитать файл текста", true);
    }
  }

  function lyricsDownloadText(lyrics) {
    if (typeof lyrics.raw === "string") return lyrics.raw;
    if (!lyrics.synced) return lyrics.lines.map((line) => line.text).join("\n");
    return lyrics.lines.map((line) => {
      const hundredths = Math.max(0, Math.round(line.time / 10));
      const minutes = Math.floor(hundredths / 6000);
      const seconds = Math.floor(hundredths / 100) % 60;
      const fraction = hundredths % 100;
      const timestamp = `${String(minutes).padStart(2, "0")}:${String(seconds).padStart(2, "0")}.${String(fraction).padStart(2, "0")}`;
      return `[${timestamp}]${line.text}`;
    }).join("\n");
  }

  function lyricsDownloadName(track) {
    const original = track.file?.name || track.title || "lyrics";
    const withoutExtension = original.replace(/\.[^.]+$/, "");
    const base = withoutExtension.replace(/[<>:"/\\|?*]/g, "_").replace(/[. ]+$/, "") || "lyrics";
    return `${base}.${track.lyrics.synced ? "lrc" : "txt"}`;
  }

  async function downloadCurrentLyrics() {
    const track = currentTrack();
    if (!track?.lyrics) return;
    const contents = lyricsDownloadText(track.lyrics);
    const fileName = lyricsDownloadName(track);
    const extension = track.lyrics.synced ? "lrc" : "txt";
    elements.downloadLyrics.disabled = true;
    try {
      const tauri = window.__TAURI__;
      if (tauri?.dialog?.save && tauri?.core?.invoke) {
        const path = await tauri.dialog.save({
          defaultPath: fileName,
          filters: [{ name: "Текст песни", extensions: [extension] }],
        });
        if (!path) return;
        await tauri.core.invoke("save_lyrics", { path, contents });
        notify(`Текст сохранён: ${path}`);
        return;
      }

      const url = URL.createObjectURL(new Blob([contents], { type: "text/plain;charset=utf-8" }));
      const link = document.createElement("a");
      link.href = url;
      link.download = fileName;
      document.body.append(link);
      link.click();
      link.remove();
      window.setTimeout(() => URL.revokeObjectURL(url), 1000);
      notify(`Скачивание: ${fileName}`);
    } catch (error) {
      notify(`Не удалось сохранить текст: ${error.message || error}`, true);
    } finally {
      elements.downloadLyrics.disabled = !currentTrack()?.lyrics;
    }
  }

  async function findLyricsOnline() {
    const track = currentTrack();
    if (!track || state.findingLyrics) return;
    const requestId = ++lyricRequest;
    state.findingLyrics = true;
    elements.findLyrics.disabled = true;
    const label = elements.findLyrics.querySelector("span");
    label.textContent = "Ищем…";
    const controller = new AbortController();
    const timeout = window.setTimeout(() => controller.abort(), 12_000);

    try {
      const query = new URLSearchParams({ track_name: track.title, limit: "5" });
      if (track.artist) query.set("artist_name", track.artist);
      const response = await fetch(`https://lrclib.net/api/search?${query}`, { signal: controller.signal });
      if (!response.ok) throw new Error(`LRCLIB: ${response.status}`);
      const results = await response.json();
      if (!Array.isArray(results) || !results.length) throw new Error("Текст не найден");
      const match = results.find((item) => item.syncedLyrics) || results.find((item) => item.plainLyrics);
      if (!match) throw new Error("Текст не найден");
      const raw = match.syncedLyrics || match.plainLyrics;
      const lyricsDocument = parseLyrics(raw);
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
      window.clearTimeout(timeout);
      if (requestId === lyricRequest) {
        state.findingLyrics = false;
        elements.findLyrics.disabled = !currentTrack();
        label.textContent = "Найти текст";
      }
    }
  }

  /* ---- SoundCloud search adapter & UI ---- */
  function updateScUrlHint() {
    const raw = elements.scSearchInput.value.trim();
    const parsed = parseSoundCloudUrl(raw);
    elements.scSearchClear.hidden = !raw.length;
    $("#sc-search-submit span").textContent = parsed && scConnectedMode() === "official" ? "Открыть" : "Найти";
    if (parsed) {
      const kindNames = { track: "трек", playlist: "плейлист", artist: "профиль исполнителя", shortlink: "короткая ссылка" };
      elements.scUrlHintText.textContent = `${parsed.titleGuess} · ${kindNames[parsed.kind] || "SoundCloud"}`;
      elements.scUrlHint.hidden = false;
    } else {
      elements.scUrlHint.hidden = true;
    }
  }

  function scConnectedMode() {
    if (scCustomAdapter && typeof scCustomAdapter.search === "function") return "adapter";
    if (window.__TAURI__?.core?.invoke && window.__SLMR_SC_TAURI_ENABLED__) return "tauri";
    if (state.scEndpoint) return "proxy";
    return "official";
  }

  function updateScSourceStatus() {
    const mode = scConnectedMode();
    const labels = {
      adapter: "Внешний адаптер SlmrSoundCloud",
      tauri: "Tauri soundcloud_search",
      proxy: "Пользовательский API-прокси",
      official: "Сайт SoundCloud",
    };
    const pillLabels = { adapter: "Адаптер подключён", tauri: "Tauri API", proxy: "Прокси API", official: "Поиск и музыка" };
    updateScUrlHint();
    elements.scModeLabel.textContent = labels[mode];
    elements.scStatusPill.textContent = pillLabels[mode];
    elements.scStatusPill.hidden = mode === "official";
    elements.scStatusPill.classList.toggle("connected", mode !== "official");
    $(".sc-toolbar-right").hidden = mode === "official";
    $("#sc-search-tip").hidden = mode !== "official";
    $("#sc-search-tip").textContent = window.__TAURI__?.core?.invoke
      ? "Поиск откроется в отдельном окне slmr. Чтобы слушать здесь, вставьте ссылку на трек или плейлист."
      : "Поиск откроется в новой вкладке. Чтобы слушать здесь, вставьте ссылку на трек или плейлист.";
  }

  async function fetchSoundCloudResults(query, filters, signal) {
    if (!SOUNDCLOUD_ENABLED) return;
    const mode = scConnectedMode();
    if (mode === "adapter") {
      const results = await scCustomAdapter.search({ query, ...filters });
      if (!Array.isArray(results)) throw new Error("Адаптер SoundCloud вернул некорректный ответ");
      return results;
    }
    if (mode === "tauri") {
      const results = await window.__TAURI__.core.invoke("soundcloud_search", { query, filters });
      if (!Array.isArray(results)) throw new Error("Tauri soundcloud_search вернул некорректный ответ");
      return results;
    }
    if (mode === "proxy") {
      const url = new URL(state.scEndpoint);
      url.searchParams.set("q", query);
      url.searchParams.set("kind", filters.kind);
      url.searchParams.set("sort", filters.sort);
      url.searchParams.set("duration", filters.duration);
      const response = await fetch(url.toString(), { signal });
      if (!response.ok) throw new Error(`Прокси SoundCloud: ${response.status}`);
      const payload = await response.json();
      const results = Array.isArray(payload) ? payload : payload.results;
      if (!Array.isArray(results)) throw new Error("Прокси должен вернуть массив треков или { results: [...] }");
      return results;
    }

    throw new Error("Источник поиска изменился");
  }

  function renderScRecent() {
    elements.scRecentBlock.hidden = state.scRecent.length === 0;
    const fragment = document.createDocumentFragment();
    for (const query of state.scRecent) {
      const wrapper = document.createElement("span");
      wrapper.className = "sc-recent-item";
      const button = document.createElement("button");
      button.type = "button";
      button.className = "sc-recent-query";
      button.dataset.scRecent = query;
      button.textContent = query;
      const remove = document.createElement("button");
      remove.type = "button";
      remove.className = "sc-recent-remove";
      remove.dataset.scRemoveRecent = query;
      remove.setAttribute("aria-label", `Удалить запрос ${query}`);
      remove.innerHTML = "<svg><use href=\"#i-x\"/></svg>";
      wrapper.append(button, remove);
      fragment.append(wrapper);
    }
    elements.scRecentList.replaceChildren(fragment);
  }

  function rememberScQuery(query) {
    const trimmed = query.trim();
    if (!trimmed || /(?:https?:\/\/|soundcloud\.com\/)/i.test(trimmed)) return;
    state.scRecent = [trimmed, ...state.scRecent.filter((item) => item !== trimmed)].slice(0, 8);
    renderScRecent();
    savePreferences();
  }

  function createSoundCloudCard(item) {
    const card = document.createElement("li");
    card.className = "sc-card";
    card.dataset.scId = String(item.id || item.permalinkUrl || item.title);

    const cover = document.createElement("div");
    cover.className = "sc-cover";
    const icon = item.kind === "playlist" ? "#i-queue" : item.kind === "artist" ? "#i-cloud" : "#i-music";
    cover.innerHTML = `<svg><use href="${icon}"/></svg>`;

    const copy = document.createElement("div");
    copy.className = "sc-card-copy";
    const titleRow = document.createElement("div");
    titleRow.className = "sc-card-title-row";
    const title = document.createElement("span");
    title.className = "sc-card-title";
    title.textContent = item.title || "Без названия";
    const kindTag = document.createElement("span");
    kindTag.className = "sc-kind-tag";
    kindTag.textContent = item.preview ? "Preview" : item.kind === "playlist" ? "SET" : item.kind === "artist" ? "ARTIST" : "SC";
    titleRow.append(title, kindTag);
    const artist = document.createElement("div");
    artist.className = "sc-card-artist";
    artist.textContent = `${item.artist || "Неизвестный исполнитель"}${item.handle ? ` · ${item.handle}` : ""}`;
    const meta = document.createElement("div");
    meta.className = "sc-card-meta";
    const metaParts = [
      item.kind === "artist" ? `${formatCompactCount(item.plays)} подписчиков` : `${formatCompactCount(item.plays)} прослушиваний`,
      item.tag,
      Number.isFinite(Number(item.duration)) && item.kind !== "artist" ? formatTime(item.duration) : "",
    ].filter(Boolean);
    for (const text of metaParts) {
      const span = document.createElement("span");
      span.textContent = text;
      meta.append(span);
    }
    copy.append(titleRow, artist, meta);

    const waveform = document.createElement("div");
    waveform.className = "sc-waveform";
    const bars = Array.isArray(item.waveform) ? item.waveform.slice(0, 30) : [];
    if (bars.length) {
      for (const value of bars) {
        const bar = document.createElement("span");
        bar.style.height = `${Math.max(8, Math.round(value * 100))}%`;
        waveform.append(bar);
      }
    }

    const actions = document.createElement("div");
    actions.className = "sc-card-actions";
    const add = document.createElement("button");
    add.type = "button";
    add.className = "icon-button sc-action-add";
    add.title = "Добавить в очередь";
    add.setAttribute("aria-label", `Добавить ${item.title} в очередь`);
    add.innerHTML = "<svg><use href=\"#i-list-plus\"/></svg>";
    const play = document.createElement("button");
    play.type = "button";
    play.className = "button button-quiet sc-action-play";
    play.innerHTML = "<svg><use href=\"#i-play\"/></svg><span>Слушать</span>";
    if (item.permalinkUrl) {
      const link = document.createElement("a");
      link.className = "icon-button";
      link.href = item.permalinkUrl;
      link.target = "_blank";
      link.rel = "noopener noreferrer";
      link.title = "Открыть на SoundCloud";
      link.setAttribute("aria-label", `Открыть ${item.title} на SoundCloud`);
      link.innerHTML = "<svg><use href=\"#i-link\"/></svg>";
      actions.append(link);
    }
    actions.append(add, play);
    card.append(cover, copy, waveform, actions);
    return card;
  }

  function renderSoundCloudResults() {
    state.scVisibleResults = filterSoundCloudResults(state.scRawResults, state.scFilters);
    const filteredCount = state.scVisibleResults.length;
    const totalCount = state.scRawResults.length;
    const filtersActive = state.scFilters.kind !== "all" || state.scFilters.duration !== "any";
    elements.scResultsMeta.textContent = `По запросу «${state.scQuery}»${filtersActive ? ` · отфильтровано ${filteredCount} из ${totalCount}` : ` · ${trackCountLabel(totalCount)}`}`;
    elements.scEmptyResults.hidden = filteredCount > 0;
    elements.scResultsWrap.hidden = !state.scSearched || (!filteredCount && !filtersActive);

    const fragment = document.createDocumentFragment();
    for (const item of state.scVisibleResults) fragment.append(createSoundCloudCard(item));
    elements.scResultsList.replaceChildren(fragment);
  }

  function setScFilter(type, value) {
    state.scFilters = normalizeSoundCloudFilters({ ...state.scFilters, [type]: value });
    const attr = type === "kind" ? "data-sc-kind" : type === "sort" ? "data-sc-sort" : "data-sc-duration";
    document.querySelectorAll(`[${attr}]`).forEach((button) => {
      button.classList.toggle("active", button.getAttribute(attr) === state.scFilters[type]);
    });
    if (state.scSearched) renderSoundCloudResults();
  }

  function cancelSoundCloudSearch(showDiscover = false) {
    closeSoundCloudPlayer();
    scRequest += 1;
    if (scController) {
      scController.abort();
      scController = null;
    }
    elements.scLoading.hidden = true;
    if (!showDiscover) return;
    state.scSearched = false;
    state.scRawResults = [];
    state.scVisibleResults = [];
    elements.scResultsList.replaceChildren();
    elements.scResultsWrap.hidden = true;
    elements.scEmptyResults.hidden = true;
    elements.scDiscover.hidden = false;
  }

  // Store public permalinks and display names only, never audio or sharing parameters.
  const SAVED_STREAMS = "slmr.soundcloud.saved.v1";
  let activeStream = null;
  const streamNames = new Map();
  let savedStreams = SOUNDCLOUD_ENABLED ? readSavedStreams() : [];

  function readSavedStreams() {
    try {
      const urls = JSON.parse(localStorage.getItem(SAVED_STREAMS) || "[]");
      if (!Array.isArray(urls)) return [];
      const valid = new Set();
      for (const entry of urls) {
        const url = typeof entry === "string" ? entry : entry?.url;
        if (typeof url !== "string") continue;
        const item = parseSoundCloudUrl(url);
        if (item?.kind !== "track" && item?.kind !== "playlist") continue;
        valid.add(item.normalizedUrl);
        if (typeof entry.title === "string" && typeof entry.artist === "string") {
          streamNames.set(item.normalizedUrl, { title: entry.title, artist: entry.artist });
        }
      }
      return [...valid];
    } catch {
      return [];
    }
  }

  function persistStreams(urls) {
    const entries = urls.map((url) => streamNames.has(url) ? { url, ...streamNames.get(url) } : url);
    localStorage.setItem(SAVED_STREAMS, JSON.stringify(entries));
  }

  function toggleSavedStream(url) {
    const remove = savedStreams.includes(url);
    const next = remove ? savedStreams.filter((entry) => entry !== url) : [...savedStreams, url];
    try {
      persistStreams(next);
    } catch {
      notify("Не удалось изменить сохранённые треки. Проверьте доступ к хранилищу.", true);
      return;
    }
    savedStreams = next;
    if (!remove) elements.search.value = "";
    renderLibrary();
    updateStreamBar();
  }

  function streamName(item) {
    return streamNames.get(item.normalizedUrl) || { title: item.titleGuess, artist: item.artistGuess };
  }

  function renderSavedStreams(query) {
    const fragment = document.createDocumentFragment();
    for (const url of savedStreams) {
      const item = parseSoundCloudUrl(url);
      const { title, artist } = streamName(item);
      if (!`${title} ${artist} ${url}`.toLocaleLowerCase("ru").includes(query)) continue;
      const row = document.createElement("li");
      row.className = "sc-saved-row";
      row.dataset.url = url;
      row.innerHTML = `<button class="sc-saved-play" type="button">
          <svg><use href="#i-play"/></svg>
          <span class="track-copy"><span class="track-title"></span><span class="track-artist"><span class="track-artist-name"></span></span></span>
        </button><button class="icon-button sc-saved-remove" type="button"><svg><use href="#i-x"/></svg></button>`;
      row.querySelector(".track-title").textContent = title;
      row.querySelector(".track-artist-name").textContent = item.kind === "playlist" ? `${artist} · Плейлист` : artist;
      const play = row.querySelector(".sc-saved-play");
      play.setAttribute("aria-label", `Слушать ${title}, ${artist}`);
      if (activeStream?.normalizedUrl === url) play.setAttribute("aria-current", "true");
      row.querySelector(".sc-saved-remove").setAttribute("aria-label", `Убрать ${title} из сохранённых`);
      fragment.append(row);
    }
    const count = fragment.childElementCount;
    $("#sc-saved-list").replaceChildren(fragment);
    $("#sc-saved-count").textContent = String(count);
    $("#sc-saved").hidden = !count;
    $("#sc-show-saved").hidden = !savedStreams.length;
    return count > 0;
  }

  function updateStreamBar() {
    $("#sc-streambar").hidden = !activeStream;
    if (!activeStream) return;
    const { title, artist } = streamName(activeStream);
    const saved = savedStreams.includes(activeStream.normalizedUrl);
    $("#sc-save").setAttribute("aria-pressed", String(saved));
    $("#sc-save span").textContent = saved ? "Сохранено" : "Сохранить";
    $("#sc-save").title = saved ? "Убрать из сохранённых" : "Сохранить в slmr";
    $("#sc-stream-title").textContent = title;
    $("#sc-stream-artist").textContent = `${artist} · SoundCloud`;
    $("#sc-prev").hidden = $("#sc-next").hidden = !saved || savedStreams.length < 2;
  }

  async function lookupStreamName(item) {
    if (!SOUNDCLOUD_ENABLED) return;
    const url = item.normalizedUrl;
    if (streamNames.has(url)) return;
    try {
      const endpoint = new URL("https://soundcloud.com/oembed");
      endpoint.searchParams.set("format", "json");
      endpoint.searchParams.set("url", url);
      const response = await fetch(endpoint, { credentials: "omit" });
      if (!response.ok) return;
      const { title, author_name: artist } = await response.json();
      if (typeof title !== "string" || typeof artist !== "string") return;
      const suffix = ` by ${artist}`;
      streamNames.set(url, { title: title.endsWith(suffix) ? title.slice(0, -suffix.length) : title, artist });
      if (activeStream === item) updateStreamBar();
      if (savedStreams.includes(url)) {
        renderLibrary();
        persistStreams(savedStreams);
      }
    } catch { /* A missing title must not block streaming. */ }
  }

  function focusStream() {
    setMobileView("soundcloud");
    $("#sc-scroll").scrollTop = 0;
    elements.scEmbed.querySelector("iframe")?.focus();
  }

  function playSaved(url) {
    if (!savedStreams.includes(url)) return;
    if (activeStream?.normalizedUrl !== url) {
      elements.scSearchInput.value = url;
      updateScUrlHint();
      showSoundCloudPlayer(parseSoundCloudUrl(url), true);
    }
    focusStream();
  }

  function stepSaved(delta) {
    const index = savedStreams.indexOf(activeStream?.normalizedUrl);
    if (index < 0 || savedStreams.length < 2) return;
    playSaved(savedStreams[(index + delta + savedStreams.length) % savedStreams.length]);
  }

  function closeSoundCloudPlayer() {
    activeStream = null;
    updateStreamBar();
    $("#sc-saved-list [aria-current]")?.removeAttribute("aria-current");
    elements.scEmbed.replaceChildren();
    elements.scPlayer.hidden = true;
    if (!state.scSearched) elements.scDiscover.hidden = false;
  }

  function showSoundCloudPlayer(parsed, play = false) {
    if (!SOUNDCLOUD_ENABLED) return;
    cancelSoundCloudSearch(true);
    audio.pause();
    activeStream = parsed;
    setFxOpen(false);
    const playlist = parsed.kind === "playlist";
    const frame = document.createElement("iframe");
    const src = new URL("https://w.soundcloud.com/player/");
    src.searchParams.set("url", parsed.normalizedUrl);
    src.searchParams.set("auto_play", String(play));
    src.searchParams.set("show_comments", "false");
    frame.title = `SoundCloud: ${parsed.titleGuess}`;
    frame.allow = "autoplay";
    frame.height = playlist ? "360" : "166";
    frame.src = src.href;
    elements.scEmbed.replaceChildren(frame);
    $("#sc-player-kind").textContent = playlist ? "Плейлист SoundCloud" : "Трек SoundCloud";
    $("#sc-open-track").dataset.url = parsed.normalizedUrl;
    $("#sc-download-tip").hidden = playlist;
    elements.scDiscover.hidden = true;
    elements.scPlayer.hidden = false;
    updateStreamBar();
    for (const row of $("#sc-saved-list").children) {
      if (row.dataset.url === parsed.normalizedUrl) row.querySelector("button").setAttribute("aria-current", "true");
    }
    void lookupStreamName(parsed);
    $("#sc-scroll").scrollTop = 0;
  }

  async function openSoundCloudPage(url) {
    if (!SOUNDCLOUD_ENABLED) return;
    try {
      if (window.__TAURI__?.core?.invoke) {
        await window.__TAURI__.core.invoke("open_soundcloud", { url });
      } else {
        window.open(url, "_blank", "noopener,noreferrer");
      }
      audio.pause();
      closeSoundCloudPlayer();
    } catch {
      notify("Не удалось открыть SoundCloud. Проверьте подключение и повторите попытку.", true);
    }
  }

  async function runSoundCloudSearch() {
    if (!SOUNDCLOUD_ENABLED) return;
    const query = elements.scSearchInput.value.trim();
    if (!query) {
      elements.scSearchInput.focus();
      notify("Введите название трека, исполнителя или ссылку SoundCloud");
      return;
    }
    if (scConnectedMode() === "official") {
      const parsed = parseSoundCloudUrl(query);
      if (parsed?.kind === "track" || parsed?.kind === "playlist") {
        showSoundCloudPlayer(parsed, true);
      } else if (parsed) {
        await openSoundCloudPage(parsed.normalizedUrl);
      } else if (/^(?:\w+:\/\/|(?:[\w-]+\.)?soundcloud\.com\/)/i.test(query)) {
        notify("Вставьте публичную ссылку SoundCloud или введите название трека", true);
      } else {
        rememberScQuery(query);
        await openSoundCloudPage(soundCloudSearchUrl(query, state.scFilters.kind));
      }
      return;
    }
    if (activeStream) closeSoundCloudPlayer();
    scController?.abort();
    const controller = new AbortController();
    scController = controller;
    const requestId = ++scRequest;
    state.scQuery = query;
    state.scSearched = false;
    elements.scDiscover.hidden = true;
    elements.scResultsWrap.hidden = true;
    elements.scEmptyResults.hidden = true;
    elements.scLoading.hidden = false;
    rememberScQuery(query);

    try {
      const items = await fetchSoundCloudResults(query, state.scFilters, controller.signal);
      if (requestId !== scRequest) return;
      state.scRawResults = items;
      state.scSearched = true;
      renderSoundCloudResults();
      if (!items.length) {
        elements.scEmptyResults.hidden = false;
      }
    } catch (error) {
      if (requestId !== scRequest) return;
      notify(`Не удалось выполнить поиск SoundCloud: ${error.message || error}`, true);
      elements.scDiscover.hidden = false;
    } finally {
      if (requestId === scRequest) {
        elements.scLoading.hidden = true;
        if (scController === controller) scController = null;
      }
    }
  }

  function handleSoundCloudAction(item, shouldPlay) {
    if (!item) return;
    if (item.streamUrl && item.kind === "track") {
      void addRemoteSoundCloudTrack(item, shouldPlay);
      return;
    }
    if (item.preview) {
      notify("Карточка предпросмотра: подключите SoundCloud API в «Источник» для добавления и прослушивания", true);
      setFxOpen(false);
      elements.scConfigPanel.hidden = false;
      elements.scConfigToggle.setAttribute("aria-expanded", "true");
      return;
    }
    if (item.kind !== "track") {
      notify("Для этого типа результата нужен бэкенд-загрузчик плейлиста SoundCloud", true);
    } else {
      notify("У трека нет потока: адаптер SoundCloud должен вернуть поле streamUrl", true);
    }
  }

  function bindSoundCloudAdapter() {
    if (!SOUNDCLOUD_ENABLED) return;
    scCustomAdapter = window.SlmrSoundCloud || null;
    updateScSourceStatus();
    elements.scEndpointInput.value = state.scEndpoint;
    renderScRecent();
  }

  if (SOUNDCLOUD_ENABLED) {
    window.slmrRegisterSoundCloudProvider = (adapter) => {
      const nextAdapter = adapter && typeof adapter.search === "function" ? adapter : null;
      if (nextAdapter !== scCustomAdapter) cancelSoundCloudSearch(true);
      scCustomAdapter = nextAdapter;
      window.SlmrSoundCloud = scCustomAdapter;
      updateScSourceStatus();
      notify(scCustomAdapter ? "Адаптер SoundCloud подключён" : "Адаптер SoundCloud отключён");
    };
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
      if (!event.isPrimary || event.button !== 0 || elements.vizPosition.hidden) return;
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
    elements.addFiles.addEventListener("click", () => elements.fileInput.click());
    elements.emptyAdd.addEventListener("click", () => elements.fileInput.click());
    elements.addFolder.addEventListener("click", () => void chooseDirectory());
    $("#restore-folder").addEventListener("click", () => void restoreDirectory(true));
    $("#forget-folder").addEventListener("click", forgetDirectory);
    elements.addLyrics.addEventListener("click", () => elements.lyricsInput.click());
    elements.downloadLyrics.addEventListener("click", () => void downloadCurrentLyrics());
    elements.fileInput.addEventListener("change", async () => {
      await addFiles(elements.fileInput.files);
      elements.fileInput.value = "";
    });
    elements.folderInput.addEventListener("change", async () => {
      await addFiles(elements.folderInput.files);
      elements.folderInput.value = "";
    });
    elements.lyricsInput.addEventListener("change", async () => {
      await attachExplicitLyrics(elements.lyricsInput.files[0]);
      elements.lyricsInput.value = "";
    });

    elements.play.addEventListener("click", togglePlayback);
    elements.next.addEventListener("click", () => void nextTrack(true));
    elements.previous.addEventListener("click", () => void previousTrack());
    elements.clearQueue.addEventListener("click", clearQueue);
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
    document.querySelectorAll("[data-stage-tab]").forEach((button) => {
      button.addEventListener("click", () => setStage(button.dataset.stageTab));
    });
    document.querySelectorAll("[data-viz-mode]").forEach((button) => {
      button.addEventListener("click", () => setVisualizerMode(button.dataset.vizMode));
    });

    elements.fullscreenToggle.addEventListener("click", () => void setCinemaMode(!state.cinemaMode));
    elements.fullscreenExit.addEventListener("click", () => void setCinemaMode(false));
    document.addEventListener("fullscreenchange", () => {
      if (!document.fullscreenElement && state.cinemaMode) {
        state.cinemaMode = false;
        document.body.classList.remove("cinema-mode");
        elements.fullscreenExit.hidden = true;
        elements.fullscreenToggle.classList.remove("active");
        elements.fullscreenToggle.setAttribute("aria-pressed", "false");
        elements.fullscreenToggle.title = "Полноэкранный режим";
        elements.fullscreenIcon.setAttribute("href", "#i-fullscreen");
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

    if (SOUNDCLOUD_ENABLED) {
      elements.emptySoundCloud.addEventListener("click", () => openSoundCloudSearch());
      elements.searchInSoundCloud.addEventListener("click", () => openSoundCloudSearch(elements.search.value));
      $("#sc-save").addEventListener("click", () => {
        if (activeStream) toggleSavedStream(activeStream.normalizedUrl);
      });
      $("#sc-saved-list").addEventListener("click", (event) => {
        const row = event.target.closest(".sc-saved-row");
        if (!row) return;
        if (event.target.closest(".sc-saved-remove")) toggleSavedStream(row.dataset.url);
        else if (event.target.closest(".sc-saved-play")) playSaved(row.dataset.url);
      });
      $("#sc-show-saved").addEventListener("click", () => setMobileView("queue"));
      $("#sc-prev").addEventListener("click", () => stepSaved(-1));
      $("#sc-next").addEventListener("click", () => stepSaved(1));
      $("#sc-return-player").addEventListener("click", focusStream);
      $("#sc-focus").addEventListener("click", focusStream);
      $("#sc-stop").addEventListener("click", closeSoundCloudPlayer);
      $("#sc-close-player").addEventListener("click", closeSoundCloudPlayer);
      $("#sc-open-track").addEventListener("click", (event) => void openSoundCloudPage(event.currentTarget.dataset.url));
      const listen = window.__TAURI__?.event?.listen;
      if (listen) {
        void listen("soundcloud-download", ({ payload }) => notify(payload));
        void listen("soundcloud-save", ({ payload }) => {
          const item = payload && parseSoundCloudUrl(`https://soundcloud.com${payload}`);
          if (item?.kind !== "track" && item?.kind !== "playlist") {
            notify("Откройте страницу трека или плейлиста, чтобы сохранить его", true);
            return;
          }
          if (savedStreams.includes(item.normalizedUrl)) {
            notify("Уже в сохранённых");
            return;
          }
          toggleSavedStream(item.normalizedUrl);
          if (savedStreams.includes(item.normalizedUrl)) {
            void lookupStreamName(item);
            notify("Сохранено в slmr");
          }
        });
        void listen("soundcloud-return", ({ payload }) => {
          openSoundCloudSearch();
          const parsed = payload && parseSoundCloudUrl(`https://soundcloud.com${payload}`);
          if (parsed?.kind !== "track" && parsed?.kind !== "playlist") return;
          elements.scSearchInput.value = parsed.normalizedUrl;
          updateScUrlHint();
          showSoundCloudPlayer(parsed);
        });
      }
      elements.scSearchForm.addEventListener("submit", (event) => {
        event.preventDefault();
        void runSoundCloudSearch();
      });
      elements.scSearchInput.addEventListener("input", updateScUrlHint);
      elements.scSearchClear.addEventListener("click", () => {
        elements.scSearchInput.value = "";
        updateScUrlHint();
        elements.scSearchInput.focus();
      });
      elements.scConfigToggle.addEventListener("click", () => {
        elements.scConfigPanel.hidden = !elements.scConfigPanel.hidden;
        elements.scConfigToggle.setAttribute("aria-expanded", String(!elements.scConfigPanel.hidden));
      });
      elements.scEndpointSave.addEventListener("click", () => {
        const endpoint = elements.scEndpointInput.value.trim();
        if (endpoint) {
          try {
            const parsed = new URL(endpoint);
            if (!["http:", "https:"].includes(parsed.protocol)) throw new Error("protocol");
          } catch {
            notify("Укажите корректный адрес прокси, начиная с http:// или https://", true);
            return;
          }
        }
        if (endpoint !== state.scEndpoint) cancelSoundCloudSearch(true);
        state.scEndpoint = endpoint;
        updateScSourceStatus();
        savePreferences();
        notify(endpoint ? "Прокси SoundCloud сохранён" : "Прокси отключён");
      });
      elements.scEndpointReset.addEventListener("click", () => {
        const hadEndpoint = Boolean(state.scEndpoint);
        state.scEndpoint = "";
        elements.scEndpointInput.value = "";
        if (hadEndpoint) cancelSoundCloudSearch(true);
        updateScSourceStatus();
        savePreferences();
      });
      elements.scPresets.addEventListener("click", (event) => {
        const button = event.target.closest("[data-sc-preset]");
        if (!button) return;
        elements.scSearchInput.value = button.dataset.scPreset;
        updateScUrlHint();
        void runSoundCloudSearch();
      });
      elements.scRecentList.addEventListener("click", (event) => {
        const removeButton = event.target.closest("[data-sc-remove-recent]");
        if (removeButton) {
          state.scRecent = state.scRecent.filter((item) => item !== removeButton.dataset.scRemoveRecent);
          renderScRecent();
          savePreferences();
          return;
        }
        const queryButton = event.target.closest("[data-sc-recent]");
        if (!queryButton) return;
        elements.scSearchInput.value = queryButton.dataset.scRecent;
        updateScUrlHint();
        void runSoundCloudSearch();
      });
      elements.scClearRecent.addEventListener("click", () => {
        state.scRecent = [];
        renderScRecent();
        savePreferences();
      });
      document.querySelectorAll("[data-sc-kind]").forEach((button) => {
        button.addEventListener("click", () => setScFilter("kind", button.dataset.scKind));
      });
      document.querySelectorAll("[data-sc-sort]").forEach((button) => {
        button.addEventListener("click", () => setScFilter("sort", button.dataset.scSort));
      });
      document.querySelectorAll("[data-sc-duration]").forEach((button) => {
        button.addEventListener("click", () => setScFilter("duration", button.dataset.scDuration));
      });
      elements.scBackDiscover.addEventListener("click", () => {
        elements.scResultsWrap.hidden = true;
        elements.scEmptyResults.hidden = true;
        elements.scDiscover.hidden = false;
      });
      elements.scResetFilters.addEventListener("click", () => {
        state.scFilters = normalizeSoundCloudFilters({});
        for (const type of ["kind", "sort", "duration"]) {
          const attr = type === "kind" ? "data-sc-kind" : type === "sort" ? "data-sc-sort" : "data-sc-duration";
          const defaultValue = state.scFilters[type];
          document.querySelectorAll(`[${attr}]`).forEach((button) => {
            button.classList.toggle("active", button.getAttribute(attr) === defaultValue);
          });
        }
        if (state.scSearched) renderSoundCloudResults();
      });
      elements.scResultsList.addEventListener("click", (event) => {
        const card = event.target.closest(".sc-card");
        if (!card) return;
        const item = state.scVisibleResults.find((result) => String(result.id || result.permalinkUrl || result.title) === card.dataset.scId);
        if (event.target.closest(".sc-action-add")) handleSoundCloudAction(item, false);
        else if (event.target.closest(".sc-action-play")) handleSoundCloudAction(item, true);
      });
    }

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
      if (SOUNDCLOUD_ENABLED && !elements.scPlayer.hidden) closeSoundCloudPlayer();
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
      try {
        const files = await droppedFiles(event.dataTransfer);
        if (files) await addFiles(files);
      } catch {
        notify("Не удалось прочитать перетащенные файлы", true);
      }
    });

    document.addEventListener("keydown", (event) => {
      const target = event.target;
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
          if (target === elements.scSearchInput) {
            elements.scSearchInput.value = "";
            updateScUrlHint();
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
      if (SOUNDCLOUD_ENABLED && activeStream && ["KeyN", "KeyP", "Space"].includes(event.code)) {
        event.preventDefault();
        if (event.code === "Space") focusStream();
        else stepSaved(event.code === "KeyN" ? 1 : -1);
        return;
      }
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
  if (SOUNDCLOUD_ENABLED) bindSoundCloudAdapter();
  setStage("lyrics");
  setVisualizerMode(state.visualizerMode);
  renderCurrent();
  bindLaunchMotion();
  if (typeof window.showDirectoryPicker === "function") void restoreDirectory();
})();
