(() => {
  // Auto-remove startup opening-hands splash cleanly after animation finishes
  setTimeout(() => {
    const sp = document.getElementById("startupSplash");
    if (sp) sp.classList.add("done");
  }, 1620);

  const $ = (id) => document.getElementById(id);
  const canvas = $("videoCanvas");
  // alpha:false + desynchronized:true bypasses browser compositor queue for minimum latency
  const ctx = canvas.getContext("2d", { alpha: false, desynchronized: true });

  let appState = null;
  let ws = null;
  let rotation = 0;
  let pinned = false;
  let audioCtx = null;
  let audioGain = null;
  let nextAudioTime = 0;
  let selectedMode = "aoa";
  let selfTestActive = false;
  let audioVolume = Math.max(0, Math.min(100, Number(localStorage.getItem("gc_audio_vol") ?? 100)));
  let audioMuted = localStorage.getItem("gc_audio_muted") === "1";
  let audioLatencyMode = localStorage.getItem("gc_audio_latency") || "auto";
  let perfAudioUnderruns = 0;
  let perfAudioResets = 0;
  let perfVideoDrops = 0;
  let audioDeafened = localStorage.getItem("gc_audio_deafen") === "1";
  let deafenSinkId = localStorage.getItem("gc_deafen_sink") || "";
  let audioOutputs = [];
  let pendingFrame = null;
  let rafScheduled = false;
  let snapshotWaiter = null;

  const toast = (message, level = "info") => {
    const el = document.createElement("div");
    el.className = `toast ${level === "error" ? "error" : ""}`;
    el.textContent = message;
    $("toastStack").appendChild(el);
    setTimeout(() => el.remove(), 3200);
  };

  async function api(path, opts = {}) {
    try {
      const res = await fetch(path, {
        headers: { "Content-Type": "application/json" },
        ...opts,
      });
      const text = await res.text();
      try {
        return JSON.parse(text);
      } catch (_) {
        return { ok: false, error: res.ok ? "Invalid server response" : `HTTP ${res.status}: ${text.slice(0, 120)}` };
      }
    } catch (err) {
      return { ok: false, error: String(err?.message || err) };
    }
  }

  function grabSnapshotBlob() {
    return new Promise((resolve) => {
      if (!canvas.width || !canvas.height) {
        resolve(null);
        return;
      }
      // Prefer capturing directly from the next live WebCodecs VideoFrame (avoids blank desynchronized canvas)
      let done = false;
      const finish = (blob) => {
        if (done) return;
        done = true;
        snapshotWaiter = null;
        resolve(blob);
      };
      snapshotWaiter = finish;
      setTimeout(() => {
        if (done) return;
        try {
          const off = document.createElement("canvas");
          off.width = canvas.width;
          off.height = canvas.height;
          off.getContext("2d", { alpha: false }).drawImage(canvas, 0, 0);
          off.toBlob((blob) => finish(blob), "image/png");
        } catch (_) {
          finish(null);
        }
      }, 160);
    });
  }

  // ---- Crisp Web Audio UI Sound Effects (zero external files) ----
  let uiAudioCtx = null;
  let uiSoundsEnabled = true;

  function playUiSound(kind = "click") {
    if (!uiSoundsEnabled) return;
    try {
      const AC = window.AudioContext || window.webkitAudioContext;
      if (!AC) return;
      if (!uiAudioCtx) uiAudioCtx = new AC();
      if (uiAudioCtx.state === "suspended") uiAudioCtx.resume();
      const now = uiAudioCtx.currentTime;
      const osc = uiAudioCtx.createOscillator();
      const gain = uiAudioCtx.createGain();
      osc.connect(gain);
      gain.connect(uiAudioCtx.destination);

      if (kind === "primary") {
        // Warm soft two-note chime
        osc.type = "sine";
        osc.frequency.setValueAtTime(520, now);
        osc.frequency.exponentialRampToValueAtTime(780, now + 0.065);
        gain.gain.setValueAtTime(0.06, now);
        gain.gain.exponentialRampToValueAtTime(0.001, now + 0.13);
        osc.start(now);
        osc.stop(now + 0.14);
      } else if (kind === "toggle") {
        osc.type = "triangle";
        osc.frequency.setValueAtTime(640, now);
        osc.frequency.exponentialRampToValueAtTime(480, now + 0.055);
        gain.gain.setValueAtTime(0.045, now);
        gain.gain.exponentialRampToValueAtTime(0.001, now + 0.07);
        osc.start(now);
        osc.stop(now + 0.08);
      } else if (kind === "nav") {
        osc.type = "sine";
        osc.frequency.setValueAtTime(440, now);
        osc.frequency.exponentialRampToValueAtTime(560, now + 0.045);
        gain.gain.setValueAtTime(0.032, now);
        gain.gain.exponentialRampToValueAtTime(0.001, now + 0.06);
        osc.start(now);
        osc.stop(now + 0.065);
      } else {
        // Subtle tactile Studio click
        osc.type = "sine";
        osc.frequency.setValueAtTime(860, now);
        osc.frequency.exponentialRampToValueAtTime(340, now + 0.032);
        gain.gain.setValueAtTime(0.04, now);
        gain.gain.exponentialRampToValueAtTime(0.001, now + 0.04);
        osc.start(now);
        osc.stop(now + 0.045);
      }
    } catch (_) {}
  }

  document.addEventListener("click", (e) => {
    const el = e.target.closest("button, .nav-btn, .seg-btn, .tool-pill, .card-btn, .primary-pill, .icon-btn, summary, input[type='checkbox']");
    if (!el || el.disabled) return;
    if (el.matches(".primary-pill")) playUiSound("primary");
    else if (el.matches(".nav-btn, .seg-btn")) playUiSound("nav");
    else if (el.matches("input[type='checkbox'], #btnTheme, #btnMute, #btnStayAwake, #btnVcamToggle")) playUiSound("toggle");
    else playUiSound("click");
  }, true);

  if ($("setUiSounds")) {
    $("setUiSounds").addEventListener("change", () => {
      uiSoundsEnabled = $("setUiSounds").checked;
      if (uiSoundsEnabled) playUiSound("toggle");
    });
  }

  // ---- Navigation ----
  function switchView(name) {
    document.querySelectorAll(".nav-btn[data-view]").forEach((b) => {
      b.classList.toggle("active", b.dataset.view === name);
    });
    document.querySelectorAll(".view").forEach((v) => {
      v.classList.toggle("active", v.id === `view-${name}`);
    });
    if (name === "sources") refreshAdb();
    if (name === "drivers") scanDrivers();
    if (name === "vcam") refreshVcam();
    if (name === "captures") refreshCaptures();
    if (name === "apk" || name === "settings" || name === "legal") refreshState();
  }

  document.querySelectorAll(".nav-btn[data-view]").forEach((btn) => {
    btn.addEventListener("click", () => switchView(btn.dataset.view));
  });
  document.querySelectorAll("[data-goto]").forEach((btn) => {
    btn.addEventListener("click", () => switchView(btn.dataset.goto));
  });
  document.querySelectorAll("[data-hero-action='start-aoa']").forEach((btn) => {
    btn.addEventListener("click", async () => {
      setModePill("aoa");
      const res = await api("/api/aoa/start", { method: "POST", body: "{}" });
      if (!res.ok) toast(res.error || "USB cast unavailable", "error");
      else toast("Plug in USB cable & tap Allow on your phone");
    });
  });
  $("btnSidebarToggle").addEventListener("click", () => {
    $("sidebar").classList.toggle("expanded");
  });

  // ---- Window Controls (pywebview) ----
  const winApi = () => window.pywebview && window.pywebview.api;
  $("winMin")?.addEventListener("click", () => winApi()?.minimize());
  $("winMax")?.addEventListener("click", () => winApi()?.toggle_maximize());
  $("winClose")?.addEventListener("click", () => winApi()?.close());
  $("btnFullscreen").addEventListener("click", () => winApi()?.toggle_fullscreen());
  $("btnPin").addEventListener("click", async () => {
    pinned = !pinned;
    $("btnPin").classList.toggle("active", pinned);
    await winApi()?.set_on_top(pinned);
    toast(pinned ? "Window pinned on top" : "Window unpinned");
  });
  function applyAudioGain() {
    const target = audioMuted ? 0 : (audioVolume / 100);
    if (audioGain && audioCtx) {
      try {
        audioGain.gain.setTargetAtTime(target, audioCtx.currentTime, 0.015);
      } catch {
        audioGain.gain.value = target;
      }
    }
    const pctText = audioMuted ? "0%" : `${audioVolume}%`;
    const btnMute = $("btnMute");
    if (btnMute) btnMute.classList.toggle("active", audioMuted);
    if ($("muteLabel")) $("muteLabel").textContent = audioMuted ? "Muted" : "Audio";
    if ($("muteIcon")) {
      $("muteIcon").innerHTML = audioMuted
        ? `<path d="M11 5 6 9H2v6h4l5 4V5z"/><line x1="22" y1="9" x2="16" y2="15"/><line x1="16" y1="9" x2="22" y2="15"/>`
        : `<path d="M11 5 6 9H2v6h4l5 4V5z"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/>`;
    }
    if ($("audioVolSlider")) $("audioVolSlider").value = String(audioMuted ? 0 : audioVolume);
    if ($("audioVolLabel")) $("audioVolLabel").textContent = pctText;
    if ($("vcamVolSlider")) $("vcamVolSlider").value = String(audioMuted ? 0 : audioVolume);
    if ($("vcamVolLabel")) $("vcamVolLabel").textContent = pctText;
    if ($("btnVcamMute")) {
      $("btnVcamMute").textContent = audioMuted ? "Unmute Audio" : "Mute Audio";
      $("btnVcamMute").classList.toggle("danger", audioMuted);
    }
  }
  function setAudioVolume(val) {
    audioVolume = Math.max(0, Math.min(100, Math.round(Number(val))));
    audioMuted = audioVolume === 0;
    localStorage.setItem("gc_audio_vol", String(audioVolume));
    localStorage.setItem("gc_audio_muted", audioMuted ? "1" : "0");
    applyAudioGain();
  }
  function toggleAudioMute() {
    audioMuted = !audioMuted;
    if (!audioMuted && audioVolume === 0) audioVolume = 100;
    localStorage.setItem("gc_audio_vol", String(audioVolume));
    localStorage.setItem("gc_audio_muted", audioMuted ? "1" : "0");
    applyAudioGain();
    toast(audioMuted ? "Phone audio muted" : `Phone audio ${audioVolume}%`);
  }
  function isVirtualSinkLabel(label) {
    return /vb-audio|cable input|voicemeeter|virtual audio|blackhole|scream/i.test(String(label || ""));
  }
  async function applyAudioSink() {
    if (!audioCtx || typeof audioCtx.setSinkId !== "function") return;
    const targetSink = audioDeafened && deafenSinkId ? deafenSinkId : "";
    try {
      await audioCtx.setSinkId(targetSink);
    } catch (_) {
      // Device removed or unsupported — keep default safely
    }
  }
  function renderDeafenUI() {
    const btnDef = $("btnDeafen");
    const vDef = $("btnVcamDeafen");
    const active = audioDeafened;
    if (btnDef) btnDef.classList.toggle("active", active);
    if ($("deafenLabel")) $("deafenLabel").textContent = active ? "Deafened" : "Deafen";
    if ($("deafenIcon")) {
      $("deafenIcon").innerHTML = active
        ? `<path d="M3 14h3a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-7a9 9 0 0 1 18 0v7a2 2 0 0 1-2 2h-1a2 2 0 0 1-2-2v-3a2 2 0 0 1 2-2h3"/><line x1="2" y1="2" x2="22" y2="22"/>`
        : `<path d="M3 14h3a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-7a9 9 0 0 1 18 0v7a2 2 0 0 1-2 2h-1a2 2 0 0 1-2-2v-3a2 2 0 0 1 2-2h3"/>`;
    }
    if (vDef) {
      vDef.textContent = active ? "Deafen: ON (OBS)" : "Deafen (OBS)";
      vDef.classList.toggle("active", active);
    }
    const hint = $("deafenStatusHint");
    if (hint) {
      const sel = audioOutputs.find((d) => d.deviceId === deafenSinkId);
      if (active) {
        hint.innerHTML = `<strong style="color:#4ade80">Deafen ON — Main speakers muted!</strong> OBS <em>Application Audio Capture</em> (GhostifyCast) still captures full ${audioVolume}% audio.${sel ? ` Also routed to <strong>${sel.label}</strong>.` : ""}`;
      } else {
        hint.innerHTML = `<strong>Deafen</strong> mutes your main Windows speakers while keeping <em>OBS Application Audio Capture</em> active. Optional: pick a virtual cable (e.g. <strong>VB-Cable</strong>) for <em>Desktop Audio</em>.`;
      }
    }
  }
  async function refreshAudioOutputs() {
    const sel = $("audioOutputSelect");
    if (!sel || !navigator.mediaDevices?.enumerateDevices) return;
    try {
      const all = await navigator.mediaDevices.enumerateDevices();
      audioOutputs = all.filter((d) => d.kind === "audiooutput");
      const opts = [`<option value="">Default Speakers / Headphones</option>`];
      let autoCable = "";
      for (const d of audioOutputs) {
        if (!d.deviceId || d.deviceId === "default" || d.deviceId === "communications") continue;
        const lbl = d.label || `Audio Output (${d.deviceId.slice(0, 6)})`;
        if (!autoCable && isVirtualSinkLabel(lbl)) autoCable = d.deviceId;
        const isSel = d.deviceId === deafenSinkId ? " selected" : "";
        opts.push(`<option value="${d.deviceId}"${isSel}>${lbl}</option>`);
      }
      if (!deafenSinkId && autoCable) {
        deafenSinkId = autoCable;
        localStorage.setItem("gc_deafen_sink", deafenSinkId);
      }
      sel.innerHTML = opts.join("");
      if (deafenSinkId) sel.value = deafenSinkId;
    } catch (_) {}
    renderDeafenUI();
  }
  async function syncDeafenState() {
    try {
      const r = await api("/api/audio/deafen");
      if (r && r.ok) {
        audioDeafened = Boolean(r.deafened);
        localStorage.setItem("gc_audio_deafen", audioDeafened ? "1" : "0");
        renderDeafenUI();
      }
    } catch (_) {}
  }
  async function toggleDeafen() {
    const next = !audioDeafened;
    try {
      const res = await api("/api/audio/deafen", {
        method: "POST",
        body: JSON.stringify({ enabled: next }),
      });
      if (!res || !res.ok) {
        toast(res?.error || "Could not toggle Windows speaker mute", "error");
        return;
      }
      audioDeafened = Boolean(res.deafened);
    } catch {
      toast("Could not reach audio controller", "error");
      return;
    }
    if (audioDeafened && audioMuted) {
      // Deafen keeps full app audio flowing for OBS Application Audio Capture!
      audioMuted = false;
      localStorage.setItem("gc_audio_muted", "0");
    }
    localStorage.setItem("gc_audio_deafen", audioDeafened ? "1" : "0");
    applyAudioGain();
    applyAudioSink();
    renderDeafenUI();
    toast(audioDeafened
      ? "Main speakers muted — OBS Application Audio Capture still live!"
      : "Main speakers unmuted");
  }
  syncDeafenState();
  $("btnDeafen")?.addEventListener("click", toggleDeafen);
  $("btnVcamDeafen")?.addEventListener("click", toggleDeafen);
  $("btnRefreshAudioOutputs")?.addEventListener("click", refreshAudioOutputs);
  $("audioOutputSelect")?.addEventListener("change", (e) => {
    deafenSinkId = e.target.value || "";
    localStorage.setItem("gc_deafen_sink", deafenSinkId);
    applyAudioSink();
    renderDeafenUI();
    if (audioDeafened) toast("OBS audio output updated");
  });
  refreshAudioOutputs();

  $("btnMute").addEventListener("click", toggleAudioMute);
  $("btnVcamMute")?.addEventListener("click", toggleAudioMute);
  $("audioVolSlider")?.addEventListener("input", (e) => setAudioVolume(e.target.value));
  $("vcamVolSlider")?.addEventListener("input", (e) => setAudioVolume(e.target.value));
  applyAudioGain();
  let stayAwakeOn = true;
  let fpsOverlayOn = localStorage.getItem("gc_fps_overlay") === "1";
  function renderFpsOverlayToggle() {
    document.body.classList.toggle("show-fps-overlay", fpsOverlayOn);
    $("btnFpsOverlay")?.classList.toggle("active", fpsOverlayOn);
    if ($("setFpsOverlay")) $("setFpsOverlay").checked = fpsOverlayOn;
  }
  function toggleFpsOverlay(force) {
    fpsOverlayOn = typeof force === "boolean" ? force : !fpsOverlayOn;
    localStorage.setItem("gc_fps_overlay", fpsOverlayOn ? "1" : "0");
    renderFpsOverlayToggle();
    toast(fpsOverlayOn ? "Digital FPS meter ON" : "Digital FPS meter OFF");
  }
  $("btnFpsOverlay")?.addEventListener("click", () => toggleFpsOverlay());
  $("setFpsOverlay")?.addEventListener("change", (e) => toggleFpsOverlay(Boolean(e.target.checked)));
  renderFpsOverlayToggle();
  function renderStayAwake(on) {
    stayAwakeOn = Boolean(on);
    $("btnStayAwake").classList.toggle("active", stayAwakeOn);
    $("stayAwakeLabel").textContent = stayAwakeOn ? "Stay Awake" : "Sleep OK";
    $("setStayAwake").checked = stayAwakeOn;
  }
  $("btnStayAwake").addEventListener("click", async () => {
    const next = !stayAwakeOn;
    const res = await api("/api/stay_awake", { method: "POST", body: JSON.stringify({ enabled: next }) });
    if (res.ok) {
      renderStayAwake(res.stay_awake);
      toast(res.stay_awake ? "Stay Awake ON (PC + Phone)" : "Stay Awake OFF");
    }
  });

  // ---- Smart Hover-Expanding Control Center Pods (no accidental collapse!) ----
  (() => {
    const groups = Array.from(document.querySelectorAll("[data-tb-group]"));
    if (!groups.length) return;
    let draggingSlider = false;
    window.addEventListener("pointerup", () => {
      draggingSlider = false;
      groups.forEach((g) => {
        if (!g.matches(":hover")) g._scheduleClose?.();
      });
    });
    groups.forEach((group) => {
      let closeTimer = null;
      const open = () => {
        if (closeTimer) { clearTimeout(closeTimer); closeTimer = null; }
        groups.forEach((other) => {
          if (other !== group) other.classList.remove("expanded");
        });
        group.classList.add("expanded");
      };
      const scheduleClose = () => {
        if (draggingSlider) return;
        if (closeTimer) clearTimeout(closeTimer);
        closeTimer = setTimeout(() => {
          if (!draggingSlider && !group.matches(":hover")) {
            group.classList.remove("expanded");
          }
        }, 260);
      };
      group._scheduleClose = scheduleClose;
      group.addEventListener("pointerenter", open);
      group.addEventListener("pointerleave", scheduleClose);
      group.querySelectorAll("input[type='range']").forEach((sl) => {
        sl.addEventListener("pointerdown", () => { draggingSlider = true; open(); });
      });
    });
  })();

  // ---- Theme (with Liquid Drop Wave Transition) ----
  function applyTheme(theme) {
    document.documentElement.setAttribute("data-theme", theme);
    if ($("setTheme")) $("setTheme").value = theme;
  }
  async function toggleThemeLiquid(ev) {
    const next = document.documentElement.getAttribute("data-theme") === "dark" ? "light" : "dark";
    const btn = $("btnTheme");
    const rect = btn ? btn.getBoundingClientRect() : null;
    const x = ev && typeof ev.clientX === "number" && ev.clientX > 0
      ? ev.clientX
      : (rect ? rect.left + rect.width / 2 : window.innerWidth - 180);
    const y = ev && typeof ev.clientY === "number" && ev.clientY > 0
      ? ev.clientY
      : (rect ? rect.top + rect.height / 2 : 28);
    const endRadius = Math.hypot(
      Math.max(x, window.innerWidth - x),
      Math.max(y, window.innerHeight - y)
    );

    if (btn) {
      btn.classList.remove("theme-spin");
      void btn.offsetWidth;
      btn.classList.add("theme-spin");
    }

    if (typeof document.startViewTransition === "function") {
      const transition = document.startViewTransition(() => {
        applyTheme(next);
      });
      transition.ready.then(() => {
        document.documentElement.animate(
          {
            clipPath: [
              `circle(0px at ${x}px ${y}px)`,
              `circle(${endRadius}px at ${x}px ${y}px)`,
            ],
          },
          {
            duration: 620,
            easing: "cubic-bezier(0.22, 1, 0.36, 1)",
            pseudoElement: "::view-transition-new(root)",
          }
        );
      }).catch(() => {});
    } else {
      document.documentElement.classList.add("theme-fade");
      applyTheme(next);
      setTimeout(() => document.documentElement.classList.remove("theme-fade"), 450);
    }

    await api("/api/settings", { method: "POST", body: JSON.stringify({ theme: next }) });
  }
  $("btnTheme").addEventListener("click", toggleThemeLiquid);

  // ---- Mode pills ----
  function setModePill(mode) {
    selectedMode = mode;
    $("pillAdb")?.classList.toggle("active", mode === "adb");
    $("pillAoa")?.classList.toggle("active", mode === "aoa");
    $("pillWifi")?.classList.toggle("active", mode === "wifi_apk");
  }
  $("pillAdb")?.addEventListener("click", () => { setModePill("adb"); switchView("sources"); });
  $("pillAoa")?.addEventListener("click", () => { setModePill("aoa"); switchView("drivers"); });
  $("pillWifi")?.addEventListener("click", () => { setModePill("wifi_apk"); switchView("mirror"); });

  // ---- Primary Action ----
  $("btnPrimaryAction").addEventListener("click", async () => {
    if (appState?.state?.streaming) {
      await api("/api/stream/selftest", { method: "POST", body: JSON.stringify({ action: "stop" }) });
      await api("/api/aoa/stop", { method: "POST", body: "{}" });
      await api("/api/scrcpy/stop", { method: "POST", body: "{}" });
      selfTestActive = false;
      $("selfTestLabel").textContent = "Test Feed";
      return;
    }
    if (selectedMode === "adb") {
      const data = await api("/api/adb/devices");
      const ready = (data.devices || []).filter((d) => d.ready);
      if (ready.length === 1) {
        const res = await api("/api/scrcpy/start", { method: "POST", body: JSON.stringify({ serial: ready[0].serial }) });
        if (res.ok) toast(`Launching scrcpy for ${ready[0].model}…`);
        else toast(res.error || "scrcpy failed", "error");
        return;
      }
      switchView("sources");
      await refreshAdb();
    } else if (selectedMode === "aoa") {
      const res = await api("/api/aoa/start", { method: "POST", body: "{}" });
      if (!res.ok) toast(res.error || "AOA unavailable", "error");
      else toast("Listening for AOA USB device…");
    } else {
      switchView("mirror");
      const res = await api("/api/wifi/prompt", { method: "POST", body: "{}" });
      if (res.ok) toast("Prompt sent to your phone — tap Start now!");
      else toast("Waiting for GhostifyCast APK on TCP 53541 (UDP 53540)");
    }
  });

  // ---- Toolbar Actions ----
  $("btnRotate").addEventListener("click", () => {
    rotation = (rotation + 90) % 360;
    canvas.style.transform = `rotate(${rotation}deg)`;
  });
  function openMirrorRequiredModal(actionLabel) {
    const msg = $("mirrorReqMsg");
    if (msg) {
      msg.textContent = `${actionLabel} only works while screen mirroring is active. Connect your Android phone or tablet over USB or Wi-Fi and click Start Mirroring first.`;
    }
    $("mirrorRequiredModal")?.classList.add("open");
  }
  function closeMirrorRequiredModal() {
    $("mirrorRequiredModal")?.classList.remove("open");
  }
  $("btnMirrorReqClose")?.addEventListener("click", closeMirrorRequiredModal);
  $("btnMirrorReqOk")?.addEventListener("click", closeMirrorRequiredModal);
  $("mirrorRequiredModal")?.addEventListener("click", (e) => {
    if (e.target === $("mirrorRequiredModal")) closeMirrorRequiredModal();
  });
  $("btnMirrorReqStart")?.addEventListener("click", () => {
    closeMirrorRequiredModal();
    switchView("mirror");
    $("btnPrimaryAction")?.click();
  });

  $("btnScreenshot").addEventListener("click", async () => {
    if (!appState?.state?.streaming) {
      openMirrorRequiredModal("Screenshot");
      return;
    }
    const mode = appState?.state?.mode;
    if (mode === "scrcpy") {
      const res = await api("/api/scrcpy/screenshot", { method: "POST", body: "{}" });
      if (res.ok) toast(`Saved ${res.file}`);
      else toast(res.error || "Screenshot failed", "error");
      return;
    }
    try {
      const blob = await grabSnapshotBlob();
      let res;
      if (blob && blob.size > 0) {
        const r = await fetch("/api/stream/screenshot", {
          method: "POST",
          headers: { "Content-Type": "image/png" },
          body: blob,
        });
        const text = await r.text();
        res = (() => { try { return JSON.parse(text); } catch (_) { return { ok: false, error: `HTTP ${r.status}: ${text.slice(0, 100)}` }; } })();
      } else {
        // Trigger server-side keyframe fallback (ffmpeg decodes cached SPS+PPS+IDR)
        res = await api("/api/stream/screenshot", { method: "POST", body: "{}" });
      }
      if (res.ok) toast(`Saved ${res.file}`);
      else toast(res.error || "No active frame", "error");
    } catch (err) {
      toast(`Screenshot failed: ${err?.message || err}`, "error");
    }
  });
  function openFfmpegModal() {
    $("ffmpegModal")?.classList.add("open");
  }
  function closeFfmpegModal() {
    $("ffmpegModal")?.classList.remove("open");
  }
  $("btnFfmpegModalClose")?.addEventListener("click", closeFfmpegModal);
  $("btnFfmpegModalCancel")?.addEventListener("click", closeFfmpegModal);
  $("btnFfmpegModalInstall")?.addEventListener("click", async () => {
    const btn = $("btnFfmpegModalInstall");
    const msg = $("ffmpegModalMsg");
    if (btn) { btn.disabled = true; btn.textContent = "Downloading…"; }
    if (msg) msg.textContent = "Downloading & setting up FFmpeg (one-time, ~30–60s)…";
    const res = await api("/api/ffmpeg/install", { method: "POST" });
    if (btn) { btn.disabled = false; btn.textContent = "Download & Setup FFmpeg"; }
    if (res.ok) {
      toast("FFmpeg installed and ready!");
      closeFfmpegModal();
      refreshFfmpegStatus();
      refreshSetupChecks();
    } else {
      if (msg) msg.textContent = res.error || "Download failed — check internet and retry.";
      toast(res.error || "FFmpeg install failed", "error");
    }
  });

  let liveRecActive = false;
  let liveVcamActive = false;
  function syncCapturePodStatus() {
    const grp = $("tbCaptureGroup");
    const icon = $("tbCaptureIcon");
    const lbl = $("tbCaptureLabel");
    if (!grp) return;
    grp.classList.remove("state-vcam", "state-rec", "state-both");
    if (liveVcamActive && liveRecActive) {
      grp.classList.add("state-both");
      if (icon) icon.innerHTML = `<rect x="2" y="6" width="14" height="12" rx="2"/><path d="m16 10 6-3v10l-6-3z"/>`;
      if (lbl) lbl.textContent = "Cam + Rec";
    } else if (liveVcamActive) {
      grp.classList.add("state-vcam");
      if (icon) icon.innerHTML = `<rect x="2" y="6" width="14" height="12" rx="2"/><path d="m16 10 6-3v10l-6-3z"/>`;
      if (lbl) lbl.textContent = "Cam Live";
    } else if (liveRecActive) {
      grp.classList.add("state-rec");
      if (icon) icon.innerHTML = `<circle cx="12" cy="12" r="8"/><circle cx="12" cy="12" r="3.5" fill="currentColor" stroke="none"/>`;
      if (lbl) lbl.textContent = "Recording";
    } else {
      if (icon) icon.innerHTML = `<circle cx="12" cy="12" r="8"/><circle cx="12" cy="12" r="3" fill="currentColor" stroke="none"/>`;
      if (lbl) lbl.textContent = "Capture";
    }
  }

  $("btnRecord").addEventListener("click", async () => {
    if (!appState?.state?.streaming && !appState?.state?.recording) {
      openMirrorRequiredModal("Recording");
      return;
    }
    const ff = await api("/api/ffmpeg/status");
    if (!ff.installed) { openFfmpegModal(); return; }
    const res = await api("/api/stream/record", { method: "POST", body: JSON.stringify({ action: "toggle" }) });
    if (res.ok) {
      $("btnRecord").classList.toggle("recording", res.recording);
      $("recordLabel").textContent = res.recording ? "Stop Rec" : "Record";
      liveRecActive = Boolean(res.recording);
      syncCapturePodStatus();
      toast(res.recording ? `Recording ${res.file}` : `Saved ${res.file}`);
    } else {
      $("btnRecord").classList.toggle("recording", Boolean(res.recording));
      $("recordLabel").textContent = res.recording ? "Stop Rec" : "Record";
      liveRecActive = Boolean(res.recording);
      syncCapturePodStatus();
      toast(res.error || "Recording failed", "error");
    }
  });
  $("btnSelfTest").addEventListener("click", async () => {
    selfTestActive = !selfTestActive;
    const res = await api("/api/stream/selftest", {
      method: "POST",
      body: JSON.stringify({ action: selfTestActive ? "start" : "stop" }),
    });
    if (!res.ok && selfTestActive) {
      selfTestActive = false;
      toast(res.error || "Test feed failed", "error");
    }
    $("selfTestLabel").textContent = selfTestActive ? "Stop Test" : "Test Feed";
    if (selfTestActive) switchView("mirror");
  });

  // ---- Stick-Man Motion Graphic "How to Use" Guide ----
  const HOWTO_SCENES = [
    { label: "Step 1 of 4 — Install the Android App", caption: "Install the GhostifyCast APK on your Android phone (Android 6.0+). No USB Debugging needed." },
    { label: "Step 2 of 4 — Connect via USB or Wi-Fi", caption: "Plug in your USB cable or join the same Wi-Fi network as your Windows PC." },
    { label: "Step 3 of 4 — Tap Allow on Your Phone", caption: "Click Start Mirroring on Windows and tap Allow / Start Now when the prompt pops up." },
    { label: "Step 4 of 4 — Stream, Record & OBS Cam", caption: "Enjoy smooth 60 FPS casting with audio, MP4 recording, live phone Temp, and GhostifyCast Virtual Camera." },
  ];
  let howtoIdx = 0;
  let howtoTimer = null;
  let howtoPlaying = true;

  function renderHowToScene(idx) {
    howtoIdx = (idx + HOWTO_SCENES.length) % HOWTO_SCENES.length;
    $("howtoStage").setAttribute("data-scene", String(howtoIdx));
    $("howtoSceneLabel").textContent = HOWTO_SCENES[howtoIdx].label;
    $("howtoCaption").textContent = HOWTO_SCENES[howtoIdx].caption;
    $("howtoProgressBar").style.width = `${((howtoIdx + 1) / HOWTO_SCENES.length) * 100}%`;
    document.querySelectorAll("#howtoSteps [data-htstep]").forEach((b) => {
      b.classList.toggle("active", Number(b.dataset.htstep) === howtoIdx);
    });
  }

  function startHowToLoop() {
    if (howtoTimer) clearInterval(howtoTimer);
    howtoPlaying = true;
    $("btnHowToPlayPause").textContent = "Pause";
    howtoTimer = setInterval(() => renderHowToScene(howtoIdx + 1), 3200);
  }

  function stopHowToLoop() {
    if (howtoTimer) { clearInterval(howtoTimer); howtoTimer = null; }
    howtoPlaying = false;
    $("btnHowToPlayPause").textContent = "Play";
  }

  if ($("btnOpenHowTo") && $("btnOpenHowTo").tagName !== "A") {
    $("btnOpenHowTo").addEventListener("click", () => {
      renderHowToScene(0);
      $("howToModal").classList.add("open");
      startHowToLoop();
    });
  }
  $("btnHowToClose").addEventListener("click", () => {
    stopHowToLoop();
    $("howToModal").classList.remove("open");
  });
  $("howToModal").addEventListener("click", (e) => {
    if (e.target.id === "howToModal") {
      stopHowToLoop();
      $("howToModal").classList.remove("open");
    }
  });
  $("btnHowToPlayPause").addEventListener("click", () => {
    if (howtoPlaying) stopHowToLoop();
    else startHowToLoop();
  });
  document.querySelectorAll("#howtoSteps [data-htstep]").forEach((btn) => {
    btn.addEventListener("click", () => {
      renderHowToScene(Number(btn.dataset.htstep));
      if (howtoPlaying) startHowToLoop();
    });
  });

  // ---- About Modal ----
  $("btnAbout").addEventListener("click", () => $("aboutModal").classList.add("open"));
  $("btnCloseAbout").addEventListener("click", () => $("aboutModal").classList.remove("open"));

  // ---- Windows App Update Checker ----
  let pendingUpdateUrl = "";
  async function checkWindowsUpdate() {
    $("appUpdateStatus").textContent = "Checking for updates…";
    $("btnDownloadAppUpdate").style.display = "none";
    const typedUrl = $("setUpdateUrl").value.trim();
    const qs = typedUrl ? `?url=${encodeURIComponent(typedUrl)}` : "";
    const res = await api(`/api/app/update/check${qs}`);
    if (!res.ok) {
      $("appUpdateStatus").textContent = res.error || "Update check failed";
      toast(res.error || "Update check failed", "error");
      return;
    }
    if (res.current_version) {
      $("appVersionBadge").textContent = `v${res.current_version}`;
      $("aboutVersionText").textContent = `v${res.current_version}`;
    }
    if (res.update_available) {
      pendingUpdateUrl = res.download_url || "";
      $("appUpdateStatus").textContent = `Update v${res.remote_version} available — ${res.notes || "Ready to download."}`;
      if (pendingUpdateUrl) $("btnDownloadAppUpdate").style.display = "inline-flex";
      showUpdatePopup(res);
    } else {
      $("appUpdateStatus").textContent = res.message || `Up to date (v${res.current_version})`;
      toast(res.message || "You're up to date!");
    }
  }
  $("btnCheckAppUpdate").addEventListener("click", checkWindowsUpdate);
  $("btnAboutCheckUpdate").addEventListener("click", () => {
    $("aboutModal").classList.remove("open");
    switchView("settings");
    checkWindowsUpdate();
  });
  async function installWindowsUpdate() {
    if (!pendingUpdateUrl) return;
    $("updateModal").classList.remove("open");
    $("appUpdateStatus").textContent = "Downloading update & preparing installer…";
    $("btnDownloadAppUpdate").disabled = true;
    toast("Downloading update — GhostifyCast will restart automatically…");
    const res = await api("/api/app/update/install", { method: "POST", body: JSON.stringify({ url: pendingUpdateUrl }) });
    if (res.ok) {
      $("appUpdateStatus").textContent = res.message || "Installing update — restarting…";
      // Close the old app window immediately so only the newly updated window stays open
      setTimeout(() => {
        try { window.open("", "_self"); window.close(); } catch {}
      }, 350);
    } else {
      $("btnDownloadAppUpdate").disabled = false;
      $("appUpdateStatus").textContent = res.error || "Update install failed";
      toast(res.error || "Could not install update", "error");
    }
  }
  $("btnDownloadAppUpdate").addEventListener("click", installWindowsUpdate);

  function showUpdatePopup(upd) {
    if (!upd || !upd.update_available) return;
    pendingUpdateUrl = upd.download_url || "";
    $("updateModalTitle").textContent = `Update v${upd.remote_version} Ready`;
    $("updateModalSub").textContent = `Installed: v${upd.current_version} → Available: v${upd.remote_version}`;
    $("updateModalNotes").textContent = upd.notes || "Performance & stability improvements.";
    $("btnUpdateModalDownload").style.display = pendingUpdateUrl ? "inline-flex" : "none";
    $("appUpdateStatus").textContent = `Update v${upd.remote_version} available — ${upd.notes || "Ready to install."}`;
    if (pendingUpdateUrl) $("btnDownloadAppUpdate").style.display = "inline-flex";
    $("updateModal").classList.add("open");
  }
  $("btnUpdateModalLater").addEventListener("click", () => $("updateModal").classList.remove("open"));
  $("btnUpdateModalDownload").addEventListener("click", installWindowsUpdate);
  $("updateModal").addEventListener("click", (e) => {
    if (e.target.id === "updateModal") $("updateModal").classList.remove("open");
  });
  $("aboutModal").addEventListener("click", (e) => {
    if (e.target.id === "aboutModal") $("aboutModal").classList.remove("open");
  });

  // ---- Telemetry & State ----
  function renderState(s) {
    if (!s) return;
    const live = Boolean(s.streaming);
    const hasVideo = Boolean(live && (s.width > 0 && s.height > 0 || canvas.width > 0));
    $("mirrorStage").classList.toggle("live", hasVideo);
    $("headerStatus").classList.toggle("live", live);
    $("headerStatusText").textContent = live
      ? (hasVideo ? (s.device?.name || "Connected") : `${s.device?.name || "Connected"} · awaiting video…`)
      : "Idle";
    $("btnPrimaryAction").textContent = live ? "Stop Mirroring" : "Start Mirroring";
    $("btnPrimaryAction").classList.toggle("danger", live);
    if ($("fpsOverlayVal")) {
      $("fpsOverlayVal").textContent = s.streaming ? String(Math.round(Number(s.fps) || 0)) : "0";
    }
    const dispW = canvas.width > 0 ? canvas.width : s.width;
    const dispH = canvas.height > 0 ? canvas.height : s.height;
    $("statRes").textContent = dispW && dispH ? `${dispW}×${dispH}` : "—";
    $("statFps").textContent = live ? Number(s.fps || 0).toFixed(1) : "—";
    $("statLat").textContent = live ? `${Math.round(Number(s.latency_ms || 0))}` : "—";
    if ($("statCpu")) {
      const ac = s.app_cpu_pct !== undefined && s.app_cpu_pct !== null ? Number(s.app_cpu_pct).toFixed(1) : "—";
      $("statCpu").textContent = ac === "—" ? "—" : `${ac}%`;
      $("statCpuWrap").title = `GhostifyCast CPU: ${ac}% | Windows total: ${Number(s.cpu_pct || 0).toFixed(0)}%`;
    }
    if ($("statRam")) {
      if (s.app_ram_mb !== undefined && s.app_ram_mb !== null && s.app_ram_mb > 0) {
        $("statRam").textContent = `${Number(s.app_ram_mb).toFixed(1)} MB`;
        $("statRamWrap").title = `GhostifyCast RAM: ${s.app_ram_mb} MB | Windows total: ${s.ram_used_gb} / ${s.ram_total_gb} GB (${Math.round(s.ram_pct || 0)}%)`;
      } else {
        $("statRam").textContent = "—";
      }
    }
    $("statAudio").textContent = `${((s.audio_rate || 44100) / 1000).toFixed(1)} · ${s.audio_ch || 2}ch`;
    $("statMode").textContent = s.mode || "—";
    $("statCodec").textContent = s.codec || "H.264";
    const tempWrap = $("statTempWrap");
    const tempEl = $("statTemp");
    tempWrap.classList.remove("cool", "warm", "hot");
    if (s.temp_c !== null && s.temp_c !== undefined) {
      const t = Number(s.temp_c);
      const bat = (s.battery_pct !== null && s.battery_pct !== undefined && s.battery_pct >= 0)
        ? ` · ${s.battery_pct}%${s.charging ? "⚡" : ""}` : "";
      tempEl.textContent = `${t.toFixed(1)}°C${bat}`;
      if (t >= 42) tempWrap.classList.add("hot");
      else if (t >= 38) tempWrap.classList.add("warm");
      else tempWrap.classList.add("cool");
      tempWrap.title = `Device temp: ${t.toFixed(1)}°C` + (s.battery_pct >= 0 ? ` | Battery: ${s.battery_pct}%${s.charging ? " (Charging)" : ""}` : "");
    } else {
      tempEl.textContent = "—";
      tempWrap.title = "Update phone APK to v1.2.0 for live device temperature";
    }
    $("btnRecord").classList.toggle("recording", Boolean(s.recording));
    $("recordLabel").textContent = s.recording ? "Stop Rec" : "Record";
    liveRecActive = Boolean(s.recording);
    syncCapturePodStatus();
  }

  // ---- Virtual Camera (OBS / Discord / Zoom / Teams) ----
  let vcamState = null;
  function renderVcam(v) {
    if (!v) return;
    vcamState = v;
    const running = Boolean(v.running);
    $("btnVcamToggle").classList.toggle("vcam-live", running);
    $("vcamPillLabel").textContent = running ? "Cam Live" : "Virtual Cam";
    liveVcamActive = running;
    syncCapturePodStatus();
    $("btnVcamStartStop").textContent = running ? "Stop Virtual Cam" : "Start Virtual Cam";
    $("btnVcamStartStop").classList.toggle("danger", running);
    $("vcamStatState").textContent = running ? (v.has_signal ? "Live" : "Standby") : "Stopped";
    const c = v.config || {};
    const camName = v.device || "OBS Virtual Camera";
    $("vcamStatDevice").textContent = camName;
    $("vcamGuideName").textContent = `“${camName}”`;
    $("btnVcamToggle").title = `Virtual Camera: ${camName}`;
    $("vcamNameNotice").style.display = v.ghostify_cam_installed ? "none" : "block";
    $("vcamStatSource").textContent = `${v.source_size || "—"} → ${c.width || 1920}×${c.height || 1080}`;
    $("vcamStatFps").textContent = running ? `${v.send_fps ?? 0} fps · ${v.frames_sent ?? 0}` : `0 fps · ${v.frames_sent ?? 0}`;
    if (c.width && c.height) {
      const val = `${c.width}x${c.height}`;
      if ([...$("vcamResolution").options].some((o) => o.value === val)) {
        $("vcamResolution").value = val;
      }
    }
    if (c.aspect) $("vcamAspect").value = c.aspect;
    if (c.bg_mode) $("vcamBgMode").value = c.bg_mode;
    if (c.fps) $("vcamFps").value = String(c.fps);
    if (c.fit) $("vcamFit").value = c.fit;
    if (c.backend) $("vcamBackend").value = c.backend;
    $("vcamMirrorH").classList.toggle("active", Boolean(c.mirror_h));
    $("vcamFlipV").classList.toggle("active", Boolean(c.flip_v));
    $("vcamPause").classList.toggle("active", Boolean(c.paused));
    $("vcamPause").textContent = c.paused ? "Resume Live" : "Freeze Frame";
    document.querySelectorAll("#vcamRotGroup [data-rot]").forEach((b) => {
      b.classList.toggle("active", Number(b.dataset.rot) === Number(c.rotation || 0));
    });
    const setSlider = (id, labelId, val, suffix = "") => {
      if (val !== undefined) {
        $(id).value = String(val);
        $(labelId).textContent = `${val}${suffix}`;
      }
    };
    setSlider("vcamZoom", "vcamZoomVal", c.zoom, "%");
    setSlider("vcamCropTop", "vcamCropTopVal", c.crop_top, "%");
    setSlider("vcamCropBottom", "vcamCropBottomVal", c.crop_bottom, "%");
    setSlider("vcamCropLeft", "vcamCropLeftVal", c.crop_left, "%");
    setSlider("vcamCropRight", "vcamCropRightVal", c.crop_right, "%");
    setSlider("vcamBrightness", "vcamBrightVal", c.brightness);
    if (c.contrast !== undefined) {
      $("vcamContrast").value = String(c.contrast);
      $("vcamContrastVal").textContent = Number(c.contrast).toFixed(2);
    }
  }

  async function refreshVcam() {
    const res = await api("/api/vcam/status");
    if (res.ok && res.vcam) renderVcam(res.vcam);
  }

  async function toggleVcam() {
    const isRunning = Boolean(vcamState?.running);
    if (isRunning) {
      const res = await api("/api/vcam/stop", { method: "POST", body: "{}" });
      if (res.vcam) renderVcam(res.vcam);
      toast("Virtual Camera stopped");
      return;
    }
    const [w, h] = $("vcamResolution").value.split("x").map(Number);
    const payload = {
      width: w || 1920,
      height: h || 1080,
      fps: Number($("vcamFps").value) || 30,
      fit: $("vcamFit").value || "fit",
      backend: $("vcamBackend").value || "auto",
    };
    const res = await api("/api/vcam/start", { method: "POST", body: JSON.stringify(payload) });
    if (res.vcam) renderVcam(res.vcam);
    if (res.ok) toast(`Virtual Cam live: ${res.vcam.device} (${payload.width}×${payload.height} @ ${payload.fps})`);
    else toast(res.error || "Virtual Camera failed", "error");
  }

  async function patchVcam(patch) {
    const res = await api("/api/vcam/config", { method: "POST", body: JSON.stringify(patch) });
    if (res.vcam) renderVcam(res.vcam);
    if (!res.ok && res.error) toast(res.error, "error");
  }

  $("btnVcamToggle").addEventListener("click", toggleVcam);
  $("btnVcamStartStop").addEventListener("click", toggleVcam);
  $("btnVcamInstall").addEventListener("click", async () => {
    const res = await api("/api/vcam/install", { method: "POST", body: "{}" });
    if (res.ok) {
      toast("Accept the Admin prompt to register GhostifyCast Virtual Camera");
      setTimeout(refreshVcam, 2500);
      setTimeout(refreshVcam, 5000);
    } else {
      toast(res.error || "Could not launch installer", "error");
    }
  });
  $("vcamResolution").addEventListener("change", () => {
    const [w, h] = $("vcamResolution").value.split("x").map(Number);
    patchVcam({ width: w, height: h });
  });
  $("vcamFps").addEventListener("change", () => patchVcam({ fps: Number($("vcamFps").value) }));
  $("vcamFit").addEventListener("change", () => patchVcam({ fit: $("vcamFit").value }));
  $("vcamAspect").addEventListener("change", () => patchVcam({ aspect: $("vcamAspect").value }));
  $("vcamBgMode").addEventListener("change", () => patchVcam({ bg_mode: $("vcamBgMode").value }));
  $("vcamBackend").addEventListener("change", () => patchVcam({ backend: $("vcamBackend").value }));
  $("vcamMirrorH").addEventListener("click", () => patchVcam({ mirror_h: !vcamState?.config?.mirror_h }));
  $("vcamFlipV").addEventListener("click", () => patchVcam({ flip_v: !vcamState?.config?.flip_v }));
  $("vcamPause").addEventListener("click", () => patchVcam({ paused: !vcamState?.config?.paused }));
  document.querySelectorAll("#vcamRotGroup [data-rot]").forEach((btn) => {
    btn.addEventListener("click", () => patchVcam({ rotation: Number(btn.dataset.rot) }));
  });
  const bindSlider = (id, labelId, key, suffix = "") => {
    $(id).addEventListener("input", () => { $(labelId).textContent = `${$(id).value}${suffix}`; });
    $(id).addEventListener("change", () => patchVcam({ [key]: Number($(id).value) }));
  };
  bindSlider("vcamZoom", "vcamZoomVal", "zoom", "%");
  bindSlider("vcamCropTop", "vcamCropTopVal", "crop_top", "%");
  bindSlider("vcamCropBottom", "vcamCropBottomVal", "crop_bottom", "%");
  bindSlider("vcamCropLeft", "vcamCropLeftVal", "crop_left", "%");
  bindSlider("vcamCropRight", "vcamCropRightVal", "crop_right", "%");
  bindSlider("vcamBrightness", "vcamBrightVal", "brightness");
  $("vcamContrast").addEventListener("input", () => {
    $("vcamContrastVal").textContent = Number($("vcamContrast").value).toFixed(2);
  });
  $("vcamContrast").addEventListener("change", () => patchVcam({ contrast: Number($("vcamContrast").value) }));
  $("vcamResetAdj").addEventListener("click", () => patchVcam({
    aspect: "auto", bg_mode: "black", zoom: 100,
    crop_top: 0, crop_bottom: 0, crop_left: 0, crop_right: 0,
    mirror_h: false, flip_v: false, rotation: 0, paused: false, brightness: 0, contrast: 1.0, fit: "fit",
  }));
  $("vcamResync").addEventListener("click", async () => {
    const res = await api("/api/vcam/resync", { method: "POST", body: "{}" });
    if (res.vcam) renderVcam(res.vcam);
    toast("Virtual Camera decoder re-synced");
  });
  $("vcamPresetLandscape").addEventListener("click", () => patchVcam({
    width: 1280, height: 720, aspect: "auto", fit: "fill", bg_mode: "black", zoom: 100,
    crop_top: 0, crop_bottom: 0, crop_left: 0, crop_right: 0, rotation: 0,
  }));
  $("vcamPresetUnsquish").addEventListener("click", () => patchVcam({
    width: 1280, height: 720, aspect: "20:9", fit: "fit", bg_mode: "black", zoom: 100,
    crop_top: 0, crop_bottom: 0, crop_left: 0, crop_right: 0, rotation: 0,
  }));
  $("vcamPresetPortrait").addEventListener("click", () => patchVcam({
    width: 720, height: 1280, aspect: "auto", fit: "fit", bg_mode: "black", zoom: 100,
    crop_top: 0, crop_bottom: 0, crop_left: 0, crop_right: 0, rotation: 0,
  }));
  $("vcamPresetBlur").addEventListener("click", () => patchVcam({
    width: 1280, height: 720, aspect: "auto", fit: "fit", bg_mode: "blur", zoom: 100,
    crop_top: 0, crop_bottom: 0, crop_left: 0, crop_right: 0, rotation: 0,
  }));

  async function refreshState() {
    appState = await api("/api/state");
    renderState(appState.state);
    if (appState.vcam) renderVcam(appState.vcam);
    applyTheme(appState.settings.theme || "light");
    $("setResolution").value = String(appState.settings.resolution ?? 1920);
    $("setFps").value = String(appState.settings.fps ?? 60);
    const savedBr = Number(appState.settings.bitrate_mbps ?? 20);
    $("setBitrate").value = savedBr >= 40 ? "50" : savedBr >= 25 ? "30" : "20";
    $("setAudio").checked = Boolean(appState.settings.enable_audio);
    uiSoundsEnabled = appState.settings.ui_sounds !== false;
    if ($("setUiSounds")) $("setUiSounds").checked = uiSoundsEnabled;
    $("setStayAwake").checked = Boolean(appState.settings.stay_awake);
    renderStayAwake(Boolean(appState.settings.stay_awake));
    $("setScreenOff").checked = Boolean(appState.settings.turn_screen_off);
    $("setScrcpyDir").value = appState.settings.scrcpy_dir || "";
    $("setUpdateUrl").value = appState.settings.update_manifest_url || "";
    const curVer = appState.version || "1.2.6";
    $("appVersionBadge").textContent = `v${curVer}`;
    $("aboutVersionText").textContent = `v${curVer}`;
    if (appState.hardware) renderHardwareCaps(appState.hardware);
    $("setAoaProfile").value = appState.settings.aoa_profile || "ghostifycast";

    const net = appState.network;
    $("emptyWifiInfo").textContent = `PC IP: ${net.ips.join(", ")} · UDP ${net.discovery_port} · TCP ${net.stream_port}`;
    const primaryIp = net.ips[0] || "127.0.0.1";
    const updateUrl = `http://${primaryIp}:${net.update_port || 53543}/apk/latest`;
    if ($("networkInfoList")) $("networkInfoList").innerHTML = `
      <div><span>PC IP Address</span><strong>${net.ips.join(", ")}</strong></div>
      <div><span>Wi-Fi Stream Port (TCP)</span><strong>${net.stream_port}</strong></div>
      <div><span>Auto-Discovery Port (UDP)</span><strong>${net.discovery_port}</strong></div>
      <div><span>APK Update Server</span><strong>${updateUrl}</strong></div>
      <div><span>Latest Companion APK</span><strong>${net.latest_apk ? `${net.latest_apk} (v${net.latest_apk_version})` : "None found"}</strong></div>
      <div><span>FFmpeg Decoder</span><strong>${appState.tools.ffmpeg_available ? "Ready" : "Missing"}</strong></div>
      <div><span>scrcpy / adb</span><strong>${appState.tools.scrcpy_available ? "Ready" : "Not in PATH / tools"}</strong></div>
    `;
    $("aoaStatusText").textContent = appState.aoa.note;
    if (Array.isArray(appState.logs)) {
      allLogs = appState.logs.slice();
      renderLogs();
    }
    refreshFfmpegStatus();
  }

  // ---- FFmpeg Status & One-Click Installer ----
  async function refreshFfmpegStatus() {
    const res = await api("/api/ffmpeg/status");
    const badge = $("ffmpegBadge");
    const txt = $("ffmpegStatusText");
    const btn = $("btnInstallFfmpeg");
    if (!badge || !txt) return;
    if (res.installed) {
      badge.className = "badge ok";
      badge.textContent = "Installed";
      txt.textContent = res.path || "FFmpeg ready";
      if (btn) btn.style.display = "none";
    } else {
      badge.className = "badge warn";
      badge.textContent = "Missing";
      txt.textContent = "FFmpeg not found — click Install FFmpeg to enable Recording & Virtual Camera.";
      if (btn) btn.style.display = "inline-flex";
    }
  }
  $("btnCheckFfmpeg")?.addEventListener("click", refreshFfmpegStatus);
  $("btnInstallFfmpeg")?.addEventListener("click", async () => {
    const btn = $("btnInstallFfmpeg");
    if (btn) { btn.disabled = true; btn.textContent = "Installing…"; }
    $("ffmpegStatusText").textContent = "Downloading official FFmpeg build (may take ~30–60s)…";
    toast("Downloading FFmpeg — please wait…");
    const res = await api("/api/ffmpeg/install", { method: "POST" });
    if (btn) { btn.disabled = false; btn.textContent = "Install FFmpeg"; }
    if (res.ok) {
      toast("FFmpeg installed successfully!");
    } else {
      toast(res.error || "FFmpeg install failed", "error");
    }
    refreshFfmpegStatus();
  });

  // ---- Log Reader & Export ZIP to Downloads ----
  let allLogs = [];
  let logFilter = "all";
  function renderLogs() {
    const box = $("logBox");
    if (!box) return;
    const filtered = allLogs.filter((l) => logFilter === "all" || (l.level || "info").toLowerCase() === logFilter);
    if (!filtered.length) {
      box.textContent = logFilter === "all" ? "No logs recorded yet." : `No ${logFilter} logs yet.`;
      return;
    }
    box.textContent = filtered.map((l) => `[${l.time}] [${(l.level || "info").toUpperCase()}] ${l.message}`).join("\n");
    box.scrollTop = box.scrollHeight;
  }
  async function refreshLogs() {
    const res = await api("/api/logs");
    if (res.ok && Array.isArray(res.logs)) {
      allLogs = res.logs;
      const kb = ((res.file_size || 0) / 1024).toFixed(1);
      if ($("logFileMeta")) $("logFileMeta").textContent = `${res.path} · ${kb} KB`;
      renderLogs();
    }
  }
  document.querySelectorAll("[data-log-filter]").forEach((btn) => {
    btn.addEventListener("click", () => {
      document.querySelectorAll("[data-log-filter]").forEach((b) => b.classList.remove("active"));
      btn.classList.add("active");
      logFilter = btn.dataset.logFilter || "all";
      renderLogs();
    });
  });
  $("btnRefreshLogs")?.addEventListener("click", refreshLogs);
  $("btnCopyLogs")?.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText($("logBox")?.textContent || "");
      toast("Logs copied to clipboard");
    } catch {
      toast("Could not copy logs", "error");
    }
  });
  $("btnClearLogs")?.addEventListener("click", async () => {
    await api("/api/logs/clear", { method: "POST" });
    refreshLogs();
    toast("Logs cleared");
  });
  $("btnExportLogs")?.addEventListener("click", async () => {
    const btn = $("btnExportLogs");
    if (btn) { btn.disabled = true; btn.textContent = "Exporting…"; }
    await reportPerfSample();
    const res = await api("/api/logs/export", { method: "POST" });
    if (btn) { btn.disabled = false; btn.textContent = "Export Logs (.zip)"; }
    if (res.ok) {
      toast(`Saved ${res.file} to Downloads!`);
    } else {
      toast(res.error || "Log export failed", "error");
    }
    refreshLogs();
  });

  // ---- Sources / ADB ----
  async function refreshAdb() {
    const st = await api("/api/state");
    $("adbToolStatus").textContent = `scrcpy: ${st.tools.scrcpy_available ? (st.tools.scrcpy_version || "ready") + " (" + st.tools.scrcpy_path + ")" : "not found"}`;
    const data = await api("/api/adb/devices");
    const list = $("adbDeviceList");
    if (!data.devices || !data.devices.length) {
      list.innerHTML = `<div class="meta-line">${data.error ? data.error : "No ADB devices connected. Plug in Android with USB Debugging ON (Allow dialog on phone) or pair wirelessly."}</div>`;
      return;
    }
    list.innerHTML = data.devices.map((d) => `
      <div class="device-row">
        <div class="device-meta">
          <strong>${d.model} <span class="badge ${d.ready ? "ok" : "warn"}">${d.state}</span></strong>
          <small>${d.serial} · ${d.transport.toUpperCase()}</small>
        </div>
        <div class="btn-row">
          ${d.transport === "usb" && d.ready ? `<button class="card-btn" onclick="window._tcpip('${d.serial}')">USB → Wi-Fi</button>` : ""}
          <button class="primary-pill" onclick="window._startScrcpy('${d.serial}')" ${d.ready ? "" : "disabled"}>${d.casting ? "Restart" : "Cast"}</button>
        </div>
      </div>
    `).join("");
  }

  window._startScrcpy = async (serial) => {
    const res = await api("/api/scrcpy/start", { method: "POST", body: JSON.stringify({ serial }) });
    if (res.ok) toast(`Launched scrcpy for ${serial}`);
    else toast(res.error || "scrcpy failed", "error");
  };
  window._tcpip = async (serial) => {
    $("adbOutput").textContent = `Switching ${serial} to wireless ADB…`;
    const res = await api("/api/adb/switch_wifi", { method: "POST", body: JSON.stringify({ serial, port: 5555 }) });
    $("adbOutput").textContent = res.output;
    toast(res.ok ? `Connected wirelessly: ${res.target}` : res.output, res.ok ? "info" : "error");
    refreshAdb();
  };

  $("btnRefreshAdb").addEventListener("click", refreshAdb);
  $("btnAdbConnect").addEventListener("click", async () => {
    const res = await api("/api/adb/connect", { method: "POST", body: JSON.stringify({ host_port: $("adbConnectAddr").value }) });
    $("adbOutput").textContent = res.output;
    refreshAdb();
  });
  $("btnAdbPair").addEventListener("click", async () => {
    const res = await api("/api/adb/pair", {
      method: "POST",
      body: JSON.stringify({ host_port: $("adbPairAddr").value, code: $("adbPairCode").value }),
    });
    $("adbOutput").textContent = res.output;
  });
  $("btnAoaStart").addEventListener("click", async () => {
    const res = await api("/api/aoa/start", { method: "POST", body: "{}" });
    toast(res.ok ? "AOA receiver listening…" : res.error, res.ok ? "info" : "error");
  });
  $("btnAoaStop").addEventListener("click", async () => {
    await api("/api/aoa/stop", { method: "POST", body: "{}" });
    toast("AOA receiver stopped");
  });

  // ---- Drivers ----
  async function scanDrivers() {
    $("driverDevicesTable").innerHTML = `<p class="meta-line">Scanning Windows USB PnP devices…</p>`;
    const data = await api("/api/drivers");
    const s = data.summary || {};
    $("driverStats").innerHTML = `
      <div class="stat-card"><span>Total USB</span><strong>${s.total_usb ?? 0}</strong></div>
      <div class="stat-card"><span>Android Candidates</span><strong>${s.android_candidates ?? 0}</strong></div>
      <div class="stat-card"><span>AOA Ready</span><strong>${s.aoa_ready ?? 0}</strong></div>
      <div class="stat-card"><span>ADB Ready</span><strong>${s.adb_ready ?? 0}</strong></div>
    `;
    const rows = (data.android_devices?.length ? data.android_devices : data.devices || []).slice(0, 40);
    $("driverDevicesTable").innerHTML = rows.length ? `
      <table>
        <thead><tr><th>Device</th><th>VID:PID</th><th>Driver / Service</th><th>Mode</th><th>Guidance</th></tr></thead>
        <tbody>
          ${rows.map((d) => {
            const cls = (d.driver_mode === "AOA_READY" || d.driver_mode === "ADB_READY") ? "ok"
              : (d.driver_mode === "WINUSB" || d.driver_mode === "LIBUSBK") ? "info" : "warn";
            const needsFix = (d.driver_mode === "NEEDS_WINUSB" || d.driver_mode === "OEM_DRIVER");
            const actionHtml = needsFix
              ? `<button class="card-btn" data-fix-device="${String(d.name || d.vendor || "Android Device").replace(/"/g, "&quot;")}" data-fix-vid="${String(d.vid || "")}" data-fix-pid="${String(d.pid || "")}" data-fix-mi="${String(d.mi || "")}" style="padding:4px 9px;font-size:11.5px">Fix Driver</button>`
              : (d.recommendation || d.status || "—");
            return `<tr>
              <td><strong>${d.name || d.vendor || "USB Device"}</strong><br><small style="color:var(--text-muted)">${d.vendor || "Android"}</small></td>
              <td><code>${d.vid || "—"}:${d.pid || "—"}</code>${d.mi ? ` <small>MI_${d.mi}</small>` : ""}</td>
              <td><code>${d.service || d.class || "USB"}</code></td>
              <td><span class="badge ${cls}">${d.driver_label || d.status || "Detected"}</span></td>
              <td>${actionHtml}</td>
            </tr>`;
          }).join("")}
        </tbody>
      </table>
    ` : `<p class="meta-line">${data.error || "No USB devices found."}</p>`;
    $("driverDevicesTable").querySelectorAll("[data-fix-device]").forEach((b) => {
      b.addEventListener("click", () => openUsbFixModal(b.dataset.fixDevice || "Your Android Phone / Tablet", b.dataset.fixVid || "", b.dataset.fixPid || "", b.dataset.fixMi || ""));
    });

    $("supportedDriversList").innerHTML = (data.supported_drivers || []).map((dr) => `
      <div class="driver-info-card">
        <strong>${dr.name}</strong>
        <p>${dr.purpose}</p>
      </div>
    `).join("");
  }
  $("btnScanDrivers").addEventListener("click", scanDrivers);

  // ---- Native 1-Click USB Setup Modal ----
  const usbFixAutoShownKeys = new Set();
  let lastUsbFixDevice = "Your Android Phone / Tablet";
  let lastUsbFixVid = "";
  let lastUsbFixPid = "";
  let lastUsbFixMi = "";
  function usbKeyFrom(vid, pid, name) {
    if (vid && pid) return `${vid}:${pid}`.toUpperCase();
    const m = String(name || "").match(/\(([0-9A-Fa-f]{4}:[0-9A-Fa-f]{4})\)/);
    return m ? m[1].toUpperCase() : String(name || "unknown").toUpperCase();
  }
  function openUsbFixModal(deviceName, vid, pid, mi) {
    const clean = (deviceName || "").trim() || "Your Android Phone / Tablet";
    lastUsbFixDevice = clean;
    if (vid !== undefined) lastUsbFixVid = String(vid || "").replace(/[^0-9A-Fa-f]/g, "").toUpperCase();
    if (pid !== undefined) lastUsbFixPid = String(pid || "").replace(/[^0-9A-Fa-f]/g, "").toUpperCase();
    if (mi !== undefined) lastUsbFixMi = String(mi || "").replace(/[^0-9A-Fa-f]/g, "").toUpperCase();
    if (!lastUsbFixVid || !lastUsbFixPid) {
      const m = clean.match(/\(([0-9A-Fa-f]{4}):([0-9A-Fa-f]{4})\)/);
      if (m) { lastUsbFixVid = m[1].toUpperCase(); lastUsbFixPid = m[2].toUpperCase(); }
    }
    if ($("usbFixDeviceName")) $("usbFixDeviceName").textContent = clean;
    if ($("usbFixStepDevice")) $("usbFixStepDevice").textContent = clean;
    if ($("usbFixDeviceIds")) {
      $("usbFixDeviceIds").textContent = (lastUsbFixVid && lastUsbFixPid)
        ? `Ready for 1-click WinUSB install (${lastUsbFixVid}:${lastUsbFixPid}${lastUsbFixMi ? ` MI_${lastUsbFixMi}` : ""})`
        : "Pick your phone in USB Drivers for 1-click install, or click Open Zadig below.";
    }
    if ($("usbFixStatus")) {
      $("usbFixStatus").innerHTML = `Click <strong>Fix Driver (1 Click)</strong> below and tap <strong>Yes</strong> on the Windows popup. GhostifyCast uses built-in <strong>libwdi</strong> to install Microsoft's official <strong>WinUSB</strong> driver automatically.`;
    }
    const autoBtn = $("btnUsbFixAuto");
    if (autoBtn) {
      autoBtn.disabled = false;
      autoBtn.textContent = (lastUsbFixVid && lastUsbFixPid) ? "Fix Driver (1 Click)" : "Open Zadig";
    }
    $("usbFixModal")?.classList.add("open");
  }
  function closeUsbFixModal() {
    usbFixAutoShownKeys.add(usbKeyFrom(lastUsbFixVid, lastUsbFixPid, lastUsbFixDevice));
    $("usbFixModal")?.classList.remove("open");
  }
  $("btnUsbFixClose")?.addEventListener("click", closeUsbFixModal);
  $("usbFixModal")?.addEventListener("click", (e) => {
    if (e.target === $("usbFixModal")) closeUsbFixModal();
  });
  $("btnUsbFixWifi")?.addEventListener("click", () => {
    closeUsbFixModal();
    setModePill("wifi");
    switchView("cast");
    toast("Switched to Wi-Fi Cast — no USB driver needed!");
  });
  let usbFixTimerId = null;
  let usbFixEndTs = 0;
  function stopUsbFixProgress() {
    if (usbFixTimerId) {
      clearInterval(usbFixTimerId);
      usbFixTimerId = null;
    }
  }
  function formatMmSs(sec) {
    const s = Math.max(0, Math.floor(sec));
    const m = Math.floor(s / 60);
    const r = s % 60;
    return `${String(m).padStart(2, "0")}:${String(r).padStart(2, "0")}`;
  }
  function openUsbReplugModal(devName) {
    if ($("usbReplugSub")) {
      $("usbReplugSub").textContent = `Microsoft WinUSB driver was installed for ${devName || "your device"}. Follow these 3 quick steps:`;
    }
    $("usbReplugModal")?.classList.add("open");
  }
  function closeUsbReplugModal() {
    $("usbReplugModal")?.classList.remove("open");
  }
  $("btnUsbReplugClose")?.addEventListener("click", closeUsbReplugModal);
  $("usbReplugModal")?.addEventListener("click", (e) => {
    if (e.target === $("usbReplugModal")) closeUsbReplugModal();
  });
  $("btnUsbReplugStart")?.addEventListener("click", () => {
    closeUsbReplugModal();
    switchView("mirror");
    $("btnPrimaryAction")?.click();
  });

  $("btnUsbFixAuto")?.addEventListener("click", async (e) => {
    const btn = e.currentTarget;
    if (!lastUsbFixVid || !lastUsbFixPid) {
      return launchZadigHelper(btn);
    }
    stopUsbFixProgress();
    btn.disabled = true;
    btn.textContent = "Installing…";
    const wrap = $("usbFixProgressWrap");
    const bar = $("usbFixProgressBar");
    const timerEl = $("usbFixTimer");
    const pctEl = $("usbFixPct");
    const stageEl = $("usbFixStageLabel");
    if (wrap) wrap.style.display = "block";
    if (bar) { bar.className = "usb-fix-fill"; bar.style.width = "10%"; }
    if (pctEl) pctEl.textContent = "10%";
    if (stageEl) stageEl.textContent = "Waiting for Windows Admin (Yes) popup…";
    if ($("usbFixStatus")) {
      $("usbFixStatus").textContent = "Tap Yes on the Windows Admin popup — this can take up to 5 minutes on some PCs.";
    }

    const totalSec = 300; // 5 minutes
    const startMs = Date.now();
    usbFixEndTs = startMs + totalSec * 1000;
    if (timerEl) timerEl.textContent = "05:00";

    usbFixTimerId = setInterval(() => {
      const rem = Math.max(0, Math.ceil((usbFixEndTs - Date.now()) / 1000));
      const elapsedSec = (Date.now() - startMs) / 1000;
      if (timerEl) timerEl.textContent = formatMmSs(rem);
      // Smooth asymptotic progress (10% -> 92% while waiting)
      const pct = Math.min(92, Math.round(10 + 82 * (1 - Math.exp(-elapsedSec / 28))));
      if (bar) bar.style.width = `${pct}%`;
      if (pctEl) pctEl.textContent = `${pct}%`;
      if (stageEl) {
        if (elapsedSec < 4) stageEl.textContent = "Waiting for Windows Admin (Yes) popup…";
        else if (elapsedSec < 12) stageEl.textContent = "Preparing WinUSB driver package…";
        else if (elapsedSec < 35) stageEl.textContent = "Installing Microsoft WinUSB driver…";
        else stageEl.textContent = "Still working — Windows is finishing driver setup…";
      }
      if (rem <= 0) stopUsbFixProgress();
    }, 500);

    try {
      const res = await api("/api/drivers/auto-install", {
        method: "POST",
        body: JSON.stringify({
          vid: lastUsbFixVid,
          pid: lastUsbFixPid,
          name: lastUsbFixDevice,
          mi: lastUsbFixMi || undefined,
        }),
      });
      stopUsbFixProgress();
      if (res.ok) {
        if (bar) { bar.className = "usb-fix-fill ok"; bar.style.width = "100%"; }
        if (pctEl) pctEl.textContent = "100%";
        if (stageEl) stageEl.textContent = "WinUSB installed successfully!";
        if (timerEl) timerEl.textContent = "Done";
        btn.textContent = "Installed ✓";
        toast("WinUSB driver installed! Unplug & replug USB.");
        setTimeout(() => {
          closeUsbFixModal();
          openUsbReplugModal(lastUsbFixDevice);
          scanDrivers();
        }, 700);
      } else {
        if (bar) { bar.className = "usb-fix-fill err"; }
        if (stageEl) stageEl.textContent = "Install did not finish";
        if ($("usbFixStatus")) {
          $("usbFixStatus").textContent = res.error || "Could not auto-install driver. Try Open Zadig below.";
        }
        toast(res.error || "Driver install failed", "error");
        btn.disabled = false;
        btn.textContent = "Try Again";
      }
    } catch {
      stopUsbFixProgress();
      if (bar) bar.className = "usb-fix-fill err";
      if (stageEl) stageEl.textContent = "Installer error";
      toast("Driver installer error", "error");
      btn.disabled = false;
      btn.textContent = "Fix Driver (1 Click)";
    }
  });
  $("btnUsbFixLaunch")?.addEventListener("click", (e) => launchZadigHelper(e.currentTarget));

  async function launchZadigHelper(btn) {
    const orig = btn ? btn.textContent : "";
    if (btn) { btn.disabled = true; btn.textContent = "Opening Zadig…"; }
    toast("Opening Zadig — follow the 5 quick steps on screen.");
    try {
      const res = await api("/api/drivers/zadig", { method: "POST" });
      if (res.ok) {
        toast("Zadig opened! Pick your device → WinUSB → Replace Driver.");
      } else {
        toast(res.error || "Could not launch Zadig", "error");
      }
    } catch {
      toast("Failed to start Zadig helper", "error");
    } finally {
      if (btn) { btn.disabled = false; btn.textContent = orig || "Setup USB Driver (Zadig)"; }
    }
  }
  $("btnLaunchZadig")?.addEventListener("click", () => openUsbFixModal(lastUsbFixDevice));

  // ---- Captures ----
  let activePlayerName = "";
  function openCapturePlayer(name, type, url) {
    const modal = $("capPlayerModal");
    const stage = $("capPlayerStage");
    if (!modal || !stage) return;
    activePlayerName = name;
    $("capPlayerTitle").textContent = name;
    if (type === "video") {
      stage.innerHTML = `<video src="${url}" controls autoplay playsinline></video>`;
    } else {
      stage.innerHTML = `<img src="${url}" alt="${name}" />`;
    }
    modal.classList.add("open");
  }
  function closeCapturePlayer() {
    const modal = $("capPlayerModal");
    const stage = $("capPlayerStage");
    if (modal) modal.classList.remove("open");
    if (stage) {
      const v = stage.querySelector("video");
      if (v) { try { v.pause(); } catch {} }
      stage.innerHTML = "";
    }
  }
  $("btnCapPlayerClose")?.addEventListener("click", closeCapturePlayer);
  $("btnCapPlayerDone")?.addEventListener("click", closeCapturePlayer);
  $("btnCapPlayerFolder")?.addEventListener("click", () => {
    if (activePlayerName) api("/api/captures/share", { method: "POST", body: JSON.stringify({ name: activePlayerName }) });
  });
  $("capPlayerModal")?.addEventListener("click", (e) => {
    if (e.target.id === "capPlayerModal") closeCapturePlayer();
  });

  function showDeleteConfirm(name) {
    return new Promise((resolve) => {
      const modal = $("capDeleteModal");
      const btnCancel = $("btnCapDeleteCancel");
      const btnConfirm = $("btnCapDeleteConfirm");
      if (!modal || !btnCancel || !btnConfirm) { resolve(true); return; }
      $("capDeleteFileName").textContent = name;
      modal.classList.add("open");

      const done = (val) => {
        modal.classList.remove("open");
        btnCancel.removeEventListener("click", onCancel);
        btnConfirm.removeEventListener("click", onConfirm);
        modal.removeEventListener("click", onBackdrop);
        document.removeEventListener("keydown", onKey);
        resolve(val);
      };
      const onCancel = () => done(false);
      const onConfirm = () => done(true);
      const onBackdrop = (e) => { if (e.target === modal) done(false); };
      const onKey = (e) => { if (e.key === "Escape") done(false); };

      btnCancel.addEventListener("click", onCancel);
      btnConfirm.addEventListener("click", onConfirm);
      modal.addEventListener("click", onBackdrop);
      document.addEventListener("keydown", onKey);
    });
  }

  async function refreshCaptures() {
    const data = await api("/api/captures");
    $("capturesFolderText").textContent = data.folder;
    const grid = $("capturesGrid");
    if (!data.items.length) {
      grid.innerHTML = `<div class="meta-line">No screenshots or recordings yet.</div>`;
      return;
    }
    grid.innerHTML = data.items.map((it) => {
      const isImg = it.type === "image";
      return `
      <div class="capture-card">
        <div class="cap-thumb" data-play="${it.url}" data-play-type="${it.type}" data-play-name="${it.name}" title="Click to ${isImg ? "preview" : "play"}">
          ${isImg
            ? `<img src="${it.url}" alt="${it.name}" />`
            : `<video class="cap-vid-thumb" src="${it.url}#t=0.5" preload="metadata" muted playsinline></video>
               <div class="cap-play-overlay"><span class="cap-play-btn"><svg viewBox="0 0 24 24" fill="currentColor" width="18" height="18"><polygon points="6 4 20 12 6 20 6 4"/></svg></span></div>`}
          <span class="cap-badge ${isImg ? "png" : "mp4"}">${isImg ? "PNG" : "MP4"}</span>
        </div>
        <div class="cap-meta">
          <strong title="${it.name}">${it.name}</strong>
          <small>${it.modified ? `${it.modified} · ` : ""}${(it.size / 1024).toFixed(1)} KB</small>
        </div>
        <div class="cap-actions">
          <button class="cap-btn" data-cap="copy" data-name="${it.name}" title="Copy file">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="9" y="9" width="13" height="13" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/></svg>
          </button>
          <button class="cap-btn" data-cap="cut" data-name="${it.name}" title="Cut file">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="6" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><line x1="20" y1="4" x2="8.12" y2="15.88"/><line x1="14.47" y1="14.48" x2="20" y2="20"/><line x1="8.12" y1="8.12" x2="12" y2="12"/></svg>
          </button>
          <button class="cap-btn" data-cap="share" data-name="${it.name}" title="Share / reveal in Explorer">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="18" cy="5" r="3"/><circle cx="6" cy="12" r="3"/><circle cx="18" cy="19" r="3"/><line x1="8.59" y1="13.51" x2="15.42" y2="17.49"/><line x1="15.41" y1="6.51" x2="8.59" y2="10.49"/></svg>
          </button>
          <button class="cap-btn" data-cap="props" data-name="${it.name}" title="Properties">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><line x1="12" y1="16" x2="12" y2="12"/><line x1="12" y1="8" x2="12.01" y2="8"/></svg>
          </button>
          <button class="cap-btn danger" data-cap="delete" data-name="${it.name}" title="Delete file">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="3 6 5 6 21 6"/><path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6"/><path d="M10 11v6"/><path d="M14 11v6"/><path d="M9 6V4a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2"/></svg>
          </button>
        </div>
      </div>
    `;
    }).join("");

    grid.querySelectorAll("[data-play]").forEach((el) => {
      el.addEventListener("click", () => openCapturePlayer(el.dataset.playName, el.dataset.playType, el.dataset.play));
    });

    grid.querySelectorAll("[data-cap]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        const act = btn.dataset.cap;
        const name = btn.dataset.name;
        if (act === "copy" || act === "cut") {
          const res = await api("/api/captures/clipboard", { method: "POST", body: JSON.stringify({ name, mode: act }) });
          toast(res.ok ? `${act === "cut" ? "Cut" : "Copied"} ${name} to clipboard` : (res.error || "Clipboard failed"), res.ok ? "info" : "error");
        } else if (act === "share") {
          const res = await api("/api/captures/share", { method: "POST", body: JSON.stringify({ name }) });
          toast(res.ok ? `Opened ${name} in Explorer to share` : (res.error || "Share failed"), res.ok ? "info" : "error");
        } else if (act === "props") {
          const res = await api(`/api/captures/properties?name=${encodeURIComponent(name)}`);
          if (!res.ok) { toast(res.error || "Could not load properties", "error"); return; }
          $("capPropsPreview").innerHTML = res.type.includes("Image")
            ? `<img src="${res.url}" alt="${res.name}" />`
            : `<div class="vid-placeholder" style="border-radius:10px">${res.type}</div>`;
          const kb = (res.size / 1024).toFixed(1);
          const mb = (res.size / (1024 * 1024)).toFixed(2);
          $("capPropsList").innerHTML = `
            <div><span>Name</span><strong>${res.name}</strong></div>
            <div><span>Type</span><strong>${res.type}</strong></div>
            <div><span>Size</span><strong>${res.size >= 1048576 ? `${mb} MB` : `${kb} KB`} (${res.size} bytes)</strong></div>
            <div><span>Modified</span><strong>${res.modified || "—"}</strong></div>
            <div><span>Location</span><strong style="word-break:break-all">${res.path}</strong></div>
          `;
          $("btnCapPropsReveal").onclick = () => api("/api/captures/share", { method: "POST", body: JSON.stringify({ name: res.name }) });
          $("capPropsModal").classList.add("open");
        } else if (act === "delete") {
          const ok = await showDeleteConfirm(name);
          if (!ok) return;
          const res = await api("/api/captures/delete", { method: "POST", body: JSON.stringify({ name }) });
          if (res.ok) {
            toast(`Deleted ${name}`);
            refreshCaptures();
          } else {
            toast(res.error || "Delete failed", "error");
          }
        }
      });
    });
  }
  $("btnCapPropsClose").addEventListener("click", () => $("capPropsModal").classList.remove("open"));
  $("btnCapPropsOk").addEventListener("click", () => $("capPropsModal").classList.remove("open"));
  $("capPropsModal").addEventListener("click", (e) => {
    if (e.target.id === "capPropsModal") $("capPropsModal").classList.remove("open");
  });
  $("btnRefreshCaptures").addEventListener("click", refreshCaptures);
  $("btnOpenCaptures").addEventListener("click", () => api("/api/open_folder", { method: "POST", body: JSON.stringify({ target: "captures" }) }));
  $("btnOpenApkFolder")?.addEventListener("click", () => api("/api/open_folder", { method: "POST", body: JSON.stringify({ target: "apk" }) }));

  // ---- Settings ----
  $("btnSaveSettings").addEventListener("click", async () => {
    const payload = {
      resolution: Number($("setResolution").value),
      fps: Number($("setFps").value),
      bitrate_mbps: Number($("setBitrate").value),
      enable_audio: $("setAudio").checked,
      ui_sounds: $("setUiSounds") ? $("setUiSounds").checked : true,
      stay_awake: $("setStayAwake").checked,
      turn_screen_off: $("setScreenOff").checked,
      scrcpy_dir: $("setScrcpyDir").value.trim(),
      update_manifest_url: $("setUpdateUrl").value.trim(),
      aoa_profile: $("setAoaProfile").value,
      theme: $("setTheme").value,
    };
    await api("/api/settings", { method: "POST", body: JSON.stringify(payload) });
    applyTheme(payload.theme);
    toast("Settings saved");
    refreshState();
  });

  // ---- GPU-Accelerated WebCodecs H.264 VideoDecoder (Ultra-Low Latency, 60 FPS) ----
  let videoDecoder = null;
  let decoderConfigured = false;
  let cachedSps = null;
  let cachedPps = null;
  let waitingForKey = true;
  let frameTsUs = 0;

  function splitAnnexBNals(bytes) {
    const nals = [];
    let i = 0;
    const len = bytes.length;
    const findStart = (from) => {
      for (let p = from; p < len - 3; p++) {
        if (bytes[p] === 0 && bytes[p + 1] === 0) {
          if (bytes[p + 2] === 1) return { idx: p, scLen: 3 };
          if (p + 3 < len && bytes[p + 2] === 0 && bytes[p + 3] === 1) return { idx: p, scLen: 4 };
        }
      }
      return null;
    };
    let cur = findStart(0);
    while (cur) {
      const dataStart = cur.idx + cur.scLen;
      const next = findStart(dataStart);
      const end = next ? next.idx : len;
      if (end > dataStart) {
        nals.push(bytes.subarray(dataStart, end));
      }
      cur = next;
    }
    return nals;
  }

  function hex2(n) {
    return n.toString(16).padStart(2, "0");
  }

  function resetVideoDecoder() {
    if (videoDecoder) {
      try { videoDecoder.close(); } catch (_) {}
    }
    videoDecoder = null;
    decoderConfigured = false;
    cachedSps = null;
    cachedPps = null;
    waitingForKey = true;
    frameTsUs = 0;
  }

  function flushPendingFrame() {
    rafScheduled = false;
    const frame = pendingFrame;
    if (!frame) return;
    pendingFrame = null;
    const w = frame.displayWidth || frame.codedWidth;
    const h = frame.displayHeight || frame.codedHeight;
    if (canvas.width !== w || canvas.height !== h) {
      canvas.width = w;
      canvas.height = h;
    }
    ctx.drawImage(frame, 0, 0);
    if (snapshotWaiter) {
      const cb = snapshotWaiter;
      snapshotWaiter = null;
      try {
        const off = document.createElement("canvas");
        off.width = w;
        off.height = h;
        off.getContext("2d", { alpha: false }).drawImage(frame, 0, 0);
        off.toBlob((blob) => cb(blob), "image/png");
      } catch (_) {
        cb(null);
      }
    }
    frame.close();
    if (appState?.state && (!appState.state.streaming || appState.state.width !== w || appState.state.height !== h)) {
      appState.state.width = w;
      appState.state.height = h;
      appState.state.streaming = true;
      $("mirrorStage").classList.add("live");
      $("statRes").textContent = `${w}×${h}`;
      $("headerStatusText").textContent = appState.state.device?.name || "Connected";
    }
  }

  function ensureDecoderConfigured(sps) {
    if (!("VideoDecoder" in window) || !sps || sps.length < 4) return false;
    const codec = `avc1.${hex2(sps[1])}${hex2(sps[2])}${hex2(sps[3])}`;
    if (videoDecoder && decoderConfigured && videoDecoder.state === "configured" && videoDecoder._ghostifyCodec === codec) return true;
    try {
      if (videoDecoder) {
        try { videoDecoder.close(); } catch (_) {}
      }
      videoDecoder = new VideoDecoder({
        output: (frame) => {
          // V-synced latest-frame painting eliminates main-thread stutter & tearing
          if (pendingFrame) {
            try { pendingFrame.close(); } catch (_) {}
          }
          pendingFrame = frame;
          if (!rafScheduled) {
            rafScheduled = true;
            requestAnimationFrame(flushPendingFrame);
          }
        },
        error: () => {
          decoderConfigured = false;
          waitingForKey = true;
        },
      });
      videoDecoder._ghostifyCodec = codec;
      videoDecoder.configure({
        codec,
        hardwareAcceleration: "prefer-hardware",
        optimizeForLatency: true,
      });
      decoderConfigured = true;
      return true;
    } catch (_) {
      decoderConfigured = false;
      return false;
    }
  }

  function concatAnnexB(nalList) {
    let total = 0;
    for (const n of nalList) total += 4 + n.length;
    const out = new Uint8Array(total);
    let off = 0;
    for (const n of nalList) {
      out[off] = 0; out[off + 1] = 0; out[off + 2] = 0; out[off + 3] = 1;
      out.set(n, off + 4);
      off += 4 + n.length;
    }
    return out;
  }

  function feedH264(bytes) {
    const nals = splitAnnexBNals(bytes);
    if (!nals.length) return;
    let hasIdr = false;
    let spsChanged = false;
    let newPps = null;
    const accessUnit = [];
    for (const nal of nals) {
      const t = nal[0] & 0x1f;
      if (t === 7) {
        // Detect resolution/orientation SPS change and reconfigure cleanly
        if (!cachedSps || cachedSps.length !== nal.length || !nal.every((b, i) => b === cachedSps[i])) {
          spsChanged = true;
        }
        cachedSps = nal;
      } else if (t === 8) {
        newPps = nal;
        cachedPps = nal;
      } else if (t === 5) {
        hasIdr = true;
        accessUnit.push(nal);
      } else if (t === 1) {
        accessUnit.push(nal);
      }
    }
    if (spsChanged && cachedSps) {
      decoderConfigured = false;
      waitingForKey = true;
      // Only clear old PPS if this same packet did NOT already contain the fresh PPS!
      if (!newPps) cachedPps = null;
      ensureDecoderConfigured(cachedSps);
    }
    if (!accessUnit.length) return;
    if (!decoderConfigured && cachedSps) ensureDecoderConfigured(cachedSps);
    if (!videoDecoder || !decoderConfigured || videoDecoder.state !== "configured") return;

    // Never feed a delta P-frame to a freshly configured decoder (eliminates 5-second start glitch!)
    if (waitingForKey) {
      if (!hasIdr || !cachedSps || !cachedPps) return;
      waitingForKey = false;
    }

    // Never drop a single P-frame mid-GOP (causes 5-second macroblock glitch on Wi-Fi TCP bursts!).
    // Only shed load on severe backlog (>12 queued frames), then wait cleanly for the next IDR keyframe.
    if (!hasIdr && videoDecoder.decodeQueueSize > 12) {
      perfVideoDrops += 1;
      waitingForKey = true;
      return;
    }

    let chunkBytes;
    if (hasIdr && cachedSps && cachedPps) {
      chunkBytes = concatAnnexB([cachedSps, cachedPps, ...accessUnit]);
    } else {
      chunkBytes = concatAnnexB(accessUnit);
    }
    frameTsUs += 16667;
    try {
      videoDecoder.decode(new EncodedVideoChunk({
        type: hasIdr ? "key" : "delta",
        timestamp: frameTsUs,
        data: chunkBytes,
      }));
    } catch (_) {
      decoderConfigured = false;
      waitingForKey = true;
    }
  }

  function getAudioJitterProfile() {
    const mode = String(appState?.state?.mode || "").toLowerCase();
    const isWifi = mode.includes("wifi");
    let prof = audioLatencyMode;
    if (prof === "auto") {
      prof = isWifi ? "balanced" : "gaming";
    }
    if (prof === "gaming") {
      // USB Gaming mode: ultra-tight 20–60ms buffer (instant gunshots/footsteps)
      return { start: 0.02, maxLead: 0.06, resetTo: 0.025, recover: 0.02 };
    }
    if (prof === "stable") {
      // Weak Wi-Fi / noisy network fallback
      return { start: 0.08, maxLead: 0.25, resetTo: 0.1, recover: 0.06 };
    }
    // Balanced Wi-Fi mode (3x tighter than old 450ms buffer)
    return { start: 0.045, maxLead: 0.14, resetTo: 0.05, recover: 0.035 };
  }

  $("setAudioLatency")?.addEventListener("change", (e) => {
    audioLatencyMode = e.target.value || "auto";
    localStorage.setItem("gc_audio_latency", audioLatencyMode);
    if (audioCtx) {
      const p = getAudioJitterProfile();
      nextAudioTime = audioCtx.currentTime + p.start;
    }
    toast(`Audio latency: ${e.target.selectedOptions?.[0]?.textContent || audioLatencyMode}`);
  });
  if ($("setAudioLatency")) $("setAudioLatency").value = audioLatencyMode;

  // ---- App-Only Delay & Performance Telemetry Reporter (every 5s while streaming) ----
  async function reportPerfSample() {
    try {
      const now = audioCtx ? audioCtx.currentTime : 0;
      const bufMs = audioCtx ? Math.max(0, (nextAudioTime - now) * 1000) : 0;
      const baseMs = audioCtx && typeof audioCtx.baseLatency === "number" ? audioCtx.baseLatency * 1000 : 0;
      const outMs = audioCtx && typeof audioCtx.outputLatency === "number" ? audioCtx.outputLatency * 1000 : 0;
      await api("/api/logs/perf", {
        method: "POST",
        body: JSON.stringify({
          audio_latency_mode: audioLatencyMode,
          audio_buffer_ms: Math.round(bufMs * 10) / 10,
          audio_base_latency_ms: Math.round(baseMs * 10) / 10,
          audio_output_latency_ms: Math.round(outMs * 10) / 10,
          audio_underruns: perfAudioUnderruns,
          audio_resets: perfAudioResets,
          audio_muted: audioMuted,
          audio_deafened: audioDeafened,
          decode_queue_size: videoDecoder ? (videoDecoder.decodeQueueSize || 0) : 0,
          dropped_frames: perfVideoDrops,
        }),
      });
    } catch (_) {}
  }
  setInterval(() => {
    if (appState?.state?.streaming) reportPerfSample();
  }, 5000);

  // ---- Audio (Adaptive Low-Latency Web Audio API — USB Gaming & Smooth Wi-Fi) ----
  function playPcm(bytes) {
    const p = getAudioJitterProfile();
    if (!audioCtx) {
      const AC = window.AudioContext || window.webkitAudioContext;
      if (!AC) return;
      audioCtx = new AC({ sampleRate: 44100, latencyHint: "interactive" });
      audioGain = audioCtx.createGain();
      audioGain.gain.value = audioMuted ? 0 : (audioVolume / 100);
      audioGain.connect(audioCtx.destination);
      nextAudioTime = audioCtx.currentTime + p.start;
      applyAudioSink();
    }
    if (audioCtx.state === "suspended") audioCtx.resume().catch(() => {});
    if (audioMuted) return;
    const samples = bytes.byteLength >> 2; // 2ch * 2 bytes
    if (samples <= 0) return;
    const now = audioCtx.currentTime;
    let applyFade = false;
    // Adaptive jitter buffer: tight 60ms cap on USB gaming, 140ms on Wi-Fi
    if (nextAudioTime - now > p.maxLead) {
      nextAudioTime = now + p.resetTo;
      perfAudioResets += 1;
      applyFade = true;
    } else if (nextAudioTime < now) {
      nextAudioTime = now + p.recover;
      perfAudioUnderruns += 1;
      applyFade = true;
    }
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    const buf = audioCtx.createBuffer(2, samples, 44100);
    const L = buf.getChannelData(0);
    const R = buf.getChannelData(1);
    const inv = 1 / 32768;
    for (let i = 0; i < samples; i++) {
      L[i] = view.getInt16(i * 4, true) * inv;
      R[i] = view.getInt16(i * 4 + 2, true) * inv;
    }
    if (applyFade && samples > 64) {
      // Smooth 1.5 ms ramp prevents audible clicks or mute cuts on Wi-Fi recovery
      for (let i = 0; i < 64; i++) {
        const g = i / 64;
        L[i] *= g;
        R[i] *= g;
      }
    }
    const src = audioCtx.createBufferSource();
    src.buffer = buf;
    src.connect(audioGain || audioCtx.destination);
    src.start(nextAudioTime);
    nextAudioTime += buf.duration;
  }

  let decoding = false;
  function connectWs() {
    const proto = location.protocol === "https:" ? "wss" : "ws";
    ws = new WebSocket(`${proto}://${location.host}/ws`);
    ws.binaryType = "arraybuffer";
    ws.onmessage = async (ev) => {
      if (typeof ev.data === "string") {
        const msg = JSON.parse(ev.data);
        if (msg.type === "state" || msg.type === "telemetry") {
          const wasStreaming = Boolean(appState?.state?.streaming);
          appState = appState || {};
          appState.state = msg.state;
          if (wasStreaming && !msg.state?.streaming) {
            resetVideoDecoder();
            if (audioCtx) nextAudioTime = audioCtx.currentTime;
            canvas.width = 0;
            canvas.height = 0;
          }
          renderState(msg.state);
        } else if (msg.type === "app_update_available" && msg.update) {
          showUpdatePopup(msg.update);
        } else if (msg.type === "vcam" && msg.vcam) {
          renderVcam(msg.vcam);
        } else if (msg.type === "toast") {
          const text = String(msg.message || "");
          const isUsbDriverErr = /entity not found|winusb|libusbk|mtp driver|oem\/mtp|aoa handshake failed|cannot open/i.test(text);
          if (isUsbDriverErr && msg.level === "error") {
            const vidPid = text.match(/([0-9A-Fa-f]{4}:[0-9A-Fa-f]{4})/);
            const nameMatch = text.match(/([A-Za-z][A-Za-z0-9 /+_-]{1,36}?\s*\([0-9A-Fa-f]{4}:[0-9A-Fa-f]{4}\))/);
            const dev = nameMatch ? nameMatch[1].trim() : (vidPid ? `Android Device (${vidPid[1].toUpperCase()})` : "Your Android Phone / Tablet");
            const key = vidPid ? vidPid[1].toUpperCase() : dev.toUpperCase();
            const isOpen = $("usbFixModal")?.classList.contains("open");
            const isWifi = String(appState?.state?.mode || "").toLowerCase().includes("wifi");
            if (!isOpen && !isWifi && !appState?.state?.streaming && !usbFixAutoShownKeys.has(key)) {
              usbFixAutoShownKeys.add(key);
              const [v, p] = vidPid ? vidPid[1].toUpperCase().split(":") : ["", ""];
              openUsbFixModal(dev, v, p, "");
            } else if (!usbFixAutoShownKeys.has(key)) {
              toast(`${dev} needs a 1-time USB driver setup.`, "info");
            }
          } else {
            toast(text, msg.level);
          }
        } else if (msg.type === "log" && msg.entry) {
          allLogs.push(msg.entry);
          if (allLogs.length > 400) allLogs.splice(0, allLogs.length - 400);
          renderLogs();
        }
        return;
      }
      const arr = new Uint8Array(ev.data);
      const tag = arr[0];
      const payload = arr.subarray(1);
      if (tag === 3 || tag === 4) {
        // Raw H.264 -> WebCodecs GPU VideoDecoder (ultra-low latency)
        feedH264(payload);
      } else if (tag === 1 && !decoding) {
        decoding = true;
        try {
          const blob = new Blob([payload], { type: "image/jpeg" });
          const bmp = await createImageBitmap(blob);
          if (canvas.width !== bmp.width || canvas.height !== bmp.height) {
            canvas.width = bmp.width;
            canvas.height = bmp.height;
          }
          ctx.drawImage(bmp, 0, 0);
          bmp.close();
          if (appState?.state) {
            appState.state.width = canvas.width;
            appState.state.height = canvas.height;
            appState.state.streaming = true;
            $("mirrorStage").classList.add("live");
            $("statRes").textContent = `${canvas.width}×${canvas.height}`;
          }
        } catch (_) {
        } finally {
          decoding = false;
        }
      } else if (tag === 2) {
        playPcm(payload);
      }
    };
    ws.onclose = () => setTimeout(connectWs, 1500);
  }

  // ---- First-Run Startup Setup Wizard ----
  let wizardStep = 0;
  const WIZARD_TOTAL = 4;

  function renderLegalConsent() {
    const accepted = Boolean(appState?.settings?.terms_accepted);
    const ts = appState?.settings?.terms_accepted_at || "";
    const badge = $("legalConsentBadge");
    badge.className = `badge ${accepted ? "ok" : "warn"}`;
    badge.textContent = accepted ? `Accepted${ts ? " · " + ts.slice(0, 10) : ""}` : "Consent Required";
    $("btnLegalAccept").style.display = accepted ? "none" : "inline-flex";
    $("btnLegalRevoke").style.display = accepted ? "inline-flex" : "none";
    $("chkWizardConsent").checked = accepted;
    syncWizardConsentGate();
  }

  function syncWizardConsentGate() {
    const ok = $("chkWizardConsent").checked;
    $("btnWizardNext").disabled = (wizardStep === 0 && !ok);
  }

  async function saveLegalConsent(accepted) {
    const ts = accepted ? new Date().toISOString() : "";
    await api("/api/settings", {
      method: "POST",
      body: JSON.stringify({ terms_accepted: accepted, terms_accepted_at: ts }),
    });
    if (appState?.settings) {
      appState.settings.terms_accepted = accepted;
      appState.settings.terms_accepted_at = ts;
    }
    renderLegalConsent();
  }

  function setWizardStep(step) {
    wizardStep = Math.max(0, Math.min(WIZARD_TOTAL - 1, step));
    document.querySelectorAll(".wizard-step").forEach((el) => {
      el.classList.toggle("active", Number(el.dataset.step) === wizardStep);
    });
    document.querySelectorAll("#wizardDots .w-dot").forEach((dot) => {
      const idx = Number(dot.dataset.wstep);
      dot.classList.toggle("active", idx === wizardStep);
      dot.classList.toggle("done", idx < wizardStep);
    });
    $("btnWizardBack").style.visibility = wizardStep === 0 ? "hidden" : "visible";
    $("wizardStepLabel").textContent = `Step ${wizardStep + 1} of ${WIZARD_TOTAL}`;
    $("btnWizardNext").textContent = wizardStep === 0 ? "Get Started →"
      : wizardStep === WIZARD_TOTAL - 1 ? "Start Using GhostifyCast"
      : "Next →";
    syncWizardConsentGate();
    if (wizardStep === 1 || wizardStep === 2) refreshSetupChecks();
  }

  function renderHardwareCaps(hw) {
    if (!hw) return;
    const badge = $("hwRecommendedBadge");
    if (badge) badge.textContent = hw.recommended || "60 FPS Ready";
    const list = $("hwCapsList");
    if (list) {
      list.innerHTML = `
        <div><span>CPU</span><strong>${hw.cpu || "—"} (${hw.arch || "x64"})</strong></div>
        <div><span>GPU</span><strong>${hw.gpu || "—"}</strong></div>
        <div><span>Video Decoder</span><strong>${hw.decoder || "WebCodecs Auto"}</strong></div>
        <div><span>System RAM</span><strong>${hw.ram_total_gb ? `${hw.ram_total_gb} GB` : "—"}</strong></div>
      `;
    }
    const note = $("hwCapsNote");
    if (note && hw.note) note.textContent = hw.note;
    const wb = $("wizardHwBanner");
    if (wb && hw.recommended) {
      wb.style.display = "block";
      wb.innerHTML = `<strong>Your PC:</strong> ${hw.cpu || "64-bit CPU"} · ${hw.decoder || "WebCodecs"} · Recommended: <strong>${hw.recommended}</strong>`;
    }
  }

  async function refreshSetupChecks() {
    const list = $("wizardChecksList");
    const res = await api("/api/setup/status");
    if (!res.ok) {
      list.innerHTML = `<div class="meta-line">Could not scan system right now.</div>`;
      return;
    }
    if (res.hardware) renderHardwareCaps(res.hardware);
    const c = res.checks || {};
    const DIRECT_APK_URL = "https://github.com/N-narendra/GhostifyCast/raw/main/GhostifyCast-v1.3.7-debug.apk";
    const apkLinkEl = $("wizardApkUrl");
    if (apkLinkEl) {
      apkLinkEl.textContent = DIRECT_APK_URL;
      apkLinkEl.href = DIRECT_APK_URL;
    }
    const copyApkBtn = $("btnWizardCopyApk");
    if (copyApkBtn && !copyApkBtn._bound) {
      copyApkBtn._bound = true;
      copyApkBtn.addEventListener("click", async () => {
        try {
          await navigator.clipboard.writeText(DIRECT_APK_URL);
          copyApkBtn.textContent = "Copied ✓";
          toast("APK download link copied!");
          setTimeout(() => { copyApkBtn.textContent = "Copy Link"; }, 1800);
        } catch {
          toast("Could not copy link", "error");
        }
      });
    }
    const itemHtml = (title, desc, ok, actionHtml = "") => `
      <div class="setup-item">
        <div class="setup-item-info">
          <strong>${title}</strong>
          <small>${desc}</small>
        </div>
        <div class="setup-item-right">
          ${actionHtml}
          <span class="badge ${ok ? "ok" : "warn"}">${ok ? "Ready" : "Needed"}</span>
        </div>
      </div>`;
    list.innerHTML = [
      itemHtml(
        "USB Plug & Play Backend (AOA)",
        c.aoa_backend ? (c.aoa_note || "libusb backend ready") : "Install pyusb + libusb-package for no-debug USB casting.",
        c.aoa_backend
      ),
      itemHtml(
        "GhostifyCast Virtual Camera (OBS / Discord)",
        c.vcam_named
          ? "Registered as GhostifyCast Virtual Camera."
          : `Currently using ${c.vcam_device || "OBS Virtual Camera"}. Install once to show GhostifyCast Virtual Camera.`,
        c.vcam_named,
        c.vcam_named ? "" : `<button class="primary-pill" id="btnWizardInstallCam">Install Camera</button>`
      ),
      itemHtml(
        "FFmpeg Media Engine",
        c.ffmpeg
          ? "Ready for MP4 recording, screenshots & Virtual Camera."
          : "Missing — click Download & Setup to install FFmpeg automatically (one-time).",
        c.ffmpeg,
        c.ffmpeg ? "" : `<button class="primary-pill" id="btnWizardInstallFfmpeg">Download &amp; Setup</button>`
      ),
      itemHtml(
        "Android Phone USB Drivers",
        c.android_usb_count > 0
          ? `${c.android_usb_count} Android USB device(s) detected (${c.aoa_ready_count} AOA ready).`
          : "No Android phone plugged in yet (connect anytime).",
        c.android_usb_count > 0 || true,
        `<button class="card-btn" id="btnWizardZadig" style="margin-right:6px;">Setup Driver (Zadig)</button><button class="card-btn" id="btnWizardDrivers">Check Drivers</button>`
      ),
      itemHtml(
        "scrcpy v5.1 (Optional ADB Mode)",
        c.scrcpy ? "Bundled and ready for USB Debugging / Wireless ADB." : "Optional — not detected.",
        c.scrcpy
      ),
    ].join("");

    const instFfBtn = $("btnWizardInstallFfmpeg");
    if (instFfBtn) {
      instFfBtn.addEventListener("click", async () => {
        instFfBtn.disabled = true;
        instFfBtn.textContent = "Downloading…";
        toast("Downloading & setting up FFmpeg (~30–60s)…");
        const r = await api("/api/ffmpeg/install", { method: "POST" });
        if (r.ok) {
          toast("FFmpeg installed and ready!");
          refreshFfmpegStatus();
          refreshSetupChecks();
        } else {
          instFfBtn.disabled = false;
          instFfBtn.textContent = "Download & Setup";
          toast(r.error || "FFmpeg install failed", "error");
        }
      });
    }

    const instBtn = $("btnWizardInstallCam");
    if (instBtn) {
      instBtn.addEventListener("click", async () => {
        const r = await api("/api/vcam/install", { method: "POST", body: "{}" });
        if (r.ok) {
          toast("Accept the Admin prompt to register GhostifyCast Virtual Camera");
          setTimeout(refreshSetupChecks, 2800);
          setTimeout(refreshSetupChecks, 5500);
        } else {
          toast(r.error || "Installer cancelled", "error");
        }
      });
    }
    const wzZadigBtn = $("btnWizardZadig");
    if (wzZadigBtn) {
      wzZadigBtn.addEventListener("click", () => {
        $("setupWizard")?.classList.remove("open");
        openUsbFixModal(lastUsbFixDevice);
      });
    }
    const drvBtn = $("btnWizardDrivers");
    if (drvBtn) {
      drvBtn.addEventListener("click", () => {
        $("setupWizard").classList.remove("open");
        switchView("drivers");
      });
    }
    const readyCount = [c.aoa_backend, c.ffmpeg, c.vcam_python].filter(Boolean).length;
    $("wizardSummaryText").textContent = `${readyCount}/3 core engines ready`
      + (c.vcam_named ? " with GhostifyCast Virtual Camera registered." : " (you can install GhostifyCast Virtual Camera anytime from Virtual Cam).");
  }

  function openSetupWizard() {
    setWizardStep(0);
    $("setupWizard").classList.add("open");
  }

  async function finishSetupWizard() {
    $("setupWizard").classList.remove("open");
    await api("/api/settings", { method: "POST", body: JSON.stringify({ setup_completed: true }) });
    if (appState?.settings) appState.settings.setup_completed = true;
    toast("Setup complete — ready to cast!");
  }

  $("btnWizardBack").addEventListener("click", () => setWizardStep(wizardStep - 1));
  $("btnWizardNext").addEventListener("click", async () => {
    if (wizardStep === 0) {
      if (!$("chkWizardConsent").checked) {
        toast("Please agree to the Terms & Privacy Policy first", "error");
        return;
      }
      await saveLegalConsent(true);
    }
    if (wizardStep === WIZARD_TOTAL - 1) finishSetupWizard();
    else setWizardStep(wizardStep + 1);
  });
  $("btnWizardSkip").addEventListener("click", async () => {
    if (!$("chkWizardConsent").checked && !appState?.settings?.terms_accepted) {
      toast("Please accept the Terms & Privacy Policy to continue", "error");
      return;
    }
    await saveLegalConsent(true);
    finishSetupWizard();
  });
  $("chkWizardConsent").addEventListener("change", syncWizardConsentGate);
  $("linkWizardTerms").addEventListener("click", (e) => { e.preventDefault(); $("legalModal").classList.add("open"); });
  $("linkWizardPrivacy").addEventListener("click", (e) => { e.preventDefault(); $("legalModal").classList.add("open"); });
  $("btnLegalModalClose").addEventListener("click", () => $("legalModal").classList.remove("open"));
  $("btnLegalModalAgree").addEventListener("click", async () => {
    $("chkWizardConsent").checked = true;
    await saveLegalConsent(true);
    $("legalModal").classList.remove("open");
  });
  $("legalModal").addEventListener("click", (e) => {
    if (e.target.id === "legalModal") $("legalModal").classList.remove("open");
  });
  $("btnLegalAccept").addEventListener("click", async () => {
    await saveLegalConsent(true);
    toast("Terms & Privacy accepted");
  });
  $("btnLegalRevoke").addEventListener("click", async () => {
    await saveLegalConsent(false);
    toast("Consent reset — review Terms anytime");
    openSetupWizard();
  });
  $("btnWizardRecheck").addEventListener("click", refreshSetupChecks);
  $("btnWizardOpenApk").addEventListener("click", () => api("/api/open_folder", { method: "POST", body: JSON.stringify({ target: "apk" }) }));
  $("btnRunSetupWizard").addEventListener("click", openSetupWizard);

  refreshState().then(() => {
    renderLegalConsent();
    if (appState?.settings && (!appState.settings.setup_completed || !appState.settings.terms_accepted)) {
      openSetupWizard();
    }
  });
  connectWs();
})();
