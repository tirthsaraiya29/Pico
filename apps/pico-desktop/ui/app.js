(() => {
  const SECTIONS = [
    { id: "general", title: "General", controls: [
      { key: "general.launch_at_login", label: "Launch Pico at login", type: "checkbox" },
      { key: "general.global_shortcut", label: "Global activation shortcut", type: "text" },
      { key: "general.locale", label: "Language / locale", type: "text" },
      { key: "general.verbosity", label: "Assistant verbosity", type: "select", options: ["concise", "balanced", "detailed"] }
    ]},
    { id: "appearance", title: "Appearance", controls: [
      { key: "appearance.theme", label: "Theme", type: "select", options: ["system", "dark", "light", "high_contrast"] },
      { key: "appearance.reduced_motion", label: "Reduced motion", type: "checkbox" },
      { key: "appearance.ui_scale", label: "UI scale", type: "number" }
    ]},
    { id: "halo", title: "Halo", controls: [
      { key: "halo.visibility_mode", label: "Visibility", type: "select", options: ["auto_hide_idle", "always_minimal"] },
      { key: "halo.anchor", label: "Screen anchor", type: "select", options: ["top_center", "bottom_center", "top_right", "bottom_right", "top_left", "bottom_left"] },
      { key: "halo.click_to_barge_in", label: "Click Halo to interrupt speech", type: "checkbox" }
    ]},
    { id: "voice_wake", title: "Voice and wake phrase", controls: [
      { key: "voice_wake.activation_mode", label: "Wake mode (Pico)", type: "select", options: ["strict_mic_off", "hardware_wake", "software_wake_explicit"] },
      { key: "voice_wake.sensitivity_threshold", label: "Wake sensitivity", type: "number" },
      { key: "voice_wake.speaker_verification_enabled", label: "Speaker verification", type: "checkbox" }
    ]},
    { id: "microphones", title: "Microphones", controls: [
      { key: "microphones.automatic_gain_control", label: "Automatic gain control", type: "checkbox" },
      { key: "microphones.noise_suppression", label: "Noise suppression", type: "checkbox" },
      { key: "microphones.acoustic_echo_cancellation", label: "Acoustic echo cancellation", type: "checkbox" }
    ]},
    { id: "speakers_bluetooth", title: "Speakers and Bluetooth", controls: [
      { key: "speakers_bluetooth.lock_bluetooth_a2dp_stereo", label: "Lock Bluetooth A2DP stereo", type: "checkbox" },
      { key: "speakers_bluetooth.output_volume_percent", label: "Output volume (%)", type: "number" }
    ]},
    { id: "speech_recognition", title: "Speech recognition", controls: [
      { key: "speech_recognition.engine", label: "STT engine", type: "select", options: ["auto", "parakeet", "moonshine", "whisper", "mock"] },
      { key: "speech_recognition.endpoint_silence_ms", label: "Endpoint silence (ms)", type: "number" },
      { key: "speech_recognition.punctuation_and_casing", label: "Punctuation and casing", type: "checkbox" },
      { key: "speech_recognition.multilingual_enabled", label: "Multilingual recognition", type: "checkbox" }
    ]},
    { id: "speech_synthesis", title: "Speech synthesis", controls: [
      { key: "speech_synthesis.engine", label: "TTS engine", type: "select", options: ["auto", "piper", "winrt", "espeak", "mock"] },
      { key: "speech_synthesis.speaking_rate", label: "Speaking rate", type: "number" },
      { key: "speech_synthesis.streaming_enabled", label: "Streaming synthesis", type: "checkbox" },
      { key: "speech_synthesis.barge_in_enabled", label: "Barge-in interruption", type: "checkbox" }
    ]},
    { id: "decision_models", title: "Decision models", controls: [
      { key: "decision_models.provider_id", label: "Provider ID", type: "text" },
      { key: "decision_models.endpoint_url", label: "Endpoint URL", type: "text" },
      { key: "decision_models.confidence_threshold", label: "Confidence threshold", type: "number" },
      { key: "decision_models.timeout_ms", label: "Timeout (ms)", type: "number" }
    ]},
    { id: "advanced_models", title: "Advanced models", controls: [
      { key: "advanced_models.enabled", label: "Enable advanced reasoning escalation", type: "checkbox" },
      { key: "advanced_models.auto_escalate_multi_step", label: "Auto-escalate multi-step workflows", type: "checkbox" },
      { key: "advanced_models.max_context_tokens", label: "Context token budget", type: "number" }
    ]},
    { id: "tool_permissions", title: "Tool permissions", controls: [
      { key: "tool_permissions.default_policy", label: "Default tool policy", type: "select", options: ["allow", "ask", "deny"] },
      { key: "tool_permissions.confirm_destructive_actions", label: "Confirm destructive actions", type: "checkbox" }
    ]},
    { id: "application_integrations", title: "Application integrations", controls: [
      { key: "application_integrations.browser_integration_enabled", label: "Browser integration", type: "checkbox" },
      { key: "application_integrations.accessibility_bridge_enabled", label: "Accessibility API bridge (UIA / AT-SPI)", type: "checkbox" },
      { key: "application_integrations.app_adapters_enabled", label: "Application command adapters", type: "checkbox" }
    ]},
    { id: "privacy", title: "Privacy", controls: [
      { key: "privacy.strict_mic_off_master", label: "Strict MicOff master switch", type: "checkbox" },
      { key: "privacy.emergency_mute_shortcut", label: "Emergency mute shortcut", type: "text" },
      { key: "privacy.zero_audio_recording", label: "Zero audio recording enforcement", type: "checkbox" },
      { key: "privacy.redact_decision_traces", label: "Redact sensitive payloads in traces", type: "checkbox" }
    ]},
    { id: "performance", title: "Performance", controls: [
      { key: "performance.lazy_model_loading", label: "Lazy model loading", type: "checkbox" },
      { key: "performance.model_idle_unload_secs", label: "Idle unload timeout (s)", type: "number" },
      { key: "performance.decision_cache_ttl_secs", label: "Decision cache TTL (s)", type: "number" }
    ]},
    { id: "diagnostics", title: "Diagnostics", controls: [
      { key: "diagnostics.health_check", label: "Subsystem health status", type: "action", actionLabel: "Run check" },
      { key: "diagnostics.export_bundle", label: "Export redacted diagnostics", type: "action", actionLabel: "Export" }
    ]},
    { id: "updates", title: "Updates", controls: [
      { key: "updates.channel", label: "Release channel", type: "select", options: ["stable", "beta"] },
      { key: "updates.auto_check", label: "Check for updates automatically", type: "checkbox" }
    ]},
    { id: "about", title: "About", controls: [
      { key: "about.reset_all", label: "Reset all settings to defaults", type: "action", actionLabel: "Reset" },
      { key: "about.export_settings", label: "Export configuration JSON", type: "action", actionLabel: "Export" }
    ]}
  ];

  const navEl = document.getElementById("section-nav");
  const panelsEl = document.getElementById("section-panels");
  const searchEl = document.getElementById("settings-search");
  let activeId = SECTIONS[0].id;

  function dispatchSetting(key, value) {
    if (window.picoSettingsBridge && typeof window.picoSettingsBridge.update === "function") {
      window.picoSettingsBridge.update(key, value);
    }
    if (key === "appearance.theme") {
      document.documentElement.setAttribute("data-theme", value);
    }
  }

  function render(filter = "") {
    const q = filter.trim().toLowerCase();
    navEl.innerHTML = "";
    panelsEl.innerHTML = "";

    const visible = SECTIONS.filter((s) =>
      !q || s.title.toLowerCase().includes(q) || s.controls.some((c) => c.label.toLowerCase().includes(q))
    );
    if (visible.length > 0 && !visible.some((s) => s.id === activeId)) {
      activeId = visible[0].id;
    }

    for (const section of visible) {
      const btn = document.createElement("button");
      btn.className = "nav-item";
      btn.setAttribute("role", "tab");
      btn.setAttribute("aria-selected", String(section.id === activeId));
      btn.textContent = section.title;
      btn.onclick = () => { activeId = section.id; render(searchEl.value); };
      navEl.appendChild(btn);

      const sec = document.createElement("section");
      sec.setAttribute("role", "tabpanel");
      sec.hidden = section.id !== activeId;
      const h2 = document.createElement("h2");
      h2.textContent = section.title;
      sec.appendChild(h2);

      for (const ctrl of section.controls) {
        const row = document.createElement("div");
        row.className = "row";
        const label = document.createElement("label");
        label.textContent = ctrl.label;
        label.htmlFor = `ctrl-${ctrl.key}`;
        row.appendChild(label);

        let input;
        if (ctrl.type === "select") {
          input = document.createElement("select");
          for (const opt of ctrl.options) {
            const o = document.createElement("option");
            o.value = opt;
            o.textContent = opt;
            input.appendChild(o);
          }
          input.onchange = () => dispatchSetting(ctrl.key, input.value);
        } else if (ctrl.type === "action") {
          input = document.createElement("button");
          input.type = "button";
          input.className = "btn";
          input.textContent = ctrl.actionLabel;
          input.onclick = () => dispatchSetting(ctrl.key, true);
        } else {
          input = document.createElement("input");
          input.type = ctrl.type;
          input.onchange = () => dispatchSetting(ctrl.key, ctrl.type === "checkbox" ? input.checked : input.value);
        }
        input.id = `ctrl-${ctrl.key}`;
        row.appendChild(input);
        sec.appendChild(row);
      }
      panelsEl.appendChild(sec);
    }
  }

  const ONBOARDING_STEPS = [
    { title: "Step 1/4: Privacy Mode", desc: "Start with strict MicOff or explicitly opt into local Pico wake." },
    { title: "Step 2/4: Audio Devices", desc: "Select your microphone and speaker while keeping Bluetooth A2DP stereo locked." },
    { title: "Step 3/4: Wake Phrase", desc: "Test single-utterance \"Pico\" activation." },
    { title: "Step 4/4: Decision Model", desc: "Configure local or remote decision models (optional)." }
  ];
  let stepIdx = 0;
  document.getElementById("onboarding-next").onclick = () => {
    stepIdx += 1;
    if (stepIdx >= ONBOARDING_STEPS.length) {
      document.getElementById("onboarding-panel").hidden = true;
      dispatchSetting("onboarding.completed", true);
    } else {
      document.getElementById("onboarding-title").textContent = ONBOARDING_STEPS[stepIdx].title;
      document.getElementById("onboarding-desc").textContent = ONBOARDING_STEPS[stepIdx].desc;
    }
  };
  document.getElementById("onboarding-skip").onclick = () => {
    document.getElementById("onboarding-panel").hidden = true;
    dispatchSetting("onboarding.skipped", true);
  };

  searchEl.oninput = () => render(searchEl.value);
  render();
})();
