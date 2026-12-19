#[cfg(feature = "gap-agent")]
mod imp {
    use crate::v7_prefs::{resolve_effective_gap_ipc_path, GapSecrets, V7Prefs};
    use pixel_core::{ControlClient, DeviceHealth, NotificationPayload, SavedDevice, SecureUiSnapshot};
    use pixel_gap::{
        AuditRecord, DeviceSnapshot, GapAgentConfig, GapAgentRuntime, GapAgentStatus,
        GapLlmConfig, GapRouterConfig, GapSafetyProfile, LiveAdbDeviceBridge, LlmClient,
        LlmHealthCheck, MockDeviceBridge, S1ProviderPreset, SecureUiTree, SharedDeviceBridge,
        canonical_s1_provider_id, test_s1_connection_blocking,
    };
    use std::net::SocketAddr;
    use std::path::PathBuf;
    use std::sync::{mpsc, Arc};

    pub struct AsyncPromptOutcome {
        pub output: String,
        pub allowed: Option<bool>,
        pub error: Option<String>,
        pub health: Option<LlmHealthCheck>,
    }

    pub struct GapHost {
        mock_bridge: MockDeviceBridge,
        live_bridge: LiveAdbDeviceBridge,
        shared_bridge: SharedDeviceBridge,
        runtime: Option<Arc<GapAgentRuntime>>,
        async_rx: Option<mpsc::Receiver<AsyncPromptOutcome>>,
        pub prompt_in_flight: bool,
        pub last_error: Option<String>,
        pub last_prompt_output: String,
        pub last_prompt_allowed: Option<bool>,
        pub last_llm_health: Option<LlmHealthCheck>,
    }

    impl GapHost {
        pub fn new() -> Self {
            let mock_bridge = MockDeviceBridge::new();
            let live_bridge = LiveAdbDeviceBridge::with_inner(mock_bridge.clone());
            let shared_bridge = SharedDeviceBridge::new(live_bridge.clone());
            Self {
                mock_bridge,
                live_bridge,
                shared_bridge,
                runtime: None,
                async_rx: None,
                prompt_in_flight: false,
                last_error: None,
                last_prompt_output: String::new(),
                last_prompt_allowed: None,
                last_llm_health: None,
            }
        }

        pub fn is_running(&self) -> bool {
            self.runtime.as_ref().is_some_and(|rt| rt.status().running)
        }

        pub fn status(&self) -> Option<GapAgentStatus> {
            self.runtime.as_ref().map(|rt| rt.status())
        }

        #[allow(dead_code)]
        pub fn start(&mut self, prefs: &V7Prefs) -> Result<GapAgentStatus, String> {
            let secrets = GapSecrets::load_default();
            self.start_with_secrets(prefs, &secrets)
        }

        pub fn start_with_secrets(
            &mut self,
            prefs: &V7Prefs,
            secrets: &GapSecrets,
        ) -> Result<GapAgentStatus, String> {
            if let Some(rt) = &self.runtime {
                let st = rt.status();
                if st.running {
                    return Ok(st);
                }
            }
            if !secrets.s1_api_key.trim().is_empty() {
                // SAFETY: called on UI thread before background spawn reads OMNI_CUTE_S1_API_KEY.
                std::env::set_var("OMNI_CUTE_S1_API_KEY", secrets.s1_api_key.trim());
            }
            let cfg = build_config_from_prefs_with_secrets(prefs, secrets)?;
            match GapAgentRuntime::spawn(cfg, self.shared_bridge.clone()) {
                Ok(rt) => {
                    let st = rt.status();
                    self.last_error = None;
                    self.runtime = Some(Arc::new(rt));
                    Ok(st)
                }
                Err(e) => {
                    let msg = e.to_string();
                    self.last_error = Some(msg.clone());
                    Err(msg)
                }
            }
        }

        pub fn stop(&mut self) {
            if let Some(rt) = self.runtime.take() {
                rt.shutdown();
            }
        }

        pub fn set_profile(&mut self, profile_str: &str) {
            if let Ok(profile) = GapSafetyProfile::parse(profile_str) {
                if let Some(rt) = &self.runtime {
                    if let Err(e) = rt.set_safety_profile(profile) {
                        self.last_error = Some(e.to_string());
                    }
                }
            }
        }

        #[allow(dead_code)]
        pub fn send_prompt(&mut self, prompt: &str) -> Result<String, String> {
            let Some(rt) = &self.runtime else {
                return Err("GAP AI Agent is not running. Start the runtime first.".to_string());
            };
            match rt.send_prompt(prompt) {
                Ok(res) => {
                    let mut out = format!("[{}] {}", res.state, res.summary);
                    if !res.steps.is_empty() {
                        for st in &res.steps {
                            out.push_str(&format!(
                                "\n  #{} {} ({}) -> {} [hash:{}]",
                                st.step_index + 1,
                                st.action,
                                st.target,
                                if st.blocked {
                                    "BLOCKED"
                                } else if st.ok {
                                    "OK"
                                } else {
                                    "ERR"
                                },
                                &st.audit_hash[..st.audit_hash.len().min(12)]
                            ));
                        }
                    }
                    self.last_prompt_allowed = Some(res.allowed);
                    self.last_prompt_output = out.clone();
                    self.last_error = None;
                    Ok(out)
                }
                Err(e) => {
                    let msg = e.to_string();
                    self.last_prompt_allowed = Some(false);
                    self.last_prompt_output = msg.clone();
                    self.last_error = Some(msg.clone());
                    Err(msg)
                }
            }
        }

        pub fn send_prompt_async(&mut self, prompt: &str) {
            if self.prompt_in_flight {
                return;
            }
            let Some(rt) = self.runtime.as_ref().map(Arc::clone) else {
                self.last_prompt_allowed = Some(false);
                self.last_error =
                    Some("GAP AI Agent chưa chạy. Hãy bấm Khởi chạy GAP trước.".to_string());
                return;
            };
            let prompt_owned = prompt.to_string();
            let (tx, rx) = mpsc::sync_channel(1);
            self.async_rx = Some(rx);
            self.prompt_in_flight = true;
            self.last_error = None;
            std::thread::Builder::new()
                .name("gap-ui-prompt".to_string())
                .spawn(move || {
                    let outcome = match rt.send_prompt(&prompt_owned) {
                        Ok(res) => {
                            let mode_tag = res
                                .planner_mode
                                .as_deref()
                                .map(|m| match res.llm_model.as_deref() {
                                    Some(mdl) if !mdl.is_empty() => format!(" ({m}: {mdl})"),
                                    _ => format!(" ({m})"),
                                })
                                .unwrap_or_default();
                            let mut out = format!("[{}]{} {}", res.state, mode_tag, res.summary);
                            for st in &res.steps {
                                out.push_str(&format!(
                                    "\n  #{} {} ({}) -> {} [hash:{}]",
                                    st.step_index + 1,
                                    st.action,
                                    st.target,
                                    if st.blocked {
                                        "BLOCKED"
                                    } else if st.ok {
                                        "OK"
                                    } else {
                                        "ERR"
                                    },
                                    &st.audit_hash[..st.audit_hash.len().min(12)]
                                ));
                            }
                            AsyncPromptOutcome {
                                output: out,
                                allowed: Some(res.allowed),
                                error: None,
                                health: None,
                            }
                        }
                        Err(e) => AsyncPromptOutcome {
                            output: e.to_string(),
                            allowed: Some(false),
                            error: Some(e.to_string()),
                            health: None,
                        },
                    };
                    let _ = tx.send(outcome);
                })
                .ok();
        }

        pub fn test_llm_async(&mut self, prefs: &V7Prefs, secrets: &GapSecrets) {
            if self.prompt_in_flight {
                return;
            }
            let Some(llm_cfg) = build_llm_config_from_prefs(prefs, secrets) else {
                self.last_prompt_allowed = Some(false);
                self.last_error = Some("Chọn LLM Provider khác Off trước khi Test LLM.".to_string());
                return;
            };
            let (tx, rx) = mpsc::sync_channel(1);
            self.async_rx = Some(rx);
            self.prompt_in_flight = true;
            self.last_error = None;
            std::thread::Builder::new()
                .name("gap-ui-test-llm".to_string())
                .spawn(move || {
                    let outcome = match LlmClient.test_connection_blocking(&llm_cfg) {
                        Ok(chk) => {
                            let msg = format!(
                                "[LLM OK] {} ({}) {}ms -> {}",
                                chk.provider, chk.model, chk.latency_ms, chk.reply_preview
                            );
                            AsyncPromptOutcome {
                                output: msg,
                                allowed: Some(true),
                                error: None,
                                health: Some(chk),
                            }
                        }
                        Err(err) => AsyncPromptOutcome {
                            output: err.clone(),
                            allowed: Some(false),
                            error: Some(err),
                            health: None,
                        },
                    };
                    let _ = tx.send(outcome);
                })
                .ok();
        }

        pub fn test_s1_async(&mut self, prefs: &V7Prefs, secrets: &GapSecrets) {
            if self.prompt_in_flight {
                return;
            }
            if !secrets.s1_api_key.trim().is_empty() {
                // SAFETY: set before spawning worker thread below.
                std::env::set_var("OMNI_CUTE_S1_API_KEY", secrets.s1_api_key.trim());
            }
            let router_cfg = build_router_config_from_prefs(prefs).unwrap_or_default();
            let (tx, rx) = mpsc::sync_channel(1);
            self.async_rx = Some(rx);
            self.prompt_in_flight = true;
            self.last_error = None;
            std::thread::Builder::new()
                .name("gap-ui-test-s1".to_string())
                .spawn(move || {
                    let outcome = match test_s1_connection_blocking(&router_cfg) {
                        Ok(chk) => {
                            let msg = format!(
                                "[S1 OK] {} ({}) {}ms -> {}",
                                chk.provider, chk.model, chk.latency_ms, chk.message
                            );
                            AsyncPromptOutcome {
                                output: msg,
                                allowed: Some(true),
                                error: None,
                                health: None,
                            }
                        }
                        Err(err) => AsyncPromptOutcome {
                            output: err.clone(),
                            allowed: Some(false),
                            error: Some(err),
                            health: None,
                        },
                    };
                    let _ = tx.send(outcome);
                })
                .ok();
        }

        pub fn poll_async_result(&mut self) -> bool {
            let Some(rx) = &self.async_rx else {
                return false;
            };
            match rx.try_recv() {
                Ok(outcome) => {
                    self.prompt_in_flight = false;
                    self.async_rx = None;
                    if let Some(health) = outcome.health {
                        self.last_llm_health = Some(health);
                    }
                    self.last_prompt_allowed = outcome.allowed;
                    if !outcome.output.is_empty() {
                        self.last_prompt_output = outcome.output;
                    }
                    self.last_error = outcome.error;
                    true
                }
                Err(mpsc::TryRecvError::Empty) => false,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.prompt_in_flight = false;
                    self.async_rx = None;
                    self.last_error = Some("Background AI worker exited unexpectedly".to_string());
                    true
                }
            }
        }

        pub fn audit_log(&self) -> Vec<AuditRecord> {
            self.runtime
                .as_ref()
                .map(|rt| rt.audit_log())
                .unwrap_or_default()
        }

        pub fn verify_audit_chain(&self) -> Result<(), String> {
            match &self.runtime {
                Some(rt) => rt.guard().verify_chain(),
                None => Ok(()),
            }
        }

        pub fn sync_devices(&self, devices: &[SavedDevice]) {
            for dev in devices {
                let snap = DeviceSnapshot::from_saved_device(dev);
                self.mock_bridge.upsert_device_metadata(snap);
            }
        }

        pub fn attach_control(&self, device_id: &str, client: Arc<ControlClient>) {
            if !device_id.trim().is_empty() {
                self.mock_bridge.attach_control_client(device_id, client);
            }
        }

        pub fn sync_health(&self, dev: &SavedDevice, health: DeviceHealth, codec: &str, fps: u32, w: i32, h: i32) {
            let mut snap = DeviceSnapshot::from_saved_device(dev);
            snap.online = true;
            snap.apply_health(health);
            if !codec.is_empty() {
                snap.codec = codec.to_string();
            }
            if fps > 0 {
                snap.fps = fps;
            }
            if w > 0 && h > 0 {
                snap.width = w;
                snap.height = h;
            }
            let serial_key = snap.serial.clone();
            self.mock_bridge.upsert_device(snap);
            self.live_bridge.note_stream_health(&serial_key);
        }

        pub fn sync_secure_ui(&self, device_id: &str, snap: &SecureUiSnapshot) {
            if device_id.trim().is_empty() {
                return;
            }
            self.mock_bridge.set_secure_screen(device_id, snap.secure);
            let tree = SecureUiTree::from_pixel_snapshot(device_id, snap);
            self.mock_bridge.set_screen_tree(device_id, tree);
        }

        pub fn push_notification(&self, device_id: &str, payload: NotificationPayload) {
            if !device_id.trim().is_empty() {
                self.mock_bridge.push_notification(device_id, payload);
            }
        }

        pub fn sync_clipboard(&self, device_id: &str, text: &str) {
            if !device_id.trim().is_empty() && !text.is_empty() {
                self.mock_bridge.set_clipboard_text(device_id, text);
            }
        }

        pub fn sync_screenshot(&self, device_id: &str, w: i32, h: i32, png_bytes: Vec<u8>) {
            if !device_id.trim().is_empty() && !png_bytes.is_empty() {
                self.mock_bridge
                    .set_screenshot_bytes(device_id, "image/png", w, h, png_bytes);
            }
        }
    }

    pub fn build_llm_config_from_prefs(prefs: &V7Prefs, secrets: &GapSecrets) -> Option<GapLlmConfig> {
        let prov = prefs.gap_llm_provider.trim();
        if prov.is_empty() || prov.eq_ignore_ascii_case("disabled") {
            return None;
        }
        let opt_str = |s: &str| {
            let t = s.trim();
            if t.is_empty() { None } else { Some(t.to_string()) }
        };
        let direct_key = opt_str(&secrets.llm_api_key);
        Some(GapLlmConfig {
            provider: prov.to_string(),
            endpoint: opt_str(&prefs.gap_llm_endpoint),
            model: opt_str(&prefs.gap_llm_model),
            api_key_env: opt_str(&prefs.gap_llm_api_key_env),
            api_key: direct_key,
            ..GapLlmConfig::default()
        })
    }

    pub fn build_config_from_prefs(prefs: &V7Prefs) -> Result<GapAgentConfig, String> {
        build_config_from_prefs_with_secrets(prefs, &GapSecrets::default())
    }

    pub fn build_config_from_prefs_with_secrets(
        prefs: &V7Prefs,
        secrets: &GapSecrets,
    ) -> Result<GapAgentConfig, String> {
        let http_addr: SocketAddr = prefs
            .gap_http_addr
            .trim()
            .parse()
            .map_err(|e| format!("Invalid GAP HTTP bind address `{}`: {e}", prefs.gap_http_addr))?;
        let effective_ipc = resolve_effective_gap_ipc_path(&prefs.gap_ipc_path);
        let ipc_path = if effective_ipc.trim().is_empty() {
            None
        } else {
            Some(PathBuf::from(effective_ipc.trim()))
        };
        let safety_profile = GapSafetyProfile::parse(&prefs.gap_safety_profile)
            .unwrap_or(GapSafetyProfile::Standard);
        let router = build_router_config_from_prefs(prefs);
        let llm = build_llm_config_from_prefs(prefs, secrets);
        Ok(GapAgentConfig {
            http_addr,
            ipc_path,
            enable_lan_pqc: prefs.gap_lan_pqc,
            safety_profile,
            router,
            llm,
            ..GapAgentConfig::default()
        })
    }

    pub fn build_router_config_from_prefs(prefs: &V7Prefs) -> Option<GapRouterConfig> {
        let canon = canonical_s1_provider_id(&prefs.gap_s1_provider);
        if canon == "disabled" {
            return None;
        }
        let preset = S1ProviderPreset::for_id(canon);
        let opt_str = |s: &str| {
            let t = s.trim();
            if t.is_empty() { None } else { Some(t.to_string()) }
        };
        let min_confidence = if prefs.gap_s1_min_confidence > 0.0
            && prefs.gap_s1_min_confidence <= 1.0
        {
            Some(prefs.gap_s1_min_confidence)
        } else {
            None
        };
        let max_len = if prefs.gap_s1_max_len >= 64 {
            Some(prefs.gap_s1_max_len)
        } else {
            None
        };
        let endpoint = if preset.needs_endpoint {
            opt_str(&prefs.gap_s1_endpoint).or_else(|| {
                if preset.default_endpoint.is_empty() {
                    None
                } else {
                    Some(preset.default_endpoint.to_string())
                }
            })
        } else {
            None
        };
        let model = opt_str(&prefs.gap_s1_model).filter(|m| {
            canon != "laya_candle"
                || (!m.eq_ignore_ascii_case("f16") && !m.eq_ignore_ascii_case("f32"))
        });
        let api_key_env = if !preset.needs_endpoint || canon == "ollama_local" {
            None
        } else {
            opt_str(&prefs.gap_s1_api_key_env)
        };
        Some(GapRouterConfig {
            provider: canon.to_string(),
            endpoint,
            model,
            api_key_env,
            pqc_tls_mode: opt_str(&prefs.gap_s1_pqc_tls_mode)
                .unwrap_or_else(|| "hybrid_preferred".to_string()),
            min_confidence,
            max_len,
            timeout_ms: if matches!(canon, "ollama_local" | "ollama_cloud") {
                4_000
            } else {
                400
            },
        })
    }

    pub fn self_check_gap_embedded() -> Result<String, String> {
        let bridge = SharedDeviceBridge::demo();
        let cfg = GapAgentConfig {
            http_addr: SocketAddr::from(([127, 0, 0, 1], 0)),
            safety_profile: GapSafetyProfile::Standard,
            ..GapAgentConfig::default()
        };
        let rt = GapAgentRuntime::spawn(cfg, bridge)
            .map_err(|e| format!("GapAgentRuntime spawn failed: {e}"))?;
        let status = rt.status();
        if !status.running || status.http_endpoint.is_none() {
            rt.shutdown();
            return Err("GAP embedded gateway failed to bind HTTP endpoint".to_string());
        }
        let gql = rt
            .execute_graphql("{ devices { serial name online codec fps } }", serde_json::Value::Null)
            .map_err(|e| format!("GAP GraphQL query failed: {e}"))?;
        if !gql.errors.is_empty() {
            rt.shutdown();
            return Err(format!("GAP GraphQL returned errors: {:?}", gql.errors));
        }
        let res = rt
            .send_prompt("nhấn nút Home")
            .map_err(|e| format!("GAP A2A prompt failed: {e}"))?;
        if !res.allowed {
            rt.shutdown();
            return Err("GAP A2A Standard profile unexpectedly denied safe Home prompt".to_string());
        }
        // Verify Strict blocks mutation under Cedar / SensitiveActionGuard
        rt.set_safety_profile(GapSafetyProfile::Strict)
            .map_err(|e| format!("Cedar Strict switch failed: {e}"))?;
        let strict_res = rt
            .send_prompt("nhấn nút Home")
            .map_err(|e| format!("GAP Strict prompt failed: {e}"))?;
        if strict_res.allowed {
            rt.shutdown();
            return Err("GAP Strict policy failed to block mutation".to_string());
        }
        rt.guard().verify_chain()?;
        let ep = status.http_endpoint.unwrap_or_default();
        rt.shutdown();
        Ok(format!(
            "GAP gateway ({ep}) + GraphQL + A2A + Cedar Strict/Standard + BLAKE3 audit OK"
        ))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn build_config_uses_safe_default_gap_ipc_path() {
            let mut prefs = V7Prefs::default();
            let cfg = build_config_from_prefs(&prefs).expect("default config");
            let sock = cfg.ipc_path.expect("default ipc_path must be Some");
            #[cfg(not(windows))]
            assert!(
                !sock.starts_with("/tmp") && !sock.starts_with("/private/tmp"),
                "ipc_path must not live under /tmp: {}",
                sock.display()
            );

            prefs.gap_ipc_path = "/tmp/omni-cute-gap.sock".to_string();
            let migrated = build_config_from_prefs(&prefs).expect("migrated config");
            let migrated_sock = migrated.ipc_path.expect("migrated ipc_path must be Some");
            let _ = (&sock, &migrated_sock);
            #[cfg(not(windows))]
            assert!(
                !migrated_sock.starts_with("/tmp") && !migrated_sock.starts_with("/private/tmp"),
                "legacy /tmp socket must migrate: {}",
                migrated_sock.display()
            );
        }
    }
}

#[cfg(feature = "gap-agent")]
pub use imp::*;

#[cfg(not(feature = "gap-agent"))]
pub fn self_check_gap_embedded() -> Result<String, String> {
    Ok("GAP agent feature disabled at compile time".to_string())
}
