(function () {
  const SECTIONS = [
    { id: "general", title: "General", fields: [
      { key: "general.launch_at_login", label: "Launch Pico at login", type: "checkbox" },
      { key: "general.global_shortcut", label: "Global activation shortcut", type: "text" },
      { key: "general.locale", label: "Language / locale", type: "text" },
      { key: "general.verbosity", label: "Assistant verbosity", type: "select", options: ["concise", "balanced", "detailed"] }
    ]},
    { id: "appearance", title: "Appearance", fields: [
      { key: "appearance.theme", label: "Theme", type: "select", options: ["system", "dark", "light", "high_contrast"] },
      { key: "appearance.reduced_motion", label: "Reduced motion", type: "checkbox" },
      { key: "appearance.ui_scale", label: "UI scale", type: "number" }
    ]},
    { id: "halo", title: "Halo", fields: [
      { key: "halo.visibility_mode", label: "Visibility", type: "select", options: ["auto_hide_idle", "always_minimal"] },
      { key: "halo.target_monitor_index", label: "Target monitor (blank = all)", type: "number" },
      { key: "halo.anchor", label: "Screen anchor", type: "select", options: ["top_center", "bottom_center", "top_right", "bottom_right", "top_left", "bottom_left"] },
      { key: "halo.compact_scale", label: "Halo compact scale", type: "number" },
      { key: "halo.click_to_barge_in", label: "Click Halo to interrupt speech", type: "checkbox" }
    ]},
    { id: "voice_wake", title: "Voice & Wake", fields: [
      { key: "voice_wake.activation_mode", label: "Wake mode (Pico)", type: "select", options: ["strict_mic_off", "hardware_wake", "software_wake_explicit"] },
      { key: "voice_wake.wake_phrase", label: "Wake phrase", type: "text" },
      { key: "voice_wake.sensitivity_threshold", label: "Wake sensitivity", type: "number" },
      { key: "voice_wake.speaker_verification_enabled", label: "Speaker verification", type: "checkbox" },
      { key: "voice_wake.speaker_verification_threshold", label: "Speaker threshold", type: "number" }
    ]},
    { id: "microphones", title: "Microphones", fields: [
      { key: "microphones.selected_device", label: "Input device (blank = system default)", type: "text" },
      { key: "microphones.automatic_gain_control", label: "Automatic gain control", type: "checkbox" },
      { key: "microphones.noise_suppression", label: "Noise suppression", type: "checkbox" },
      { key: "microphones.acoustic_echo_cancellation", label: "Acoustic echo cancellation", type: "checkbox" },
      { key: "microphones.calibration_gain_db", label: "Calibration gain (dB)", type: "number" }
    ]},
    { id: "speakers_bluetooth", title: "Speakers & Bluetooth", fields: [
      { key: "speakers_bluetooth.selected_output_device", label: "Output device (blank = system default)", type: "text" },
      { key: "speakers_bluetooth.lock_bluetooth_a2dp_stereo", label: "Lock Bluetooth A2DP stereo", type: "checkbox" },
      { key: "speakers_bluetooth.output_volume_percent", label: "Output volume (%)", type: "number" }
    ]},
    { id: "speech_recognition", title: "Speech Recognition", fields: [
      { key: "speech_recognition.engine", label: "STT engine", type: "select", options: ["auto", "parakeet", "moonshine", "whisper", "mock"] },
      { key: "speech_recognition.endpoint_silence_ms", label: "Endpoint silence (ms)", type: "number" },
      { key: "speech_recognition.punctuation_and_casing", label: "Punctuation and casing", type: "checkbox" },
      { key: "speech_recognition.multilingual_enabled", label: "Multilingual recognition", type: "checkbox" }
    ]},
    { id: "speech_synthesis", title: "Speech Synthesis", fields: [
      { key: "speech_synthesis.engine", label: "TTS engine", type: "select", options: ["auto", "piper", "winrt", "espeak", "mock"] },
      { key: "speech_synthesis.voice_id", label: "Voice ID", type: "text" },
      { key: "speech_synthesis.speaking_rate", label: "Speaking rate", type: "number" },
      { key: "speech_synthesis.pitch_scale", label: "Pitch scale", type: "number" },
      { key: "speech_synthesis.streaming_enabled", label: "Streaming synthesis", type: "checkbox" },
      { key: "speech_synthesis.barge_in_enabled", label: "Barge-in interruption", type: "checkbox" }
    ]},
    { id: "decision_models", title: "Decision Models", fields: [
      { key: "decision_models.provider_id", label: "Provider ID", type: "text" },
      { key: "decision_models.model_id", label: "Model ID", type: "text" },
      { key: "decision_models.endpoint_url", label: "Endpoint URL", type: "text" },
      { key: "decision_models.confidence_threshold", label: "Confidence threshold", type: "number" },
      { key: "decision_models.timeout_ms", label: "Timeout (ms)", type: "number" },
      { key: "decision_models.idle_unload_secs", label: "Idle unload (s)", type: "number" }
    ]},
    { id: "advanced_models", title: "Advanced Models", fields: [
      { key: "advanced_models.enabled", label: "Enable advanced reasoning escalation", type: "checkbox" },
      { key: "advanced_models.provider_id", label: "Provider ID", type: "text" },
      { key: "advanced_models.model_id", label: "Model ID", type: "text" },
      { key: "advanced_models.auto_escalate_multi_step", label: "Auto-escalate multi-step workflows", type: "checkbox" },
      { key: "advanced_models.max_context_tokens", label: "Context token budget", type: "number" },
      { key: "advanced_models.max_output_tokens", label: "Output token limit", type: "number" }
    ]},
    { id: "tool_permissions", title: "Tool Permissions", fields: [
      { key: "tool_permissions.default_policy", label: "Default tool policy", type: "select", options: ["allow", "ask", "deny"] },
      { key: "tool_permissions.confirm_destructive_actions", label: "Confirm destructive actions", type: "checkbox" }
    ]},
    { id: "application_integrations", title: "Application Integrations", fields: [
      { key: "application_integrations.browser_integration_enabled", label: "Browser integration", type: "checkbox" },
      { key: "application_integrations.accessibility_bridge_enabled", label: "Accessibility API bridge (UIA / AT-SPI)", type: "checkbox" },
      { key: "application_integrations.app_adapters_enabled", label: "Application command adapters", type: "checkbox" }
    ]},
    { id: "privacy", title: "Privacy", fields: [
      { key: "privacy.strict_mic_off_master", label: "Strict MicOff master switch", type: "checkbox" },
      { key: "privacy.emergency_mute_shortcut", label: "Emergency mute shortcut", type: "text" },
      { key: "privacy.zero_audio_recording", label: "Zero audio recording enforcement", type: "checkbox" },
      { key: "privacy.redact_decision_traces", label: "Redact sensitive payloads in traces", type: "checkbox" }
    ]},
    { id: "performance", title: "Performance", fields: [
      { key: "performance.lazy_model_loading", label: "Lazy model loading", type: "checkbox" },
      { key: "performance.model_idle_unload_secs", label: "Idle unload timeout (s)", type: "number" },
      { key: "performance.background_cpu_limit_percent", label: "Background CPU cap (%)", type: "number" },
      { key: "performance.decision_cache_max_entries", label: "Decision cache max entries", type: "number" },
      { key: "performance.decision_cache_ttl_secs", label: "Decision cache TTL (s)", type: "number" }
    ]},
    { id: "diagnostics", title: "Diagnostics (Read-only)", resettable: false, fields: [
      { key: "diagnostics.health_check", label: "Subsystem health status", type: "action", actionLabel: "Run check" },
      { key: "diagnostics.export_bundle", label: "Export redacted diagnostics", type: "action", actionLabel: "Export" }
    ]},
    { id: "updates", title: "Updates", fields: [
      { key: "updates.channel", label: "Release channel", type: "select", options: ["stable", "beta"] },
      { key: "updates.auto_check", label: "Check for updates automatically", type: "checkbox" }
    ]},
    { id: "about", title: "About (Read-only)", resettable: false, fields: [
      { key: "about.reset_all", label: "Reset all settings to defaults", type: "action", actionLabel: "Reset" },
      { key: "about.export_settings", label: "Export configuration JSON", type: "action", actionLabel: "Export" }
    ]}
  ];

  let activeSection = SECTIONS[0].id;
  let searchQuery = "";

  const navEl = document.getElementById("section-nav");
  const listEl = document.getElementById("settings-list");
  const titleEl = document.getElementById("section-title");
  const searchEl = document.getElementById("settings-search");

  function bridgeGet(key) {
    if (window.picoSettingsBridge && typeof window.picoSettingsBridge.get === "function") {
      return window.picoSettingsBridge.get(key);
    }
    return undefined;
  }

  function dispatchSetting(key, value) {
    if (window.picoSettingsBridge && typeof window.picoSettingsBridge.update === "function") {
      window.picoSettingsBridge.update(key, value);
    }
    if (key === "appearance.theme") {
      document.documentElement.setAttribute("data-theme", value);
    }
  }

  function renderNav(filtered) {
    navEl.innerHTML = "";
    for (const sec of filtered) {
      const btn = document.createElement("button");
      btn.className = "nav-btn" + (sec.id === activeSection ? " active" : "");
      btn.textContent = sec.title;
      btn.addEventListener("click", () => {
        activeSection = sec.id;
        render();
      });
      navEl.appendChild(btn);
    }
  }

  function renderFieldControl(f) {
    const existing = bridgeGet(f.key);
    if (f.type === "checkbox") {
      const input = document.createElement("input");
      input.type = "checkbox";
      if (typeof existing === "boolean") input.checked = existing;
      input.addEventListener("change", () => dispatchSetting(f.key, input.checked));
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
      sel.addEventListener("change", () => dispatchSetting(f.key, sel.value));
      return sel;
    }
    if (f.type === "action") {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.textContent = f.actionLabel || "Run";
      btn.addEventListener("click", () => dispatchSetting(f.key, { triggered: true }));
      return btn;
    }
    const input = document.createElement("input");
    input.type = f.type === "number" ? "number" : "text";
    if (f.type === "number") input.step = "any";
    if (existing !== undefined && existing !== null) input.value = String(existing);
    input.addEventListener("change", () => {
      if (f.type === "number") {
        const parsed = input.value.trim() === "" ? null : Number(input.value);
        dispatchSetting(f.key, parsed);
      } else {
        dispatchSetting(f.key, input.value);
      }
    });
    return input;
  }

  function renderFields(sec) {
    titleEl.textContent = sec.title;
    listEl.innerHTML = "";
    for (const f of sec.fields) {
      const row = document.createElement("div");
      row.className = "setting-row";
      const label = document.createElement("label");
      label.textContent = f.label;
      label.htmlFor = f.key;
      const ctrl = renderFieldControl(f);
      ctrl.id = f.key;
      row.appendChild(label);
      row.appendChild(ctrl);
      listEl.appendChild(row);
    }
  }

  function render() {
    const q = searchQuery.trim().toLowerCase();
    const filtered = !q ? SECTIONS : SECTIONS.filter((s) =>
      s.title.toLowerCase().includes(q) || s.fields.some((f) => f.label.toLowerCase().includes(q))
    );
    if (filtered.length > 0 && !filtered.some((s) => s.id === activeSection)) {
      activeSection = filtered[0].id;
    }
    renderNav(filtered);
    const active = filtered.find((s) => s.id === activeSection) || filtered[0];
    if (active) {
      renderFields(active);
    } else {
      titleEl.textContent = "No matching settings";
      listEl.innerHTML = "";
    }
  }

  searchEl.addEventListener("input", (e) => {
    searchQuery = e.target.value;
    render();
  });

  document.getElementById("btn-reset-section").addEventListener("click", () => {
    const current = SECTIONS.find((s) => s.id === activeSection);
    if (current && current.resettable === false) {
      return;
    }
    dispatchSetting("section.reset", activeSection);
  });
  document.getElementById("btn-export").addEventListener("click", () => {
    dispatchSetting("about.export_settings", true);
  });

  render();
})();
