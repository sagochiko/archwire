//! The reasons for every frame, place and kind archwire decides, the holes left open, and the notes.

use super::build::moved;
use super::links::attached_by;
use super::Checked;
use crate::def::{Definition, Ref, Rel};
use crate::diag::{Derived, DerivedKind, Diagnostics, Hole};
use crate::model::{Area, Model, Tier};
use crate::rules::{DerivedRole, Lang, Place, Rules, Scope, VpcReasons};

pub(crate) fn derived(rules: &Rules, lang: Lang, target: &str, id: &str, added: bool) -> Derived {
    let r = rules.rule(id);
    Derived {
        target: target.into(),
        added,
        kind: r.kind.clone(),
        rule: id.into(),
        reason: match lang {
            Lang::En => r.reason_en.clone(),
            Lang::Ja => r.reason_ja.clone(),
        },
        source: r.source.clone(),
    }
}

/// The `vpc_reasons` of the services of the parts, in the order of the service keys, so that the
/// order the parts are written in does not change them. Empty when no part's service has them.
pub(super) fn vpc_reasons<'r>(rules: &'r Rules, parts: &[&Ref]) -> Vec<&'r VpcReasons> {
    rules.services().filter(|s| parts.iter().any(|r| r.service == s.key)).filter_map(|s| s.vpc_reasons.as_ref()).collect()
}

/// The rule ids once each, constraints first and defaults after, each kind in the order given.
fn constraints_first<'a>(rules: &Rules, ids: impl IntoIterator<Item = &'a String>) -> Vec<&'a str> {
    let mut out: Vec<&str> = Vec::new();
    for id in ids {
        if !out.contains(&id.as_str()) {
            out.push(id);
        }
    }
    out.sort_by_key(|id| rules.rule(id).kind != DerivedKind::Constraint);
    out
}

/// Whether a node is inside the VPC: on its edge or in a subnet.
fn in_vpc(area: Area) -> bool {
    matches!(area, Area::VpcEdge | Area::Subnet(_))
}

/// The reasons of a model, in the order the diagram reads: the frames, the VPC, its zones and
/// subnets, each written part, then the gateways added. Then its open holes and its notes.
pub(super) fn explain(def: &Definition, rules: &Rules, model: &Model, checked: &Checked, diag: &mut Diagnostics) {
    let Checked { vpc, parts, accepted, kinds, routes, .. } = checked;
    let lang = model.lang;
    let svc = |name: &str| rules.service(name).expect("names were checked");
    let kind_of = |name: &str| model.nodes.iter().find(|n| n.part == name).and_then(|n| n.option.clone());
    // The parts drawn: a main flow to where traffic leaves the VPC is not a part.
    let drawn: Vec<&Ref> = parts.iter().copied().filter(|r| !svc(&r.service).egress).collect();
    // A target the definition did not write is something archwire added.
    let written = |target: &str| drawn.iter().any(|r| r.name == target);
    let by_role = |role: DerivedRole| {
        model.nodes.iter().filter(move |n| n.added && rules.service(&n.service).and_then(|s| s.derived_role) == Some(role))
    };

    let mut why = |target: &str, id: &str| diag.derived.push(derived(rules, lang, target, id, !written(target)));
    why("aws-cloud", "resources-inside-aws-cloud-frame");
    // The Region frame, and the Region chosen for it, when the VPC or a part is drawn inside it.
    if *vpc || model.nodes.iter().any(|n| n.area == Area::Region) {
        why("region", "resources-inside-region-frame");
        if !def.set.contains_key("region") {
            why("region", "default-region");
        }
    }
    let zones = vpc_reasons(rules, parts);
    if let Some(first) = zones.first().filter(|_| *vpc) {
        // Every part's reasons for the VPC and for its zones. The number of zones is one choice,
        // so the default for it is given once, that of the first service, and only when the
        // definition does not give the number.
        for id in constraints_first(rules, zones.iter().map(|v| &v.vpc)) {
            why("vpc", id);
        }
        let default_azs = Some(&first.default_azs).filter(|_| !def.set.contains_key("azs"));
        for id in constraints_first(rules, zones.iter().flat_map(|v| &v.az).chain(default_azs)) {
            why("az", id);
        }
        let tier = |t: Tier| model.nodes.iter().any(|n| n.area == Area::Subnet(t));
        match (tier(Tier::Public), tier(Tier::Private)) {
            (true, true) => why("subnet", "public-and-private-subnet-per-az"),
            (true, false) => why("subnet", "public-subnet-per-az"),
            (false, true) => why("subnet", "private-subnet-per-az"),
            (false, false) => {}
        }
        // A group frame, drawn with the VPC around the group's parts beside it.
        for g in rules.groups() {
            if model.nodes.iter().any(|n| n.area == Area::Region && rules.group_of(&n.service).is_some_and(|x| x.key == g.key)) {
                why(&crate::ids::group_frame_id(&g.key), &g.rule);
            }
        }
    }
    for r in &drawn {
        let s = svc(&r.service);
        let private = area_of_part(model, &r.name) == Some(Area::Subnet(Tier::Private));
        // A part a connection places in a subnet tier is explained by that connection.
        let place: Vec<String> = if let Some(rule) = attached_by(accepted, &r.name) {
            rule.from_subnet_rule.iter().chain(rule.from_copies_rule.iter()).cloned().collect()
        } else {
            match (moved(accepted, &r.name), s.place_rule.is_empty(), s.scope) {
                (Some(rule), _, _) => rule.from_rule.iter().cloned().collect(),
                (None, false, _) => s.place_rule.clone(),
                (None, true, Scope::Global) => vec!["global-service-outside-region".into()],
                (None, true, Scope::Regional) => vec!["regional-service-outside-vpc".into()],
                (None, true, Scope::Vpc) if private && s.place == Place::PerAz => vec!["compute-in-private".into()],
                (None, true, Scope::Vpc) if private && s.place == Place::WriterReader => {
                    vec!["database-in-private".into(), "aurora-writer-reader".into()]
                }
                (None, true, Scope::Outside | Scope::Vpc) => Vec::new(),
            }
        };
        for id in &place {
            why(&r.name, id);
        }
        // A part whose traffic leaves the VPC through a NAT gateway, when its service says why.
        let to_nat = |to: &str| {
            model.nodes.iter().any(|n| n.id == to && rules.service(&n.service).and_then(|s| s.derived_role) == Some(DerivedRole::EgressNat))
        };
        let from_part = |from: &str| model.nodes.iter().any(|n| n.id == from && n.part == r.name && !n.added);
        if let Some(id) = s.nat_rule.as_ref().filter(|_| model.edges.iter().any(|e| from_part(&e.from) && to_nat(&e.to))) {
            why(&r.name, id);
        }
        // A part whose kind or service allows only one route from a private subnet, which a line to it takes.
        if let Some(rule) = routes.iter().filter(|x| x.link.to.name == r.name && x.only().is_some()).find_map(|x| x.rule.as_deref()) {
            why(&r.name, rule);
        }
        let Some(kind) = kind_of(&r.name) else { continue };
        let mut given: Vec<&str> = Vec::new();
        for (_, rule) in accepted.iter().filter(|(l, _)| l.to.name == r.name) {
            let Some(note) = rule.to_kind.get(&kind) else { continue };
            if !given.contains(&note.rule.as_str()) {
                given.push(&note.rule);
                why(&r.name, &note.rule);
            }
        }
    }
    // The entry gateway: for traffic coming in from outside the VPC, else for traffic leaving it.
    for g in by_role(DerivedRole::EntryGateway) {
        let from_outside = model.edges.iter().any(|e| {
            e.to == g.id && model.nodes.iter().any(|n| n.id == e.from && matches!(n.area, Area::Outside | Area::Cloud))
        });
        why(&g.id, if from_outside { "internet-facing-alb-in-vpc-with-igw" } else { "private-egress-through-nat" });
    }
    let nats: Vec<_> = by_role(DerivedRole::EgressNat).collect();
    for n in &nats {
        why(&n.id, "private-egress-through-nat");
        why(&n.id, "nat-device-is-nat-gateway");
    }
    if let Some(n) = nats.first().filter(|_| !def.set.contains_key("nat")) {
        why(&n.part, "nat-per-az");
    }

    let answered = |id: &String| def.choose.contains_key(id);
    for (id, r) in kinds.iter().filter(|(id, _)| !answered(id)) {
        diag.holes.push(Hole {
            hole: id.clone(),
            at: r.at.clone(),
            need: rules.text("need.kind", lang).replace("{part}", &r.name),
            choices: svc(&r.service).options.keys().cloned().collect(),
        });
    }
    for r in routes.iter().filter(|r| r.only().is_none() && !answered(&r.id)) {
        let l = r.link;
        diag.holes.push(Hole {
            hole: r.id.clone(),
            at: l.at.clone(),
            need: rules.text("need.route", lang).replace("{from}", &l.from.name).replace("{to}", &l.to.name),
            choices: r.choices.clone(),
        });
    }

    let aux_from_vpc = accepted.iter().any(|(l, _)| l.rel == Rel::Aux && area_of_part(model, &l.from.name).is_some_and(in_vpc));
    if aux_from_vpc {
        diag.notes.push(rules.text("note.aux_not_routed", lang));
    }
    if routes.iter().any(|r| r.taken(def) == Some("endpoint")) {
        diag.notes.push(rules.text("note.endpoint_not_drawn", lang));
    }
}

/// The area of a written part: that of its nodes, which its copies share.
fn area_of_part(model: &Model, part: &str) -> Option<Area> {
    model.nodes.iter().find(|n| n.part == part && !n.added).map(|n| n.area)
}
