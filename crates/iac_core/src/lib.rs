//! IaC（Infrastructure as Code）の値を保持する器。docs/18。
//!
//! - `sim_core` から分けてある——`sim_core` は AWS 固有の概念を知らない層（docs/03 §1・§6.1）。
//! - provider 非依存へ一般化しない（docs/18 §2）。CFn の `Ref` / `GetAtt` / `Fn::Sub` は
//!   AWS 固有の構造で、Terraform と共通化するとどちらでも嘘になる。`tf` は [`cfn`] と並べて足す。
//! - `serde_json` に依存しない。JSON の読み書きは game 層で行い、そこで [`cfn::CfnValue`] へ変換する。

pub mod alloc;
pub mod cdk;
pub mod cfn;
pub mod deps;
pub mod display;
pub mod elastic;
pub mod enclosure;
pub mod flow;
pub mod ledger;
mod ledger_generated;
pub mod merge;
pub mod model;
pub mod model_tier;
pub mod network_ops;
pub mod plan;
pub mod policy;
pub mod redact;
pub mod relation;
pub mod rule;
pub mod subnet_move;
pub mod topic;
pub mod vpc_reach;

pub use alloc::{AllocError, LogicalIdAllocator, prefix_for};
pub use cfn::{
    CfnExpr, CfnValue, ChosenName, IdError, LogicalId, NameProblem, NumLexeme, NumLexemeError,
    PathSegment, PropertyBag, PropertyPath, RefName, Reference,
};
pub use deps::{DepDeferred, DepReport, DepViolation};
pub use flow::{
    Direction, EVENT_HOPS, EVENT_JOINS, EventDerivation, EventHop, EventJoin, EventPath, FanOut,
    MismatchedProtocol, ProtocolProblem, SUBSCRIPTION_PROTOCOLS, TrafficDerivation, TrafficHop,
    TrafficPath, UnexpectedTarget, derive_event_paths, derive_traffic_paths,
};
pub use ledger::{
    Editability, PropFlags, PropType, PropertyDef, ScalarType, SensitivePath, Sensitivity,
    SimEffect, State,
};
pub use merge::{MergeError, MergeReport, merge_documents};
pub use model::{
    BindError, DependsOn, EventBinding, EventTarget, IaCDocument, IaCProperties, IaCResource,
    ImportSource, IntegrityProblem, NodeBinding, NodeBindings, check_integrity,
};
pub use plan::{
    ImportPlan, Placement, PlanError, PlannedResource, PropertyOrigin, UnplacedReason,
    VariantOrigin, plan_import,
};
pub use redact::{OmittedForSave, redact_for_save};
pub use relation::{
    PrimaryKind, PrimaryResource, ReferenceKind, ReferenceTarget, ResourceReference,
    derive_references, is_primary, placeable_primary_of, primaries_of, primary_service_of,
};
