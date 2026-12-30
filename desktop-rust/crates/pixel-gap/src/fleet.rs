//! Opt-in A2A `T0/T1` Fleet Runtime Provider exposing Omni-Cute's GAP gateway and connected
//! Android Nexus/Pixel fleet (`spec/21-agent-profiles.md`, `PROF-001`..`PROF-008`, `ADR-060`).

use std::sync::{Arc, RwLock};

use gap_core::config::A2aRuntimeProfile;
use gap_core::context::RequestContext;
use gap_core::error::GapResult;
use gap_core::snapshot::TrustTier;
use gap_core::traits::BoxFuture;
use gap_sec::vault::Redactor;
use gap_server::{FleetHardwareLoad, FleetRuntimeDescriptor, FleetRuntimeProvider};

use crate::bridge::SharedDeviceBridge;
use crate::connector::AgentConfigSnapshot;

/// [`FleetRuntimeProvider`] emitting one `T0` local gateway descriptor and one sanitized `T1`
/// descriptor per known Android device scoped strictly to `ctx.tenant_scope()` (`PROF-006`).
#[derive(Debug, Clone)]
pub struct OmniCuteFleetRuntimeProvider {
    node_id: String,
    profile: A2aRuntimeProfile,
    bridge: SharedDeviceBridge,
    config_snapshot: Arc<RwLock<AgentConfigSnapshot>>,
    redactor: Arc<Redactor>,
}

impl OmniCuteFleetRuntimeProvider {
    /// Constructs a new [`OmniCuteFleetRuntimeProvider`].
    #[must_use]
    pub fn new(
        node_id: impl Into<String>,
        profile: A2aRuntimeProfile,
        bridge: SharedDeviceBridge,
        config_snapshot: Arc<RwLock<AgentConfigSnapshot>>,
    ) -> Self {
        Self {
            node_id: node_id.into(),
            profile,
            bridge,
            config_snapshot,
            redactor: Arc::new(Redactor::new()),
        }
    }

    /// Attaches a shared [`Redactor`] used to scrub secrets and tokens from emitted descriptors.
    #[must_use]
    pub fn with_redactor(mut self, redactor: Arc<Redactor>) -> Self {
        self.redactor = redactor;
        self
    }

    fn collect_sync(&self, ctx: &RequestContext) -> Vec<FleetRuntimeDescriptor> {
        let tenant = ctx.tenant_scope().tenant().clone();
        let snap = self
            .config_snapshot
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let devices = self.bridge.list_devices().unwrap_or_default();
        let online_count = u32::try_from(devices.iter().filter(|d| d.online).count()).unwrap_or(u32::MAX);

        let profile_label = match self.profile {
            A2aRuntimeProfile::Lite => "lite",
            A2aRuntimeProfile::Enterprise => "enterprise",
        };
        let mut warm_models = Vec::new();
        if !snap.s1_router_id.trim().is_empty() {
            warm_models.push(snap.s1_router_id.clone());
        }
        if snap.llm_enabled && !snap.llm_model.trim().is_empty() {
            warm_models.push(snap.llm_model.clone());
        }

        let mut out = Vec::with_capacity(1 + devices.len());
        out.push(
            FleetRuntimeDescriptor {
                node_id: self.node_id.clone(),
                tenant_id: tenant.clone(),
                trust_tier: TrustTier::T0,
                provider: "omni-cute-gap".to_owned(),
                model_family: if snap.llm_enabled && !snap.llm_model.trim().is_empty() {
                    snap.llm_model.clone()
                } else {
                    "deterministic".to_owned()
                },
                parameter_class: "gateway".to_owned(),
                quantization: None,
                context_window: 0,
                sampling_bounds: None,
                hardware_load: FleetHardwareLoad {
                    vram_free_mb: 0,
                    active_slots: online_count,
                    warm_models,
                },
                description: Some(format!(
                    "Omni-Cute GAP v{} runtime ({profile_label})",
                    snap.gap_version
                )),
            }
            .sanitized_with_redactor(&self.redactor),
        );

        for dev in devices {
            let temp_c = f32::from(dev.temp_tenths_c) / 10.0;
            out.push(
                FleetRuntimeDescriptor {
                    node_id: format!("android:{}", dev.serial),
                    tenant_id: tenant.clone(),
                    trust_tier: TrustTier::T1,
                    provider: "omni-cute-android".to_owned(),
                    model_family: dev.name.clone(),
                    parameter_class: if dev.online { "online" } else { "offline" }.to_owned(),
                    quantization: Some(dev.codec.clone()),
                    context_window: 0,
                    sampling_bounds: None,
                    hardware_load: FleetHardwareLoad {
                        vram_free_mb: u64::from(dev.free_ram_mb),
                        active_slots: u32::from(dev.online),
                        warm_models: vec![
                            format!("battery:{}%", dev.battery_pct),
                            format!("temp:{temp_c:.1}C"),
                        ],
                    },
                    description: Some(format!(
                        "{} ({}) online={} secure={} keyguardLocked={}",
                        dev.name, dev.model, dev.online, dev.secure_screen, dev.keyguard_locked
                    )),
                }
                .sanitized_with_redactor(&self.redactor),
            );
        }

        out
    }
}

impl FleetRuntimeProvider for OmniCuteFleetRuntimeProvider {
    fn collect_fleet_runtimes<'a>(
        &'a self,
        ctx: &'a RequestContext,
    ) -> BoxFuture<'a, GapResult<Vec<FleetRuntimeDescriptor>>> {
        let descriptors = self.collect_sync(ctx);
        Box::pin(async move { Ok(descriptors) })
    }
}
