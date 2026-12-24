//! AWS都市ゲームのシミュレーションコア。
//!
//! エンジン（Bevy等）に依存しない決定的シミュレーション。
//! サービスは Role（振る舞い=コード）と Catalog（性能・料金=データ）に分離しており、
//! 同Roleのサービス/インスタンスタイプ追加は assets/catalog.ron の編集だけで可能。
//! 対応Role は [`Role`] の10種（LoadBalancer / Compute / Database / Cache / Queue / Storage /
//! Serverless / EventRouter / Inference / Observability）。
//! 主な経路: `[Cache?]→[LB]→[Compute/Serverless]→[DB|Queue|Inference]、Queue→[ワーカー]→[DB]`。
//! 発火の辺（Storage/EventRouter/Observability から出る線）は [`is_event_edge`] が決める。

pub mod catalog;
pub mod concurrency;
mod eval;
pub mod graph;
pub mod load;
pub mod mission;
pub mod resource;
pub mod sim;

pub use catalog::{
    Axis, AxisValues, BillingMeter, Catalog, CatalogError, Elastic, Fidelity, PROVENANCE_FILE,
    PricingComponent, Region, Role, Scope, ServiceDef, ServiceRef, UsageBasis, Variant,
    is_event_edge, provenance_id, source_ref_for,
};
pub use concurrency::{
    Admission, Allocation, Arrival, ConcurrencyError, ConcurrencyLimit,
    DEFAULT_ACCOUNT_CONCURRENCY, PROVISIONED_HEADROOM, admit, allocated_total, reserved_total,
    unreserved_pool, validate_provisioned, validate_reservations,
};
pub use eval::{Evaluation, evaluate};
pub use graph::{Graph, Node, NodeId, TokenUsage, TrafficSource};
pub use load::{LoadScale, LoadScaleError};
pub use mission::{
    ClearConditions, DemandPoint, EdgeSpec, InitialGraph, JobSpec, Mission, MissionError,
    ResolvedJob, Schedule, Workload, has_demand_cycle,
};
pub use resource::{
    AxisCapacityModel, CacheHitSource, CacheModel, CapacityAxis, CapacityFact, CapacityUnit,
    DerivedThroughput, LegacyCacheHitRatio, LegacyRps, MemoryCapacity, PerfModel, QueueQuota,
    ServiceManagedScale, StorageRequestModel, ThroughputAxis, TtlPolicy, WorkloadProfile,
};
pub use sim::{
    CostLine, DesignCapacity, EntryFlow, NodeStat, RegionConcurrency, ReservationProblem,
    SimSummary, Simulation, SimulationPlan, TickReport, accepts_traffic, demand_entrances,
    design_capacity, effective_elastic, event_inflow, injected_total, injected_traffic,
    workers_without_db_path,
};
