//! 一覧の行に出す建物の呼び名を組む1か所（docs/50 §3.1）。
//!
//! 警報は型だけ（`ec2 t3.micro`）、処理能力の総覧は論理IDだけ（`Instance1`）と、どちらも
//! 「押すとその建物を選ぶ」行なのに同じ建物が別の名前で出ていたので、ここへ寄せた。
//!
//! インスペクタは対象外——選んだ1棟の詳細なので、表示名を主にする（`Amazon EC2（Instance2）`）。
//! ここが担うのは「並んだ行の中から目当ての1つを見つける」形だけ。

use iac_core::NodeBindings;
use sim_core::{Graph, NodeId};

/// 一覧の行に出す建物の呼び名。
///
/// | 正本に結ばれている | `Instance1（ec2 t3.micro）`——探すのは論理IDなので先に出す |
/// |---|---|
/// | 結ばれていない | `ec2 t3.micro` |
/// | 盤面に居ない | `node3（盤面にありません）`——観測は直前の tick のもので、その後に撤去されうる |
pub fn building(graph: &Graph, bindings: &NodeBindings, id: NodeId) -> String {
    let Some(n) = graph.node(id) else {
        return format!("node{}（盤面にありません）", id.0);
    };
    let kind = format!("{} {}", n.service.service, n.service.variant);
    match bindings.resources_of(id).first() {
        Some(logical) => format!("{logical}（{kind}）"),
        None => kind,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim_core::ServiceRef;

    fn one(service: &str, variant: &str) -> (Graph, NodeId) {
        let mut g = Graph::new();
        let id = g.add_node(ServiceRef::new(service, variant));
        (g, id)
    }

    #[test]
    fn a_bound_building_leads_with_its_logical_id() {
        let (g, id) = one("ec2", "t3.micro");
        let mut b = NodeBindings::default();
        b.bind(id, vec![iac_core::LogicalId::parse("Instance1").unwrap()])
            .unwrap();
        assert_eq!(building(&g, &b, id), "Instance1（ec2 t3.micro）");
    }

    #[test]
    fn an_unbound_building_still_says_what_it_is() {
        let (g, id) = one("rds", "db.t3.micro");
        assert_eq!(
            building(&g, &NodeBindings::default(), id),
            "rds db.t3.micro"
        );
    }

    #[test]
    fn a_building_that_left_the_board_says_so() {
        let (g, _) = one("ec2", "t3.micro");
        let gone = building(&g, &NodeBindings::default(), NodeId(99));
        assert!(gone.contains("盤面にありません"), "{gone}");
    }
}
