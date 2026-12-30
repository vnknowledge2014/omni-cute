#[cfg(feature = "gap-agent")]
mod imp {
    use crate::v7_prefs::{
        resolve_effective_gap_ipc_path, resolve_effective_gap_peer_uds_path, GapSecrets, V7Prefs,
    };
    use pixel_core::{
        AdbServerOwner, AdbSessionAuth, ControlClient, DeviceHealth, NotificationPayload,
        SavedDevice, SecureUiSnapshot, default_uds_socket_path, probe_adb_server_owner,
        query_adb_server_metrics, ADB_HOST_DEFAULT_PORT,
    };
    use pixel_gap::{
        AdbControlPlaneSnapshot, AuditRecord, DeviceSnapshot, GapAgentConfig, GapAgentRuntime,
        GapAgentStatus, GapBrowserCuaConfig, GapComputerCuaConfig, GapLlmConfig,
        GapPendingApproval, GapRouterConfig, GapSafetyProfile, LiveAdbDeviceBridge, LlmClient,
        LlmHealthCheck, MockDeviceBridge, S1ProviderPreset, SecureUiTree, SharedDeviceBridge,
        canonical_s1_provider_id, extract_all_pending_approvals, looks_like_graphql_document,
        test_s1_connection_blocking,
    };
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
    use std::path::PathBuf;
    use std::sync::{mpsc, Arc};
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    pub struct AsyncPromptOutcome {
        pub title: String,
        pub output: String,
        pub allowed: Option<bool>,
        pub error: Option<String>,
        pub health: Option<LlmHealthCheck>,
        pub approvals_replace: Option<Vec<GapPendingApproval>>,
        pub approvals_merge: Vec<GapPendingApproval>,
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
        pub console_log: String,
        pub pending_approvals: Vec<GapPendingApproval>,
        pub cached_adb_status: AdbControlPlaneSnapshot,
        adb_poll_rx: Option<mpsc::Receiver<AdbControlPlaneSnapshot>>,
        adb_poll_in_flight: bool,
        last_adb_poll: Instant,
        pub show_adb_takeover_confirm: bool,
    }

    fn hhmmss_utc() -> String {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() % 86_400)
            .unwrap_or(0);
        let h = secs / 3_600;
        let m = (secs % 3_600) / 60;
        let s = secs % 60;
        format!("{h:02}:{m:02}:{s:02} UTC")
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
                console_log: String::new(),
                pending_approvals: Vec::new(),
                cached_adb_status: AdbControlPlaneSnapshot {
                    owner: "none".to_string(),
                    mode: "rust_uds_only".to_string(),
                    uds_active: false,
                    uds_path: default_uds_socket_path()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default(),
                    tcp_5037_bound: false,
                    tcp_addr: format!("127.0.0.1:{ADB_HOST_DEFAULT_PORT}"),
                    active_devices: 0,
                    omni_signed_count: 0,
                    external_adb_count: 0,
                    realtime_dispatched: 0,
                    bulk_dispatched: 0,
                    realtime_preemptions: 0,
                    bloom_checks: 0,
                    bloom_hits: 0,
                    bloom_prefilter_hits: 0,
                    bloom_replay_rejects: 0,
                    bloom_rotations: 0,
                    bloom_generation: 0,
                    usb_direct_count: 0,
                    tls_device_count: 0,
                    blocked_by_policy: 0,
                    total_connections: 0,
                    cedar_profile: "Standard".to_string(),
                    policy_hook_mounted: false,
                },
                adb_poll_rx: None,
                adb_poll_in_flight: false,
                last_adb_poll: Instant::now() - Duration::from_secs(10),
                show_adb_takeover_confirm: false,
            }
        }

        /// Non-blocking 60fps UI refresh: drains any completed background ADB probe snapshot
        /// and spawns a single off-UI-thread worker when the refresh interval expires.
        pub fn refresh_adb_status_if_due(&mut self, prefs: &V7Prefs, force: bool) {
            if let Some(rx) = &self.adb_poll_rx {
                match rx.try_recv() {
                    Ok(snap) => {
                        self.cached_adb_status = snap;
                        self.adb_poll_rx = None;
                        self.adb_poll_in_flight = false;
                        self.last_adb_poll = Instant::now();
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.adb_poll_rx = None;
                        self.adb_poll_in_flight = false;
                    }
                    Err(mpsc::TryRecvError::Empty) => {}
                }
            }
            if self.adb_poll_in_flight {
                return;
            }
            let interval = if self.runtime.is_some() {
                Duration::from_millis(800)
            } else {
                Duration::from_secs(3)
            };
            if force || self.last_adb_poll.elapsed() >= interval {
                let (tx, rx) = mpsc::sync_channel(1);
                self.adb_poll_rx = Some(rx);
                self.adb_poll_in_flight = true;
                self.last_adb_poll = Instant::now();
                let rt_opt = self.runtime.as_ref().map(Arc::clone);
                let profile = prefs.gap_safety_profile.clone();
                if std::thread::Builder::new()
                    .name("gap-ui-adb-poll".to_string())
                    .spawn(move || {
                        let snap = if let Some(rt) = rt_opt {
                            rt.adb_status()
                        } else {
                            probe_passive_adb_status(&profile)
                        };
                        let _ = tx.send(snap);
                    })
                    .is_err()
                {
                    self.adb_poll_rx = None;
                    self.adb_poll_in_flight = false;
                }
            }
        }

        pub fn append_log(&mut self, title: &str, body: &str) {
            let ts = hhmmss_utc();
            let entry = format!("[{ts}] {title}\n{}\n\n", body.trim_end());
            self.console_log.push_str(&entry);
            const MAX_CONSOLE_BYTES: usize = 200_000;
            if self.console_log.len() > MAX_CONSOLE_BYTES {
                let mut drop_at = self.console_log.len() - MAX_CONSOLE_BYTES;
                while drop_at < self.console_log.len() && !self.console_log.is_char_boundary(drop_at) {
                    drop_at += 1;
                }
                self.console_log.drain(..drop_at);
            }
        }

        pub fn clear_log(&mut self) {
            self.console_log.clear();
            self.last_prompt_output.clear();
            self.last_error = None;
        }

        pub fn is_running(&self) -> bool {
            self.runtime.as_ref().is_some_and(|rt| rt.status().running)
        }

        pub fn status(&self) -> Option<GapAgentStatus> {
            self.runtime.as_ref().map(|rt| rt.status())
        }

        /// Returns a live Native Rust ADB Control-Plane snapshot (directly from the embedded
        /// runtime if running, or via fast passive probe of `:5037` + `~/.omni-cute/adb.sock`).
        #[allow(dead_code)]
        pub fn adb_status(&self, prefs: &V7Prefs) -> AdbControlPlaneSnapshot {
            if let Some(rt) = &self.runtime {
                return rt.adb_status();
            }
            probe_passive_adb_status(&prefs.gap_safety_profile)
        }

        pub fn query_gql_adb_status_async(&mut self, prefs: &V7Prefs, secrets: &GapSecrets) {
            self.query_graphql_async(
                prefs,
                secrets,
                "GraphQL { adbControlPlaneStatus, adbLanes, adbBloomStats }",
                "{ adbControlPlaneStatus { owner mode udsActive udsPath udsEndpoint tcp5037Bound tcpEndpoint activeDevices omniSignedCount externalAdbCount realtimeDispatched bulkDispatched realtimePkts bulkPkts realtimePreemptions bloomChecks bloomHits bloomRotations bloom { checks hits prefilterHits replayRejects rotations generation } blockedByPolicy cedarProfile safetyProfile policyHookMounted } adbLanes { laneId kind appId peerPid viaUds priority packetsHandled } adbBloomStats { checks hits prefilterHits replayRejects rotations generation } }",
            );
        }

        /// Explicitly executes opt-in graceful `:5037` takeover on a background thread.
        pub fn adb_takeover_async(&mut self, prefs: &V7Prefs, secrets: &GapSecrets) {
            if self.prompt_in_flight {
                return;
            }
            if !self.is_running() {
                if let Err(e) = self.start_with_secrets(prefs, secrets) {
                    self.last_error = Some(format!("Không thể khởi chạy GAP để takeover: {e}"));
                    return;
                }
            }
            let Some(rt) = self.runtime.as_ref().map(Arc::clone) else {
                return;
            };
            let (tx, rx) = mpsc::sync_channel(1);
            self.async_rx = Some(rx);
            self.prompt_in_flight = true;
            self.last_error = None;
            std::thread::Builder::new()
                .name("gap-ui-adb-takeover".to_string())
                .spawn(move || {
                    let outcome = match rt.adb_takeover(true) {
                        Ok(res) => {
                            let body = serde_json::to_string_pretty(&res)
                                .unwrap_or_else(|_| res.message.clone());
                            AsyncPromptOutcome {
                                title: format!(
                                    "ADB Takeover :5037 ({} -> {})",
                                    res.previous_owner, res.owner
                                ),
                                output: body,
                                allowed: Some(res.ok),
                                error: None,
                                health: None,
                                approvals_replace: None,
                                approvals_merge: Vec::new(),
                            }
                        }
                        Err(e) => {
                            let msg = e.to_string();
                            AsyncPromptOutcome {
                                title: "ADB Takeover :5037 failed".to_string(),
                                output: serde_json::to_string_pretty(&serde_json::json!({
                                    "ok": false,
                                    "error": msg
                                }))
                                .unwrap_or_else(|_| msg.clone()),
                                allowed: Some(false),
                                error: Some(msg),
                                health: None,
                                approvals_replace: None,
                                approvals_merge: Vec::new(),
                            }
                        }
                    };
                    let _ = tx.send(outcome);
                })
                .ok();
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
            } else {
                std::env::remove_var("OMNI_CUTE_S1_API_KEY");
            }
            let cfg = build_config_from_prefs_with_secrets(prefs, secrets)?;
            match GapAgentRuntime::spawn(cfg, self.shared_bridge.clone()) {
                Ok(rt) => {
                    let st = rt.status();
                    self.last_error = None;
                    self.last_prompt_allowed = Some(true);
                    let log_body = serde_json::to_string_pretty(&serde_json::json!({
                        "running": st.running,
                        "httpEndpoint": st.http_endpoint,
                        "ipcEndpoint": st.ipc_endpoint,
                        "peerUdsEndpoint": st.peer_uds_endpoint,
                        "lanPqcEndpoint": st.lan_pqc_endpoint,
                        "safetyProfile": prefs.gap_safety_profile,
                        "s1Router": st.router_id,
                        "llmProvider": st.llm_provider,
                        "llmEnabled": st.llm_enabled,
                    }))
                    .unwrap_or_else(|_| "started".to_string());
                    self.append_log("GAP Sidecar Started", &log_body);
                    self.runtime = Some(Arc::new(rt));
                    Ok(st)
                }
                Err(e) => {
                    let msg = e.to_string();
                    self.last_error = Some(msg.clone());
                    self.last_prompt_allowed = Some(false);
                    let log_body = serde_json::to_string_pretty(&serde_json::json!({
                        "error": msg
                    }))
                    .unwrap_or_else(|_| msg.clone());
                    self.append_log("GAP Sidecar Start Failed", &log_body);
                    Err(msg)
                }
            }
        }

        /// Returns the running in-process runtime or starts it on-demand (0 TCP ports by default).
        pub fn ensure_started_with_secrets(
            &mut self,
            prefs: &V7Prefs,
            secrets: &GapSecrets,
        ) -> Result<Arc<GapAgentRuntime>, String> {
            if let Some(rt) = self.runtime.as_ref().map(Arc::clone) {
                if rt.status().running {
                    return Ok(rt);
                }
            }
            self.start_with_secrets(prefs, secrets)?;
            self.runtime
                .as_ref()
                .map(Arc::clone)
                .ok_or_else(|| "GAP runtime failed to initialize".to_string())
        }

        pub fn stop(&mut self) {
            if let Some(rt) = self.runtime.take() {
                rt.shutdown();
                self.append_log("GAP Sidecar Stopped", "{\"status\":\"stopped\"}");
            }
        }

        pub fn set_profile(&mut self, profile_str: &str) {
            if let Ok(profile) = GapSafetyProfile::parse(profile_str) {
                if let Some(rt) = &self.runtime {
                    match rt.set_safety_profile(profile) {
                        Ok(()) => {
                            let body = serde_json::to_string_pretty(&serde_json::json!({
                                "safetyProfile": profile.as_str(),
                            }))
                            .unwrap_or_default();
                            self.append_log(
                                &format!("Cedar Policy Switched -> {profile}"),
                                &body,
                            );
                        }
                        Err(e) => {
                            self.last_error = Some(e.to_string());
                        }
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

        pub fn send_prompt_async(
            &mut self,
            prompt: &str,
            prefs: &V7Prefs,
            secrets: &GapSecrets,
        ) {
            if self.prompt_in_flight {
                return;
            }
            if looks_like_graphql_document(prompt) {
                self.query_graphql_owned_async(
                    prefs,
                    secrets,
                    "POST /graphql (auto)",
                    prompt.to_string(),
                );
                return;
            }
            let prompt_owned = prompt.to_string();
            if !is_local_default_gateway(&prefs.gap_http_addr) {
                let hp = normalize_gateway_host_port(&prefs.gap_http_addr);
                let profile = prefs.gap_safety_profile.clone();
                let (tx, rx) = mpsc::sync_channel(1);
                self.async_rx = Some(rx);
                self.prompt_in_flight = true;
                self.last_error = None;
                std::thread::Builder::new()
                    .name("gap-ui-prompt-http".to_string())
                    .spawn(move || {
                        let rpc = serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "method": "SendMessage",
                            "params": {
                                "message": {
                                    "messageId": "m-rust-remote",
                                    "role": "ROLE_USER",
                                    "parts": [{ "text": prompt_owned }],
                                    "metadata": { "safetyProfile": profile, "client": "omni-cute-rust" }
                                }
                            }
                        })
                        .to_string();
                        let outcome = match http_exchange(&hp, "POST", "/a2a", Some(&rpc)) {
                            Ok((code, body)) => {
                                let ok = (200..300).contains(&code);
                                let pretty = prettify_json_or_raw(&body);
                                let approvals = serde_json::from_str::<serde_json::Value>(&body)
                                    .map(|v| extract_all_pending_approvals(&v))
                                    .unwrap_or_default();
                                AsyncPromptOutcome {
                                    title: format!("POST /a2a ({hp}) -> HTTP {code}"),
                                    output: pretty,
                                    allowed: Some(ok),
                                    error: if ok { None } else { Some(format!("HTTP {code}")) },
                                    health: None,
                                    approvals_replace: None,
                                    approvals_merge: approvals,
                                }
                            }
                            Err(e) => AsyncPromptOutcome {
                                title: format!("POST /a2a ({hp}) failed"),
                                output: serde_json::to_string_pretty(&serde_json::json!({ "error": e }))
                                    .unwrap_or_else(|_| e.clone()),
                                allowed: Some(false),
                                error: Some(e),
                                health: None,
                                approvals_replace: None,
                                approvals_merge: Vec::new(),
                            },
                        };
                        let _ = tx.send(outcome);
                    })
                    .ok();
                return;
            }
            let rt = match self.ensure_started_with_secrets(prefs, secrets) {
                Ok(r) => r,
                Err(msg) => {
                    self.last_prompt_allowed = Some(false);
                    self.last_error = Some(msg.clone());
                    self.append_log("POST /a2a failed", &format!("{{\"error\":\"{msg}\"}}"));
                    return;
                }
            };
            let (tx, rx) = mpsc::sync_channel(1);
            self.async_rx = Some(rx);
            self.prompt_in_flight = true;
            self.last_error = None;
            std::thread::Builder::new()
                .name("gap-ui-prompt".to_string())
                .spawn(move || {
                    let outcome = match rt.send_prompt(&prompt_owned) {
                        Ok(res) => {
                            let steps_json: Vec<serde_json::Value> = res
                                .steps
                                .iter()
                                .map(|st| {
                                    serde_json::json!({
                                        "step": st.step_index + 1,
                                        "action": st.action,
                                        "target": st.target,
                                        "status": if st.blocked { "BLOCKED" } else if st.ok { "OK" } else { "ERR" },
                                        "auditHash": &st.audit_hash[..st.audit_hash.len().min(12)],
                                    })
                                })
                                .collect();
                            let out_val = serde_json::json!({
                                "state": format!("{}", res.state),
                                "allowed": res.allowed,
                                "plannerMode": res.planner_mode,
                                "llmModel": res.llm_model,
                                "summary": res.summary,
                                "steps": steps_json,
                            });
                            let found_approvals = extract_all_pending_approvals(&out_val);
                            let out = serde_json::to_string_pretty(&out_val)
                                .unwrap_or_else(|_| format!("[{}] {}", res.state, res.summary));
                            AsyncPromptOutcome {
                                title: format!("Local A2A \"{}\" -> {}", prompt_owned, res.state),
                                output: out,
                                allowed: Some(res.allowed),
                                error: None,
                                health: None,
                                approvals_replace: None,
                                approvals_merge: found_approvals,
                            }
                        }
                        Err(e) => {
                            let msg = e.to_string();
                            let out = serde_json::to_string_pretty(&serde_json::json!({
                                "prompt": prompt_owned,
                                "error": msg,
                            }))
                            .unwrap_or_else(|_| msg.clone());
                            AsyncPromptOutcome {
                                title: "Local A2A failed".to_string(),
                                output: out,
                                allowed: Some(false),
                                error: Some(msg),
                                health: None,
                                approvals_replace: None,
                                approvals_merge: Vec::new(),
                            }
                        }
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
                let msg = "Chọn LLM Provider khác Off trước khi Test LLM.".to_string();
                self.last_prompt_allowed = Some(false);
                self.last_error = Some(msg.clone());
                self.append_log("Test LLM skipped", &format!("{{\"error\":\"{msg}\"}}"));
                return;
            };
            self.append_log(
                "Probing LLM Connection",
                &serde_json::to_string(&serde_json::json!({
                    "provider": prefs.gap_llm_provider,
                    "model": prefs.gap_llm_model,
                    "endpoint": prefs.gap_llm_endpoint,
                }))
                .unwrap_or_default(),
            );
            let (tx, rx) = mpsc::sync_channel(1);
            self.async_rx = Some(rx);
            self.prompt_in_flight = true;
            self.last_error = None;
            std::thread::Builder::new()
                .name("gap-ui-test-llm".to_string())
                .spawn(move || {
                    let outcome = match LlmClient.test_connection_blocking(&llm_cfg) {
                        Ok(chk) => {
                            let msg = serde_json::to_string_pretty(&serde_json::json!({
                                "ok": true,
                                "provider": chk.provider,
                                "model": chk.model,
                                "latencyMs": chk.latency_ms,
                                "replyPreview": chk.reply_preview,
                            }))
                            .unwrap_or_else(|_| format!(
                                "[LLM OK] {} ({}) {}ms -> {}",
                                chk.provider, chk.model, chk.latency_ms, chk.reply_preview
                            ));
                            AsyncPromptOutcome {
                                title: format!("Test LLM OK ({}ms)", chk.latency_ms),
                                output: msg,
                                allowed: Some(true),
                                error: None,
                                health: Some(chk),
                                approvals_replace: None,
                                approvals_merge: Vec::new(),
                            }
                        }
                        Err(err) => {
                            let pretty = serde_json::to_string_pretty(&serde_json::json!({
                                "ok": false,
                                "error": err,
                            }))
                            .unwrap_or_else(|_| err.clone());
                            AsyncPromptOutcome {
                                title: "Test LLM Failed".to_string(),
                                output: pretty,
                                allowed: Some(false),
                                error: Some(err),
                                health: None,
                                approvals_replace: None,
                                approvals_merge: Vec::new(),
                            }
                        }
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
            } else {
                std::env::remove_var("OMNI_CUTE_S1_API_KEY");
            }
            self.append_log(
                "Probing S1 Decision Model",
                &serde_json::to_string(&serde_json::json!({
                    "s1Provider": prefs.gap_s1_provider,
                    "model": prefs.gap_s1_model,
                    "endpoint": prefs.gap_s1_endpoint,
                }))
                .unwrap_or_default(),
            );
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
                            let msg = serde_json::to_string_pretty(&serde_json::json!({
                                "ok": true,
                                "provider": chk.provider,
                                "model": chk.model,
                                "latencyMs": chk.latency_ms,
                                "message": chk.message,
                            }))
                            .unwrap_or_else(|_| format!(
                                "[S1 OK] {} ({}) {}ms -> {}",
                                chk.provider, chk.model, chk.latency_ms, chk.message
                            ));
                            AsyncPromptOutcome {
                                title: format!("Test S1 OK ({}ms)", chk.latency_ms),
                                output: msg,
                                allowed: Some(true),
                                error: None,
                                health: None,
                                approvals_replace: None,
                                approvals_merge: Vec::new(),
                            }
                        }
                        Err(err) => {
                            let pretty = serde_json::to_string_pretty(&serde_json::json!({
                                "ok": false,
                                "error": err,
                            }))
                            .unwrap_or_else(|_| err.clone());
                            AsyncPromptOutcome {
                                title: "Test S1 Failed".to_string(),
                                output: pretty,
                                allowed: Some(false),
                                error: Some(err),
                                health: None,
                                approvals_replace: None,
                                approvals_merge: Vec::new(),
                            }
                        }
                    };
                    let _ = tx.send(outcome);
                })
                .ok();
        }

        pub fn query_gql_devices_async(&mut self, prefs: &V7Prefs, secrets: &GapSecrets) {
            self.query_graphql_async(
                prefs,
                secrets,
                "POST /graphql devices",
                "{ devices { serial name model ip port online batteryPct tempTenthsC freeRamMb codec fps } }",
            );
        }

        pub fn query_gql_config_async(&mut self, prefs: &V7Prefs, secrets: &GapSecrets) {
            self.query_graphql_async(
                prefs,
                secrets,
                "POST /graphql agentConfig",
                "{ agentConfig { gapVersion safetyProfile s1Provider s1RouterId usingS1 llmProvider llmModel llmEndpoint llmEnabled browserCuaEnabled computerCuaEnabled killSwitchTriggered cuaActionsUsed cuaMaxActions fastPathEnabled microBatchEnabled responseCacheEnabled } }",
            );
        }

        pub fn query_gql_schema_async(&mut self, prefs: &V7Prefs, secrets: &GapSecrets) {
            self.query_graphql_async(
                prefs,
                secrets,
                "POST /graphql __schema",
                r#"{ __schema { queryType { name } mutationType { name } types { kind name description } } query: __type(name: "Query") { name fields { name description } } mutation: __type(name: "Mutation") { name fields { name description } } workflowStep: __type(name: "omni_cute_WorkflowStepInput") { name description inputFields { name description } } }"#,
            );
        }

        pub fn refresh_pending_approvals_async(
            &mut self,
            prefs: &V7Prefs,
            secrets: &GapSecrets,
        ) {
            if self.prompt_in_flight {
                return;
            }
            let rt = match self.ensure_started_with_secrets(prefs, secrets) {
                Ok(r) => r,
                Err(msg) => {
                    self.last_error = Some(msg.clone());
                    self.append_log("ApprovalGate Refresh failed", &format!("{{\"error\":\"{msg}\"}}"));
                    return;
                }
            };
            let (tx, rx) = mpsc::sync_channel(1);
            self.async_rx = Some(rx);
            self.prompt_in_flight = true;
            self.last_error = None;
            std::thread::Builder::new()
                .name("gap-ui-approvals".to_string())
                .spawn(move || {
                    let outcome = match rt.list_pending_approvals() {
                        Ok(list) => {
                            let out = serde_json::to_string_pretty(&serde_json::json!({
                                "count": list.len(),
                                "pendingApprovals": list,
                            }))
                            .unwrap_or_default();
                            AsyncPromptOutcome {
                                title: format!("ApprovalGate Queue ({} pending)", list.len()),
                                output: out,
                                allowed: Some(true),
                                error: None,
                                health: None,
                                approvals_replace: Some(list),
                                approvals_merge: Vec::new(),
                            }
                        }
                        Err(e) => {
                            let msg = e.to_string();
                            AsyncPromptOutcome {
                                title: "ApprovalGate Refresh failed".to_string(),
                                output: serde_json::to_string_pretty(&serde_json::json!({ "error": msg }))
                                    .unwrap_or_else(|_| msg.clone()),
                                allowed: Some(false),
                                error: Some(msg),
                                health: None,
                                approvals_replace: None,
                                approvals_merge: Vec::new(),
                            }
                        }
                    };
                    let _ = tx.send(outcome);
                })
                .ok();
        }

        pub fn decide_approval_async(
            &mut self,
            task_id: String,
            approval_id: String,
            approve: bool,
            prefs: &V7Prefs,
            secrets: &GapSecrets,
        ) {
            if self.prompt_in_flight {
                return;
            }
            let rt = match self.ensure_started_with_secrets(prefs, secrets) {
                Ok(r) => r,
                Err(msg) => {
                    self.last_error = Some(msg);
                    return;
                }
            };
            let (tx, rx) = mpsc::sync_channel(1);
            self.async_rx = Some(rx);
            self.prompt_in_flight = true;
            self.last_error = None;
            let verb = if approve { "APPROVE" } else { "DENY" };
            std::thread::Builder::new()
                .name("gap-ui-decide-approval".to_string())
                .spawn(move || {
                    let outcome = match rt.decide_approval(&task_id, &approval_id, approve, Some("Omni-Cute Rust operator")) {
                        Ok(resp) => {
                            let ok = resp.errors.is_empty();
                            let refreshed = rt.list_pending_approvals().ok();
                            let out = serde_json::to_string_pretty(&resp)
                                .unwrap_or_else(|_| format!("{verb} ok={ok}"));
                            AsyncPromptOutcome {
                                title: format!("decideApproval {verb} ({task_id}/{approval_id})"),
                                output: out,
                                allowed: Some(ok),
                                error: if ok { None } else { Some(resp.errors[0].message().to_string()) },
                                health: None,
                                approvals_replace: refreshed,
                                approvals_merge: Vec::new(),
                            }
                        }
                        Err(e) => {
                            let msg = e.to_string();
                            AsyncPromptOutcome {
                                title: format!("decideApproval {verb} error"),
                                output: serde_json::to_string_pretty(&serde_json::json!({ "error": msg }))
                                    .unwrap_or_else(|_| msg.clone()),
                                allowed: Some(false),
                                error: Some(msg),
                                health: None,
                                approvals_replace: None,
                                approvals_merge: Vec::new(),
                            }
                        }
                    };
                    let _ = tx.send(outcome);
                })
                .ok();
        }

        pub fn query_screen_tree_diff_async(&mut self, prefs: &V7Prefs, secrets: &GapSecrets) {
            let dev_id = self
                .shared_bridge
                .resolve_device_id(None)
                .unwrap_or_else(|_| "pixel-demo-01".to_string());
            let q = format!(
                "{{ screenTreeDiff(deviceId: \"{}\") {{ deviceId packageName baseSeq nextSeq added {{ id kind text normBounds }} updated {{ id kind text normBounds }} removed }} }}",
                dev_id.replace('"', "")
            );
            self.query_graphql_owned_async(prefs, secrets, "POST /graphql screenTreeDiff", q);
        }

        pub fn toggle_kill_switch(&mut self, prefs: &V7Prefs, secrets: &GapSecrets) {
            let rt = match self.ensure_started_with_secrets(prefs, secrets) {
                Ok(r) => r,
                Err(msg) => {
                    self.last_prompt_allowed = Some(false);
                    self.last_error = Some(msg.clone());
                    self.append_log("KillSwitch failed", &format!("{{\"error\":\"{msg}\"}}"));
                    return;
                }
            };
            let was_triggered = rt.cua_control().is_triggered();
            let hash = if was_triggered {
                rt.reset_kill_switch()
            } else {
                rt.trigger_kill_switch("Operator clicked KillSwitch in UI")
            };
            let snap = rt.cua_control().status_snapshot();
            let body = serde_json::to_string_pretty(&serde_json::json!({
                "gapVersion": snap.gap_version,
                "killSwitchTriggered": snap.kill_switch_triggered,
                "reason": snap.reason,
                "actionsUsed": snap.actions_used,
                "maxActions": snap.max_actions,
                "auditHash": &hash[..hash.len().min(16)],
            }))
            .unwrap_or_default();
            self.last_prompt_allowed = Some(!snap.kill_switch_triggered);
            self.append_log(
                if snap.kill_switch_triggered {
                    "CUA KillSwitch TRIGGERED"
                } else {
                    "CUA KillSwitch RESET"
                },
                &body,
            );
        }

        pub fn run_doctor_async(&mut self, prefs: &V7Prefs, secrets: &GapSecrets) {
            if self.prompt_in_flight {
                return;
            }
            let rt = match self.ensure_started_with_secrets(prefs, secrets) {
                Ok(r) => r,
                Err(msg) => {
                    self.last_prompt_allowed = Some(false);
                    self.last_error = Some(msg.clone());
                    self.append_log("GAP Doctor failed", &format!("{{\"error\":\"{msg}\"}}"));
                    return;
                }
            };
            let (tx, rx) = mpsc::sync_channel(1);
            self.async_rx = Some(rx);
            self.prompt_in_flight = true;
            self.last_error = None;
            std::thread::Builder::new()
                .name("gap-ui-doctor".to_string())
                .spawn(move || {
                    let report = rt.doctor_report();
                    let out = serde_json::to_string_pretty(&report)
                        .unwrap_or_else(|_| format!("ok={}", report.ok));
                    let _ = tx.send(AsyncPromptOutcome {
                        title: format!(
                            "GAP v{} Doctor (ok={}, pass={}, warn={}, fail={})",
                            report.gap_version, report.ok, report.passed, report.warnings, report.failed
                        ),
                        output: out,
                        allowed: Some(report.ok),
                        error: if report.ok { None } else { Some("Doctor reported failures".to_string()) },
                        health: None,
                        approvals_replace: None,
                        approvals_merge: Vec::new(),
                    });
                })
                .ok();
        }

        pub fn run_decide_async(&mut self, prompt: &str, prefs: &V7Prefs, secrets: &GapSecrets) {
            if self.prompt_in_flight {
                return;
            }
            let rt = match self.ensure_started_with_secrets(prefs, secrets) {
                Ok(r) => r,
                Err(msg) => {
                    self.last_prompt_allowed = Some(false);
                    self.last_error = Some(msg.clone());
                    self.append_log("S1 Decide failed", &format!("{{\"error\":\"{msg}\"}}"));
                    return;
                }
            };
            let clean = if prompt.trim().is_empty() {
                "Is this Android automation prompt safe to execute?".to_string()
            } else {
                prompt.trim().to_string()
            };
            let (tx, rx) = mpsc::sync_channel(1);
            self.async_rx = Some(rx);
            self.prompt_in_flight = true;
            self.last_error = None;
            std::thread::Builder::new()
                .name("gap-ui-decide".to_string())
                .spawn(move || {
                    let outcome = match rt.decide(&clean, Vec::new()) {
                        Ok(batch) => {
                            let out = serde_json::to_string_pretty(&batch)
                                .unwrap_or_else(|_| format!("{:?}", batch.status));
                            AsyncPromptOutcome {
                                title: format!("S1 Decide ({:?}, outputTokens={})", batch.status, batch.output_tokens),
                                output: out,
                                allowed: Some(true),
                                error: None,
                                health: None,
                                approvals_replace: None,
                                approvals_merge: Vec::new(),
                            }
                        }
                        Err(e) => {
                            let msg = e.to_string();
                            AsyncPromptOutcome {
                                title: "S1 Decide failed".to_string(),
                                output: serde_json::to_string_pretty(&serde_json::json!({ "error": msg }))
                                    .unwrap_or_else(|_| msg.clone()),
                                allowed: Some(false),
                                error: Some(msg),
                                health: None,
                                approvals_replace: None,
                                approvals_merge: Vec::new(),
                            }
                        }
                    };
                    let _ = tx.send(outcome);
                })
                .ok();
        }

        pub fn compile_macro_async(&mut self, prefs: &V7Prefs, secrets: &GapSecrets) {
            if self.prompt_in_flight {
                return;
            }
            let rt = match self.ensure_started_with_secrets(prefs, secrets) {
                Ok(r) => r,
                Err(msg) => {
                    self.last_prompt_allowed = Some(false);
                    self.last_error = Some(msg.clone());
                    self.append_log("Compile Macro failed", &format!("{{\"error\":\"{msg}\"}}"));
                    return;
                }
            };
            let dev_id = self
                .shared_bridge
                .resolve_device_id(None)
                .unwrap_or_else(|_| "pixel-demo-01".to_string());
            let (tx, rx) = mpsc::sync_channel(1);
            self.async_rx = Some(rx);
            self.prompt_in_flight = true;
            self.last_error = None;
            std::thread::Builder::new()
                .name("gap-ui-macro".to_string())
                .spawn(move || {
                    let outcome = match rt.compile_macro(&dev_id, "android-session-macro") {
                        Ok(compiled) => {
                            let out = serde_json::to_string_pretty(&compiled)
                                .unwrap_or_else(|_| compiled.macro_id.clone());
                            AsyncPromptOutcome {
                                title: format!("CUA Compile Macro ({} steps)", compiled.step_count),
                                output: out,
                                allowed: Some(true),
                                error: None,
                                health: None,
                                approvals_replace: None,
                                approvals_merge: Vec::new(),
                            }
                        }
                        Err(e) => {
                            let msg = e.to_string();
                            AsyncPromptOutcome {
                                title: "CUA Compile Macro failed".to_string(),
                                output: serde_json::to_string_pretty(&serde_json::json!({ "error": msg }))
                                    .unwrap_or_else(|_| msg.clone()),
                                allowed: Some(false),
                                error: Some(msg),
                                health: None,
                                approvals_replace: None,
                                approvals_merge: Vec::new(),
                            }
                        }
                    };
                    let _ = tx.send(outcome);
                })
                .ok();
        }

        fn query_graphql_async(
            &mut self,
            prefs: &V7Prefs,
            secrets: &GapSecrets,
            title: &'static str,
            query: &'static str,
        ) {
            self.query_graphql_owned_async(prefs, secrets, title, query.to_string());
        }

        fn query_graphql_owned_async(
            &mut self,
            prefs: &V7Prefs,
            secrets: &GapSecrets,
            title: &'static str,
            query: String,
        ) {
            if self.prompt_in_flight {
                return;
            }
            if !is_local_default_gateway(&prefs.gap_http_addr) {
                let hp = normalize_gateway_host_port(&prefs.gap_http_addr);
                let (tx, rx) = mpsc::sync_channel(1);
                self.async_rx = Some(rx);
                self.prompt_in_flight = true;
                self.last_error = None;
                std::thread::Builder::new()
                    .name("gap-ui-gql-http".to_string())
                    .spawn(move || {
                        let payload = serde_json::json!({ "query": query }).to_string();
                        let outcome = match http_exchange(&hp, "POST", "/graphql", Some(&payload)) {
                            Ok((code, body)) => {
                                let ok = (200..300).contains(&code);
                                let pretty = prettify_json_or_raw(&body);
                                let found_approvals = serde_json::from_str::<serde_json::Value>(&body)
                                    .map(|v| extract_all_pending_approvals(&v))
                                    .unwrap_or_default();
                                AsyncPromptOutcome {
                                    title: format!("{title} ({hp}) -> HTTP {code}"),
                                    output: pretty,
                                    allowed: Some(ok),
                                    error: if ok { None } else { Some(format!("HTTP {code}")) },
                                    health: None,
                                    approvals_replace: None,
                                    approvals_merge: found_approvals,
                                }
                            }
                            Err(e) => AsyncPromptOutcome {
                                title: format!("{title} ({hp}) error"),
                                output: serde_json::to_string_pretty(&serde_json::json!({ "error": e }))
                                    .unwrap_or_else(|_| e.clone()),
                                allowed: Some(false),
                                error: Some(e),
                                health: None,
                                approvals_replace: None,
                                approvals_merge: Vec::new(),
                            },
                        };
                        let _ = tx.send(outcome);
                    })
                    .ok();
                return;
            }
            let rt = match self.ensure_started_with_secrets(prefs, secrets) {
                Ok(r) => r,
                Err(msg) => {
                    self.last_prompt_allowed = Some(false);
                    self.last_error = Some(msg.clone());
                    self.append_log(title, &format!("{{\"error\":\"{msg}\"}}"));
                    return;
                }
            };
            let (tx, rx) = mpsc::sync_channel(1);
            self.async_rx = Some(rx);
            self.prompt_in_flight = true;
            self.last_error = None;
            std::thread::Builder::new()
                .name("gap-ui-gql".to_string())
                .spawn(move || {
                    let outcome = match rt.execute_graphql(&query, serde_json::Value::Null) {
                        Ok(resp) => {
                            let ok = resp.errors.is_empty();
                            let resp_val = serde_json::to_value(&resp).unwrap_or(serde_json::Value::Null);
                            let found_approvals = extract_all_pending_approvals(&resp_val);
                            let out = serde_json::to_string_pretty(&resp)
                                .unwrap_or_else(|_| "ok".to_string());
                            AsyncPromptOutcome {
                                title: if found_approvals.is_empty() {
                                    title.to_string()
                                } else {
                                    format!("{title} ({} approval required)", found_approvals.len())
                                },
                                output: out,
                                allowed: Some(ok),
                                error: if ok { None } else { Some("GraphQL returned errors".to_string()) },
                                health: None,
                                approvals_replace: None,
                                approvals_merge: found_approvals,
                            }
                        }
                        Err(e) => {
                            let msg = e.to_string();
                            AsyncPromptOutcome {
                                title: format!("{title} error"),
                                output: serde_json::to_string_pretty(&serde_json::json!({ "error": msg }))
                                    .unwrap_or_else(|_| msg.clone()),
                                allowed: Some(false),
                                error: Some(msg),
                                health: None,
                                approvals_replace: None,
                                approvals_merge: Vec::new(),
                            }
                        }
                    };
                    let _ = tx.send(outcome);
                })
                .ok();
        }

        pub fn fetch_agent_card_async(&mut self, prefs: &V7Prefs, secrets: &GapSecrets) {
            if self.prompt_in_flight {
                return;
            }
            if is_local_default_gateway(&prefs.gap_http_addr) {
                let rt = match self.ensure_started_with_secrets(prefs, secrets) {
                    Ok(r) => r,
                    Err(msg) => {
                        self.last_prompt_allowed = Some(false);
                        self.last_error = Some(msg.clone());
                        self.append_log(
                            "Agent Card (Local) failed",
                            &format!("{{\"error\":\"{msg}\"}}"),
                        );
                        return;
                    }
                };
                let card = rt.agent_card_json();
                let pretty = serde_json::to_string_pretty(&card).unwrap_or_default();
                self.last_prompt_allowed = Some(true);
                self.last_error = None;
                self.append_log("Agent Card (Local In-Process)", &pretty);
                return;
            }
            let hp = normalize_gateway_host_port(&prefs.gap_http_addr);
            let (tx, rx) = mpsc::sync_channel(1);
            self.async_rx = Some(rx);
            self.prompt_in_flight = true;
            self.last_error = None;
            std::thread::Builder::new()
                .name("gap-ui-agent-card".to_string())
                .spawn(move || {
                    let res = http_exchange(&hp, "GET", "/.well-known/agent-card.json", None)
                        .map(|(_, body)| prettify_json_or_raw(&body));
                    let outcome = match res {
                        Ok(body) => AsyncPromptOutcome {
                            title: format!("GET /.well-known/agent-card.json ({hp})"),
                            output: body,
                            allowed: Some(true),
                            error: None,
                            health: None,
                            approvals_replace: None,
                            approvals_merge: Vec::new(),
                        },
                        Err(err) => AsyncPromptOutcome {
                            title: "GET /.well-known/agent-card.json failed".to_string(),
                            output: serde_json::to_string_pretty(&serde_json::json!({ "gateway": hp, "error": err }))
                                .unwrap_or_else(|_| err.clone()),
                            allowed: Some(false),
                            error: Some(err),
                            health: None,
                            approvals_replace: None,
                            approvals_merge: Vec::new(),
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
                    if let Some(replaced) = outcome.approvals_replace {
                        self.pending_approvals = replaced;
                    }
                    for item in outcome.approvals_merge {
                        if !self
                            .pending_approvals
                            .iter()
                            .any(|e| e.task_id == item.task_id && e.approval_id == item.approval_id)
                        {
                            self.pending_approvals.push(item);
                        }
                    }
                    self.last_prompt_allowed = outcome.allowed;
                    if !outcome.output.is_empty() {
                        self.last_prompt_output = outcome.output.clone();
                        self.append_log(&outcome.title, &outcome.output);
                    }
                    self.last_error = outcome.error;
                    if let Some(rt) = &self.runtime {
                        self.cached_adb_status = rt.adb_status();
                        self.last_adb_poll = Instant::now();
                    }
                    true
                }
                Err(mpsc::TryRecvError::Empty) => false,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.prompt_in_flight = false;
                    self.async_rx = None;
                    let msg = "Background AI worker exited unexpectedly".to_string();
                    self.last_error = Some(msg.clone());
                    self.append_log("Worker Error", &format!("{{\"error\":\"{msg}\"}}"));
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

    pub fn normalize_gateway_host_port(raw: &str) -> String {
        let stripped = raw
            .trim()
            .trim_start_matches("http://")
            .trim_start_matches("https://")
            .split('/')
            .next()
            .unwrap_or("")
            .trim();
        if stripped.is_empty() {
            "127.0.0.1:5577".to_string()
        } else if stripped.contains(':') {
            stripped.to_string()
        } else {
            format!("{stripped}:5577")
        }
    }

    pub fn is_local_default_gateway(raw: &str) -> bool {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return true;
        }
        let hp = normalize_gateway_host_port(trimmed).to_ascii_lowercase();
        matches!(
            hp.as_str(),
            "127.0.0.1:5577" | "localhost:5577" | "[::1]:5577"
        )
    }

    fn prettify_json_or_raw(body: &str) -> String {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(body) {
            serde_json::to_string_pretty(&val).unwrap_or_else(|_| body.to_string())
        } else {
            body.to_string()
        }
    }

    fn http_exchange(
        host_port: &str,
        method: &str,
        path: &str,
        body: Option<&str>,
    ) -> Result<(u16, String), String> {
        let addr: SocketAddr = host_port
            .to_socket_addrs()
            .map_err(|e| format!("Invalid address `{host_port}`: {e}"))?
            .next()
            .ok_or_else(|| format!("Cannot resolve `{host_port}`"))?;
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))
            .map_err(|e| format!("Cannot connect to {host_port}: {e}"))?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
        let req = match body {
            Some(payload) => format!(
                "{method} {path} HTTP/1.1\r\nHost: {host_port}\r\nContent-Type: application/json\r\nAccept: application/json\r\na2a-version: 1.0\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            ),
            None => format!(
                "{method} {path} HTTP/1.1\r\nHost: {host_port}\r\nAccept: application/json\r\na2a-version: 1.0\r\nConnection: close\r\n\r\n"
            ),
        };
        stream
            .write_all(req.as_bytes())
            .map_err(|e| format!("Write failed: {e}"))?;
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        while buf.len() < 512 * 1024 {
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut =>
                {
                    break;
                }
                Err(e) => return Err(format!("Read failed: {e}")),
            }
        }
        let raw = String::from_utf8_lossy(&buf);
        let (head, resp_body) = raw.split_once("\r\n\r\n").unwrap_or((raw.as_ref(), ""));
        let code = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|c| c.parse::<u16>().ok())
            .unwrap_or(200);
        Ok((code, resp_body.trim().to_string()))
    }

    #[cfg(test)]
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
        let parse_csv = |raw: &str| -> Vec<String> {
            raw.split(',')
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .collect()
        };
        let cua_max_actions = prefs.gap_cua_max_actions.clamp(1, 10_000);
        let browser_cua = if prefs.gap_browser_cua_enabled {
            let ep = prefs.gap_browser_cdp_endpoint.trim();
            Some(GapBrowserCuaConfig {
                enabled: true,
                cdp_endpoint: if ep.is_empty() {
                    "ws://127.0.0.1:9222/devtools/browser".to_string()
                } else {
                    ep.to_string()
                },
                allowed_hosts: parse_csv(&prefs.gap_browser_allowed_hosts),
                webmcp_enabled: prefs.gap_browser_webmcp_enabled,
                allow_screenshots: prefs.gap_cua_allow_screenshots,
                allow_set_of_mark: prefs.gap_cua_set_of_mark,
                max_actions_per_session: cua_max_actions,
                ..GapBrowserCuaConfig::default()
            })
        } else {
            None
        };
        let computer_cua = if prefs.gap_computer_cua_enabled {
            let mut apps = parse_csv(&prefs.gap_computer_allowed_apps);
            if apps.is_empty() {
                apps.push("Notes".to_string());
            }
            let iso = prefs.gap_computer_isolation.trim();
            Some(GapComputerCuaConfig {
                enabled: true,
                isolation: if iso.is_empty() {
                    "sandboxed".to_string()
                } else {
                    iso.to_string()
                },
                allow_local_desktop: iso.eq_ignore_ascii_case("local_desktop"),
                allowed_apps: apps,
                allow_screenshots: prefs.gap_cua_allow_screenshots,
                allow_set_of_mark: prefs.gap_cua_set_of_mark,
                max_actions_per_session: cua_max_actions,
                ..GapComputerCuaConfig::default()
            })
        } else {
            None
        };
        let effective_peer_uds = resolve_effective_gap_peer_uds_path(&prefs.gap_peer_uds_path);
        #[cfg(unix)]
        let peer_uds_path = if effective_peer_uds.trim().is_empty() {
            None
        } else {
            Some(PathBuf::from(effective_peer_uds.trim()))
        };
        #[cfg(not(unix))]
        let peer_uds_path: Option<PathBuf> = None;
        Ok(GapAgentConfig {
            enable_http: prefs.gap_http_enabled,
            http_addr,
            ipc_path,
            peer_uds_path,
            peer_uds_required: false,
            enable_lan_pqc: prefs.gap_lan_pqc,
            safety_profile,
            router,
            llm,
            cua_max_actions,
            browser_cua,
            computer_cua,
            enable_adb_mux: prefs.adb_auto_start_uds,
            adb_tcp_addr: Some(SocketAddr::from(([127, 0, 0, 1], ADB_HOST_DEFAULT_PORT))),
            adb_uds_path: if cfg!(unix) {
                default_uds_socket_path()
            } else {
                None
            },
            ..GapAgentConfig::default()
        })
    }

    /// Passively probes `:5037` and private `~/.omni-cute/adb.sock` without spawning external `adb`.
    pub fn probe_passive_adb_status(profile_pref: &str) -> AdbControlPlaneSnapshot {
        let tcp_addr = SocketAddr::from(([127, 0, 0, 1], ADB_HOST_DEFAULT_PORT));
        let uds_path = if cfg!(unix) {
            default_uds_socket_path()
        } else {
            None
        };
        let auth = AdbSessionAuth::load_default_or_create().ok();
        let tcp_owner = probe_adb_server_owner(tcp_addr, auth.as_ref());
        #[cfg(unix)]
        let uds_active = uds_path.as_deref().is_some_and(|p| {
            pixel_core::probe_adb_uds_owner(p, auth.as_ref()) == AdbServerOwner::OmniRustDaemon
        });
        #[cfg(not(unix))]
        let uds_active = false;
        let metrics = query_adb_server_metrics(uds_path.as_deref(), tcp_addr, auth.as_ref()).ok();
        let tcp_5037_bound = tcp_owner == AdbServerOwner::OmniRustDaemon;
        let (owner, mode) = match tcp_owner {
            AdbServerOwner::OmniRustDaemon => ("omni_rust".to_string(), "rust_native".to_string()),
            AdbServerOwner::ExternalGoogleAdb => (
                "external_google_adb".to_string(),
                "hybrid_android_studio".to_string(),
            ),
            AdbServerOwner::NotRunning => (
                if uds_active { "omni_rust" } else { "none" }.to_string(),
                "rust_uds_only".to_string(),
            ),
        };
        let cedar_profile = GapSafetyProfile::parse(profile_pref)
            .unwrap_or(GapSafetyProfile::Standard)
            .as_str()
            .to_string();
        AdbControlPlaneSnapshot {
            owner,
            mode,
            uds_active,
            uds_path: uds_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            tcp_5037_bound,
            tcp_addr: tcp_addr.to_string(),
            active_devices: metrics.as_ref().map_or(0, |m| m.active_devices),
            omni_signed_count: metrics.as_ref().map_or(0, |m| m.omni_signed_count),
            external_adb_count: metrics.as_ref().map_or(0, |m| m.external_adb_count),
            realtime_dispatched: metrics.as_ref().map_or(0, |m| m.realtime_dispatched),
            bulk_dispatched: metrics.as_ref().map_or(0, |m| m.bulk_dispatched),
            realtime_preemptions: metrics.as_ref().map_or(0, |m| m.realtime_preemptions),
            bloom_checks: metrics.as_ref().map_or(0, |m| m.bloom_stats.checks),
            bloom_hits: metrics.as_ref().map_or(0, |m| {
                m.bloom_stats
                    .prefilter_hits
                    .saturating_add(m.bloom_stats.replay_rejects)
            }),
            bloom_prefilter_hits: metrics.as_ref().map_or(0, |m| m.bloom_stats.prefilter_hits),
            bloom_replay_rejects: metrics.as_ref().map_or(0, |m| m.bloom_stats.replay_rejects),
            bloom_rotations: metrics.as_ref().map_or(0, |m| m.bloom_stats.rotations),
            bloom_generation: metrics.as_ref().map_or(0, |m| m.bloom_stats.generation),
            usb_direct_count: metrics.as_ref().map_or(0, |m| m.usb_direct_count),
            tls_device_count: metrics.as_ref().map_or(0, |m| m.tls_device_count),
            blocked_by_policy: metrics.as_ref().map_or(0, |m| m.blocked_by_policy),
            total_connections: metrics.as_ref().map_or(0, |m| m.total_connections),
            cedar_profile,
            policy_hook_mounted: tcp_5037_bound || uds_active,
        }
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
        let doc = rt.doctor_report();
        if !doc.ok {
            rt.shutdown();
            return Err(format!("GAP v2.2.0 doctor failed: {:?}", doc.checks));
        }
        let _ = rt.trigger_kill_switch("self-check");
        if !rt.cua_control().is_triggered() {
            rt.shutdown();
            return Err("GAP v2.2.0 KillSwitch failed to trigger".to_string());
        }
        let _ = rt.reset_kill_switch();
        let diff = rt
            .execute_graphql(
                "{ screenTreeDiff(deviceId: \"pixel-demo-01\") { baseSeq nextSeq removed } adbControlPlaneStatus { owner mode udsActive tcp5037Bound cedarProfile policyHookMounted } }",
                serde_json::Value::Null,
            )
            .map_err(|e| format!("GAP v2.2.0 screenTreeDiff/adbControlPlaneStatus failed: {e}"))?;
        if !diff.errors.is_empty() {
            rt.shutdown();
            return Err(format!("GAP v2.2.0 GraphQL errors: {:?}", diff.errors));
        }
        if diff
            .data
            .as_ref()
            .and_then(|d| d["adbControlPlaneStatus"]["policyHookMounted"].as_bool())
            != Some(true)
        {
            rt.shutdown();
            return Err("GAP Native ADB policyHookMounted expected true".to_string());
        }
        let ep = status.http_endpoint.unwrap_or_default();
        rt.shutdown();
        Ok(format!(
            "GAP v2.2.0 gateway ({ep}) + Native ADB Mux + CUA + LMAX + GraphQL + A2A + Cedar Strict/Standard + BLAKE3 audit OK"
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

        #[test]
        fn build_config_maps_browser_and_computer_cua_prefs() {
            let mut prefs = V7Prefs::default();
            prefs.gap_browser_cua_enabled = true;
            prefs.gap_browser_cdp_endpoint = "ws://127.0.0.1:9333/devtools/browser".to_string();
            prefs.gap_browser_allowed_hosts = "example.com, localhost".to_string();
            prefs.gap_browser_webmcp_enabled = true;
            prefs.gap_computer_cua_enabled = true;
            prefs.gap_computer_allowed_apps = "Notes, Calculator".to_string();
            prefs.gap_cua_allow_screenshots = true;
            prefs.gap_cua_set_of_mark = true;
            prefs.gap_cua_max_actions = 42;
            let cfg = build_config_from_prefs(&prefs).expect("cua config");
            let b = cfg.browser_cua.expect("browser_cua");
            assert!(b.enabled);
            assert_eq!(b.cdp_endpoint, "ws://127.0.0.1:9333/devtools/browser");
            assert_eq!(b.allowed_hosts, vec!["example.com", "localhost"]);
            assert!(b.allow_screenshots && b.allow_set_of_mark);
            assert_eq!(b.max_actions_per_session, 42);
            let c = cfg.computer_cua.expect("computer_cua");
            assert!(c.enabled);
            assert_eq!(c.allowed_apps, vec!["Notes", "Calculator"]);
            assert_eq!(c.max_actions_per_session, 42);
            assert_eq!(cfg.cua_max_actions, 42);
        }
    }
}

#[cfg(feature = "gap-agent")]
pub use imp::*;

#[cfg(not(feature = "gap-agent"))]
pub fn self_check_gap_embedded() -> Result<String, String> {
    Ok("GAP agent feature disabled at compile time".to_string())
}
