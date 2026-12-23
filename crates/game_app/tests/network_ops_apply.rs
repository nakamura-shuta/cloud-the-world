//! ネットワーク部品の操作を正本へ当てる（docs/37 段2）。
//!
//! 「何が書かれるか」は `network_ops::plan` が決め、ここは書くだけ——窓に出した内容と
//! 実際に書かれる内容が同じ1本から出ることが要点。

use game_app::iac::author::apply_network;
use iac_core::cfn::{CfnValue, LogicalId};
use iac_core::network_ops::{NetworkOp, plan};
use iac_core::{IaCDocument, ImportSource, LogicalIdAllocator};

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

/// 種まきした初期ネットワーク（VPC・Subnet×2・IGW・Attachment・RT・Route・Assoc）。
fn seeded() -> (IaCDocument, LogicalIdAllocator) {
    (
        game_app::iac::author::sandbox_network(),
        LogicalIdAllocator::new(),
    )
}

fn value(doc: &IaCDocument, id_: &str, prop: &str) -> Option<CfnValue> {
    doc.resources.get(&id(id_))?.props()?.get(prop).cloned()
}

/// Private Subnet を外向きにする一連の操作が、正本だけで成立する（docs/37 受入1）。
/// 判定（`network_panel::outbound_of`）は書かれた正本を読むだけで `あり` に変わる。
#[test]
fn the_private_subnet_becomes_outbound_through_operations_only() {
    use game_app::play::ui::network_panel::{Outbound, outbound_of};
    let (mut doc, mut alloc) = seeded();
    let private = id(game_app::iac::author::SANDBOX_PRIVATE_SUBNET);
    let vpc = id(game_app::iac::author::SANDBOX_VPC);

    // 前提: いまは外へ出られない
    assert_eq!(outbound_of(&doc.resources, &private), Outbound::No);

    // ① RouteTable を作る
    let p = plan(
        &doc.resources,
        &NetworkOp::CreateRouteTable { vpc: vpc.clone() },
    )
    .unwrap();
    let table = apply_network(&mut doc, &mut alloc, &p).unwrap()[0].clone();

    // ② 既にある IGW へ 0.0.0.0/0 のルートを足す
    let igw = id(game_app::iac::author::SANDBOX_IGW);
    let p = plan(
        &doc.resources,
        &NetworkOp::AddRoute {
            table: table.clone(),
            destination: "0.0.0.0/0".into(),
            gateway: igw.clone(),
        },
    )
    .unwrap();
    apply_network(&mut doc, &mut alloc, &p).unwrap();

    // ③ Private Subnet を関連付ける
    let p = plan(
        &doc.resources,
        &NetworkOp::Associate {
            subnet: private.clone(),
            table: table.clone(),
        },
    )
    .unwrap();
    apply_network(&mut doc, &mut alloc, &p).unwrap();

    // 判定は既存の1本のまま
    assert_eq!(
        outbound_of(&doc.resources, &private),
        Outbound::Yes(igw),
        "操作だけで外向きにならない"
    );
}

/// IGW は「作って付ける」が一組で確定する（docs/37 §2.4）。
#[test]
fn creating_a_gateway_writes_both_halves_with_a_reference() {
    let mut doc = IaCDocument::new(ImportSource::InGame);
    doc.resources
        .insert(id("Vpc"), iac_core::IaCResource::new("AWS::EC2::VPC"))
        .unwrap();
    let mut alloc = LogicalIdAllocator::new();
    let p = plan(
        &doc.resources,
        &NetworkOp::AttachInternetGateway { vpc: id("Vpc") },
    )
    .unwrap();
    let made = apply_network(&mut doc, &mut alloc, &p).unwrap();
    assert_eq!(made.len(), 2, "一組で確定していない: {made:?}");
    let (gw, attach) = (&made[0], &made[1]);
    // Attachment が IGW を `Ref` で指している
    assert_eq!(
        value(&doc, attach.as_str(), "InternetGatewayId"),
        Some(CfnValue::reference(gw.as_str()).unwrap()),
        "Attachment が IGW を指していない（どの VPC の物か言えなくなる）"
    );
    assert_eq!(
        value(&doc, attach.as_str(), "VpcId"),
        Some(CfnValue::reference("Vpc").unwrap())
    );
    // IGW 側には何も書かない——`VpcId` を持たない型
    assert!(
        doc.resources.get(gw).and_then(|r| r.props()).is_none(),
        "IGW にプロパティを書いている"
    );
}

/// 他から指されているものは消せない（2026-08-12 決定・docs/37 §2.3 を改めた）。
/// 順に消せば消せる（行き止まりにしない）。消えるのは指名した1件だけ（巻き添えで掃除しない）。
#[test]
fn deleting_refuses_while_referenced_then_removes_exactly_one() {
    let (mut doc, mut alloc) = seeded();
    let table = id(game_app::iac::author::SANDBOX_PUBLIC_ROUTE_TABLE);
    // ① `Route` と `Association` から指されているので消せない
    let Err(e) = plan(&doc.resources, &NetworkOp::Delete { id: table.clone() }) else {
        panic!("指されているのに消せてしまう");
    };
    let msg = e.to_string();
    for referrer in [
        game_app::iac::author::SANDBOX_DEFAULT_ROUTE,
        game_app::iac::author::SANDBOX_PUBLIC_ASSOCIATION,
    ] {
        assert!(msg.contains(referrer), "参照元を示していない: {msg}");
    }

    // ② 参照元を先に消す（それぞれ誰にも指されていない）
    let before = doc.resources.iter().count();
    for referrer in [
        game_app::iac::author::SANDBOX_DEFAULT_ROUTE,
        game_app::iac::author::SANDBOX_PUBLIC_ASSOCIATION,
    ] {
        let p = plan(&doc.resources, &NetworkOp::Delete { id: id(referrer) }).unwrap();
        // 消えるのは指名した1件だけ
        assert_eq!(p.deletes.len(), 1, "{referrer}: 1件だけ消していない");
        apply_network(&mut doc, &mut alloc, &p).unwrap();
    }
    assert_eq!(doc.resources.iter().count(), before - 2, "巻き添えで消した");

    // ③ これで消せる——行き止まりではない
    let p = plan(&doc.resources, &NetworkOp::Delete { id: table.clone() })
        .expect("参照元を消しても、まだ消せない");
    apply_network(&mut doc, &mut alloc, &p).unwrap();
    assert!(doc.resources.get(&table).is_none());
    // VPC も Subnet も無傷
    for kept in [
        game_app::iac::author::SANDBOX_VPC,
        game_app::iac::author::SANDBOX_PUBLIC_SUBNET,
    ] {
        assert!(
            doc.resources.get(&id(kept)).is_some(),
            "{kept} を巻き添えで消した"
        );
    }
}

/// 採番は原子的——失敗しても `next_serial` が進まない。
#[test]
fn a_refused_operation_leaves_the_allocator_alone() {
    let (doc, alloc) = seeded();
    let before = alloc.clone();
    let snapshot = doc.clone();
    // 断られる操作（Subnet を VPC として使う）
    assert!(
        plan(
            &doc.resources,
            &NetworkOp::CreateRouteTable {
                vpc: id(game_app::iac::author::SANDBOX_PUBLIC_SUBNET)
            }
        )
        .is_err()
    );
    // `plan` で断られた時点で `apply_network` は呼ばれない——正本も採番も無傷
    assert_eq!(alloc, before, "断ったのに採番が進んだ");
    assert_eq!(doc, snapshot, "断ったのに正本が変わった");
}

/// `NodeBinding` は作らない（docs/37 §1.2）——ノードが無い。
#[test]
fn network_parts_get_no_node_binding() {
    let (mut doc, mut alloc) = seeded();
    let bindings = iac_core::NodeBindings::default();
    let p = plan(
        &doc.resources,
        &NetworkOp::CreateRouteTable {
            vpc: id(game_app::iac::author::SANDBOX_VPC),
        },
    )
    .unwrap();
    let made = apply_network(&mut doc, &mut alloc, &p).unwrap();
    for id_ in &made {
        assert!(
            bindings.owner_of(id_).is_none(),
            "{} に対応表ができている（盤面に描かれないのに）",
            id_.as_str()
        );
    }
}

/// 操作で作った部品が、既存の表示の1本にそのまま出る（docs/37 受入3）。
#[test]
fn the_created_parts_show_up_in_the_network_panel() {
    use game_app::play::ui::network_panel::network_of;
    let (mut doc, mut alloc) = seeded();
    let p = plan(
        &doc.resources,
        &NetworkOp::CreateRouteTable {
            vpc: id(game_app::iac::author::SANDBOX_VPC),
        },
    )
    .unwrap();
    let table = apply_network(&mut doc, &mut alloc, &p).unwrap()[0].clone();
    // Public Subnet に建物を1つ置いた体で読む
    doc.resources
        .insert(id("Web"), {
            let mut r = iac_core::IaCResource::new("AWS::EC2::Instance");
            let mut bag = iac_core::cfn::PropertyBag::new();
            bag.insert(
                "SubnetId".into(),
                CfnValue::reference(game_app::iac::author::SANDBOX_PUBLIC_SUBNET).unwrap(),
            );
            r.properties = Some(bag);
            r
        })
        .unwrap();
    let view = network_of(&doc.resources, &id("Web"));
    assert!(
        view.parts.iter().any(|p| p.logical_id == table),
        "作った RouteTable が NETWORK 節に出ない: {:?}",
        view.parts
    );
}

/// Private の建物から `SandboxPublicRouteTable` へ関連付けたら `外向き: あり` になる
/// （実機で「なし」のままだった形の再現）。
#[test]
fn associating_the_private_subnet_with_the_public_table_makes_it_outbound() {
    use game_app::play::ui::network_panel::{Outbound, network_of, outbound_of};
    let (mut doc, mut alloc) = seeded();
    let private = id(game_app::iac::author::SANDBOX_PRIVATE_SUBNET);
    let table = id(game_app::iac::author::SANDBOX_PUBLIC_ROUTE_TABLE);

    let p = plan(
        &doc.resources,
        &NetworkOp::Associate {
            subnet: private.clone(),
            table: table.clone(),
        },
    )
    .expect("関連付けが断られた");
    println!("warnings: {:?}", p.warnings);
    let made = apply_network(&mut doc, &mut alloc, &p).unwrap();
    println!("作られた: {made:?}");
    for (i, r) in doc.resources.iter() {
        if r.cfn_type.contains("Association") {
            println!("  {} {:?}", i.as_str(), r.props());
        }
    }
    println!("outbound = {:?}", outbound_of(&doc.resources, &private));

    // 建物を Private に置いた体で NETWORK 節を読む
    doc.resources
        .insert(id("Web"), {
            let mut r = iac_core::IaCResource::new("AWS::EC2::Instance");
            let mut bag = iac_core::cfn::PropertyBag::new();
            bag.insert(
                "SubnetId".into(),
                CfnValue::reference(private.as_str()).unwrap(),
            );
            r.properties = Some(bag);
            r
        })
        .unwrap();
    let view = network_of(&doc.resources, &id("Web"));
    println!("view.outbound = {:?}", view.outbound);
    assert!(
        matches!(view.outbound, Outbound::Yes(_)),
        "関連付けたのに外向きにならない"
    );
}

// =============================================================================
// 確認の答えを当てる（本番の `ui::windows::network_op::settle`・docs/71 R3-2 まとまり C）
// =============================================================================

mod settle {
    use super::*;
    use game_app::dialogs::{FrontDialog, FrontWindow};
    use game_app::play::design::document::IaCState;
    use game_app::play::diagnostics::notice::{NoticeStyle, Notices, Topic};
    use game_app::play::ui::windows::network_op::{
        Answer, PendingNetworkOp, PendingOp, open, settle,
    };

    struct Asking {
        design: IaCState,
        dialog: FrontDialog,
        pending: PendingNetworkOp,
        notices: Notices,
    }

    /// 既定ネットワークの正本に、`op` の確認を開いたところ
    fn asking(op: NetworkOp, design: IaCState) -> Asking {
        let plan = plan(design.resources(), &op).expect("前提: 出せる操作");
        let mut dialog = FrontDialog::default();
        let mut pending = PendingNetworkOp::default();
        open(&mut dialog, &mut pending, PendingOp { op, plan });
        Asking {
            design,
            dialog,
            pending,
            notices: Notices::default(),
        }
    }

    fn seeded_design() -> IaCState {
        IaCState {
            document: Some(seeded().0),
            ..Default::default()
        }
    }

    fn answer(a: &mut Asking, answer: Answer) {
        settle(
            answer,
            &mut a.dialog,
            &mut a.pending,
            &mut a.design,
            &mut a.notices,
        );
    }

    fn create_table() -> NetworkOp {
        NetworkOp::CreateRouteTable {
            vpc: id(game_app::iac::author::SANDBOX_VPC),
        }
    }

    /// 答えるまで書かず、「はい」で正本へ書いて、作った名前を報せる
    #[test]
    fn only_apply_writes_and_it_says_what_it_made() {
        let mut a = asking(create_table(), seeded_design());
        let before = a.design.document.clone();
        answer(&mut a, Answer::Waiting);
        assert_eq!(a.design.document, before, "答える前に正本が変わった");
        assert!(a.pending.0.is_some());

        answer(&mut a, Answer::Apply);
        let after = a.design.document.as_ref().unwrap();
        assert_eq!(
            after.resources.len(),
            before.as_ref().unwrap().resources.len() + 1,
            "「はい」で正本に書いていない"
        );
        let notice = a.notices.get(Topic::Board).expect("手応えが無い");
        assert_eq!(notice.style, NoticeStyle::Success);
        assert!(notice.text.contains("を作りました"), "{}", notice.text);
        assert!(a.pending.0.is_none());
        assert!(!a.dialog.is_open(FrontWindow::ConfirmNetworkOp));
    }

    /// 「はい」の時点で計画し直し、成り立たなければ書かずに理由を出す
    #[test]
    fn apply_after_the_template_changed_writes_nothing_and_says_why() {
        // 消す対象の RouteTable を作っておき、その削除を訊いている間に別の道で消される
        let mut design = seeded_design();
        let table = {
            let doc = design.document.as_mut().unwrap();
            let p = plan(&doc.resources, &create_table()).unwrap();
            apply_network(doc, &mut design.allocator, &p).unwrap()[0].clone()
        };
        let mut a = asking(NetworkOp::Delete { id: table.clone() }, design);
        {
            let doc = a.design.document.as_mut().unwrap();
            let p = plan(&doc.resources, &NetworkOp::Delete { id: table }).unwrap();
            apply_network(doc, &mut a.design.allocator, &p).unwrap();
        }
        let before = a.design.document.clone();

        answer(&mut a, Answer::Apply);
        assert_eq!(a.design.document, before, "成り立たないのに正本が変わった");
        let notice = a.notices.get(Topic::Board).expect("理由を出していない");
        assert_eq!(notice.style, NoticeStyle::Failure);
        assert!(
            notice.text.contains("できなくなりました"),
            "{}",
            notice.text
        );
        assert!(a.pending.0.is_none());
    }

    /// 取消では正本も採番も動かさない
    #[test]
    fn cancelling_writes_nothing() {
        let mut a = asking(create_table(), seeded_design());
        let before = a.design.document.clone();
        let serial = a.design.allocator.next_serial();
        answer(&mut a, Answer::Cancel);
        assert_eq!(a.design.document, before);
        assert_eq!(
            a.design.allocator.next_serial(),
            serial,
            "取消で採番が進んだ"
        );
        assert!(a.pending.0.is_none());
        assert!(!a.dialog.is_open(FrontWindow::ConfirmNetworkOp));
        assert!(a.notices.get(Topic::Board).is_none());
    }
}
