# Project / Workspace / Capability アーキテクチャ案

> **状態: 🚧 59a を実装中（§16・§18 が正本）／59b は条件つき棚上げ**
>
> ⚠️ **59a**: 手順4' は6段完了（2026-08-24）。**いまは手順8**（**設計の書き手を Command へ**・§18）。
> ⚠️ **59b（Capability・本格 Ports）は一行も書いていない**——**条件5 の2度目**、または
> **Step Functions 着手の直前**に再開する（2026-08-24 利用者決定・[docs/60 §7](history/60-bedrock.md)）。
>
> 2026-08-20 起案・同日セルフレビュー後に全面改訂・**同日の実測レビューで分割採用へ**。
>
> | ✅ **59a = 採用** | **SimulationPlan / Session 分離**・**Command 境界**（Reset から縦切り）・**EdgeKind への縮小 Ports**（接続判定の一元化まで） |
> |---|---|
> | ⚠️ **59b = トリガー付き棚上げ** | **Capability Components**・**本格 Typed Ports**——⚠️ **再開条件は §15.3**（「2つ目の新 Role」だけでは判定しない） |
>
> ⚠️ **初版の「4本一組で採用」は撤回**——**実測が柱2 を支持しなかった**
> （**直近6サービスで新 Role は1個**・§15.0）。⚠️ **実施順は §16**。
> 採用までは現行アーキテクチャが正である。

## 1. 結論（⚠️ **2026-08-20 の分割採用で書き換え**）

> ⚠️ **初版は「次の4つを一組で設計する」と書いていた**。**撤回した**——
> **実測が柱2 を支持しなかった**（§15.0）。

✅ **59a として採用するのは2つ半**である。

| ✅ **1. Simulation Plan / Session 分離** | **設計から作る入力と、実行中の履歴を分ける**——⚠️ **最安で実害に効く**（**2026-08-20 実装済み**・§16.1） |
|---|---|
| ✅ **2. Project Model + Command 境界** | **CFn との同期を原子的に保つ**——⚠️ **実バグ3件が証明**（stale `derived_edges` ×2・**Sandbox 再入場 ×2 が現に open**） |
| ✅ **2.5. 接続判定の一元化**（`EdgeKind`） | ⚠️ **本格 Typed Ports ではない**——**「辺の種類」の enum と判定の1本化まで** |

⚠️ **59b（参考案・棚上げ）**——**採用しない。再開条件は §15.3**:

| ⚠️ **Capability Components** | **サービスを Role 名ではなく能力の組で表す**——⚠️ **直近6サービスで新 Role は1個**で、**必要を示す事例がまだ無い** |
|---|---|
| ⚠️ **本格 Typed Ports** | **入口・出口の意味で検証する**——⚠️ **実際に踏んだ接続バグは全部 Constraint 層**で、**Ports 化しても残る**（§6.2 が自認） |

⚠️ **以下の §4〜§10 は初版のまま残してある**——**59b に当たる章（§5・§6 の後半）は
「そう考えた」という記録**であって、⚠️ **実装対象ではない**（各章の冒頭に印を付けた）。

```text
CFn / Mission / Save
        ↓ Adapter
┌────────────────── Project Model ───────────────────┐
│ Workspace Core: Objects + Components + Ports       │
│                 Connections + Layout               │
│ Optional<CfnAttachment>: Document + Bindings       │
│ SimulationOverrides + Losses + Import history      │
└─────────────────────────────────────────────────────┘
        │ Commands              │ Read models
        ↓                       ├─ BoardView
  atomic update                 ├─ InspectorView
                                └─ Diagnostics
        ↓ compile
  SimulationPlan
        ↓ start / restart
  SimulationSession（時刻・滞留・累計・RNG）
```

⚠️ `Project Model` はUI状態やSimulation実行状態を詰め込むGod Objectではない。
`Workspace Core` は**プレイヤーが編集する設計だけ**を持ち、CFn型にも依存しない。

## 2. なぜWorkspaceだけでは足りないか

### 2.1 状態更新の入口が分かれている

現在は `IaCState`・`CityGraph`・`SimOverrides` が意図的に分離されている。
分離自体は正しいが、取り込み・編集・撤去・配線・Resetが複数の器を更新するとき、
後処理の入口が操作ごとに分かれる。

Project Modelはこの問題を、**一操作＝一つの原子的な変更**として解く。

### 2.2 Roleを足すたびに分岐が横へ広がる

現在の `Role` は、接続・入口・シム・容量・料金・UIなど複数の意味を兼ねている。
新しいRoleを追加すると、複数クレートの網羅分岐を直す必要がある。

網羅分岐は漏れを検出する点では強いが、サービスが増えるほど
「新しい名前を足しただけなのに、既存の意味を各所でもう一度選ぶ」作業が増える。

### 2.3 サービス定義が複数の表へ分かれる

1サービスを追加すると、カタログ、variant、配置、接続、CFn主リソース、射影、料金、
表示名、スプライトなど複数の場所を更新する。意味が異なる表を無理に一枚へ統合する必要は
ないが、**同じサービスの宣言を辿れる共通の識別子と登録単位**は要る。

## 3. 目標の層

```text
game_app
  Bevy / egui / 入力 / 描画 / ファイルダイアログ
        ↓ Command / View

app_core（新設候補）
  Project Model・原子的変更・Adapter・Projection・Compiler
        ├──────────────→ workspace_core（新設候補）
        │                 設計・能力・Port・接続・配置
        ├──────────────→ iac_core
        │                 CFn値・台帳・参照・AWS固有解析
        └──────────────→ sim_core
                          SimulationPlan・決定的実行
```

`workspace_core` は `iac_core`・`sim_core`・Bevyのいずれにも依存しない。
`app_core` が両側のAdapterを持つため、`workspace_core ↔ iac_core` の循環依存を作らない。

初めからクレートを細分化してよいとは限らない。まず同じクレート内の非公開moduleで境界と
依存方向を固定し、独立テストと公開APIが安定してからクレートへ切り出してもよい。

既存の `iac_core → sim_core` は、移行中は維持してよい。最終的に配置計画や
`NodeBindings`をWorkspace側へ移した結果として不要になった場合だけ切る。
識別子だけの `shared_types` クレートは作らない。

## 4. Project ModelとWorkspace Core

### 4.1 二つの責務

```rust
pub struct Workspace {
    objects: ObjectStore,
    connections: ConnectionStore,
    layout: Layout,
    revision: Revision,
}

pub struct ProjectModel {
    source: WorkspaceSource,
    workspace: Workspace,
    iac: Option<IacAttachment>,
    overrides: SimulationOverrides,
    revision: Revision,
}
```

両方のフィールドは非公開とする。Workspace単体の不変条件はWorkspaceが守り、
CFn正本との同期を含む変更はProject Commandだけを通す。

> ⚠️ **2026-08-20 修正: `Revision` は Project Model の1本にする**（§15.4）——
> **二重に持つと、ViewModel がどちらをキーに再計算するかが未定義になる**。
> 上のコード例の `Workspace.revision` は削る。

| 状態 | 所有者 |
|---|---|
| オブジェクト・設計上の設定・保存する位置 | Workspace |
| ミッション・CFn・手動の接続 | Workspace（由来つき） |
| `Option<IaCDocument>`・損失・取り込み履歴 | Project Model内の`IacAttachment` |
| CFnリソースとObjectIdの対応 | `IacAttachment` |
| シムだけの明示入力 | Project Model内の専用区画 |

### 4.2 どちらも持たないもの

- Bevy Entity、Handle、egui Widget
- 選択中、ドラッグ中、開いているダイアログ
- 表示だけの座標やアニメーション
- Simulationの時刻、キュー滞留、累計料金、RNG
- ファイルハンドルや保存ダイアログ
- AWSサービスごとの巨大なmatch

### 4.3 IaC正本は任意

`IaCDocument`は常に存在するわけではない。

```rust
pub struct IacAttachment {
    document: IaCDocument,
    bindings: BTreeMap<ObjectId, Vec<LogicalId>>,
    losses: ImportLosses,
    imported_from: Vec<ImportSource>,
    allocator: LogicalIdAllocator,
}
```

ミッションや未取り込みのSandboxは `iac: None` のまま表現する。
空のDocumentを常設して「未取り込み」と「空の正本」を混ぜない。

## 5. Capability Components（⚠️ **59b・棚上げ**）

> ⚠️ **2026-08-20: この章は採用しない**（§15.0 の実測——**直近6サービスで新 Role は1個**。
> **DynamoDB・API Gateway・IAM・SNS は Role 追加ゼロで入った**）。
> ⚠️ **再開条件は §15.3**。⚠️ **`Billable` は能力から外す**（§15.4）——
> **料金は能力ではなく、全サービスが持つ属性**である（既存のカタログ＋provenance を維持）。
>
> ⚠️ **実際に痛かったのは Role の粒度ではなく「Role で一括にした瞬間」**
> （`accepts_traffic`・`edge_cache`・FIFO の variant 制約）で、
> **サービス単位フラグ＋variant という解法が既に確立している**——
> **事実上の能力システムが有機的に生えており、enum を捨てる必要を示す事例がまだ無い**。

### 5.1 サービス名と振る舞いを分ける

サービスは一つのRoleだけで振る舞いを決めず、能力の組として宣言する。

```rust
pub struct ServiceDefinition {
    id: ServiceId,
    placement: PlacementSpec,
    ports: Vec<PortSpec>,
    capabilities: Vec<CapabilitySpec>,
    variants: Vec<VariantSpec>,
}

pub enum CapabilitySpec {
    RequestIngress(RequestIngressSpec),
    RequestProcessor(ProcessorSpec),
    EventSource(EventSourceSpec),
    EventRouter(EventRouterSpec),
    Queue(QueueSpec),
    DataStore(DataStoreSpec),
    Cache(CacheSpec),
    Elastic(ElasticSpec),
    Billable(Vec<PricingSpec>),
    GlobalService,
}
```

これはBevy Componentではない。ヘッドレステストと決定性を維持するための、
純Rustの検証可能な構成データである。

### 5.2 追加の規則

- 既存Capabilityだけで表せるサービス追加は、原則として定義とAdapter追加で済ませる
- 新しい振る舞いが必要なときだけCapabilityを追加する
- Capabilityの組み合わせは読み込み時に検証する
- 任意の文字列Componentや実行時trait objectにはしない
- 不正な組み合わせを「使われないからよい」で通さない

### 5.3 Bedrockを例にした効果

Bedrockを単に新Roleとして追加すると、既存のRole分岐へ横展開が必要になる。
Capability方式なら、例えば次の組で表せる。

```text
Bedrock Model
  RequestProcessor
  TokenMeter
  EventSource?（ストリーミング等を扱う場合）
  Billable
  Regional

Knowledge Base
  RequestProcessor / Retrieval
  DataDependency
  Billable
```

`TokenMeter`や`Retrieval`が本当に新しいシムの意味なら、そのCapabilityだけを実装する。
配置・料金・接続の既存判断をRole名ごと複製しない。

## 6. Typed PortsとConnection（⚠️ **59a では EdgeKind まで・本格 Ports は 59b**）

> ⚠️ **2026-08-20: 縮小して採用**——**59a で入れるのは「辺の種類の enum
> （EdgeKind: Request / Event / …）と接続判定の一元化」まで**。
> ⚠️ **実際に踏んだ接続バグは全部 Constraint 層**（FIFO・Protocol 照合・向きの案内）で、
> **それは Ports 化しても残る**（§6.2 が自認するとおり）。
> ⚠️ **`Multiplicity` は削除**（§15.4）——**現行盤面は同一ペアの多重辺を持たない**。
> **要るまで入れない**（§13 の精神そのもの）。

### 6.1 Roleの組ではなく、接続の意味を宣言する

```rust
pub enum PortKind {
    Request,
    Event,
    QueueMessage,
    DataAccess,
    CacheOrigin,
}

pub struct PortSpec {
    direction: PortDirection,
    kind: PortKind,
    multiplicity: Multiplicity,
}
```

接続はオブジェクトのRoleではなく、出力Portと入力Portの互換性で一次判定する。

```rust
pub struct Connection {
    from: PortRef,
    to: PortRef,
    origin: ConnectionOrigin,
    settings: ConnectionSettings,
}

pub enum ConnectionOrigin {
    Mission,
    CfnDerived,
    Manual,
}
```

### 6.2 PortだけでAWS制約を推測しない

SNS FIFO→Lambda不可、SubscriptionのProtocol一致などはPort互換性だけでは足りない。
次の二段階で判定する。

1. PortKindによる共通の互換性
2. variant・プロトコル・AWS固有規則によるConstraint

AWS固有Constraintは `iac_core` またはWorkspaceのCFn Adapterに置き、sim_coreへ持ち込まない。

## 7. Commandと原子的変更

### 7.1 純粋なCommand

```rust
pub enum ProjectCommand {
    ApplyImport(ImportedDesign),
    PlaceObject(PlaceObject),
    EditObject(EditObject),
    MoveObject(MoveObject),
    Connect(ConnectObjects),
    Disconnect(ConnectionId),
    RemoveObject(ObjectId),
    Reset(WorkspaceSource),
}
```

```rust
impl ProjectModel {
    pub fn apply(
        &mut self,
        command: ProjectCommand,
        services: &ServiceRegistry,
    ) -> Result<ProjectChange, ProjectError>;
}
```

1操作の検証がすべて通ってから確定する。途中までDocumentを書き、盤面更新で失敗する形を
許さない。

### 7.2 Domain Eventは使うが、Event Sourcingにはしない

`ProjectChange` は、描画更新・未保存印・診断再計算へ何が変わったかを知らせる。

```rust
pub struct ProjectChange {
    revision: Revision,
    events: Vec<WorkspaceEvent>,
}
```

イベント列を正本として保存・再生するEvent Sourcingは採用しない。現在の規模では、
移行・互換性・デバッグの負担が大きい。

### 7.3 I/OはCommandの外

```text
Import Service: ファイル読取 → CFn解析 → ImportedDesign → ApplyImport
Save Service:   Project Model → ProjectSnapshot → ファイル書込
```

`SaveWorkspace`やファイルパスを純粋なCommandへ混ぜない。

## 8. Simulation PlanとSession

### 8.1 設計と実行を分ける

```text
Project Model + ServiceRegistry
          ↓ compile
SimulationPlan
          ↓ start / restart
SimulationSession
```

`SimulationPlan`はノード・接続・性能・料金・入力を確定した、実行専用の不変データである。
`SimulationSession`は時刻・滞留・累計・RNGを持つ。

Project変更のたびにSessionを作り直さない。開始・再開始など、ライフサイクル上の
一つの入口だけがPlanからSessionを作る。

### 8.2 sim_coreからAWSとサービス名を遠ざける

最終形ではsim_coreが知るのは、コンパイル済みのRuntime Capabilityである。

```rust
pub struct SimNode {
    processor: Option<ProcessorRuntime>,
    queue: Option<QueueRuntime>,
    event_router: Option<EventRouterRuntime>,
    pricing: Vec<PricingRuntime>,
    // ...
}
```

サービスIDやCFn型からRuntime Capabilityへ写すのはapp_coreのCompilerが行う。
これにより、既存能力だけを使う新サービスでsim_coreのmatchを増やさない。

## 9. AdapterとProjection

### 9.1 CFn Adapter

`iac_core`はCFn値・台帳・参照・AWS固有の解析を持つ。Workspace固有のObjectIdや
画面座標は持たない。CFnとWorkspaceの両方を知るAdapterは`app_core`に置く。

CFn Adapterは次を担当する。

- `IaCDocument` → `ImportedDesign`
- LogicalId ↔ ObjectIdのBinding
- CFn参照 → 型付きConnection
- Project CommandによるWorkspaceの編集 → `IaCDocument`の更新
- round-trip、秘密、未対応値の契約維持

配置計画や`NodeBindings`がこの境界を越えている現状は、移行時に置き場所を再評価する。

### 9.2 UI Projection

UIはProject ModelとWorkspaceを直接変更しない。

- `BoardViewModel`
- `InspectorViewModel`
- `PaletteViewModel`
- `DiagnosticsViewModel`

を読み、入力をProject Commandへ変換する。

docs/58の表示名改善はWorkspace移行を待たずに実施できる独立タスクであり、
この移行のStepや合格条件には混ぜない。

### 9.3 Bevyとの境界

Project ModelとWorkspaceはBevy非依存の純Rust型にする。`game_app`側でResourceとして
包む場合も、変更は一つのCommand適用システムに集める。

描画・アニメーション・選択・ダイアログは別Resourceのままにする。
頻繁に読む表示系はViewModelを読み、巨大な`ResMut<ProjectModel>`を多数のシステムへ渡さない。

## 10. Service Registry

サービス追加時に「どこを直すか」を一つの登録単位から辿れるようにする。

```rust
pub struct ServiceModule {
    definition: ServiceDefinition,
    visual_key: VisualKey,
    iac_adapter: Option<IacServiceAdapter>,
}
```

実装は一つの巨大ファイルや動的Pluginにしない。次の正本は分けたまま、`ServiceId`で
機械照合する。

| 正本 | 内容 |
|---|---|
| Service definition | 能力・Port・variant・配置 |
| IaC registry | CFn型・主リソース・variant導出・固有Constraint |
| Visual registry | sprite key・寸法・fallback |
| Pricing provenance | 単価・出典・近似 |

「一枚へ統合」ではなく、**足りない登録や余った登録を機械照合する**形にする。

## 11. 移行計画（⚠️ **記録**——**実施順は §16 が正本**）

### Phase 0: 実測と採用判断

- `Role`・ServiceId・接続表・射影の全読み手を列挙
- Import／Edit／Place／Move／Connect／Remove／Reset／Saveの全書き手を列挙
- 新サービス追加時に触ったファイルと判断を、順位16〜21から集計
- 現行のgolden・fixture・実機確認を移行基準として固定

この結果、重複が局所的なら全面移行を中止し、局所修正へ戻す。

### Phase 1: Simulation Plan境界

現行RoleとGraphを使ったまま、設計状態から`Simulation::new`へ渡す値を
`SimulationPlan`として名前にする。挙動は変えない。

### Phase 2: Workspace Core・Project Model・ObjectId

- AWS・Bevy非依存のWorkspaceを追加
- Project Modelを追加し、CFn同期を含む原子的変更の境界にする
- 保存される`ObjectId`と、実行時`NodeId`を分離
- `CityGraph`の設計状態をWorkspaceへ移す
- 表示だけの状態はplay層に残す

この段で新旧の書き手を併存させず、縦切りした操作の旧書き手を削除する。

### Phase 3: Commandの縦切り

Resetを最初に通し、その後Import／Edit／Place／Connect／Removeを一つずつ移す。
各操作はDocument・Binding・Workspace・Layoutを原子的に更新する。

### Phase 4: Typed Ports

現行の接続表をPortへ写し、旧判定と結果が一致するshadow testを置く。
variant固有Constraintを共通互換性へ混ぜない。

### Phase 5: Capability移行

既存Roleを互換Adapterとして残し、RoleごとにRuntime Capabilityへ写す。
すべて移した時点でRole依存のmatchと互換Adapterを削除する。

### Phase 6: CFn Adapterと保存

- NodeBindings／配置計画の置き場所をProject Model境界へ寄せる
- `SandboxSave`の版と互換性を維持したMigratorを置く
- 内部Workspace型をそのままSerializeしない

### Phase 7: 旧経路削除

- Role pairによる接続判定
- 複数箇所の入口判定
- 操作ごとの重複後処理
- 設計NodeIdと実行NodeIdの混用

を削除する。新構造を足しただけで完了にしない。

## 12. 完了条件

### 構造

- ✅ **編集可能な設計の書き手がProject Commandの1本**（**59a**——**2026-08-24 に実測の後で確定**・§18.3）。⚠️ **分割採用のとき印を付け落としていた**
- UI・I/O・SimulationがProject Model／Workspace内部を直接変更しない
- CFn正本は`Option<IaCDocument>`の1箇所
- SimulationSessionはProject Modelから分離
- Bevy型がworkspace_coreへ入らない
- CFn型とAWS型がworkspace_coreへ入らない
- AWS型がsim_coreへ入らない

### サービス追加

> ⚠️ **2026-08-20: 下の4つのうち上2つは 59b（棚上げ）の完了条件**であり、
> ⚠️ **59a の合格条件ではない**。**59a で満たすのは下2つだけ**。

| ⚠️ **59b（参考）** | 既存Capabilityだけを使うサービス追加で、sim_coreのmatchを変更しない |
|---|---|
| ⚠️ **59b（参考）** | 新Capability追加の変更先が、定義・Compiler・Runtime・検証へ限定される |
| ✅ **59a** | Service definition／IaC／Visual／Pricing／⚠️ **表示名**の登録漏れと余りを機械検出する（**6つで1単位**・docs/46 §12.10） |
| ✅ **59a** | ⚠️ **接続可否の共通判断が1本**（`EdgeKind`——**本格 Typed Ports ではない**） |

### 品質

- `bash tools/check.sh all` が各Phaseで通る
- 旧経路と新経路のshadow testが一致する
- ⚠️ **移行した番人は、旧実装で鳴っていた変異が新実装でも鳴る**（§15.5）——
  ⚠️ **shadow test は「牙が抜けたこと」を検出しない**
- 取り込み・編集・撤去・Reset・セーブの実機確認が通る
- Simulationの時刻・滞留・累計・RNGを意図せず失わない
- 各Phaseで追加行だけでなく、削除した旧経路を報告する

## 13. 採用しないもの

- UI・IaC・Simulationを一つに詰めたGod Object
- Bevy ECSを正本にすること
- 任意文字列のComponent bag
- サービスごとのtrait object／動的Plugin乱立
- Event Sourcing
- 内部Project Model／Workspace型の直接Serialize
- 識別子だけを置く`shared_types`クレート
- 旧経路を残したまま新構造を完成扱いすること

## 14. 最大のリスク

Capability化は、設計を誤るとRole enumより分かりにくい「何でも入る袋」になる。
防止策は、Capabilityを有限の列挙として持ち、組み合わせを検証し、実際の追加事例からしか
新Capabilityを作らないことである。

また、この変更は一時的にコード量を増やす。各Phaseで旧経路を削除できない場合、
そのPhaseは完了ではない。Phase 0またはshadow testで複雑さが減らないと分かった時点で、
全面移行を中止する。

層を増やすこと自体もリスクである。`app_core`と`workspace_core`を分けても、片側が単なる
転送だけなら分割しない。採用判断は「依存方向を守れるか」「独立した不変条件とテストを
持つか」で行い、名前だけの抽象化を作らない。

## 15. ⚠️ 採用判断（**2026-08-20 レビュー・正本**）

### 15.0 実測が決めた

| 主張 | 実測 | 判定 |
|---|---|---|
| §2.1 **入口が分かれている** | `ResMut<CityGraph>` の書き手 **5ファイル**・`sync_sim_graph` の呼び忘れ禁止 **8箇所**・⚠️ **実バグ3件**（stale `derived_edges` ×2・**SANDBOX 再入場の既知バグ ×2 が現に open**） | ✅ **本物**——柱1 採用 |
| §2.2 **Role が横へ広がる** | ⚠️ **直近6サービスで新 Role は1個**（EventRouter）。**DynamoDB・API Gateway・IAM・SNS は Role 追加ゼロ**。Role 分岐 約130行は上位3ファイルに集中 | ✕ **過大**——柱2 棚上げ |

> ⚠️ **2026-08-20 更新: Bedrock で2個目が要ると分かった**（[docs/60](history/60-bedrock.md) §3.4）——
> **`Role::Serverless` は実質 Lambda**（**同時実行枠・コールドスタート・キュー消費・
> 画面の「この関数の実行時間」**）で、⚠️ **Bedrock には嘘になる**。
> ⚠️ **これは §15.3 の条件2 が着手前に立った**ということである。
> ✅ **新 Role の実績は 2/7**。⚠️ **ただし「Role を1つ足す」で足りるなら Capability までは要らない**
> ——**docs/60 段7 で残る4条件を測ってから再判断する。**
| §6 **接続を Ports で** | ⚠️ **実際に踏んだ接続バグは全部 Constraint 層**。二重表バグ（`is_event_edge` ×2）は**1本化で解決済み** | △ **EdgeKind へ縮小** |
| §8 **Plan/Session** | 走行中編集の規律を実機指摘で入れたばかり。Phase 1 はほぼ命名 | ✅ **採用**——最安・実害に効く |

⚠️ **§14 との自己矛盾も決め手**——「実際の追加事例からしか新 Capability を作らない」と
書きながら、**Bedrock をやる前に `TokenMeter` を設計例に挙げていた**。
✅ **Bedrock を現行構造で先にやり、証拠を集めてから 59b を判断する**（§16）。

### 15.1 ⚠️ Reset は二段構え（**レビュー補正1**）

⚠️ **`ProjectCommand::Reset` だけでは既知バグ2件を両方直せない**——**性質が違う**:

| **IaC 読み込み結果が残る** | ✅ `ProjectCommand::Reset` の対象（**設計状態**） |
|---|---|
| **エラー・ダイアログが残る** | ⚠️ **UI 一時状態**——**Project Model へ入れたら God Object**（§4.2 が自ら禁じている） |

> ✅ **画面遷移の Coordinator（`EnterSandbox` 相当）が、1つのライフサイクル操作として**
> **「Project Model を Reset ＋ 選択・ダイアログ・通知・ドラッグ状態を Clear ＋
> SimulationSession を破棄」を実行する。**

⚠️ **Command は設計状態を守り、Coordinator が UI 状態までまとめて初期化する**——
**この二段構えを混ぜない**。

### 15.2 ⚠️ Containment は第一級・囲いの矩形は派生（**レビュー補正2**）

> ⚠️ **2026-08-20 の手順5 で実測し、いまは足さないと決めた**（§17.2）——
> ⚠️ **`CityGraph` はそもそも Containment を持っておらず、CFn 正本から導出している**。
> ⚠️ **ミッションには VPC が1つも無い**ので、**「IaC 無しで別経路が要る」は起きていない**。
> ✅ **下は「ミッションが VPC を持つようになったときの設計目標」として残す。**

⚠️ **初版は「囲い」（VPC ⊃ Subnet ⊃ Object）に一言も触れていなかった**——
**現行モデルの最難部**（凍結中の VPC 系・`subnet_move`・`vpc_reach`）であり、
**Phase 2 の実コストを支配するのはここ**である。

| **意味上の所属**（`VPC contains Subnet` / `Subnet contains Object`） | ✅ **Workspace の Containment**（**第一級**） |
|---|---|
| **CFn の `SubnetId` 等** | **Adapter が同期** |
| **描画する囲いの矩形・座席計算** | ⚠️ **ViewModel が導出**（**保存しない**） |

⚠️ **CFn Adapter だけに置かない**——⚠️ **将来 IaC 無しで囲いを作れるようになった場合**、
**別経路が要る**（**そのとき `iac: None` でも囲いが在ることになる**）。

> ⚠️ **2026-08-20 の実測では、そうなっていない**（§17.2）——
> **ミッションに VPC は1つも無く、囲いは CFn 正本を持つ経路にしか存在しない**。
> ✅ **だからいまは導出のままにする。**

### 15.3 ⚠️ Capability（59b）の再開条件（**レビュー補正3**）

⚠️ **「2つ目の新 Role が必要になったら」だけでは判定しない**——**本当の問題を取り逃がす**。
**次のいずれかが起きたら再検討する**:

| 1 | **同じサービス判定が3つ以上の層へ複製された** |
|---|---|
| 2 | **1サービスが独立した複数の振る舞いを持ち、Role では嘘になる** |
| 3 | **サービス単位フラグの不正な組み合わせを防げなくなった** |
| 4 | **サービス追加で、登録以外の既存 match を複数箇所変更した** |
| 5 | ⚠️ **シムの固定段へ、新しい処理段が本当に必要になった**（**2026-08-21 に単独トリガーへ格上げ**） |

> ✅ **2026-08-24 利用者決定: AWS Step Functions の実装前に59bを再開し、
> 59bの基盤実装をStep Functions本体より先に完了する。** Step Functionsは
> イベント受付、下流呼び出し、待機、分岐、再試行、実行状態の保持という独立した振る舞いを
> 併せ持つため、単一Roleやサービス固有フラグを先に増やさない。
> 実装予定は [docs/61 §4](61-feature-requests.md) が管理する。

> ✅ **2026-08-21 に Bedrock で実測して再判断した**（docs/60 §7）——
> ⚠️ **条文どおりなら 3/5 で「再検討」**だが、⚠️ **当たった中身が Capability で軽くならない**。
>
> | ⚠️ **高いのは Role ではない** | **段1 の +1,713行のうち、Role のぶんは11箇所・機械的**——**残りは台帳・要素スキーマ・カタログ・表示名**で、**Capability を入れても1行も減らない** |
> |---|---|
> | ⚠️ **コンパイラが指す腕は資産** | **条件4 が数える変更は全部コンパイラが落として教えた**——**Capability へ移すと実行時の能力引きになり、決めていない組み合わせが黙って既定へ倒れる** |
> | ✅ **条件5 だけ格上げ** | **今回は段の順序を変えずに済んだ**が、⚠️ **2つ目が来るとワーカーの段に並行な段が積み上がる**——**そのときは他の条件を待たずに再開する** |
>
> ✅ **2026-08-21 時点の判断: 59b は再開しない**。
> **再開は、条件5が2度目に鳴った場合、またはStep Functionsへ着手する直前**とする。

⚠️ **採用する場合も、シムの段順序（2b→2c→2d）は固定し、能力は固定スロットを
埋めるだけに制限する**——**段順序を構成依存にするとシムがインタプリタ化し、
決定性とゴールデンを守ってきた設計の対極になる**。

### 15.4 修正メモ（初版からの差分）

| `Billable` | ⚠️ **Capability から外す**——**料金は能力ではなく全サービスの属性**。既存のカタログ＋provenance（出典必須）を維持 |
|---|---|
| `Multiplicity` | ⚠️ **削除**——現行盤面は同一ペアの多重辺を持たない。要るまで入れない |
| `Revision` | ⚠️ **Project Model の1本に**——二重だと ViewModel の再計算キーが未定義 |

### 15.5 ⚠️ 完了条件への追加——**番人の移行**

⚠️ **このリポジトリの番人（1,599本）は意図的に実際の入口へ結合している**。
⚠️ **経路が変わると番人は静かに鳴らなくなる**（2026-08-19〜20 だけで4回実測）。

> ✅ **移行した番人は、旧実装で鳴っていた変異が新実装でも鳴ることを確かめ直す。**

⚠️ **shadow test は新旧の一致を守るが、番人の牙が抜けたことは検出しない**——
**これを §12 に足さないと「テストは緑だが守られていない」状態になる**。

### 15.6 ⚠️ 保存形式の時間制約

> ⚠️ **2026-08-20 の手順5 で「いまは変えない」と決めた**（§17.3）——
> ⚠️ **保存は既に「設計だけ」を持っており**（`shown` / `display` は入っていない）、
> **内部型を割っても変換 Adapter で吸収できる**。
> ⚠️ **「公開前が最安」は「変える必要が出たら」の話**であって、
> **必要が無いのに前倒しで変える理由にはならない。**

⚠️ **`ObjectId`・保存形式を変えるなら Steam 公開前**（利用者ゼロの今が最安。
公開後は Migrator 必須）。⚠️ **ただし Command 化のためだけに変えない**——
**必要性を実施順5 で確定し、変える場合だけ早期に実施する**。

## 16. ✅ 実施順（**2026-08-20 決定・これが正本**）

| # | 何を | 補足 |
|---|---|---|
| 1 | ✅ **docs/58 を閉じて push** | 済（2026-08-20） |
| 2 | ✅ **SimulationPlan / SimulationSession を分離**（**2026-08-20 完了**） | 旧 Phase 1。**挙動は変えない**（命名と境界だけ）——**§16.1** |
| 3 | ✅ **Sandbox 再入場をライフサイクル操作にした**（**2026-08-20 完了**） | §15.1 の二段構え。⚠️ **既知バグ2件がここで閉じた**（解決済みの参照先は docs/62 §4）——**§16.2** |
| ~~4~~ | ⚠️ **一度やって取り下げた**（**2026-08-20**） | ⚠️ **`CityGraph` を割る前には原子的にできない**——**§16.3** |
| 5 | ✅ **Containment と保存形式の判断を確定した**（**2026-08-20**） | §15.2・§15.6——**§17** |
| ⚠️ **4'** | ⚠️ **`CityGraph` を割ってから、本物の Reset Command** | **手順5 の後**——**§16.3 の「正しい順序」** |
| ✅ **6** | **Bedrock を現行構造で実装**（docs/60） | ✅ **段0〜段7 完了**（2026-08-21）——⚠️ **実機17項目は 2026-08-22 に全部通した**（docs/60 §10）。**そこで見つかった2件は docs/60 §5.10** |
| ✅ **7** | **Bedrock 追加時の変更量を再測定** | ✅ **出た**（docs/60 §7.2）——**段1 だけで41ファイル・+1,713行／`Role::Inference` の網羅分岐は11箇所**。⚠️ **見込み（155行・12ファイル）を大きく超えたが、超えたのは Role ではなく連鎖のほう**（⚠️ **段5 は要素スキーマだけで +272行・Role とは無関係**）——**条件4 は「Role が高い」とは言っていない** |
| 🚧 **8** | **設計の書き手を Command へ移す**（**9操作**） | ✅ **段0 の実測で範囲を確定した**（**§18**・2026-08-24）——**Import／Recover／Load／Edit／Place・Remove／配置の確定／Move／Connect・Disconnect／SimOverride**。⚠️ **基準は「ユーザーが確定した設計変更か」**（**シム同期の有無ではない**）。**5つの縦切りで進める**（§18.3） |
| ✅ **9** | **Capability / 本格 Ports は測定結果で再判断** | ✅ **2026-08-21 にいったん再開しないと判断した**（docs/60 §7）。⚠️ **条件5（シムに2つ目の新しい段）が鳴った場合、またはStep Functionsへ着手する直前に再開し、本体より先に59bを実装する**（2026-08-24 利用者決定） |

### 16.1 ✅ 手順2 の実績（**2026-08-20**）

⚠️ **本番の生成箇所は1つしか無かった**——`game_app` の `start_sim`。
**残る `Simulation::new` の呼び出し（本番 0／テスト 57）はすべて `#[cfg(test)]` の中**である。

| 足したもの | `sim_core::SimulationPlan`（ミッション・カタログ・盤面の3つ＋`start()`） |
|---|---|
| 変えたもの | `start_sim` が `SimulationPlan::new(..).start()` を通る |
| ⚠️ **変えていないもの** | ⚠️ **挙動**（shadow test が tick 単位で固定）／⚠️ **`Simulation` の名前**（**57箇所のテストと番人を書き換えると、鳴らなくなった番人に気付けない**・§15.5） |

⚠️ **`SimulationSession` へ改名しなかった**のは意図的である——**docs/59 の語彙では
`Simulation` がそれに当たる**と doc へ書き、**型名は据え置いた**。

#### ⚠️ 番人を2本足した

| `a_plan_started_is_the_same_run_as_a_direct_construction` | ⚠️ **Plan 経由と直接生成が tick 単位で同じ**（**需要・捌けた量・落ちた量・溢れた量・遅延・累計料金・辺の流量・利用率**を10分ぶん） |
|---|---|
| `production_code_builds_a_simulation_only_through_the_plan` | ⚠️ **本番コードの `Simulation::new` 直呼びを止める**＋**Plan の入口がちょうど1本** |

#### ⚠️ 番人を2本、変異で強め直した（**この段でいちばん学びが在った所**）

| ⚠️ **等価変異だった** | **`start()` がカタログを `Catalog::slice_default()` へ差し替える変異が鳴らなかった**——⚠️ **テスト自身が既定カタログを渡していた**ので、**差し替えても同じ**だった。✅ **全 variant の単価を2倍にしたカタログ**を渡すよう直し、⚠️ **「その試験用カタログが既定と区別できること」自体を番人にした**（`the_test_catalog_is_actually_distinguishable_from_the_default`） |
|---|---|
| ⚠️ **数え方が粗かった** | **Plan の入口を同じファイルに2本目足す変異が鳴らなかった**——⚠️ **ファイル数を数えていた**（1ファイルのまま）。✅ **呼び出し回数を数える**よう直した |

⚠️ **これが §15.5 の実例である**——**番人は「在る」だけでは足りず、
「壊したときに鳴る」ことを毎回確かめないと、静かに牙が抜ける。**

#### ⚠️ レビューで3件直した（**2026-08-20**）

| **P1** | ⚠️ **§1 と §12 が分割採用前のまま**だった——**「4つを一組で設計する」「Capability と本格 Ports を必須」**と読め、**冒頭の棚上げと矛盾していた**。✅ **§1 を 59a の内容へ書き換え、§12 の完了条件に 59a/59b の印を付けた**（**将来の担当者が4本すべて実装しかねない**） |
|---|---|
| **P2** | ⚠️ **番人が `game_app/src` しか見ていなかった**——**`app_core` を新設したら見逃す**（§3 が予定している）。✅ **`crates/*/src` を全部歩き、`Simulation::new` は「本番全体でちょうど1回・`sim_core` の中」まで固定した**。⚠️ **変異で実証**——**`iac_core` に直呼びを足す変異は、旧番人では鳴らなかった** |
| **P3** | **テスト盤面の説明が「＋Queue」だったが、実際は ALB・EC2・RDS だけ**——**コメントを直した** |

⚠️ **P2 は「番人の射程」の話で、§15.5 と対になる**——
**牙が抜けていないか（変異）だけでなく、⚠️ どこまで届くか（射程）も毎回見る。**

### 16.2 ✅ 手順3 の実績（**2026-08-20**）

⚠️ **既に「入る時」に掃除する構造だった**（`OnEnter(GameState::InGame)`）——
**変えたのは「何を落とすか」と「入口を1本にすること」**である。

#### ⚠️ 漏れは実測で15件だった

⚠️ **登録済みリソース39件と、掃除している中身を機械的に突き合わせた**
（**束が抱えるものも展開して数えた**）——**15件が落ちていなかった**。

| ⚠️ **報せ**（`Notices`） | ⚠️ **これが「エラー・ダイアログが残る」バグの本体** |
|---|---|
| ⚠️ **窓5つ**（撤去・退出・Subnet 選び・論理ID・引っ越し・ネットワーク操作） | **前の盤面の `NodeId` / `LogicalId` を握っている** |
| **映し方・掴みかけ**（`BoardView` / `CameraByRegion` / `GhostAim` / `DropForecast` / `PickedSubnets` / `PaletteUi` / `DetailScopeUi`） | **前の盤面の座標・打った字** |
| ⚠️ **`SandboxSetup`** | ⚠️ **消さない**——**入場前に選ぶ設定**であって持ち越しではない |

#### ⚠️ 3処理に分けた（**混ぜない**）

| 1 | `clear_design_state` | **設計状態**（正本・対応表・上書き・選択・保存地点）——⚠️ **手順4 で `ProjectCommand::Reset` になるのはここだけ** |
|---|---|---|
| 2 | `TransientUiReset` ＋ `BoardViewReset` | ⚠️ **UI 一時状態**——**Project Model へ入れたら God Object**（§4.2） |
| 3 | `SimRes` の破棄 | ⚠️ **Simulation**（時刻・滞留・累計・RNG） |

> ✅ **`enter_sandbox`（Coordinator）が順序だけを持ち、3つを順に呼ぶ。**

⚠️ **`reset_play_state` は消した**——**入口を2本にしないため**。
⚠️ **番人がスケジュールからの直呼びも止めている**（**Coordinator を迂回する道を作らせない**）。

#### ⚠️ `Notices::clear_all` を足した

⚠️ **既存の `clear(topic)` は Topic 単位**で、⚠️ **`Topic` を足したときに消し漏れる**。
✅ **`Topic::ALL` から回す `clear_all`** を置き、**呼び側に列挙させない**
（`LinkAction::ALL` と同じ規律）。

#### ⚠️ 番人（**落とす対象ごとに分けた**）

| 既存13本 | 設計状態（正本・上書き・選択・保存地点・書き出し先・2回目も同じ） |
|---|---|
| ⚠️ **新規5本** | **報せ**／**確認画面**／**置くときの窓**／**映し方と掴みかけ**／⚠️ **リージョンは残る** |
| ⚠️ **新規1本** | **Simulation の破棄** |
| **既存1本を更新** | **登録の位置**＋⚠️ **Coordinator を迂回する道が無いこと** |

⚠️ **変異5件とも鳴った**（**報せ／退出の確認／映し方／Simulation／迂回の道**）——
**`clear` を1つ外すと、対応する番人だけが鳴る**（**壊れ方が読める**）。

#### 📝 実機確認（**2件を別々に**）

| 1 | **IaC 取り込み後**にタイトル→再入場——**盤面・正本・対応表が残らない** |
|---|---|
| 2 | ⚠️ **エラー／アラートを出してから**タイトル→再入場——**表示が残らない**（**Project Command だけでは閉じない**） |

### 16.3 ⚠️ 手順4 は一度やって取り下げた（**2026-08-20 レビュー指摘・P1**）

#### ⚠️ 何が足りなかったか

⚠️ **`ProjectCommand::Reset` を作り、`IaCState` と `SimOverrides` を持たせた**が、
⚠️ **それは設計状態の全部ではなかった**。

`crates/game_app/src/play/design/city.rs` の `CityGraph` には、⚠️ **明確な設計状態**が在る:

| `graph` | **ノードと接続** |
|---|---|
| `pos` | ⚠️ **保存対象の配置座標** |
| `change_count` | **変更回数**（★の評価に直結） |
| `default_region` | **既定リージョン** |

⚠️ **そして `setup_city` が Command の外から `MissionRes` と `CityGraph` を差し替えている**。

> ⚠️ **実際の Reset は3経路だった**:
>
> | `ProjectCommand::Reset` | `IaCState`・`SimOverrides` |
> |---|---|
> | `seed_sandbox_network` | **正本へ初期ネットワーク** |
> | `setup_city` | ⚠️ **`MissionRes`・`CityGraph`** |

⚠️ **順序付きシステムなので画面は正常**だが、⚠️ **「設計状態を変えるただ1つの入口」
にも「原子的な Reset」にもなっていなかった**——**Command 境界による構造強制ではない**。

#### ⚠️ なぜ `CityGraph` をそのまま入れられないか

⚠️ **`CityGraph` には UI 射影が同居している**:

| ⚠️ `shown` | **いま映しているノードの集合**（docs/28 §1・二層表示） |
|---|---|
| ⚠️ `display` | **表示だけの置き場所**（`pos` を上書きしない） |

⚠️ **そのまま `ProjectState` へ入れると、今度は UI 状態を Project へ持ち込む**——
**`ProjectChange` を我慢したのと同じ理由で、これも我慢する**。

#### ✅ 正しい順序（**手順4'**）

| ✅ **1** | **手順5 で Containment と保存形式を決める**（§15.2・§15.6）——✅ **完了**（**§17**） |
|---|---|
| ✅ **2** | ⚠️ **`CityGraph` を割る**——⚠️ **所属は §17.4 の作業仮説を見る**（**確定ではない**）。⚠️ **`change_count` と `default_region` を無条件に設計へ入れない**（**評価用メタデータ／Scenario Context の可能性**）。⚠️ **Containment は足さない**（**§17.2 で「導出のまま」と決めた**） |
| ✅ **3** | **Mission / Sandbox の初期設計を事前に構築する**（**`setup_city` が「作る」のではなく「差す」形へ**）——✅ **完了**（**2026-08-24・§16.4**） |
| ✅ **4** | ⚠️ **本物の `ProjectCommand::Reset` で設計全体を一括置換する**——✅ **完了**（**2026-08-24・§16.5**） |
| ✅ **5** | **UI 状態の Clear と Simulation 破棄は Coordinator 側に残す**（§15.1 の二段構え）——✅ **そのまま残した**（**手順4 で触っていない**） |
| ✅ **6** | ⚠️ **旧い更新経路を消す**（✅ **手順4 と同時に消した**——**残すと Reset が「ただ1つ」にならないので分けられなかった**）——**残したままだと「ただ1つの入口」にならない**（`setup_city` の直接差し替え・`seed_sandbox_network`）。⚠️ **移した番人は変異で鳴り直しを確かめる**（**経路が変わると、鳴っていた番人が黙る**・§15.5） |

> ✅ **この6段と手順8（Import / Remove の Command 化）が、docs/59 の完了条件である。**
> ⚠️ **59b を再開しないと決めた**（§16 手順9・docs/60 §7.2）**ことは、59a を閉じたことにはならない**——
> ⚠️ **59a の根拠は実バグ2件**（docs/62 §4）**であって、測定による見込みではない**。

#### ⚠️ 取り下げでも残したもの

| ✅ **`enter_sandbox`（Coordinator）** | **入る時に確定・3処理を順に呼ぶ**——**手順3 の成果はそのまま** |
|---|---|
| ✅ **`BoardUiReset` へ改名** | ⚠️ **もとは `ResetDesignState`**（設計状態の束）だったが、**中身は全部 UI 状態**である |
| ⚠️ **「設計状態は2件だけ」という説明は消した** | ⚠️ **`CityGraph` を数え落としていた**——**あれは誤りだった** |

⚠️ **消したもの**: `play/project/mod.rs`（`ProjectCommand` / `ProjectState` / `apply`）と、
それを見張っていた番人2本。

> ⚠️ **これで3度目である**——**順位22 の `Tier`**、**docs/59 の `ProjectChange`**、
> **そしてこの `ProjectCommand`**。⚠️ **共通しているのは
> 「器を先に作り、使い手が追いついていない」**という形で、
> ⚠️ **今回は「使い手は在るが、器が持つべきものを全部持てていない」**という別の失敗だった。
> ✅ **どちらも「先に作らない」で防げる**——**割るべきものを割ってから器を作る。**

#### 📝 実機確認について

⚠️ **手順3 の実機確認①②は、そのまま合格確認として実施してよい**——
**ただし、それが通っても手順4 の原子性までは証明しない**（**別の話**）。

### 16.4 ✅ 手順4' の3 の実績（**2026-08-24**）

⚠️ **`setup_city` は「作る」と「差す」を1つのシステムでやっていた**——
⚠️ **その形だと「設計の初期値」という値がどこにも存在せず、手順4 の
`ProjectCommand::Reset` に渡すものが無い**（§16.3 の詰まりの後半）。

| ✅ **足したもの** | `crates/game_app/src/play/project/initial.rs`——**`InitialDesign { mission, city }`** と、⚠️ **`resolve`（I/O）／`build`（純関数）の二段** |
|---|---|
| ⚠️ **`setup_city` に残したもの** | ⚠️ **丸めた添字の書き戻し**（`MissionSlot`）と **`insert_resource` 2本**だけ。⚠️ **丸めは選択画面のリソースの話**であって設計ではないので、**`InitialDesign` は丸めた後の添字を受ける**（**`ResMut` を渡すと、書き換えていなくても変更検出が立つ**） |
| ⚠️ **挙動は変えていない** | **読む順・非常口（埋め込み版）・列の位置・`change_count = 0`・既定リージョン**——**すべて移しただけ** |
| ⚠️ **種まきは畳んでいない** | **`seed_sandbox_network` はそのまま**——⚠️ **畳むのは手順4**（**Reset が正本ごと置き換えるとき**）。⚠️ **いま `InitialDesign` に正本の欄だけ足しても、差す側が `Commands` のままで使い手が無い**（**「器を先に作る」を4度目にしない**・§17.4） |

#### ✅ 純関数にした効き目は、いますぐ在った

⚠️ **列の配置（Role ごとの列・中央から等間隔）は、これまで Bevy のシステムの
中にしか無く、テストが1本も無かった**——**ゲームを起動しないと確かめられなかった**。
✅ **`build` を純関数にしたので、7本が付いた**:

| **全ノードに座標が在る** | ⚠️ **列の表から Role を1つ落とすと、そのノードは盤面に居るのに描かれない** |
|---|---|
| **Role ごとの列** | 左端 Cache … 右端 Database |
| **同じマスに2つ置かない** | ⚠️ **重なると片方が完全に隠れる** |
| **`change_count = 0`** | ⚠️ **1 から始まると★の判定が全ミッションでずれる**（docs/07 §5） |
| **既定リージョンはミッション由来** | ⚠️ **`None` にすると配線判定がシムとずれる**（docs/07 §10.1） |
| **2度組んで同じ盤面** | **`HashMap` の走査順に依存しない** |
| ⚠️ **宣言順とマスの対応** | ⚠️ **上の「2度組んで同じ」を falsifiable にする片割れ**——**同じプロセスの2度組みでは差が出ない**（下） |

#### ⚠️ 番人（**組み立てが1行でも戻ったら鳴る**）

`the_initial_design_is_built_as_a_value_before_it_is_placed`:

> 📝 **2026-12-20**: この番人は振る舞いの試験へ置き換えて外した（[docs/71 R3-2](71-refactoring-review.md) まとまり B）。入場が Reset を通して4つを置き換えることは `play_state_reset::entering_the_game_replaces_all_four_pieces_of_the_design`・`entering_the_game_drops_the_rest_of_the_imported_state` が、「Reset を組むのは入場だけ」は番人 `only_the_entry_builds_a_reset` が見る。


| ⚠️ **`setup_city` が組み立てない** | **`CityGraph {` / `load_mission(` / `load_sandbox(` / `to_graph()` / `.pos.insert(` が本体に無い** |
|---|---|
| ⚠️ **それでも差してはいる** | **`InitialDesign::resolve(` が在る**＋⚠️ **`MissionRes` と `city` の挿入を1つずつ**——⚠️ **禁止だけだと空の関数でも通り、`insert_resource(` を1つ数えるだけだと片方を消しても通る**（2026-08-24 レビュー指摘） |
| ⚠️ **移した先に在る** | **`play/project/initial.rs` が `CityGraph` を組んでいる**——⚠️ **「組み立てが消えた」で通らせない** |
| ⚠️ **道はちょうど1本** | **`InitialDesign::resolve(` が本番（`crates/*/src`・試験モジュールを除く）で1回**——⚠️ **手順4 でこの1本が Reset へ移る。2本在ったら、片方だけが Command を通らない** |

#### ✅ 変異で鳴らした（**§15.5 の規律**）

| 変異 | 鳴った番人 |
|---|---|
| **`setup_city` の中で `CityGraph` を組み直す** | ✅ `the_initial_design_is_built_as_a_value_before_it_is_placed` |
| **`resolve` を2回呼ぶ**（**道を2本にする**） | ✅ 同上（**「道が1本でない」**） |
| **`insert_resource` を消す**（**差さない**） | ✅ 同上（**禁止だけでは空の関数が通る**——**対にしてある**） |
| **列の表から Role を1つ落とす** | ⚠️ **鳴ったのは型**（`[(Role, i32); 7]` の長さ）——**コンパイルが通らない**。⚠️ **試験が要るのは「Role を足して列を足し忘れる」ほう**で、そちらは `every_node_of_the_initial_graph_gets_a_cell` が鳴る（**列を1本外して長さも直した変異で実証**） |
| **列を1つずらす**（`col + 1`） | ✅ `each_role_sits_in_its_own_column`／`nodes_sharing_a_column_do_not_share_a_cell` |
| **`change_count: 1` から始める** | ✅ `the_initial_design_counts_no_changes_yet` |
| **`default_region: None` にする** | ✅ `the_default_region_comes_from_the_mission` |
| ⚠️ **`insert_resource(design.city)` だけ消す**（**盤面を差さない**） | ✅ 同上——⚠️ **レビュー前の番人では鳴らなかった**（`insert_resource(` を1つ数えていた）。**`MissionRes` だけ消す変異も別に鳴る**ことを確かめた |
| ⚠️ **宣言順を反転して並べる** | ✅ `the_row_order_follows_the_order_the_mission_declares_them`——⚠️ **`building_the_same_mission_twice…` は鳴らなかった**（**同じプロセスの2度組みでは差が出ない**） |

#### ⚠️ レビューで3件直した（**2026-08-24・push 前**）

| **P2** | ⚠️ **「差した」番人が2リソースを見ていなかった**——**`insert_resource(` が1つ在れば通る**ので、⚠️ **`design.city` の挿入だけ消しても緑だった**（**盤面は空なのに `MissionRes` は在る**という、いちばん気付きにくい壊れ方）。✅ **2つを個別に固定した** |
|---|---|
| **P2** | ⚠️ **決定性の試験が「どのマスが埋まったか」しか見ていなかった**——**座標の集合だけを比べていたので、同じ Role の中で `NodeId` とマスが入れ替わっても通る**。✅ **`(NodeId, マス)` を `NodeId` 順で比べる形にした**。⚠️ **さらに、それだけでは足りないと分かった**（下） |
| **P2** | ⚠️ **引き継ぎ文書が自分と矛盾していた**——**PROGRESS が「Bedrock 実機17項目 完了」と「1つも通っていない」を同時に書いていた**／**docs/14 の 59b 再開条件に「Step Functions 着手前」が抜けていた**。✅ **どちらも現在地へ揃えた** |

##### ⚠️ 2度組んで比べる試験は、そのままでは falsifiable ではない

⚠️ **同じプロセスで2度組んで比べるだけでは、実質どんな実装でも通る**——
**決定的なコードは2度とも同じ答えを返す**。⚠️ **実測でも、宣言順を反転する変異の下で
`building_the_same_mission_twice_gives_the_same_board` は通った**。

✅ **対応そのものを固定する試験を足した**
（`the_row_order_follows_the_order_the_mission_declares_them`）——
**宣言順の Role 内のノードが、上から下の順のマスに入る**。
✅ **反転の変異で鳴ることを実測した**（`Compute: [10, 8]`）。

⚠️ **`building_the_same_mission_twice_gives_the_same_board` は、いまも変異で落とせない**
——**同じプロセスの2度組みでは差が出ないから**である。⚠️ **落とせるのは上の順序の試験のほう**で、
**2本は対にして読む**（**片方は「毎回同じ」、片方は「その同じ中身が正しい」**）。

#### ⚠️ ついでに直した番人3本（**手順4' の2 の取りこぼし**）

⚠️ **`&proj` が増えたぶんで、呼び出しの字面を見る番人3本が落ちていた**——
**`an_unconnected_building_always_shows_its_handle` /
`moving_a_database_into_a_vpc_says_it_did_nothing` /
`the_alert_panel_moves_the_camera_to_the_cell_it_is_showing`**。

⚠️ **前回は `cargo test --workspace` の完走を取っていなかった**ので気付いていなかった。
✅ **字面を直した**（**警報のほうは引数まで見るのをやめた**——**`&city` が `city` に
なっただけで鳴っていた**。⚠️ **直読みは別の行が捕まえている**）。


### 16.5 ✅ 手順4' の4〜6 の実績（**2026-08-24**）

⚠️ **1度目の `ProjectCommand::Reset` は、この段で取り下げになった**（§16.3）——
**`IaCState` と `SimOverrides` しか持っておらず、`MissionRes` と `CityGraph` は
`setup_city` が Command の外から差し替えていた**。
✅ **今回は前に2段やってある**（**見せ方を割り／初期設計を値にした**）ので、
**渡すものが在る**。

#### ✅ 設計状態は4つだと数え直した

| `MissionRes` | **ミッション**（`default_region` の出どころ・Scenario Context） |
|---|---|
| `CityGraph` | **ノード・接続・座標・変更回数・既定リージョン**（**保存される4つ**・§17.4） |
| `IaCState` | **正本・対応表・損失・取り込み履歴・採番**（§4.3 の `IacAttachment`） |
| `SimOverrides` | **正本を汚さない第3の層**（docs/25 §2） |

⚠️ **UI 状態と Simulation は入れていない**——**Coordinator が別に落とす**（§15.1 の二段構え）。

#### ⚠️ `Commands` で差した（**`ResMut` ではない**）

⚠️ **`MissionRes` は `Default` を持てない**（**`Mission` は読み込んで初めて在る**）ので、
⚠️ **初回の入場では resource がまだ存在しない**——**`ResMut` で受けると system ごと落ちる**。
✅ **4つとも `insert_resource`** にしたので、**スケジュール末尾の同じ1点でまとめて入れ替わる**。

⚠️ **一部だけ `ResMut` にしない**——**反映の時点が2つになり、「原子的」が嘘になる**。
**番人が4つとも `insert_resource` であることを見ている。**

#### ✅ 旧経路2本は同時に消した（**手順6 を分けられなかった**）

| ⚠️ **`setup_city`** | **`MissionRes` と `CityGraph` を差していた**——**Reset が同じものを差すので、残すと二重** |
|---|---|
| ⚠️ **`seed_sandbox_network`** | **正本へ種まきしていた**——⚠️ **「掃除の後にまく」という順序でしか守られていない約束**だった。✅ **`InitialDesign::document` に畳んだので、まく順序という概念が消えた** |

⚠️ **`IaCState` は `..default()` で書く**——⚠️ **欄を1つずつ書くと、
`IaCState` に欄が増えた日に落とし忘れる**（**1度目の Reset はまさに数え落としで取り下げた**）。

#### ⚠️ `MissionSlot` は設計に入れない

**消えたミッションを指していたときに丸めるだけ**なので、**Coordinator に残した**——
⚠️ **選択画面のリソース**であって設計ではない。

#### ⚠️ これで「設計を触る道が1本」にはなっていない（**2026-08-24 レビュー指摘・P1**）

⚠️ **この段で1本になったのは「設計を丸ごと置き換える道」だけ**である。
⚠️ **設計を書く経路はまだ3つ直に残っている**:

| **編集** | `play/ui/hud.rs`——**`IaCState` の正本を直に書く** |
|---|---|
| **接続** | `play/input/wiring.rs`——**`CityGraph::connect` を直に呼ぶ** |
| **セーブ読込** | `play/ui/windows/save.rs`——**`CityGraph` と `IaCState` を丸ごと代入する** |

⚠️ **報告でも「設計を触る道が1本」と書かない**——**言い過ぎである**。

#### ⚠️ 入力は `DesignInputs` に束ねた（**clippy が教えた**）

⚠️ **`enter_sandbox` の引数が8本になり、`clippy::too_many_arguments` で落ちた**。
⚠️ **`#[allow]` で黙らせなかった**——**`hud::ui` が引数上限を超えたときに
`ScreenState` へ束ねたのと同じ形**（手順4' の2）にした。

✅ **`DesignInputs`（カタログ・目次・スロット・由来）＋ `resolve_initial()`**。
⚠️ **束ねた効き目は上限回避だけではない**——**「設計を組むのに何が要るか」が
1箇所に書いてある**ほうが、**手順8 で Command が増えたときに読める**。

#### ✅ 変異で鳴らした（**§15.5 の規律**）

| 変異 | 鳴った番人 |
|---|---|
| **`insert_resource(city)` を消す**（**盤面を置き換えない**） | ✅ `the_design_is_replaced_only_through_the_reset_command` |
| **`insert_resource(SimOverrides::default())` を消す** | ✅ 同上 |
| **`fn setup_city` を生き返らせる** | ✅ 同上（**旧経路が残っていない**） |
| ⚠️ **`..default()` をやめて欄を1つずつ書く** | ⚠️ **最初は鳴らなかった**（**下**）——✅ **コメントを落としてから見るようにして鳴った** |
| **Coordinator が直に `insert_resource` する** | ✅ `the_initial_design_is_built_as_a_value_before_it_is_placed`（**差すのは Command の中だけ**） |
| **`ProjectCommand::Reset(` を通さない** | ✅ 同上（**禁止だけでは空の関数が通る**——**対にしてある**） |

> 📝 **2026-12-20**: この番人は振る舞いの試験へ置き換えて外した（[docs/71 R3-2](71-refactoring-review.md) まとまり B）。入場が Reset を通して4つを置き換えることは `play_state_reset::entering_the_game_replaces_all_four_pieces_of_the_design`・`entering_the_game_drops_the_rest_of_the_imported_state` が、「Reset を組むのは入場だけ」は番人 `only_the_entry_builds_a_reset` が見る。

##### ⚠️ 注意書きが自分を通してしまう形が在った

⚠️ **「`..default()` で書く」という注意書き自体が `..default()` を含んでいた**——
⚠️ **コードから消しても、番人はコメントを読んで緑になった**。
✅ **`code_only` でコメントを落としてから見るようにした**。

⚠️ **これは字面を見る番人に共通の穴である**——**禁止・必須のどちらを見るときも、
「その語がコメントに書いてあるだけ」で通らないかを1度は疑う。**

## 17. ✅ 手順5: Containment と保存形式の判断（**2026-08-20・実測から**）

⚠️ **分割案を先に決めない**——**まず数えた**（**docs/14 §2.3 の規律**）。

### 17.1 実測

| フィールド | 読み手 | 保存されるか |
|---|---:|---|
| `graph` | **235箇所** | ✅（`nodes` / `edges` へ展開） |
| `pos` | **50箇所** | ✅（`SavedNode.cell`） |
| `change_count` | 28箇所 | ✅ |
| `default_region` | 20箇所 | ✅ |
| ⚠️ `display` | 20箇所 | ⚠️ **されない** |
| ⚠️ `shown` | 10箇所 | ⚠️ **されない** |

> ✅ **保存形式は既に UI Projection を除外している**——**`shown` / `display` は入っていない**。
> ⚠️ **だから内部型の分割だけなら、保存ファイルの外形を変える必要が無い。**

⚠️ **「保存されるもの＝設計」ではない**——**`change_count` と `default_region` も保存されるが、
§17.4 では設計に入れていない**。**保存は「復元に要るもの」を持つのであって、
「設計だけ」を持つわけではない。**

### 17.2 ✅ 判断1: Containment は**いま新しく持たない**

⚠️ **§15.2 で「Containment を Workspace の第一級に」と決めた**が、
⚠️ **実測したら、そもそも `CityGraph` は Containment を持っていなかった**。

| いまどこに在るか | ⚠️ **CFn 正本から導出**（`iac_core::enclosure::enclosures_of` / `subnet_of` / `vpc_of`） |
|---|---|
| 保存されるか | ⚠️ **されない**——**正本を保存し、囲いは毎回導出する** |
| ⚠️ **ミッションでは** | ⚠️ **VPC が1つも無い**（**`assets/missions/*.ron` の初期構成に VPC・Subnet が無い**）——**囲いは CFn 正本を持つ経路にしか存在しない** |

> ✅ **「IaC を持たないミッションで別経路が要る」という §15.2 の懸念は、いまは起きていない。**
> ⚠️ **ミッションに VPC が無いから**である。

⚠️ **だからいま Containment を第一級のフィールドとして足すと、
「正本からの導出」と「保存された所属」の2つの正本ができる**——
**このリポジトリが何度も避けてきた形**である。

> ✅ **決定: Containment は当面「正本からの導出」のまま。**
> ⚠️ **第一級にするのは、ミッションが VPC を持つようになったとき**
> （**または IaC 無しで囲いを作れるようにするとき**）。
> ⚠️ **§15.2 の「意味上の所属は Workspace が持つ」は、その時点の設計目標として残す。**

### 17.3 ✅ 判断2: 保存ファイルの外形は**変えない**

| ⚠️ **内部型の分割** | ✅ **やってよい**——**保存は既に「設計だけ」**なので、**変換 Adapter で吸収できる** |
|---|---|
| ⚠️ **保存ファイルの外形** | ⚠️ **変えない**——**変える理由がまだ1つも出ていない** |

⚠️ **§15.6 は「変えるなら Steam 公開前が最安」と書いた**が、
⚠️ **それは「変える必要が出たら」の話**である——**必要が無いのに前倒しで変えない**。

> ✅ **決定: `SandboxSave` の版は上げない。`ObjectId` も導入しない。**
> ⚠️ **必要になるのは「設計 `NodeId` と実行 `NodeId` を分ける」とき**（§11 Phase 2）で、
> **それはまだ先である。**

### 17.4 ⚠️ 判断3: `CityGraph` の分割案（**確定ではない・作業仮説**）

⚠️ **`change_count` と `default_region` を無条件に設計へ入れない**（**レビュー指摘・2026-08-20**）。
**実測した結果**:

| フィールド | 実測で分かったこと | ⚠️ **所属の作業仮説** |
|---|---|---|
| `graph` | ノードと接続 | ✅ **設計** |
| `pos` | **保存対象**（`SavedNode.cell`） | ✅ **設計**——⚠️ **プレイヤーが決める配置**であり、**盤面の占有・移動・保存復元に使う**。⚠️ **「保存されるから」ではない**（**`change_count` も保存されるが設計ではない**） |
| ⚠️ `change_count` | ⚠️ **`sim_core::eval` が `par_changes` と比べて★を決める**——**増やすのは5箇所** | ⚠️ **設計ではない**——**Attempt / 評価用メタデータ**。**「いま何が在るか」ではなく「何回触ったか」** |
| ⚠️ `default_region` | **ミッション由来**（`Mission::default_region`）——**シムの `resolve_nodes` と同じ規則で解くために要る** | ⚠️ **設計ではない**——**Scenario Context**（**ミッションが決め、プレイヤーは変えない**） |
| `shown` / `display` | ⚠️ **保存されない** | ✅ **UI Projection** |

> ✅ **当たった**（**2026-08-24・手順4' の2**）。⚠️ **`default_region` を `SandboxSetup` の棚へ移すのは、今回やらない**——**読み手が全部「盤面のノードのリージョンを解く」ためだけに使っている**（`wiring::effective_region` / `iac::build` / `sim_override` / `iac_ui`）。**盤面から離すと、引数で連れ回すことになる。**

#### ✅ 実測（**2026-08-24・読み手を1つずつ当たった**）

| 保存される（`SandboxSave`） | `graph` / `pos` / ⚠️ **`change_count`**（`persistence/sandbox.rs:490`・`:633`） / ⚠️ **`default_region`**（同 `:491`・`:634`） |
|---|---|
| ⚠️ **保存されない** | `shown` / `display`——⚠️ **`board_view::project` が毎フレーム丸ごと作り直している**（差分ではなく全置換） |

⚠️ **「設計かどうか」と「Reset が置き換えるかどうか」は別の問いである。**
⚠️ **`change_count` と `default_region` は設計ではない**（§17.4 の表のまま）が、
⚠️ **どちらも Reset が置き換える対象である**——**保存に入っており、入り直せば戻る**。

#### ✅ 決定: **割るのは「設計 / 見せ方」の一本だけ**（**三分割はしない**）

| ✅ **やる** | `shown` / `display` を **`BoardProjection`（別 Resource）**へ出す。⚠️ **これで `CityGraph` が「保存される4つ」と一致する**——**`ProjectState` へ入れても UI 状態が付いてこない**（§16.3 の詰まりの正体） |
|---|---|
| ⚠️ **やらない** | ⚠️ **設計 / Attempt（`change_count`）/ Scenario Context（`default_region`）の三分割**——**分けたい理由は在るが、分かれていて得をする使い手が今日は居ない**。⚠️ **これは4度目の「器を先に作る」になる**（順位22 `Tier`・`ProjectChange`・`ProjectCommand`） |

#### ⚠️ 値段（**先に測った**）

| `display_pos` | **72箇所** | ⚠️ **`pos`（設計）と `display`（見せ方）の両方を読む**——**割ると両方を渡すことになる** |
|---|---|---|
| `is_shown` | **66箇所** | `shown` だけ |
| 触るファイル | **本番10・参照74／テスト参照40** | `iac/author` `play/board_view` `play/city` `play/enclosure_view` `play/flow` `play/notice` `play/panels/alert` `play/panels/capacity_view` `play/placement` `play/wiring_input` |
| ⚠️ **入れ子案は採らない** | ⚠️ **`CityGraph { design, view }` にすると `city.graph` が `city.design.graph` になり、`.graph` だけで本番213・テスト232箇所**——**こちらのほうが桁が大きい** |

#### ⚠️ 挙動が変わるところ（**1つある**）

⚠️ **`remove_node` が `display` も落としていた**（「消したノードの見せ方だけが居残る」）。
⚠️ **別 Resource になると落とせない**ので、**`display_pos` の側で塞ぐ**——
**`pos` に居ないノードは、射影が残っていても `None` を返す**。
⚠️ **これは番人で留める**（**射影だけが残っても掴めないこと**）。

### 17.5 ⚠️ 手順5 で「やらない」と決めたこと

| ⚠️ **Containment を第一級にする** | **17.2**——**ミッションに VPC が無いので、2つ目の正本を作るだけになる** |
|---|---|
| ⚠️ **保存形式を変える** | **17.3**——**変える理由がまだ無い** |
| ⚠️ **`CityGraph` の分割を確定する** | **17.4**——**作業仮説まで**。**割るのは手順4'** |

> ⚠️ **手順5 は「決める段」であって「作る段」ではない**——**コードは1行も変えていない。**

## 18. 🚧 手順8 段0: 設計の書き手の実測（**2026-08-24**）

⚠️ **範囲を先に決めない**——**まず数えた**（docs/14 §2.3 の規律）。
⚠️ **「3ファイル」という見積りは小さすぎた**（**利用者指摘**）——**実際は11操作**である。

### 18.1 実測（**`ResMut` で受けている本番の書き手を全部**）

| 操作 | `Mission` | `City` | `IaC` | `Ovr` | ⚠️ **失敗** | ⚠️ **再射影** | ⚠️ **シム同期** |
|---|---|---|---|---|---|---|---|
| ✅ **入場 Reset**（`project::apply_reset`） | ● | ● | ● | ● | — | — | — |
| **取り込み**（`iac_ui::run_import`） | | ● | ● | ● | ✅ | ✅ | |
| **読み直し**（`iac_ui::run_recover`） | | ● | ● | | ✅ | | |
| **セーブ読込**（`save_ui::run_load`） | | ● | ● | ● | ✅ | ✅ | |
| **編集**（`hud::ui`） | ● | ● | ● | | | ✅ | ✅ |
| **配置・撤去**（`placement::place_or_remove`） | | ● | ● | ● | | | |
| **配置の確定**（`answer_name_place` / `answer_subnet_window`） | | ● | ● | | | | ✅ |
| **引っ越し**（`placement::drag_and_select`） | | ● | ● | | | | |
| **接続・切断**（`wiring_input::link_input` / `cut_selected_edge`） | | ● | | | | | ✅ |
| **Subnet 移動の取り消し**（`subnet_move_ui::expire`） | | ● | | | | | |
| **シムの上書き**（`sim_ui`） | | | | ● | | | |

> ⚠️ **`place_or_remove` が `IaCState` を触るのは `Authoring` 束の中**である——
> **引数名で探すと見落とす**。⚠️ **`hud::ui` も `ScreenState` / `Selection` 束を持つ。**

### 18.2 ⚠️ 実測が言っていること

| ⚠️ **単一状態は3つだけ** | **接続・切断／Subnet 移動の取り消し／シムの上書き**——**残り8操作は2つ以上を同時に触る** |
|---|---|
| ⚠️ **`CityGraph` は10操作が書く** | **設計状態のうち、書き手がいちばん多い** |
| ⚠️ **`Import / Remove` だけでは足りない** | **セーブ読込・読み直し・編集も、失敗か再射影を持つ**——**stale edges と同じ形の穴が在りうる** |
| ⚠️ **「シム同期が要る」を条件に足すと、接続・切断まで入る** | **条件をそのまま当てると11操作中10が対象**になり、**「測ってから決める」の意味が消える** |

### 18.3 ✅ 判断: **§12 は 59a に残す**（**2026-08-24 利用者決定・実測の後**）

⚠️ **実測が「投機的な器」ではないことを示した**——
**8/11 操作が複数状態を同時に更新し、`CityGraph` の書き手は10操作**である。
✅ **実在する利用者が居るので、`ProjectChange` や `Tier` と同じ失敗にはならない。**

#### ✅ 判定基準は「ユーザーが確定した設計変更か」

⚠️ **「シム同期が要るか」を基準にしない**（**§18.2 のとおり11操作中10が対象になる**）。
✅ **見るのは「これはプレイヤーが確定させた設計の変更か」**である。

| ✅ **Command 対象**（**9操作**） | **Import／Recover／Load／Edit／Place・Remove／配置の確定／Move／Connect・Disconnect／SimOverride** |
|---|---|
| ⚠️ **対象外**（**UI 側に残す**） | **Subnet 移動の取消**——⚠️ **一時表示の巻き戻しだけなら UI 状態である** |

##### ⚠️ ただし取消は `CityGraph.pos` を戻している（**構造の問題**）

⚠️ **`subnet_move_ui::expire` は `city.pos.insert(node, from_cell)` で戻している**
——**つまり掴んでいる間の仮位置を、確定前に設計へ先書きしている**。
✅ **理想は「仮位置は UI・確定したときだけ Move Command」**である。
⚠️ **これは取消を Command にする話ではなく、先書きをやめる話**である。

#### ✅ 縦切り（**10変種を一度に作らない**）

| 1 | **Import／Recover／Load** | ⚠️ **失敗と再射影を持つ3つ**——**stale edges の実バグ2件と同じ形** |
|---|---|---|
| 2 | **Place／Remove／Move** | ⚠️ **仮位置の先書きをやめるのはここ** |
| 3 | **Edit／SimOverride** | |
| 4 | **Connect／Disconnect** | |
| 5 | ⚠️ **直接書き手を禁止する番人** | **最後**——**移し終える前に置くと、正しいコードが鳴る** |

⚠️ **各段の後で、報告の言い方を現在地へ合わせる**——
⚠️ **全部を移し終えるまで「設計を触る道が1本」と書かない**。

### 18.4 🚧 縦切り1: Import／Recover／Load（**2026-08-24**）

⚠️ **3操作とも形は同じだった**——**純関数で結果を作り、設計3状態へ確定する**。
✅ **移したのは「確定」だけ**である（**読むのも、失敗の報告も、呼び手に残した**）。

| ✅ **足した変種** | `Import { result, from }` ／ `Recover(Imported)` ／ `Load(Restored)` |
|---|---|
| ⚠️ **`Import` だけ `Result` ごと受ける** | **失敗も `IaCState::last` に残す**から。⚠️ **`Recover` / `Load` の失敗は `ExportState` / `SandboxSaveState`（UI）へ出る**ので、**設計は1バイトも動かない** |
| ✅ **消した2本目の道** | **`iac_ui::apply`**——**`run_import` が使わなくなった時点で、同じ判断が2箇所になっていた**。**テスト5箇所を Command の腕へ付け替えた** |

#### ⚠️ `ProjectWrite` の盤面だけ `Option` である

⚠️ **`CityGraph` は入場の Reset が作る**ので、**入場の瞬間にはまだ無い**——
**`ResMut` で受けると初回の入場で system ごと落ちる**。
✅ **Reset は `commands` で差し、他の腕は在るものを書く**。⚠️ **どちらも `play/project/mod.rs` の中**である。

#### ⚠️ 選択の掃除を Command から外したので、保証が1つ落ちた

⚠️ **`selection.clear()` は UI 状態なので Command に入れない**（§15.1 の二段構え）。
⚠️ **ところが元は `iac_ui::apply` の中に在り、「擬似システムを書くと本番の掃除漏れに
気付けない」という理由でそこに置かれていた**（2026-08-01 の変異テストで判明した穴）。
⚠️ **外へ出した結果、挙動の試験は自分で書いた擬似システムを試すことになった。**

✅ **字面の番人で埋めた**——`every_board_replacement_drops_the_selection`
（**本番3系統の本体に `selection.clear()` が在る**）。
⚠️ **挙動の保証が字面の保証へ落ちたことは、埋め合わせであって同等ではない。**

#### ✅ 変異で鳴らした

| 変異 | 鳴った番人 |
|---|---|
| **`run_recover` が選択を落とさない** | ✅ `every_board_replacement_drops_the_selection` |
| **`run_load` が `ResMut<CityGraph>` を直に受ける** | ✅ `the_import_paths_write_the_design_only_through_a_command` |
| **`run_import` が Command を通さない** | ✅ 同上（**禁止だけでは通り道が消えても鳴らない**——**対にしてある**） |

> 📝 **2026-12-20**: 上の2本は振る舞いの試験へ置き換えて外した（[docs/71 R3-2](71-refactoring-review.md) まとまり B）——**本番の `run_import`・`run_recover`・`run_load` そのものを回して、選択が落ちることを見る**（`play_state_reset::board_replacement`）。擬似システムを試す弱さは、これで解消した。設計を直に受けないことは、残した番人 `no_production_system_takes_the_raw_design_state` と、引数の衝突を見る試験（`system_params`）が見る。

#### ⚠️ 既存の番人6本が落ちた（**移した先を見ていなかった**）

⚠️ **確定を `play/project/mod.rs` へ移したので、`iac_ui.rs` / `save_ui.rs` を
読んでいた番人が字面を失った**——**宛先を `apply_import` / `apply_load` へ移した**。

| ⚠️ **受け手の名前で見ていた1本** | **`state.omitted.clear();` を探していた**が、**束の名前が `state` から `iac` に
なっただけ**で鳴った。✅ **`.omitted.clear();` で見るようにした**——**枝の中に在ることは変えていない** |
|---|---|
| ⚠️ **フォントの番人が1本鳴った** | ⚠️ **`expect("⚠️ **盤面がまだ無い**…")` の絵文字が UI 文字列として走査された**——
**panic 文字列に絵文字は入れられない**（**コメントには残せる**）。✅ **実行時メッセージは英数字にした** |

#### ⚠️ 見つけた別件: `IaCState` に UI 状態が2つ混ざっている

⚠️ **`last`（直前の取り込みの結果）と `last_merge` は「画面に出すためだけ」**に在る——
**設計ではない**。⚠️ **そのせいで `Import` の腕が失敗時にも設計状態を書く**形になった。
📝 **外へ出すのは別の作業**（**縦切り3 の Edit と一緒に見るのが自然**）。

#### ✅ 実機確認は5点とも通った（**2026-08-24**）

⚠️ **手順4'（入場経路の差し替え）と縦切り1（取り込み・LOAD の確定経路）を
まとめて見た**——**盤面を全部置き換える経路なので、縦切り2 の前に境界を確定した**。

| 1 | **サンドボックスへ初回入場** | ✅ **盤面は空・VPC と Subnet の枠が出る**——**種まきが `InitialDesign::document` へ畳まれても届いている** |
|---|---|---|
| 2 | **ミッションへ入場** | ✅ ⚠️ **画面からは入れない**（`missions_available() == false`・**押してもタイトルのまま**が正しい）。**ミッション側の Reset は単体で見ている**（2026-08-24 当時。2026-09-02 に `missions_available()` を開けたので、いまは画面から入れる——docs/14 項目12・13） |
| 3 | **タイトルへ戻って再入場** | ✅ **置いた建物が消え、枠だけ残る**。**報せ・選択も残らない** |
| 4 | **IaC を置き換え取り込み**／⚠️ **読めないパス** | ✅ **テンプレートの構成へ置き換わる**／⚠️ **読めない回は盤面が1つも変わらない** |
| 5 | **保存データを LOAD** | ✅ **セーブした構成が出る**。**選択・編集欄が残らない** |

##### ⚠️ 実機で1つ問い直した: **ALB が VPC の中に居るのは正しいか**

✅ **正しい**——**`Alb` が `Subnets: [Ref SubnetA]` を持つ**ので、**Subnet 経由で VpcA に属す**。
⚠️ **API Gateway / CloudFront のような `Loose`（VPC の外）とは扱いが違う**。
⚠️ **この fixture は ALB に Subnet を1つしか与えていない**が、**このゲームは AZ を見ていない**
と決めてある（docs/52）ので**不具合ではない**。

##### ⚠️ 権限の印が2つ出ていたのも正しい

**取り込んだ EC2 は `Properties` を持つ**ので、**「権限が要るのに付いていない」の印が出る**
（docs/55 §5.2）。⚠️ **順位19 の実機で「置くたび必ず出る」を直した規則どおり**である
——**ゲーム内で置いた直後には出ない**。

#### 📝 残り

| 2 | **Place／Remove／Move** | ⚠️ **仮位置の先書きをやめるのはここ**（§18.3） |
|---|---|---|
| 3 | **Edit／SimOverride** | ⚠️ **`IaCState` の `last` / `last_merge` もここで見る** |
| 4 | **Connect／Disconnect** | |
| 5 | ⚠️ **直接書き手を禁止する番人** | **最後** |

### 18.5 🚧 縦切り2a: Place／Remove（**2026-08-24**）

⚠️ **ここで境界の形が変わった**——**「`ProjectCommand` の1本」ではなく
「`play/project/mod.rs` の Mutation API」**である（**2026-08-24 レビュー指摘・P2 を受けた明記**）。

#### ⚠️ なぜ変種にしなかったか（**理由を書き直した**）

⚠️ **初めは「戻り値が要るから」と書いた**が、**それは弱い**——
**§7.1 が自分で「後の変種が `Result` を要るようになったら、そのとき変える」と書いている**。

✅ **本当の理由は「呼び手が誰も `ProjectWrite` を持っていない」**である:

| `author_place` | **素の `&mut CityGraph` / `&mut IaCState` を受ける関数**——**system ではない** |
|---|---|
| `hud::ui` | ⚠️ **引数が既に16**（上限）で、**`ResMut<IaCState>` を束の中に持っている**——**`ProjectWrite` を足すと二重借りで組めない** |

⚠️ **いま `ProjectCommand::Place / Remove` を足すと、使い手ゼロの変種**になる——
**この repo が4回踏んだ形**（順位22 `Tier`・`ProjectChange`・1度目の `ProjectCommand`・そして手順4' の器）。

#### ✅ 決めた形

| **`ProjectCommand` ＋ `apply`** | **戻り値の要らない、盤面ごと置き換える操作**（Reset / Import / Recover / Load） |
|---|---|
| **`play/project/mod.rs` の `pub fn`**（Mutation API） | **結果を返す操作**（`apply_place` / `apply_remove`）と、**`ProjectWrite` をまだ持てない呼び手** |
| ✅ **不変条件** | ⚠️ **「関数1本」ではなく「モジュール1つ」**——**`play/project/mod.rs` の外が `iac::author::place` / `remove` を呼ばない**（番人 `only_the_project_module_authors_the_document`） |

> ~~📝 **畳む条件**: **縦切り3 で `hud::ui` を、縦切り4 までに `placement` を `ProjectWrite` へ載せ、
> そのとき `ProjectCommand::Place / Remove` へ畳む**~~
>
> ⛔ **取り下げた**（**2026-08-26・§18.11**）——**条件（呼び手が `ProjectWrite` を持つ）は満たしたが、
> 畳むと呼び手が悪くなる**ことが実装で分かった。✅ **2入口を「決めた形」とする。**

#### ✅ レビューで2件直した

| **P1** | ⚠️ **HUD の撤去2経路（即時・確認後）が `author::remove` を直に呼んでいた**——**新しい番人が実際にそこで鳴った**。✅ **両方 `project::apply_remove` へ移した**。⚠️ **既存の番人3本も `author::place` / `remove` を期待していた**ので宛先を移した |
|---|---|
| **P2（採用した半分）** | ⚠️ **`AuthorError` を `String` へ潰していた**——**呼び手が理由で分岐できなくなる**。✅ **型のまま返し、文言への変換は UI 側**にした |

#### ✅ 変異で鳴らした（**2026-08-25 レビュー指定の5点**）

| 変異 | 鳴った番人 |
|---|---|
| **placement が `author::place` を直接呼ぶ** | ✅ `only_the_project_module_authors_the_document` |
| **HUD の即時撤去だけ旧経路へ戻す** | ✅ 同上 ＋ `what_cannot_be_undone_asks_first` |
| **HUD の確認後撤去だけ旧経路へ戻す** | ✅ 同上——⚠️ **片方ずつ別に鳴る** |
| **置けなかったとき**（盤面・正本・対応表・採番） | ✅ `a_failed_placement_leaves_neither_a_building_nor_a_serial`（**4つとも見ている・既存**） |
| ⚠️ **撤去で上書きが消える** | ✅ **新規** `removing_a_building_also_drops_its_simulation_override` |
| ⚠️ **存在しないノードの撤去** | ✅ **新規** `removing_a_node_that_is_gone_changes_nothing` |

##### ⚠️ 下2つは穴だった（**レビューで見つかった実質2件**）

⚠️ **撤去の既存テストは正本と対応表しか見ていなかった**——
**`author::remove` が引数で `overrides` を要求している理由**
（**`LogicalId` を鍵に持つので、残すと同名で作り直した別リソースに前の宣言が効く**）
**を、どのテストも守っていなかった**。
⚠️ **存在しないノードの撤去も未検証だった**——**確認の窓を出している間に取り込みで
盤面ごと入れ替わる**形が実在する。

##### ⚠️ 変異が1件、最初は鳴らなかった（**番人の穴ではない**）

⚠️ **`author::place;` と関数を値で取る変異は鳴らなかった**——
**番人が見ているのは `author::place(`＝呼び出し**である。
✅ **本物の呼び出しに直したら鳴った**。⚠️ **変異のほうが現実的でなかった**という話で、
**この形は「関数を値で渡す」実装にしない限り起きない。**

### 18.6 ✅ 縦切り2b: Move ——**仮位置の先書きをやめた**（**2026-08-25**）

⚠️ **落とした瞬間に `CityGraph.pos` を書き、断られたら戻していた**——
**`SubnetId` を変えてよいかを訊いている最中に、もう設計が動いていた**。

#### ⚠️ 「戻す処理」は3箇所に散っていた（**1箇所だと思っていた**）

| `subnet_move_ui::expire` | **窓が失効したとき** |
|---|---|
| `hud`（取消） | **「いいえ」を押したとき** |
| `hud`（もうできない） | ⚠️ **確認の間に盤面が変わって、その移動が成り立たなくなったとき** |

⚠️ **どれか1つ忘れると、建物が勝手に動いたままになる。**

#### ✅ やったこと

| ✅ **仮位置は見せ方に置く** | **`BoardProjection::pending_move`**——**設計は1バイトも書かない** |
|---|---|
| ✅ **確定したときだけ書く** | **`project::apply_move`**（`pos`）と **`EditAction`**（正本の `SubnetId`）が**同じ「はい」の枝**で走る |
| ✅ **戻す処理は「消した」のではなく「無くなった」** | ⚠️ **`PendingMove` から `from_cell` という欄自体が消えた**——**戻す先を覚えていない**。**無いものは忘れようがない** |

#### ⚠️ 仮位置を `display` に入れなかった理由（**指定と違えた1点**）

⚠️ **`display` は囲いの枠も読む**（`enclosure_view::current`）——
**混ぜると `SubnetId` を訊いている最中に VPC / Subnet の枠が動く**。
✅ **`pending_move` を別に持ち、枠は [`enclosure_cell`]（仮位置を混ぜない）を読む**。

| `display_pos` | **建物の絵・当たり判定**——⚠️ **仮位置がいちばん強い** |
|---|---|
| `enclosure_cell` | **囲いの枠**——⚠️ **確定した位置だけ**。**枠は正本が変わってから動く** |

⚠️ **`display` は「Global を帯へ射影した、確定した見せ方」**なので、
**性質の違う仮位置を混ぜると二度と分離できない。**

#### ✅ 番人と変異

`a_move_awaiting_confirmation_writes_nothing_to_the_design`。（📝 2026-12-20: 振る舞いの試験へ置き換えて外した——[docs/71 R3-2](71-refactoring-review.md) まとまり C。確認窓の答えを当てる処理を `hud::ui` から各窓のモジュールの `settle` などへ出し、本番の関数を直接試す）
⚠️ **最初「`pos` を書く本番は2箇所」と決め打ちして落ちた**——**実際は4箇所**
（**`city.rs` の `place_in`／`initial.rs` の初期配置／`project.rs` の `apply_move`／
`persistence/sandbox.rs` の復元**）で、**どれも正当**だった。
✅ **数を固定するのをやめ、許可リストにした**——**禁じたいのは「操作層が書くこと」**である。

| 変異 | 鳴った |
|---|---|
| **操作層が落とした瞬間に `pos` を書く** | ✅ |
| ⚠️ **戻す先（`from_cell`）を覚え直す** | ✅——**覚えているということは戻すつもり**である |
| **囲いの枠が仮位置を読む** | ✅ |
| **確定した移動の道を消す** | ✅（**対にしてある**——**禁止だけでは道が消えても鳴らない**） |

#### ⚠️ 既存の番人2本が落ちて、宛先を移した

⚠️ **どちらも消えた `city.pos.insert(` を探していた**——**挙動を変えたのだから鳴るのが正しい**。

| `the_confirmation_is_checked_again_when_it_is_accepted` | **「成り立たなくなったら元へ戻す」→「設計が動くのは『はい』の枝だけ」**へ。⚠️ **`pos.insert(` が無いことも足した**（**戻す形の再発を止める**） |
|---|---|
| `the_drop_target_is_decided_before_the_board_moves` | **`city.pos.insert(` → `project::apply_move(`** |

##### ⚠️ 番人自体の弱さも1つ出た

⚠️ **1本目は「腕の先頭から固定1600文字」を見ていた**——**腕が伸びたら後半の検査が
黙って素通りする**。⚠️ **実際そうなっていて、`notices.post` の検査が効かなくなっていた。**
✅ **腕の終わりで切るようにした**。

⚠️ **字面の番人で「固定の文字数」を使わない**——**切る位置は構造で決める。**

##### ✅ 付け直した2本も変異で鳴らした

| **確定しても盤面を動かさない** | ✅ |
|---|---|
| **受け口が `pos` を直に書く**（戻す形の復活） | ✅ |
| **落とし先を決める前に盤面を動かす** | ✅ |
| **盤面を動かす道を消す** | ✅ |

#### 📝 まだ確かめていない

⚠️ **確認の最中、元のマスは `pos` に残ったまま・仮位置のマスは `pos` に無い**——
**その隙に仮位置のマスへ別の建物を置けないか**は**実機で見る**（**前面ダイアログなので
置けないはずだが、未確認**）。

### 18.7 ✅ 縦切り3: Edit／SimOverride（**2026-08-26 完了**）

#### ✅ 実測してから移した

⚠️ **`hud.rs` の設計書き込みは5操作**あった（**「編集」という1つの塊ではない**）:

| # | 操作 | 状態 |
|---|---|---|
| 1 | **`apply_demand_region`**（`mission.demand_region`） | 📝 **範囲外**（Scenario Context・縦切り4 以降） |
| 2 | **network op**（正本） | 📝 **範囲外**（別の確定操作・縦切り4 以降） |
| 3 | **Edit**（正本＋射影） | ✅ `project::apply_edits` |
| 4a | **SetTraffic** | ✅ `project::apply_traffic` |
| 4b | **SetTokens** | ✅ `project::apply_tokens` |
| 5 | **SimOverride**（上書き＋盤面＋対応表＋報告） | ✅ `project::apply_sim_override` |

#### ⚠️ `hud::ui` を `ProjectWrite` へ載せるのは見送った

⚠️ **引数が既に16**（上限）で、⚠️ **残る2操作（1・2）も移さないと `ResMut<IaCState>` の
二重借りになる**。
✅ **不変条件は「`play/project/mod.rs` だけが書く」**なので、**書き込みブロックを移せば達成される**
——**`ProjectWrite` は機構であって不変条件ではない**。

📝 **§18.5 の「畳む条件」は縦切り4 の後へずれた**——
⛔ **その後 2026-08-26 に取り下げた**（§18.11）。

#### ✅ 副次的に消えたもの

| ⚠️ **同じ判断が2箇所に在った** | **「正本が在るか」を呼び手と `apply_sim_override` の両方が見ていた**。✅ **API 側に寄せ、`None`＝「当てる先が無い」（失敗ではない）と型で表した** |
|---|---|
| ⚠️ **手で借りを割る必要が消えた** | **`let state = &mut *iac.state;`**——**正本と対応表を同時に触っていたから要った**もので、**Mutation API の中に入れば不要**になる |

#### ✅ レビューで2件直した（**2026-08-26・push 前**）

| **P2** | ⚠️ **`SetTokens` だけ番人が無かった**——**描く側の禁止一覧に `set_tokens(` が無く、入口の確定も `apply_traffic` しか見ていなかった**。⚠️ **腕を空にしても鳴らず、Bedrock の課金入力が黙って消える**（**トークン量は課金の本体**・docs/60 §3.1）。✅ **到達確認と直接呼び出しの禁止を対で足した** |
|---|---|
| **P2** | ⚠️ **`apply_sim_override` が正本を丸ごと複製していた**——**借りを割る手間を避けて `document.clone()` した**が、**全 Resources とトップレベル節を含む深い複製**で、**大きいテンプレートでは画面が止まる**。✅ **`IaCState` を欄ごとに分解**（**正本は読むだけ・対応表は書くだけ**）**して写さずに済ませた** |

> ⚠️ **`clone()` は借用検査を黙らせる最短手だが、代償が見えない**——
> **「割れないか」を先に試す。**

#### ✅ 番人8本の宛先を移した

⚠️ **`only_the_project_module_authors_the_document` に3つ足した**——
**`edit::apply_action(` / `project::apply_document_to_board(` / `sim_override::apply_change(`**。

⚠️ **その結果、`hud.rs` の字面を見ていた番人が8本落ちた**——
✅ **消さずに1本ずつ宛先を移した**（**`project_src()` ヘルパで `play/project/mod.rs` を読む**）。
⚠️ **意味は変えていない**——**「描き終えてから書く」の判断は `hud.rs` に残す**、のように
**判断の在り処と字面の在り処を分けて考える**。

✅ **変異3件で鳴らした**——**hud が `edit::apply_action` へ直行／射影を編集1件ごとの中で呼ぶ／射影ごと消す**。

> ⚠️ **番人が8本も落ちたのは、`hud.rs` が設計を書く場所として深く見張られていたことの裏返し**である
> ——**消さずに1本ずつ付け替える。**

#### ⚠️ 字面の番人が5度同じ穴を踏んだ（**規律にする**）

⚠️ **切る位置を「構造」で決めないと、コードが増えた日に別物を見る**:

| **固定の文字数で切っていた** | **腕の先頭から1600文字**——**腕が伸びたら後半の検査が黙って素通り**（縦切り2b・§18.6） |
|---|---|
| **受け手の名前で見ていた** | **`state.omitted.clear()`**——**束の名前が `state` → `iac` になっただけで鳴った**（縦切り1・§18.4） |
| ⚠️ **ファイル全体から最初の一致を拾っていた** | **`project.rs` に射影が2箇所在る**（`apply_load` と `apply_edits`）ので、**先に在るほうを拾って順序が逆に見えた**（縦切り3） |
| ⚠️ **引数の字面を焼き込んでいた** | **`f(&city, &proj, &iac, ...)` と丸ごと書いていた**——⚠️ **2度鳴った**（`&proj` が増えたとき／段B で `&city` が `city` になったとき）。⚠️ **どちらも呼び出しは在る**。✅ **`drag_and_select` の本体に `f(` が在ることを見る形へ**（2026-08-26） |
| ⚠️ **`split(...).nth(1)` でファイル末尾まで見ていた** | ⚠️ **この規律を書いたその同じコミットで破っていた**（縦切り4・2026-08-26レビュー指摘）——**`apply_network_op` の後ろの関数へ `plan` が移っても通る形**だった。✅ **`brace_body` で切り直した** |

> ✅ **規律**: **字面の番人は「どの関数の本体か」で切る**——
> **`find("pub fn ...(")` → `brace_body` で本体を取る**のが既定形である
> （⚠️ **`split(...).nth(1)` は「切っている」ように見えて末尾まで見ている**）。
> ⚠️ **ファイル全体を対象にしてよいのは「在るか／無いか」だけ**で、
> ⚠️ **順序や回数を見るなら必ず本体で切る。**

##### ⚠️ 穴の形を実測した（**「移す」変異でしか出ない**）

⚠️ **`plan` を後ろの関数へ「抜き出す」だけでは、旧い形でも鳴る**
——**抜いた先が末尾に在ると順序が逆になる**ため。
✅ **穴が出るのは「入口が後ろの助っ人へ丸投げする」形**である:

| **変異** | **旧（`split(...).nth(1)`）** | **新（`brace_body`）** |
|---|---|---|
| `plan` を後ろへ抜き出す | 鳴る（順序が逆になるだけ） | 鳴る |
| ⚠️ **入口を後ろの助っ人へ丸投げ** | ⚠️ **通る（穴）**——**末尾に `plan` → `apply_network` が順序どおり在る** | ✅ **鳴る**（**入口の本体に どちらも無い**） |
| 届け先を後ろの関数へ移す（地域） | ⚠️ **通る（穴）** | ✅ **鳴る** |

⚠️ **変異は「消す・順序を変える」だけでなく「別の場所へ移す」も試す**
——**切る位置の穴は、移す変異でしか出ない。**

##### 📝 まだ固定幅で切っている番人（**2026-08-26 実測・今回の範囲外**）

⚠️ **同じ形が5箇所残っている**——**どれも「印の直後 N 文字／N 行」で窓を切っている**。
⚠️ **窓の外へ検査対象が押し出されると、黙って素通りする**（**鳴らないので気付かない**）。

| `architecture.rs:1077` / `:1110` | **印の直後300文字** |
|---|---|
| `architecture.rs:4067` | **印の直後110行**（`left_input.rs` の `観測（達成条件なし）`） |
| `architecture.rs:5753` / `:5895` | **印の直後900文字**（`wiring_input.rs`） |

⚠️ **今回のコミットでは触っていない**（**縦切り4 の範囲外**）。
✅ **直すなら `brace_body` か「腕の終わり」で切り直す**——**`architecture.rs` の再ビルドが要る**ので、
**次に同ファイルを触るついでが良い**。

### 18.8 ✅ 縦切り4: Connect／Disconnect ＋ **§18.7 で外した2操作**（**2026-08-26 完了**）

⚠️ **配線そのものは小さく、残りの2操作の方が本体だった**。

#### ✅ 移したもの（**4つ**）

| 操作 | 移した先 | ⚠️ **注意** |
|---|---|---|
| **Connect** | `project::apply_connect` | ⚠️ **配線は正本に入らない**（docs/20 §1.5）——**辺は盤面だけの概念**。それでも**設計状態（`CityGraph`）を書く**ので Command 側に置く |
| **Disconnect** | `project::apply_disconnect` | 同上。**呼び手は `wiring_input.rs` の2箇所だけ**だった |
| ⚠️ **ネットワーク操作** | `project::apply_network_op` | ⚠️ **§18.7 で範囲外にした本体**——**確かめ直しごと移した**（下記） |
| ⚠️ **需要の発生地域** | `project::apply_demand_region` | ⚠️ **§18.7 で範囲外にした本体**——`play/mod.rs` から移設。**届け先3つは変えていない** |

#### ⚠️ ネットワーク操作は「**確かめ直し**」ごと移した（**ここが判断**）

⚠️ **`network_ops::plan` を呼ぶ場所が2つある**:

| 呼ぶ時 | 誰が | なぜ |
|---|---|---|
| **窓を出すとき** | ⚠️ **画面（`hud`）に残した** | **これは読むだけ**——**何が作られるか見せるための下読み**である |
| ⚠️ **押されたとき** | ✅ **Command の中へ移した** | ⚠️ **訊いている間に取り込み直されていることがある**——**確かめ直しと書き込みが離れると、間に別のものが挟まる** |

⚠️ **「確かめ直しは画面、書き込みは Command」と割ると、
その2つの間に他のシステムが動ける**（Bevy は同じフレーム内でも順に走る）。
✅ **`plan` → `apply_network` を Command の中で連続させることが、確かめ直しの意味である。**

⚠️ **番人にした**（`every_network_operation_goes_through_the_confirmation_window`（📝 2026-12-20: 振る舞いの試験へ置き換えて外した——[docs/71 R3-2](71-refactoring-review.md) まとまり C。確認窓の答えを当てる処理を `hud::ui` から各窓のモジュールの `settle` などへ出し、本番の関数を直接試す））——
**`apply_network_op` の本体で `network_ops::plan(` が `author::apply_network(` より先に在ること**。
⚠️ **順序を見ている**ので、**確かめ直しを消しても、後ろへ動かしても鳴る**。

#### ⚠️ 報せは Command から出さない（**§15.1 の続き**）

⚠️ **`apply_network_op` は `Notices` を受け取らない**——**返すのは結果の型だけ**である。

| 返り値 | 意味 |
|---|---|
| `None` | ⚠️ **当てる先が無い**（正本を取り込む前）——**失敗ではない** |
| `Some(Ok(NetworkApplied))` | **作った／消した論理ID**——⚠️ **文言は呼び手が組む** |
| `Some(Err(Stale))` | ⚠️ **訊いている間に成り立たなくなった** |
| `Some(Err(Write))` | 正本へ書けなかった |

⚠️ **`Stale` と `Write` を1つの `Err` にまとめない**——
**呼び手が出す文言が違う**（「できなくなりました」と、書き込みの理由）。

#### ✅ 番人の一覧を1つに畳んだ（**空振りを防ぐ**）

⚠️ **`only_the_project_module_authors_the_document` は同じ表を2回書いていた**
（**①外が呼んでいない**／**②Command の中では呼んでいる**）。
⚠️ **片方だけに足すと、外を禁じたのに中でも呼んでいない状態＝入口ごと消えていても鳴らない**。
✅ **`AUTHORING_ENTRIES` の1つにした**（**6入口**）。

#### ⚠️ ここで初めて `hud::ui` を `ProjectWrite` へ載せられる（**§18.5 の畳む条件**）

⚠️ **まだ畳んでいない**——**次の一手**である。

### 18.9 🚧 段B: `placement` を `ProjectWrite` へ載せる（**2026-08-26**）

⚠️ **§18.5 の「畳む条件」の前半**である——**呼び手が `ProjectWrite` を持って初めて、
`ProjectCommand::Place / Remove` へ畳める**。

#### ✅ `Option<city>` は残した（**分解すれば本体は変わらない**）

⚠️ **`ProjectWrite::city` は `Option`**（**入場のときはまだ盤面が無い**）。
⚠️ **36箇所を `Option` 越しに書き直すのかと思ったが、要らなかった**:

```rust
let ProjectWrite { city, iac, catalog, .. } = &mut write;
let Some(city) = city.as_deref_mut() else { return };
let iac = &mut **iac;
let catalog = &**catalog;
```

✅ **系統の頭で一度分解し、名前を前と同じにする**——**以降の本体は1行も変わらない**。
⚠️ **直したのは `&mut city` → `&mut *city` の再借用が5箇所だけ**である。

> ⚠️ **`ProjectWrite` を非 `Option` の別の束に割る案は採らなかった**——
> **束が2つになると「どちらを使うのか」の判断が呼び手ごとに増える**。
> ✅ **`Option` の始末は系統の頭の1行**で済む。

#### ⚠️ `Authoring` から `IaCState` を外した（**これが本体**）

⚠️ **`cargo check` は通るのに、起動時に落ちる形**だった——
**`ProjectWrite.iac` と `Authoring.state` で、同じリソースを2度可変で取る**。
✅ **`Authoring` から外し、束の側の1つに寄せた**。

⚠️ **番人にした**——**`Authoring` の定義に `IaCState` が出てこないこと**。
⚠️ **これは型で守れない**（**Bevy の衝突検査は実行時**）ので、**字面で見るしかない**。

#### ✅ 載せた4系統（**引数はむしろ減った**）

| `drag_and_select` | **16 → 13**（`catalog` / `city` / `iac` を1つに） |
|---|---|
| `place_or_remove` | **16 → 14**（`catalog` / `city` / `overrides` を1つに） |
| `answer_name_place` | 6 → 6（`city` を差し替え） |
| `answer_place_into` | 6 → 6（同上） |

> 📝 **2026-08-28 に `answer_place_into` と `answer_move_into` を
> `answer_subnet_window` の1本へ畳んだ**——**窓を読む系統が2本あると、
> 荷物を持たない側が相手の窓を閉じる**、という回帰を実機で踏んだためである
> （`place_into_ui::PendingSubnetWindow` の注記）。

⚠️ **束は使わない欄も持つ**——`drag_and_select` は `overrides` を要らないのに宣言する。
⚠️ **その分だけ system の並列度が落ちる**が、**この4系統はいずれも `ResMut<CityGraph>` を
取っていたので、元から直列**である（**実害なし**）。

#### ⚠️ 起動時衝突の番人に穴が在った（**自分で作った穴が捕まらなかった**）

⚠️ **`tests/system_params.rs` は B0002（引数の衝突）の番人**だが、
⚠️ **`placement` の4系統が1つも登録されていなかった**——
**`Authoring` と `ProjectWrite` で `IaCState` を二重に取る**形は、
⚠️ **`cargo check` も既存の番人も素通りした**（**起動して初めて落ちる**）。

✅ **`placement.rs` の `mod tests` に `the_placement_systems_do_not_conflict` を積んだ**（**7系統**）。
⚠️ **`tests/system_params.rs` ではなくクレートの中**に置いたのは、
**`answer_name_place` / `answer_place_into` が `pub(crate)`** だからである
——⚠️ **番人のために可視性を広げるほうが悪い**。
✅ **`system_params.rs` 側には「ここには無い・placement.rs に在る」と書き残した。**

> ⚠️ **番人は積む**（既存の規律）——**`system_params.rs` を「HUD と入場」から
> 「配置も」に**書き換えるのではなく、**別の1本を足す**。

#### 📝 残り

| 段C | ⚠️ **`hud::ui` を載せる**——**引数ちょうど16**。`city`／`catalog` を外し、`IaCPanels.state` と `SimPanel.overrides` も束へ寄せる |
|---|---|
| ~~段D~~ | ⛔ **取り下げた**（**2026-08-26・§18.11**）——**畳むと呼び手に `unreachable!()` が生える** |
| 段5 | **直接書き手を禁止する番人**——**最後** |

### 18.10 ✅ 段C: `hud::ui` を `ProjectWrite` へ載せる（**2026-08-26**）

⚠️ **§18.5 の「畳む条件」の後半**——**これで畳めるようになった**が、
⛔ **測った結果、畳まないと決めた**（**2026-08-26・§18.11**）。

#### ✅ 外した4つ（**どれも束が持つ**）

| `city: ResMut<CityGraph>` | 引数から削除 |
|---|---|
| `catalog: Res<CatalogRes>` | 同上 |
| ⚠️ **`IaCPanels.state`** | **`ProjectWrite.iac` と二重取り**（B0002） |
| ⚠️ **`SimPanel.overrides`** | 同上 |

⚠️ **名前が衝突した**——**`iac` は画面側の束（`IaCPanels`）の名前**なので、
✅ **正本のほうを `design` と呼び分けた**（`iac.state` 15箇所 → `design`／`iac.sim.overrides` 6箇所 → `overrides`）。

#### ⚠️ `MissionRes` が束から漏れていた（**2026-08-26レビュー指摘・P1**）

⚠️ **設計4状態のうち `MissionRes` だけが `ProjectWrite` に無かった**——
**`hud::ui` が `ResMut<MissionRes>` を直に取り、`&mut mission.0` を Mutation API へ渡していた**。

⚠️ **B0002 の番人は二重借りしか見ない**ので、**衝突していないこの迂回は鳴らなかった**
——⚠️ **「束で受ける」規律だけが破れていて、機械では捕まらない状態**だった。

⚠️ **足すと別の衝突が生まれた**（実測）——**`place_or_remove` が `Res<MissionRes>` を別に取っており**、
**束が `ResMut` で持つと `Res` と `ResMut` の同居**になる（**2026-08-03 に実機で落ちた形**）。
✅ **そちらも束へ寄せた。**

#### ✅ 番人を3方向に広げた

| ① **直接受領の禁止** | **`ResMut<MissionRes>` と `Res<MissionRes>` を追加**し、**`hud::ui` も対象系統に**入れた |
|---|---|
| ② **画面側の束に設計を戻さない** | **`IaCPanels` に `IaCState`／`SimPanel` に `SimOverrides` が出てこないこと** |
| ③ ⚠️ **束が設計4状態を全部持つこと** | ⚠️ **1つでも欠けると、そこだけ直に受け取る道が残る**——**今回の漏れを直接塞ぐ** |

✅ **変異5件すべてで鳴ることを確認した**（③は「⚠️ **束に `mission` が無い**」で鳴る）。

##### ⚠️ 番人を足したつもりで1文字も入っていなかった（**記録**）

⚠️ **`python` が `assert` で落ちて `architecture.rs` が書き換わっていなかった**
（**`cargo fmt` が `let src = …` を2行に折っていて字面が合わなかった**）。
⚠️ **バックグラウンドに流したのでトレースバックを読まず**、
⚠️ **「216本通過」は変更前の番人の結果**だった。**その状態で変異を回して5件とも鳴らず**、
⚠️ **「番人が効かない」と誤診しかけた**——**正体は「番人がまだ存在しなかった」**である。

> ✅ **規律**: **番人を足したら `grep` で在ることを確かめてからビルドする**。
> ⚠️ **総数（216本）は変わらない**ので、**数字は「入った」の証拠にならない。**

#### ⚠️ 束から取り出すと `&名前` が冗長になる（**2度払った**）

⚠️ **`city` が `&mut CityGraph` になるので `&city` は `&&mut T`**——**clippy が `needless_borrow` で鳴る**。
**段B で18件・段C で14件**を `clippy --fix` に払った（**どちらも26分・3分**）。
✅ **次に束へ寄せるときは、`&名前` を先に全部見ておく。**

### 18.11 ⛔ 段D を取り下げる——**境界は2つで決まり**（**2026-08-26 利用者決定**）

⛔ **`ProjectCommand::Place / Remove` へ畳む計画（§18.5 の「畳む条件」）を取り下げた。**
⚠️ **条件（呼び手が `ProjectWrite` を持つ）は段B・段C で満たした**——**それでも畳まない。**

#### ⚠️ 実装で前提が変わっていた

| §7.1 が想定した `ProjectCommand` | **8変種・戻り値なし** |
|---|---|
| ⚠️ **実際の設計を書く操作** | ⚠️ **`ProjectCommand` の変種より多く、戻り値の型もばらばら**（`Result<(), AuthorError>` ／ `Option<LogicalId>` ／ `bool` ／ `Option<Result<…>>` …） |

⚠️ **`Place` と `Remove` を変種にすると `apply` は両方を包む型を返すしかない**:

```rust
match project::apply(ProjectCommand::Place(..), &mut write) {
    Applied::Placed(r) => …,
    _ => unreachable!(),   // ⚠️ 呼び手は何を送ったか知っているのに、型は知らない
}
```

⚠️ **いまは `apply_place(..) -> Result<(), AuthorError>` の1行**。
⚠️ **畳むと呼び手4箇所すべてに `unreachable!()` が生える**——**呼び手が悪くなる。**

> 📝 **関連型を持つ Command trait なら `unreachable!()` は避けられる**が、
> ⚠️ **いまの型付き API を抽象化して書き直すだけで実益がない**（2026-08-26 利用者評）。

#### ✅ 決めた境界（**暫定ではない**）

| **`ProjectCommand` ＋ [`apply`]** | ⚠️ **呼び手へ操作固有の結果を返さない**——**ライフサイクル・取り込み系**（Reset / Import / Recover / Load） |
|---|---|
| **`play/project/mod.rs` の `pub fn`**（Mutation API） | ⚠️ **呼び手が型付き結果を必要とする個別変更** |

> ⚠️ **件数はここに書かない**（2026-08-26レビュー指摘）——**操作は増える**ので、
> **数字を書くと必ず古くなる**（**実際 `apply_toggle_gate` を足した時点で「14／残り10」が嘘になった**）。
> ✅ **正本は番人の表**（`COMMAND_HANDLERS` と `MUTATION_ENTRIES`・`tests/architecture.rs`）——
> **`project.rs` の `pub fn apply_*` と一致することを番人が見ている。**

⚠️ **`ProjectCommand` は「設計を書く全操作」を表すものではない**——**そう読まないこと。**
✅ **型付き Mutation API のほうが、各操作の成功・失敗を正確に表せる。**

#### ⚠️ 守るべき不変条件を取り違えない（**これが核心**）

⛔ **「すべて同じ enum を通る」ではない。**
✅ **「設計の更新が `play/project/mod.rs` に閉じていること」である。**

⚠️ **enum への統一はアーキテクチャ上の目的ではなく、不変条件を守るための候補手段にすぎない**
——**手段が目的を悪くするなら、手段を捨てる。**

> ⚠️ **この repo は器を先に作って4回取り下げている**（`Tier`・`ProjectChange`・
> 1度目の `ProjectCommand`・手順4' の器）。**今回は器が在るのに通すと悪くなる形**で、
> **同じ失敗の別の顔**である。

#### 📝 再検討する条件（**日付つき**）

⚠️ **Undo/Redo・操作履歴・リプレイ・外部への配送のいずれかが必要になったとき**だけ、
**関連型を持つ Command trait を再検討する**（2026-08-26 利用者決定）。
⚠️ **それ以外の理由で畳み直さない。**

### 18.12 ✅ 段5: 両方向を固定する番人（**2026-08-26**）——**59a 完了**

⚠️ **番人を置く前に、迂回路が実際に残っていた**——
**段B で `apply_connect` / `apply_disconnect` を `project::` へ移したのに、
`wiring_input` の2系統（`link_input` / `cut_selected_edge`）は
`ResMut<CityGraph>` を直に受けたまま**だった。
✅ **束へ寄せて、直の設計状態受け取りはゼロになった**（**呼び手11系統すべて束経由**）。

#### ✅ 置いた番人（**対にする**）

| ① `no_production_system_takes_the_raw_design_state` | ⚠️ **受け取れる限り迂回できる**——**本番の system が `ResMut<CityGraph>` などを直に受けない** |
|---|---|
| ② `every_mutation_api_is_reached_from_a_real_caller` | ⚠️ **禁止だけでは足りない**——**入口だけ在って誰も通らない状態を捕まえる** |

⚠️ **②が要る理由は実例が在るから**——**`SetTokens` で踏んだ**（§18.7）。
**禁止は書いたが到達性を見ていなかった**ので、**入口が空でも緑だった**。

⚠️ **②には自己検査を入れた**——**入口を10個以上数えられていること**。
**今日「番人を足したのに中身が空」を4度やった**ので、**数えられていること自体を見る**。

#### ⚠️ ②の判定を一度間違えた（**2入口を番人が知らなかった**）

⚠️ **最初は「`project.rs` の外から呼ばれること」を到達の条件にした**——
**`apply_import` / `apply_recover` / `apply_load` が鳴った**。
⚠️ **これは偽陽性**で、**3つとも `ProjectCommand` の腕から呼ばれている**。
⚠️ **§18.11 で「2入口」と決めた直後に、番人が片方しか知らなかった。**
✅ **「定義以外に呼び出しが1つ以上在ること」へ直した**（`project.rs` 内では `pub fn` の行を差し引く）。

#### ⚠️ 同じ編集ミスを4度した（**確認の仕方を変えた**）

⚠️ **`python` で複数箇所を置換するとき、片方が入らなくても報告は成功になる**。
⚠️ **番人の総数は変わらない**ので、**数字は「入った」の証拠にならない。**

> ✅ **規律**: **「入ったこと」ではなく「古いものが消えたこと」を数える。**
> ⚠️ **存在確認より否定確認のほうが、この取りこぼしに強い。**

#### 📝 変異確認は保留（**隔離の代償**）

⚠️ **`target-mutate` が空なのでコールドビルドが既定のタイムアウトを超えた**
（**§18.12 の隔離の代償**——docs/23 §4.2.2b に「代償はビルド時間」と書いた通り）。
⚠️ **その後始末で `kill_group` が `PermissionError` を投げ、復元まで巻き込みかけた**
——✅ **拾うようにした**（**変異が残ったまま止まるほうが遥かに悪い**）。
📝 **変異は `target-mutate` が温まってから回す。**

### 18.13 ⚠️ 束は迂回を防がない（**2026-08-26レビュー指摘・P1**）

⛔ **「束（`ProjectWrite`）で受ければ、書ける先は `play/project/mod.rs` だけ」は誤りだった。**

⚠️ **`ProjectWrite` の欄はすべて `pub`** なので、⚠️ **束を受けた側は中身を直接変えられる**。
⚠️ **実際に `hud::ui` が `city.toggle_gate()` を直に呼んでいた**
——**`gate_open` は保存され、`change_count` も進む**（**明確な設計変更**）。

⚠️ **段5 の番人①（生の `ResMut` を受けない）はこれを見ない**——**束は受け取っているから。**

#### ✅ 採った形（**小さいほう**）

✅ **`project::apply_toggle_gate` へ移し、「既知の書き込み操作が `project.rs` 外に無い」番人を足した**
（`the_design_changing_calls_stay_inside_the_project_module`）。

⚠️ **これは構造の強制ではなく字面検査である**——
⚠️ **新しい書き込みメソッドが増えたら、番人の表にも足すこと。**

| 見る操作 | `.toggle_gate(` ／ `.place_in(` ／ `.pos.insert(` ／ `.pos.remove(` ／ `.graph.connect(` ／ `.graph.disconnect(` |
|---|---|
| 許す場所 | `play/project/mod.rs`（入口）／`play/design/city.rs`（定義）／`iac/author.rs`（`apply_place` が委譲する実装）／`play/project/initial.rs`・`iac/build.rs`（**設計の更新ではなく、更新に渡す値の構築**） |

#### 📝 強い形の費用（**採らなかった理由**）

⚠️ **型で防ぐには、欄を非公開にして `&mut CityGraph` を一切出さない**必要がある。
⚠️ **すると Mutation API 12本すべての署名が `&mut ProjectWrite` に変わり、呼び手も全部書き換わる。**
📝 **いまの規模では割に合わない**——**字面検査で押さえ、増えたら再検討する。**

#### ⚠️ 番人が2件を捕まえた（**線を引き直した**）

| `iac/build.rs` | **取り込みから「盤面の値」を組み立てる純関数**（`build_board`）——**生きた `CityGraph` ではない**ので許可へ |
|---|---|
| ⚠️ **門の番人** | **`city.toggle_gate(` を字面で焼き込み、固定幅300文字の窓で切っていた**——✅ **宛先を移し、腕の本体で切る形へ**（docs/23 §4.2.2b の「残っている固定幅の窓5箇所」の1つを潰した） |

#### ✅ 代表変異（**2026-08-26**）

| ①禁止: `wiring` が `ResMut<CityGraph>` を直に受ける | ✅ **鳴る** |
|---|---|
| ⚠️ **②束の欄から直に: `hud` が `toggle_gate` を直呼び** | ✅ **鳴る**（**指摘されるまで、この形は番人をすり抜けていた**） |

### 18.14 ⚠️ 共有した窓の持ち主を1つにする（**2026-08-28 実機の回帰**）

#### ⛔ 何が起きたか

**掴んだ移動でも Subnet を選ばせる**ため、**配置の窓（`ChooseSubnetForPlacement`）を移動でも使う**ことにした。
⚠️ **窓の描画だけを共有し、荷物と書き込みは分ける**——ここまでは意図どおりである。

⛔ **ところが、荷物を2つの資源に分けたので、窓を読む系統も2本になった。**

| `place_into_ui::window` の受け皿 | **荷物が空なら `Cancel` を返す**（「中身が消えたのに窓だけ残っている」ため） |
|---|---|
| ⚠️ **読み手が1本のとき** | **自己修復として正しく働いていた** |
| ⛔ **読み手が2本になった瞬間** | **荷物を持たない側が、相手の開けた窓を閉じた** |

📝 **実機の症状**: **名前を決めた直後に、置いたはずの建物が消えた。**

#### ⚠️ 番人も自動テストも通っていた

⚠️ **番人8本・自動テスト全数が通ったまま、起動して初めて出た。**
**2つの系統が同じフレームで同じ窓を読む**という状況は、**世界を組んで走らせないと生まれない**。

#### ⛔ 応急処置では足りない（**利用者指摘**）

**各系統の頭に「自分の荷物が無ければ帰る」を置く**のが最初の直しだった。
⚠️ **これは症状を止めるだけである**:

- ⚠️ **3本目の読み手を足した日に再発する**
- ⚠️ **両方が同時に埋まる状態を、型が許したまま**

#### ✅ 採った形——**持ち主を1つの enum にする**

```rust
pub enum PendingSubnetWindow {
    Closed,
    Place(PendingPlacement),
    Move(MovingInto),
}
```

| 窓を読む系統 | ⚠️ **1本だけ**（`placement::answer_subnet_window`） |
|---|---|
| 配送 | `match` で配置／移動へ分ける |
| 書き込み | ⛔ **共有しない**（`apply_placement_answer` / `apply_move_answer`） |
| 取消 | ⚠️ **いまの持ち主だけを降ろす** |
| 「両方が待っている」 | ⚠️ **型として作れない** |

✅ **`window` は荷物を `Option` で受けない**——⚠️ **`Cancel` を返す道ごと消した**。
**他人の窓を閉じる経路が、型として存在しない。**

#### ✅ 実行時の回帰試験（**字面の番人とは別に要る**）

⚠️ **字面の番人だけでは、この形は捕まらない**（実際に捕まらなかった）。
✅ **`play/placement/mod.rs` の `mod subnet_window_runtime`** に、**本物の `World`・`Schedule`・egui のパス**で回す5本を置いた。

| 窓が1フレーム回しても残る（配置／移動の両方） | ⛔ **回帰そのもの** |
|---|---|
| **実際にボタンを押して**確定 → 建物が盤面にも正本にも残る | **窓・配送・書き込みの結線** |
| 取消で盤面も正本も動かない | |
| Bevy を通さず窓だけ描く錨 | **切り分け用** |

⚠️ **「窓が本当に描かれたか」を毎回確かめる**——**描けていなければ空振りで緑になる**。

#### 📝 踏んだ落とし穴（**2つとも記録に値する**）

| ⚠️ **egui の `Area` は初回フレームを「測るだけ」に使う** | `sizing_pass().invisible()` で**何も塗らず** `request_repaint()` を出す。⛔ **`request_discard`（同フレーム）ではない**ので、**パスの輪では拾えない**——**1フレーム捨ててから見る** |
|---|---|
| ⚠️ **Bevy の既定のエラー処理は `match_severity`** | **system が `Err` を返しても warn が出るだけ**。⛔ **試験からは「何も起きなかった」と見分けが付かない**ので、**試験世界には `FallbackErrorHandler(panic)` を入れる** |

### 18.15 ✅ 盤面が答えられないことを、字で補う（**2026-08-31**）

#### ⛔ 何が読めなかったか

**複数の Subnet を指す型**（Fargate・Lambda・RDS）は **VPC 直下に描かれる**。
⚠️ **描き方そのものは正しい**——`Subnets` は配列で、**タスクは複数の Subnet に分散しうる**ので、
**1つの枠の中に描くと嘘になる**（§4.2.4 の `SubnetMembership::Multi`）。

⛔ **その結果、`PrivateSubnet` を指定して置いても、盤面のどこを見ても指定先が分からなかった**
（2026-08-28 実機指摘）。⚠️ **`NetworkConfiguration` は台帳で 📦（編集不可）**なので、
**置いた後に確かめる道が他に無い。**

#### ✅ 採った形——**インスペクタの NETWORK 節に1行**

```
NETWORK ▾
  属する VPC: SandboxVpc
  外向き: なし
  使う Subnet: SandboxPrivateSubnet     ← 追加
```

⛔ **枠の強調は採らなかった**（2026-08-31 利用者判断）——⚠️ **色の語彙がすでに埋まっている**:

| 白 | 落とし先 |
|---|---|
| 赤 | 断られるマス |
| 黄 | 選択線 |
| 緑 | 提案線 |
| 水色 | ハンドル |

⚠️ **6色目を足すか線種で分けるか**の判断が要り、**docs/28 §4.7「色だけに頼らない」**とも噛む。
**字なら、その判断を持ち込まずに済む。**

#### ⚠️ ここが設計の要——**描き方を決めている当人から導く**

✅ **`enclosure::subnet_membership` を読む**（`pub(crate)` → `pub` へ）。

⛔ **表示側が独自に配列を漁ってはいけない**——**描き方を変えた日に
「枠にも居ないし字にも出ない」建物が生まれる**。⚠️ **どこからも読めなくなる**のが最悪である。

| `Multi` | ⚠️ **字で補う**——**盤面が答えられない唯一の腕** |
|---|---|
| `Single` | ⛔ **出さない**——**枠が答えている**。⚠️ **重複は2箇所が食い違う余地** |
| `None` | ⛔ **出さない** |

⚠️ **操作の主語（`NetworkView::subnet`）とは別の欄にした**——
⛔ **混ぜて1つを代表に選ぶと、選ばなかったほうへ黙って操作が当たる**
（「この Subnet を RouteTable へ関連付ける」）。

⚠️ **畳まない**——**「ほか2件」と省くと、省かれたほうを確かめる道がまた無くなる。**

#### ✅ 番人と変異（**5種すべて鳴ることを実測**）

`the_words_that_replace_the_frame_come_from_the_same_judgement`

| 別の道で導く／腕を既定へ倒す／画面が読まない／一部だけ出す／欄を1つにまとめる | ✅ **全部鳴る** |
|---|---|

#### ⛔ 確認の道具が3つ壊れていた（**この日の教訓**）

⚠️ **どれも「エラーが出ているのに、結果は成功に見える」形**だった:

| `grep` / `rg` | **シェル関数が壊れた binary を呼ぶ** → ✅ `command grep` で迂回 |
|---|---|
| `ls -t target/debug/deps/structure-*` | ⚠️ **引数が多すぎて失敗** → **変異5件が空振り**したのを見逃しかけた |
| `find ... -newer` | ⚠️ **壊れて空を返す** → **「バイナリは最新」と false pass** |

✅ **「何も無かった」ではなく「0 件だった」と数を出す形に書く**——
**Skill `rust-build-test` に3件とも記録した。**
