(function () {
  const GROUPS = [
    { id: "core", label: "Core" },
    { id: "voice_audio", label: "Voice & Audio" },
    { id: "decisions_safety", label: "Decisions & Safety" },
    { id: "system", label: "System" }
  ];

  const SECTIONS = [
    { id: "general", group: "core", title: "General", fields: [
      { key: "general.launch_at_login", label: "Launch Pico at login", type: "checkbox" },
      { key: "general.global_shortcut", label: "Global activation shortcut", type: "text" },
      { key: "general.locale", label: "Language / locale", type: "text" },
      { key: "general.verbosity", label: "Assistant verbosity", type: "select", options: ["concise", "balanced", "detailed"] }
    ]},
    { id: "appearance", group: "core", title: "Appearance", fields: [
      { key: "appearance.theme", label: "Theme", type: "select", options: ["system", "dark", "light", "high_contrast"] },
      { key: "appearance.reduced_motion", label: "Reduced motion", type: "checkbox" },
      { key: "appearance.ui_scale", label: "UI scale", type: "number" }
    ]},
    { id: "halo", group: "core", title: "Halo", fields: [
      { key: "halo.visibility_mode", label: "Visibility", type: "select", options: ["auto_hide_idle", "always_minimal"] },
      { key: "halo.target_monitor_index", label: "Target monitor (blank = all)", type: "number" },
      { key: "halo.anchor", label: "Screen anchor", type: "select", options: ["top_center", "bottom_center", "top_right", "bottom_right", "top_left", "bottom_left"] },
      { key: "halo.compact_scale", label: "Halo compact scale", type: "number" },
      { key: "halo.click_to_barge_in", label: "Click Halo to interrupt speech", type: "checkbox" }
    ]},
    { id: "voice_wake", group: "voice_audio", title: "Voice & Wake", fields: [
      { key: "voice_wake.activation_mode", label: "Wake mode (Pico)", type: "select", options: ["strict_mic_off", "hardware_wake", "software_wake_explicit"] },
      { key: "voice_wake.wake_phrase", label: "Wake phrase", type: "text" },
      { key: "voice_wake.sensitivity_threshold", label: "Wake sensitivity", type: "number" },
      { key: "voice_wake.speaker_verification_enabled", label: "Speaker verification", type: "checkbox" },
      { key: "voice_wake.speaker_verification_threshold", label: "Speaker threshold", type: "number" }
    ]},
    { id: "microphones", group: "voice_audio", title: "Microphones", fields: [
      { key: "microphones.selected_device", label: "Input device (blank = system default)", type: "text" },
      { key: "microphones.automatic_gain_control", label: "Automatic gain control", type: "checkbox" },
      { key: "microphones.noise_suppression", label: "Noise suppression", type: "checkbox" },
      { key: "microphones.acoustic_echo_cancellation", label: "Acoustic echo cancellation", type: "checkbox" },
      { key: "microphones.calibration_gain_db", label: "Calibration gain (dB)", type: "number" }
    ]},
    { id: "speakers_bluetooth", group: "voice_audio", title: "Speakers & Bluetooth", fields: [
      { key: "speakers_bluetooth.selected_output_device", label: "Output device (blank = system default)", type: "text" },
      { key: "speakers_bluetooth.lock_bluetooth_a2dp_stereo", label: "Lock Bluetooth A2DP stereo", type: "checkbox" },
      { key: "speakers_bluetooth.output_volume_percent", label: "Output volume (%)", type: "number" }
    ]},
    { id: "speech_recognition", group: "voice_audio", title: "Speech Recognition", fields: [
      { key: "speech_recognition.engine", label: "STT engine", type: "select", options: ["auto", "parakeet", "moonshine", "whisper", "mock"] },
      { key: "speech_recognition.endpoint_silence_ms", label: "Endpoint silence (ms)", type: "number" },
      { key: "speech_recognition.punctuation_and_casing", label: "Punctuation and casing", type: "checkbox" },
      { key: "speech_recognition.multilingual_enabled", label: "Multilingual recognition", type: "checkbox" }
    ]},
    { id: "speech_synthesis", group: "voice_audio", title: "Speech Synthesis", fields: [
      { key: "speech_synthesis.engine", label: "TTS engine", type: "select", options: ["auto", "piper", "winrt", "espeak", "mock"] },
      { key: "speech_synthesis.voice_id", label: "Voice ID", type: "text" },
      { key: "speech_synthesis.speaking_rate", label: "Speaking rate", type: "number" },
      { key: "speech_synthesis.pitch_scale", label: "Pitch scale", type: "number" },
      { key: "speech_synthesis.streaming_enabled", label: "Streaming synthesis", type: "checkbox" },
      { key: "speech_synthesis.barge_in_enabled", label: "Barge-in interruption", type: "checkbox" }
    ]},
    { id: "decision_models", group: "decisions_safety", title: "Decision Models", fields: [
      { key: "decision_models.provider_id", label: "Provider ID", type: "text" },
      { key: "decision_models.model_id", label: "Model ID", type: "text" },
      { key: "decision_models.endpoint_url", label: "Endpoint URL", type: "text" },
      { key: "decision_models.confidence_threshold", label: "Confidence threshold", type: "number" },
      { key: "decision_models.timeout_ms", label: "Timeout (ms)", type: "number" },
      { key: "decision_models.idle_unload_secs", label: "Idle unload (s)", type: "number" }
    ]},
    { id: "advanced_models", group: "decisions_safety", title: "Advanced Models", fields: [
      { key: "advanced_models.enabled", label: "Enable advanced reasoning escalation", type: "checkbox" },
      { key: "advanced_models.provider_id", label: "Provider ID", type: "text" },
      { key: "advanced_models.model_id", label: "Model ID", type: "text" },
      { key: "advanced_models.auto_escalate_multi_step", label: "Auto-escalate multi-step workflows", type: "checkbox" },
      { key: "advanced_models.max_context_tokens", label: "Context token budget", type: "number" },
      { key: "advanced_models.max_output_tokens", label: "Output token limit", type: "number" }
    ]},
    { id: "tool_permissions", group: "decisions_safety", title: "Tool Permissions", fields: [
      { key: "tool_permissions.default_policy", label: "Default tool policy", type: "select", options: ["allow", "ask", "deny"] },
      { key: "tool_permissions.confirm_destructive_actions", label: "Confirm destructive actions", type: "checkbox" }
    ]},
    { id: "application_integrations", group: "decisions_safety", title: "Application Integrations", fields: [
      { key: "application_integrations.browser_integration_enabled", label: "Browser integration", type: "checkbox" },
      { key: "application_integrations.accessibility_bridge_enabled", label: "Accessibility API bridge (UIA / AT-SPI)", type: "checkbox" },
      { key: "application_integrations.app_adapters_enabled", label: "Application command adapters", type: "checkbox" }
    ]},
    { id: "privacy", group: "decisions_safety", title: "Privacy", fields: [
      { key: "privacy.strict_mic_off_master", label: "Strict MicOff master switch", type: "checkbox" },
      { key: "privacy.emergency_mute_shortcut", label: "Emergency mute shortcut", type: "text" },
      { key: "privacy.zero_audio_recording", label: "Zero audio recording enforcement", type: "checkbox" },
      { key: "privacy.redact_decision_traces", label: "Redact sensitive payloads in traces", type: "checkbox" }
    ]},
    { id: "performance", group: "system", title: "Performance", fields: [
      { key: "performance.lazy_model_loading", label: "Lazy model loading", type: "checkbox" },
      { key: "performance.model_idle_unload_secs", label: "Idle unload timeout (s)", type: "number" },
      { key: "performance.background_cpu_limit_percent", label: "Background CPU cap (%)", type: "number" },
      { key: "performance.decision_cache_max_entries", label: "Decision cache max entries", type: "number" },
      { key: "performance.decision_cache_ttl_secs", label: "Decision cache TTL (s)", type: "number" }
    ]},
    { id: "diagnostics", group: "system", title: "Diagnostics (Read-only)", resettable: false, fields: [
      { key: "diagnostics.health_check", label: "Subsystem health status", type: "action", actionLabel: "Run check" },
      { key: "diagnostics.export_bundle", label: "Export redacted diagnostics", type: "action", actionLabel: "Export" }
    ]},
    { id: "updates", group: "system", title: "Updates", fields: [
      { key: "updates.channel", label: "Release channel", type: "select", options: ["stable", "beta"] },
      { key: "updates.auto_check", label: "Check for updates automatically", type: "checkbox" }
    ]},
    { id: "about", group: "system", title: "About (Read-only)", resettable: false, fields: [
      { key: "about.reset_all", label: "Reset all settings to defaults", type: "action", actionLabel: "Reset all", confirm: true },
      { key: "about.export_settings", label: "Export configuration JSON", type: "action", actionLabel: "Export" }
    ]}
  ];

  const ONBOARDING_STEPS = [
    {
      id: "privacy",
      title: "Privacy mode",
      desc: "Choose how Pico handles microphone activation. Strict MicOff keeps the mic closed until you trigger it."
    },
    {
      id: "devices",
      title: "Audio devices",
      desc: "Leave fields blank to follow the system default input and output devices."
    },
    {
      id: "wake",
      title: "Wake test",
      desc: "Confirm the single-utterance wake phrase or run a quick check when your audio backend is active."
    },
    {
      id: "ready",
      title: "Ready",
      desc: "Setup choices are applied immediately. Finish to dismiss this guide."
    }
  ];

  let activeSection = SECTIONS[0].id;
  let searchQuery = "";
  let onboardingStep = 0;
  let lastFocusedBeforeModal = null;

  const navEl = document.getElementById("section-nav");
  const listEl = document.getElementById("settings-list");
  const titleEl = document.getElementById("section-title");
  const searchEl = document.getElementById("settings-search");
  const resetBtn = document.getElementById("btn-reset-section");
  const exportBtn = document.getElementById("btn-export");
  const mobileExportBtn = document.getElementById("btn-mobile-export");
  const statusBanner = document.getElementById("status-banner");
  const statusText = document.getElementById("status-text");
  const statusDismiss = document.getElementById("status-dismiss");

  const sidebarEl = document.getElementById("sidebar");
  const backdropEl = document.getElementById("nav-backdrop");
  const menuToggleBtn = document.getElementById("btn-menu-toggle");
  const closeNavBtn = document.getElementById("btn-close-nav");

  const onboardingPanel = document.getElementById("onboarding-panel");
  const onboardingStepEl = document.getElementById("onboarding-step");
  const onboardingTitleEl = document.getElementById("onboarding-title");
  const onboardingDescEl = document.getElementById("onboarding-desc");
  const onboardingBodyEl = document.getElementById("onboarding-body");
  const onboardingBackBtn = document.getElementById("onboarding-back");
  const onboardingNextBtn = document.getElementById("onboarding-next");
  const onboardingSkipBtn = document.getElementById("onboarding-skip");

  const confirmDialog = document.getElementById("confirm-dialog");
  const confirmCancelBtn = document.getElementById("confirm-cancel");
  const confirmAcceptBtn = document.getElementById("confirm-accept");

  const themeButtons = Array.from(document.querySelectorAll(".theme-btn"));

  function hasBridge() {
    return Boolean(window.picoSettingsBridge);
  }

  function bridgeGet(key) {
    if (hasBridge() && typeof window.picoSettingsBridge.get === "function") {
      try {
        return window.picoSettingsBridge.get(key);
      } catch (err) {
        showStatus("Could not read setting " + key + ": " + String(err), "error");
      }
    }
    return undefined;
  }

  function showStatus(message, kind) {
    statusText.textContent = message;
    statusBanner.classList.remove("is-error", "is-ok");
    if (kind === "error") statusBanner.classList.add("is-error");
    if (kind === "ok") statusBanner.classList.add("is-ok");
    statusBanner.hidden = false;
  }

  function resolveTheme(choice) {
    if (choice === "system") {
      const prefersLight = window.matchMedia && window.matchMedia("(prefers-color-scheme: light)").matches;
      return prefersLight ? "light" : "dark";
    }
    if (choice === "light" || choice === "high_contrast" || choice === "dark") {
      return choice;
    }
    return "dark";
  }

  function applyTheme(choice) {
    const applied = resolveTheme(choice);
    document.documentElement.setAttribute("data-theme", applied);
    for (const btn of themeButtons) {
      btn.setAttribute("aria-pressed", btn.dataset.themeChoice === applied ? "true" : "false");
    }
  }

  function dispatchSetting(key, value) {
    if (key === "appearance.theme") {
      applyTheme(value);
    }
    if (hasBridge() && typeof window.picoSettingsBridge.update === "function") {
      try {
        window.picoSettingsBridge.update(key, value);
        return true;
      } catch (err) {
        showStatus("Failed to save " + key + ": " + String(err), "error");
        return false;
      }
    }
    showStatus("Updated locally (settings bridge unavailable): " + key, "ok");
    return false;
  }

  function setDrawerOpen(open) {
    sidebarEl.classList.toggle("open", open);
    backdropEl.classList.toggle("open", open);
    backdropEl.hidden = !open;
    menuToggleBtn.setAttribute("aria-expanded", open ? "true" : "false");
    if (open) {
      closeNavBtn.focus();
    }
  }

  function closeDrawerAndRestoreFocus() {
    if (!sidebarEl.classList.contains("open")) return;
    setDrawerOpen(false);
    menuToggleBtn.focus();
  }

  function openConfirmResetAll() {
    lastFocusedBeforeModal = document.activeElement;
    if (typeof confirmDialog.showModal === "function") {
      confirmDialog.showModal();
    } else {
      confirmDialog.setAttribute("open", "");
    }
    confirmCancelBtn.focus();
  }

  function closeConfirmResetAll() {
    if (typeof confirmDialog.close === "function" && confirmDialog.open) {
      confirmDialog.close();
    } else {
      confirmDialog.removeAttribute("open");
    }
    if (lastFocusedBeforeModal && typeof lastFocusedBeforeModal.focus === "function") {
      lastFocusedBeforeModal.focus();
    }
  }

  function renderOnboarding() {
    const done = bridgeGet("onboarding.completed") === true;
    const skipped = bridgeGet("onboarding.skipped") === true;
    if (done || skipped) {
      onboardingPanel.hidden = true;
      return;
    }

    onboardingPanel.hidden = false;
    const step = ONBOARDING_STEPS[onboardingStep];
    onboardingStepEl.textContent = "Step " + (onboardingStep + 1) + " of " + ONBOARDING_STEPS.length;
    onboardingTitleEl.textContent = step.title;
    onboardingDescEl.textContent = step.desc;
    onboardingBodyEl.innerHTML = "";

    if (step.id === "privacy") {
      const wrap = document.createElement("div");
      wrap.className = "onboarding-field";
      const lbl = document.createElement("label");
      lbl.htmlFor = "ob-activation-mode";
      lbl.textContent = "Microphone activation mode";
      const sel = document.createElement("select");
      sel.id = "ob-activation-mode";
      for (const opt of ["strict_mic_off", "hardware_wake", "software_wake_explicit"]) {
        const o = document.createElement("option");
        o.value = opt;
        o.textContent = opt;
        sel.appendChild(o);
      }
      const existing = bridgeGet("voice_wake.activation_mode");
      if (typeof existing === "string") sel.value = existing;
      sel.addEventListener("change", () => dispatchSetting("voice_wake.activation_mode", sel.value));
      wrap.appendChild(lbl);
      wrap.appendChild(sel);
      onboardingBodyEl.appendChild(wrap);
    } else if (step.id === "devices") {
      const wrap = document.createElement("div");
      wrap.className = "onboarding-field";
      const micLbl = document.createElement("label");
      micLbl.htmlFor = "ob-mic-device";
      micLbl.textContent = "Input device (optional)";
      const micInput = document.createElement("input");
      micInput.id = "ob-mic-device";
      micInput.type = "text";
      micInput.placeholder = "System default";
      const existingMic = bridgeGet("microphones.selected_device");
      if (typeof existingMic === "string") micInput.value = existingMic;
      micInput.addEventListener("change", () => dispatchSetting("microphones.selected_device", micInput.value));

      const spkLbl = document.createElement("label");
      spkLbl.htmlFor = "ob-spk-device";
      spkLbl.textContent = "Output device (optional)";
      const spkInput = document.createElement("input");
      spkInput.id = "ob-spk-device";
      spkInput.type = "text";
      spkInput.placeholder = "System default";
      const existingSpk = bridgeGet("speakers_bluetooth.selected_output_device");
      if (typeof existingSpk === "string") spkInput.value = existingSpk;
      spkInput.addEventListener("change", () => dispatchSetting("speakers_bluetooth.selected_output_device", spkInput.value));

      wrap.appendChild(micLbl);
      wrap.appendChild(micInput);
      wrap.appendChild(spkLbl);
      wrap.appendChild(spkInput);
      onboardingBodyEl.appendChild(wrap);
    } else if (step.id === "wake") {
      const wrap = document.createElement("div");
      wrap.className = "onboarding-field";
      const lbl = document.createElement("label");
      lbl.htmlFor = "ob-wake-phrase";
      lbl.textContent = "Wake phrase";
      const input = document.createElement("input");
      input.id = "ob-wake-phrase";
      input.type = "text";
      const existingPhrase = bridgeGet("voice_wake.wake_phrase");
      input.value = typeof existingPhrase === "string" && existingPhrase ? existingPhrase : "Pico";
      input.addEventListener("change", () => dispatchSetting("voice_wake.wake_phrase", input.value));

      const testBtn = document.createElement("button");
      testBtn.type = "button";
      testBtn.className = "btn";
      testBtn.textContent = "Run wake check";
      testBtn.addEventListener("click", () => {
        dispatchSetting("diagnostics.health_check", { triggered: true });
        showStatus("Wake check requested.", "ok");
      });

      wrap.appendChild(lbl);
      wrap.appendChild(input);
      wrap.appendChild(testBtn);
      onboardingBodyEl.appendChild(wrap);
    }

    onboardingBackBtn.hidden = onboardingStep === 0;
    onboardingNextBtn.textContent = onboardingStep === ONBOARDING_STEPS.length - 1 ? "Finish setup" : "Next step";
  }

  function renderNav(filtered) {
    navEl.innerHTML = "";
    if (filtered.length === 0) {
      const empty = document.createElement("div");
      empty.className = "nav-empty";
      empty.textContent = "No sections match \"" + searchQuery.trim() + "\".";
      navEl.appendChild(empty);
      return;
    }

    for (const group of GROUPS) {
      const items = filtered.filter((s) => s.group === group.id);
      if (items.length === 0) continue;

      const header = document.createElement("div");
      header.className = "nav-group-header";
      header.setAttribute("role", "presentation");
      header.textContent = group.label;
      navEl.appendChild(header);

      for (const sec of items) {
        const isActive = sec.id === activeSection;
        const btn = document.createElement("button");
        btn.type = "button";
        btn.role = "tab";
        btn.id = "tab-" + sec.id;
        btn.dataset.sectionId = sec.id;
        btn.setAttribute("aria-selected", isActive ? "true" : "false");
        btn.setAttribute("aria-controls", "settings-list");
        btn.tabIndex = isActive ? 0 : -1;
        btn.className = "nav-btn" + (isActive ? " active" : "");
        btn.textContent = sec.title;
        btn.addEventListener("click", () => {
          activeSection = sec.id;
          render();
          if (window.innerWidth <= 768) {
            closeDrawerAndRestoreFocus();
          }
        });
        navEl.appendChild(btn);
      }
    }
  }

  function renderFieldControl(f) {
    const existing = bridgeGet(f.key);
    if (f.type === "checkbox") {
      const input = document.createElement("input");
      input.type = "checkbox";
      if (typeof existing === "boolean") input.checked = existing;
      input.addEventListener("change", () => {
        if (dispatchSetting(f.key, input.checked)) {
          showStatus("Saved " + f.label + ".", "ok");
        }
      });
      return input;
    }
    if (f.type === "select") {
      const sel = document.createElement("select");
      for (const opt of f.options || []) {
        const o = document.createElement("option");
        o.value = opt;
        o.textContent = opt;
        sel.appendChild(o);
      }
      if (typeof existing === "string") sel.value = existing;
      sel.addEventListener("change", () => {
        if (dispatchSetting(f.key, sel.value)) {
          showStatus("Saved " + f.label + ": " + sel.value + ".", "ok");
        }
      });
      return sel;
    }
    if (f.type === "action") {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = f.confirm ? "btn btn-danger" : "btn";
      btn.textContent = f.actionLabel || "Run";
      btn.addEventListener("click", () => {
        if (f.confirm) {
          openConfirmResetAll();
          return;
        }
        if (dispatchSetting(f.key, { triggered: true })) {
          showStatus(f.label + " requested.", "ok");
        }
      });
      return btn;
    }
    const input = document.createElement("input");
    input.type = f.type === "number" ? "number" : "text";
    if (f.type === "number") input.step = "any";
    if (existing !== undefined && existing !== null) input.value = String(existing);
    input.addEventListener("change", () => {
      if (f.type === "number") {
        const parsed = input.value.trim() === "" ? null : Number(input.value);
        if (parsed !== null && Number.isNaN(parsed)) {
          showStatus("Enter a valid number for " + f.label + ".", "error");
          return;
        }
        if (dispatchSetting(f.key, parsed)) {
          showStatus("Saved " + f.label + ".", "ok");
        }
      } else if (dispatchSetting(f.key, input.value)) {
        showStatus("Saved " + f.label + ".", "ok");
      }
    });
    return input;
  }

  function renderFields(sec) {
    titleEl.textContent = sec.title;
    resetBtn.disabled = sec.resettable === false;
    resetBtn.textContent = sec.resettable === false ? "Read-only" : "Reset section";
    listEl.innerHTML = "";
    listEl.setAttribute("aria-labelledby", "tab-" + sec.id);

    for (const f of sec.fields) {
      const row = document.createElement("div");
      row.className = "setting-row";

      const meta = document.createElement("div");
      meta.className = "setting-meta";
      const label = document.createElement("label");
      label.textContent = f.label;
      label.htmlFor = f.key;
      const keyEl = document.createElement("span");
      keyEl.className = "setting-key";
      keyEl.textContent = f.key;
      meta.appendChild(label);
      meta.appendChild(keyEl);

      const ctrlWrap = document.createElement("div");
      ctrlWrap.className = "setting-control";
      const ctrl = renderFieldControl(f);
      ctrl.id = f.key;
      ctrlWrap.appendChild(ctrl);

      row.appendChild(meta);
      row.appendChild(ctrlWrap);
      listEl.appendChild(row);
    }
  }

  function renderEmptyState() {
    titleEl.textContent = "No matching settings";
    resetBtn.disabled = true;
    listEl.innerHTML = "";
    const wrap = document.createElement("div");
    wrap.className = "state-block";
    const strong = document.createElement("strong");
    strong.textContent = "No results for \"" + searchQuery.trim() + "\"";
    const hint = document.createElement("span");
    hint.textContent = "Try searching by section title or field name.";
    const clearBtn = document.createElement("button");
    clearBtn.type = "button";
    clearBtn.className = "btn";
    clearBtn.textContent = "Clear search";
    clearBtn.addEventListener("click", () => {
      searchQuery = "";
      searchEl.value = "";
      render();
      searchEl.focus();
    });
    wrap.appendChild(strong);
    wrap.appendChild(hint);
    wrap.appendChild(clearBtn);
    listEl.appendChild(wrap);
  }

  function render() {
    const q = searchQuery.trim().toLowerCase();
    const filtered = !q
      ? SECTIONS
      : SECTIONS.filter((s) =>
          s.title.toLowerCase().includes(q) ||
          s.fields.some((f) => f.label.toLowerCase().includes(q) || f.key.toLowerCase().includes(q))
        );
    if (filtered.length > 0 && !filtered.some((s) => s.id === activeSection)) {
      activeSection = filtered[0].id;
    }
    renderNav(filtered);
    const active = filtered.find((s) => s.id === activeSection) || filtered[0];
    if (active) {
      renderFields(active);
    } else {
      renderEmptyState();
    }
  }

  navEl.addEventListener("keydown", (e) => {
    const tabs = Array.from(navEl.querySelectorAll(".nav-btn"));
    if (tabs.length === 0) return;
    const idx = tabs.indexOf(document.activeElement);
    if (idx === -1) return;

    let nextIdx = -1;
    if (e.key === "ArrowDown") nextIdx = (idx + 1) % tabs.length;
    else if (e.key === "ArrowUp") nextIdx = (idx - 1 + tabs.length) % tabs.length;
    else if (e.key === "Home") nextIdx = 0;
    else if (e.key === "End") nextIdx = tabs.length - 1;

    if (nextIdx !== -1) {
      e.preventDefault();
      const target = tabs[nextIdx];
      activeSection = target.dataset.sectionId;
      render();
      const refocused = document.getElementById("tab-" + activeSection);
      if (refocused) refocused.focus();
    }
  });

  searchEl.addEventListener("input", (e) => {
    searchQuery = e.target.value;
    render();
  });

  resetBtn.addEventListener("click", () => {
    const current = SECTIONS.find((s) => s.id === activeSection);
    if (!current || current.resettable === false) return;
    if (dispatchSetting("section.reset", activeSection)) {
      showStatus("Reset " + current.title + " to defaults.", "ok");
    }
    render();
  });

  function triggerExport() {
    if (dispatchSetting("about.export_settings", true)) {
      showStatus("Configuration export requested.", "ok");
    }
  }

  exportBtn.addEventListener("click", triggerExport);
  mobileExportBtn.addEventListener("click", triggerExport);
  statusDismiss.addEventListener("click", () => {
    statusBanner.hidden = true;
  });

  menuToggleBtn.addEventListener("click", () => {
    const isOpen = sidebarEl.classList.contains("open");
    setDrawerOpen(!isOpen);
  });
  closeNavBtn.addEventListener("click", closeDrawerAndRestoreFocus);
  backdropEl.addEventListener("click", closeDrawerAndRestoreFocus);

  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      if (confirmDialog.open || confirmDialog.hasAttribute("open")) {
        e.preventDefault();
        closeConfirmResetAll();
      } else if (sidebarEl.classList.contains("open")) {
        e.preventDefault();
        closeDrawerAndRestoreFocus();
      }
    }
  });

  confirmCancelBtn.addEventListener("click", closeConfirmResetAll);
  confirmAcceptBtn.addEventListener("click", () => {
    closeConfirmResetAll();
    if (dispatchSetting("about.reset_all", { triggered: true })) {
      showStatus("All settings reset to defaults.", "ok");
    }
    render();
  });
  confirmDialog.addEventListener("cancel", (e) => {
    e.preventDefault();
    closeConfirmResetAll();
  });

  onboardingBackBtn.addEventListener("click", () => {
    if (onboardingStep > 0) {
      onboardingStep -= 1;
      renderOnboarding();
    }
  });
  onboardingNextBtn.addEventListener("click", () => {
    if (onboardingStep < ONBOARDING_STEPS.length - 1) {
      onboardingStep += 1;
      renderOnboarding();
    } else {
      dispatchSetting("onboarding.completed", true);
      onboardingPanel.hidden = true;
      showStatus("Setup completed.", "ok");
    }
  });
  onboardingSkipBtn.addEventListener("click", () => {
    dispatchSetting("onboarding.skipped", true);
    onboardingPanel.hidden = true;
    showStatus("Setup skipped. You can change any setting below.", "ok");
  });

  for (const btn of themeButtons) {
    btn.addEventListener("click", () => {
      const theme = btn.dataset.themeChoice;
      dispatchSetting("appearance.theme", theme);
      if (activeSection === "appearance") {
        render();
      }
    });
  }

  applyTheme(bridgeGet("appearance.theme") || "dark");
  renderOnboarding();
  render();
})();
