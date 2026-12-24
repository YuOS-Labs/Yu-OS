//! Unified local model broker: memory budget, on-demand loading, LRU &
//! memory-pressure eviction, KV cache sizing, and priority inference scheduling.
//!
//! Completely runtime-agnostic: all execution goes through [`RuntimeAdapter`].
//! The embedding model is always resident; every other model is loaded on
//! demand, so systems only hold the models actually used.

pub mod adapter;
pub mod llama_adapter;
pub mod onnx_adapter;
pub mod pressure;
pub mod scheduler;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, Notify};

use adapter::{
    AdapterRegistry, BrokerRequest, BrokerResponse, LoadedHandle, ModelSpec, Priority,
    RuntimeAdapter, StreamChunk,
};
use scheduler::PriorityScheduler;

use crate::model::host_memory::{self, GIB, MIB};
use crate::model::registry::Task;

/// `oom_score_adj` of an on-demand model with nothing to do. The memory guard
/// stops only the model servers that carry it.
const IDLE_OOM_SCORE_ADJ: &str = "500";

struct LoadedModel {
    spec: ModelSpec,
    adapter: Arc<dyn RuntimeAdapter>,
    handle: Arc<LoadedHandle>,
    estimated_bytes: u64,
    actual_bytes: u64,
    last_used: Instant,
    in_flight: usize,
    last_priority: Priority,
}

impl LoadedModel {
    fn begin(&mut self, priority: Priority) {
        self.in_flight += 1;
        self.last_used = Instant::now();
        self.last_priority = priority;
        if let Ok(own) = std::fs::read_to_string("/proc/self/oom_score_adj") {
            self.set_oom_score_adj(own.trim());
        }
    }

    fn finish(&mut self) {
        self.in_flight = self.in_flight.saturating_sub(1);
        self.last_used = Instant::now();
        if self.in_flight == 0 && !self.spec.always_resident() {
            self.set_oom_score_adj(IDLE_OOM_SCORE_ADJ);
        }
    }

    fn set_oom_score_adj(&self, value: &str) {
        if let Some(pid) = self.handle.pid {
            let _ = std::fs::write(format!("/proc/{pid}/oom_score_adj"), value);
        }
    }

    fn accounted_bytes(&self) -> u64 {
        if self.actual_bytes > 0 {
            self.actual_bytes
        } else if self.adapter.capabilities().resident {
            self.estimated_bytes
        } else {
            0
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoadedModelStatus {
    pub id: String,
    pub task: Task,
    pub engine: String,
    pub resident: bool,
    pub kv_prefix_cache: bool,
    pub estimated_bytes: u64,
    pub actual_bytes: u64,
    pub in_flight: usize,
    pub idle_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrokerStatus {
    pub host_total_bytes: u64,
    pub host_available_bytes: u64,
    pub budget_bytes: u64,
    pub used_bytes: u64,
    pub pressure_floor_bytes: u64,
    pub under_pressure: bool,
    pub local_llm_allowed: bool,
    pub registered_runtimes: Vec<String>,
    pub active_requests: usize,
    pub queued_requests: usize,
    pub loaded_models: Vec<LoadedModelStatus>,
}

pub struct ModelBroker {
    adapters: AdapterRegistry,
    budget_bytes: u64,
    loaded: Mutex<HashMap<String, LoadedModel>>,
    /// Serializes load/evict decisions so two concurrent cold starts never
    /// double-load the same model or overshoot the memory budget.
    lifecycle_lock: Mutex<()>,
    scheduler: PriorityScheduler,
    activity_notify: Notify,
}

impl ModelBroker {
    pub fn with_default_adapters(slots_dir: PathBuf) -> Self {
        let mut adapters = AdapterRegistry::new();
        adapters.register(Arc::new(llama_adapter::LlamaCppAdapter::new(slots_dir)));
        adapters.register(Arc::new(onnx_adapter::OnnxAdapter));
        Self::new(adapters, host_memory::model_budget_bytes())
    }

    pub fn new(adapters: AdapterRegistry, budget_bytes: u64) -> Self {
        // Unified-memory hosts share one compute/memory bus; allow up to 2
        // concurrent foreground tasks while PriorityScheduler holds back
        // Background indexing whenever Realtime/Interactive work is present.
        Self {
            adapters,
            budget_bytes,
            loaded: Mutex::new(HashMap::new()),
            lifecycle_lock: Mutex::new(()),
            scheduler: PriorityScheduler::new(2),
            activity_notify: Notify::new(),
        }
    }

    pub async fn wait_activity(&self) {
        self.activity_notify.notified().await;
    }

    pub async fn infer(
        &self,
        spec: ModelSpec,
        priority: Priority,
        request: BrokerRequest,
    ) -> Result<BrokerResponse, String> {
        if spec.task == Task::Llm {
            host_memory::local_llm_allowed()?;
        }

        let _permit = self.scheduler.acquire(priority).await;
        let (adapter, handle) = self.acquire_model(&spec, priority).await?;

        let result = adapter.infer(&handle, &spec, request).await;

        {
            let mut map = self.loaded.lock().await;
            if let Some(entry) = map.get_mut(&spec.id) {
                entry.finish();
            }
        }
        self.activity_notify.notify_one();

        result
    }

    pub async fn infer_stream(
        self: &Arc<Self>,
        spec: ModelSpec,
        priority: Priority,
        request: BrokerRequest,
    ) -> Result<tokio::sync::mpsc::Receiver<StreamChunk>, String> {
        if spec.task == Task::Llm {
            host_memory::local_llm_allowed()?;
        }

        let permit = self.scheduler.acquire(priority).await;
        let (adapter, handle) = self.acquire_model(&spec, priority).await?;
        let (tx, rx) = tokio::sync::mpsc::channel(32);
        let broker = self.clone();

        tokio::spawn(async move {
            let _permit = permit;
            adapter.infer_stream(&handle, &spec, request, tx).await;
            {
                let mut map = broker.loaded.lock().await;
                if let Some(entry) = map.get_mut(&spec.id) {
                    entry.finish();
                }
            }
            broker.activity_notify.notify_one();
        });

        Ok(rx)
    }

    pub async fn load(&self, spec: ModelSpec) -> Result<LoadedModelStatus, String> {
        if spec.task == Task::Llm {
            host_memory::local_llm_allowed()?;
        }
        self.acquire_model(&spec, Priority::Interactive).await?;
        let status = {
            let mut map = self.loaded.lock().await;
            let entry = map
                .get_mut(&spec.id)
                .ok_or_else(|| format!("model {} disappeared after load", spec.id))?;
            entry.finish();
            Self::entry_status(entry)
        };
        self.activity_notify.notify_one();
        Ok(status)
    }

    pub async fn unload(&self, id: &str) -> Result<bool, String> {
        let _lifecycle = self.lifecycle_lock.lock().await;
        let removed = {
            let mut map = self.loaded.lock().await;
            if let Some(entry) = map.get(id) {
                if entry.in_flight > 0 {
                    return Err(format!("model {id} is busy ({} in flight)", entry.in_flight));
                }
            }
            map.remove(id)
        };
        if let Some(entry) = removed {
            entry.adapter.unload(&entry.handle).await?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub async fn unload_all(&self) {
        let _lifecycle = self.lifecycle_lock.lock().await;
        let entries: Vec<LoadedModel> = {
            let mut map = self.loaded.lock().await;
            map.drain().map(|(_, v)| v).collect()
        };
        for entry in entries {
            let _ = entry.adapter.unload(&entry.handle).await;
        }
    }

    pub async fn status(&self) -> BrokerStatus {
        let total = host_memory::total_bytes().unwrap_or(0);
        let available = host_memory::available_bytes().unwrap_or(0);
        let floor = host_memory::pressure_floor_bytes(total);
        let mut map = self.loaded.lock().await;
        let mut used = 0u64;
        let mut models = Vec::with_capacity(map.len());
        for entry in map.values_mut() {
            entry.actual_bytes = entry.adapter.actual_bytes(&entry.handle);
            used = used.saturating_add(entry.accounted_bytes());
            models.push(Self::entry_status(entry));
        }
        models.sort_by(|a, b| a.id.cmp(&b.id));

        BrokerStatus {
            host_total_bytes: total,
            host_available_bytes: available,
            budget_bytes: self.budget_bytes,
            used_bytes: used,
            pressure_floor_bytes: floor,
            under_pressure: total > 0 && available < floor,
            local_llm_allowed: host_memory::local_llm_allowed().is_ok(),
            registered_runtimes: self.adapters.names(),
            active_requests: self.scheduler.active_count(),
            queued_requests: self.scheduler.queued_count(),
            loaded_models: models,
        }
    }

    /// Evict resident models past their idle timeout and return the earliest
    /// upcoming deadline (or `None` when no idle resident model is loaded).
    pub async fn evict_idle(&self) -> Option<Instant> {
        let _lifecycle = self.lifecycle_lock.lock().await;
        let (expired, next_deadline) = {
            let mut map = self.loaded.lock().await;
            let now = Instant::now();
            let mut expired_ids = Vec::new();
            let mut earliest: Option<Instant> = None;
            for (id, entry) in map.iter_mut() {
                if !entry.adapter.capabilities().resident
                    || entry.in_flight > 0
                    || entry.spec.always_resident()
                {
                    continue;
                }
                let deadline = entry.last_used + entry.spec.idle_timeout();
                if now >= deadline {
                    expired_ids.push(id.clone());
                } else {
                    earliest = Some(match earliest {
                        Some(cur) => cur.min(deadline),
                        None => deadline,
                    });
                }
            }
            let expired = expired_ids
                .into_iter()
                .filter_map(|id| map.remove(&id))
                .collect::<Vec<_>>();
            (expired, earliest)
        };
        for entry in expired {
            let _ = entry.adapter.unload(&entry.handle).await;
        }
        next_deadline
    }

    /// Triggered by a Linux PSI memory-pressure event: evicts idle resident
    /// models (lowest priority first, then LRU) until `MemAvailable` recovers
    /// above the pressure floor (evicting at least one idle model when PSI
    /// fires under active memory contention).
    pub async fn evict_under_pressure(&self) {
        let _lifecycle = self.lifecycle_lock.lock().await;
        let total = host_memory::total_bytes().unwrap_or(0);
        let floor = host_memory::pressure_floor_bytes(total);
        let mut evicted = 0usize;
        loop {
            let available = host_memory::available_bytes().unwrap_or(u64::MAX);
            if evicted > 0 && (total == 0 || available >= floor) {
                break;
            }
            let victim = {
                let mut map = self.loaded.lock().await;
                Self::pick_eviction_victim(&map).and_then(|id| map.remove(&id))
            };
            let Some(entry) = victim else {
                break;
            };
            let _ = entry.adapter.unload(&entry.handle).await;
            evicted += 1;
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    }

    async fn acquire_model(
        &self,
        spec: &ModelSpec,
        priority: Priority,
    ) -> Result<(Arc<dyn RuntimeAdapter>, Arc<LoadedHandle>), String> {
        // Fast path: already loaded and healthy.
        {
            let mut map = self.loaded.lock().await;
            if let Some(entry) = map.get_mut(&spec.id) {
                if entry.adapter.is_alive(&entry.handle).await {
                    entry.begin(priority);
                    return Ok((entry.adapter.clone(), entry.handle.clone()));
                }
            }
        }

        let _lifecycle = self.lifecycle_lock.lock().await;

        // Re-check after acquiring lifecycle_lock; clean up dead handle if any.
        let dead = {
            let mut map = self.loaded.lock().await;
            if let Some(entry) = map.get_mut(&spec.id) {
                if entry.adapter.is_alive(&entry.handle).await {
                    entry.begin(priority);
                    return Ok((entry.adapter.clone(), entry.handle.clone()));
                }
                map.remove(&spec.id)
            } else {
                None
            }
        };
        if let Some(dead) = dead {
            let _ = dead.adapter.unload(&dead.handle).await;
        }

        let adapter = self
            .adapters
            .get(&spec.engine)
            .ok_or_else(|| format!("unknown runtime adapter '{}'", spec.engine))?;

        let kv_cache_mib = self.kv_cache_budget_mib(spec, &*adapter);
        let needed = adapter.estimate_bytes(spec, kv_cache_mib);

        if !spec.always_resident() {
            self.evict_until_fits(needed).await?;
        }

        let handle = Arc::new(adapter.load(spec, kv_cache_mib).await?);
        let actual = adapter.actual_bytes(&handle);

        let mut map = self.loaded.lock().await;
        map.insert(
            spec.id.clone(),
            LoadedModel {
                spec: spec.clone(),
                adapter: adapter.clone(),
                handle: handle.clone(),
                estimated_bytes: needed,
                actual_bytes: actual,
                last_used: Instant::now(),
                in_flight: 1,
                last_priority: priority,
            },
        );
        Ok((adapter, handle))
    }

    fn kv_cache_budget_mib(&self, spec: &ModelSpec, adapter: &dyn RuntimeAdapter) -> u32 {
        if !adapter.capabilities().kv_prefix_cache || spec.task != Task::Llm {
            return 0;
        }
        // Allocate up to 2048 MiB of KV prefix cache RAM for LLMs on 64 GB+ hosts.
        let tenth_mib = (self.budget_bytes / 10 / MIB) as u32;
        tenth_mib.clamp(512, 2048)
    }

    async fn evict_until_fits(&self, needed: u64) -> Result<(), String> {
        loop {
            let (used, victim) = {
                let mut map = self.loaded.lock().await;
                let mut used = 0u64;
                for entry in map.values_mut() {
                    entry.actual_bytes = entry.adapter.actual_bytes(&entry.handle);
                    if !entry.spec.always_resident() {
                        used = used.saturating_add(entry.accounted_bytes());
                    }
                }
                if used.saturating_add(needed) <= self.budget_bytes {
                    return Ok(());
                }
                let victim = Self::pick_eviction_victim(&map).and_then(|id| map.remove(&id));
                (used, victim)
            };

            let Some(entry) = victim else {
                return Err(format!(
                    "model memory budget exceeded: need {:.1} GiB, used {:.1} GiB / budget {:.1} GiB",
                    needed as f64 / GIB as f64,
                    used as f64 / GIB as f64,
                    self.budget_bytes as f64 / GIB as f64,
                ));
            };
            let _ = entry.adapter.unload(&entry.handle).await;
        }
    }

    /// Evict idle models with lowest priority first (Background before
    /// Interactive before Realtime), breaking ties by least-recently-used.
    fn pick_eviction_victim(map: &HashMap<String, LoadedModel>) -> Option<String> {
        map.iter()
            .filter(|(_, entry)| {
                entry.in_flight == 0
                    && entry.adapter.capabilities().resident
                    && !entry.spec.always_resident()
            })
            .max_by(|(_, a), (_, b)| {
                a.last_priority
                    .cmp(&b.last_priority)
                    .then_with(|| b.last_used.cmp(&a.last_used))
            })
            .map(|(id, _)| id.clone())
    }

    fn entry_status(entry: &LoadedModel) -> LoadedModelStatus {
        let caps = entry.adapter.capabilities();
        LoadedModelStatus {
            id: entry.spec.id.clone(),
            task: entry.spec.task,
            engine: entry.spec.engine.clone(),
            resident: caps.resident,
            kv_prefix_cache: caps.kv_prefix_cache,
            estimated_bytes: entry.estimated_bytes,
            actual_bytes: entry.actual_bytes,
            in_flight: entry.in_flight,
            idle_secs: entry.last_used.elapsed().as_secs(),
        }
    }
}
