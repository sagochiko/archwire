//! Knowledge data: services, rules and labels, loaded from TOML.
//! Every rule of kind `constraint` must carry the URL of the AWS documentation that states it.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::def::Rel;
use crate::diag::{DerivedKind, Problem};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope { Outside, Global, Regional, Vpc }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Subnet { Public, Private }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place { Single, Gateway, Span, PerAz, WriterReader, PrimaryStandby }

/// How many copies follow the first one of a place drawn with roles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Followers {
    /// One in each zone after the first, unless `set.readers` gives fewer.
    Readers,
    /// One, in the second zone.
    One,
}

/// The roles of the copies of a part in the private subnets: the copy in the first zone has the
/// role `first`, the copies after it the role `rest`. `rest_takes_lines` says whether the lines
/// written to and from the part also join the copies after the first; when it is false they join
/// the first copy only, and the rest are joined by the line inference adds between the roles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZoneRoles {
    pub first: &'static str,
    pub rest: &'static str,
    pub followers: Followers,
    pub rest_takes_lines: bool,
}

impl Place {
    /// The roles of the copies of a place drawn with roles, or None for the others.
    pub fn zone_roles(self) -> Option<ZoneRoles> {
        match self {
            Place::WriterReader => Some(ZoneRoles { first: "writer", rest: "reader", followers: Followers::Readers, rest_takes_lines: true }),
            Place::PrimaryStandby => Some(ZoneRoles { first: "primary", rest: "standby", followers: Followers::One, rest_takes_lines: false }),
            Place::Single | Place::Gateway | Place::Span | Place::PerAz => None,
        }
    }
}

/// One rule id or a list of them, read as a list.
fn one_or_more<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMore {
        One(String),
        More(Vec<String>),
    }
    Ok(match OneOrMore::deserialize(d)? {
        OneOrMore::One(id) => vec![id],
        OneOrMore::More(ids) => ids,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang { En, Ja }

/// The part a derived service plays where traffic enters or leaves the VPC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DerivedRole { EntryGateway, EgressNat }

impl DerivedRole {
    /// The name the rules data writes the role with.
    pub fn name(self) -> &'static str {
        match self {
            DerivedRole::EntryGateway => "entry_gateway",
            DerivedRole::EgressNat => "egress_nat",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IconKind { Service, Resource }

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceOption {
    pub shape: String,
    pub label: String,
    /// The routes a main flow from a private subnet to a part of this kind may take, in place of
    /// those of the service; see `Service::routes`.
    #[serde(default)]
    pub routes: Option<Vec<String>>,
    /// The rule that says why `routes` leaves out a route.
    #[serde(default)]
    pub route_rule: Option<String>,
}

/// The ways a main flow from a private subnet to a Regional part outside the VPC can leave the
/// VPC, in the order a route hole offers them.
pub const ROUTE_CHOICES: [&str; 2] = ["endpoint", "nat"];

/// `label` is either a proper name ("Amazon S3") or a key of labels.toml; resolve it with `Rules::text`.
/// `derived_only` services are added by inference only and may not be written in a definition.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Service {
    pub key: String,
    pub scope: Scope,
    #[serde(default)]
    pub subnet: Option<Subnet>,
    pub place: Place,
    pub icon: IconKind,
    pub shape: String,
    pub color: String,
    pub label: String,
    #[serde(default)]
    pub options: BTreeMap<String, ServiceOption>,
    #[serde(default)]
    pub derived_only: bool,
    /// A part of this service written without a kind is a hole.
    #[serde(default)]
    pub kind_hole: bool,
    /// Main flows start here: every main flow must be reachable from a part of such a service.
    #[serde(default)]
    pub origin: bool,
    /// The rules, in order, that give the reasons for where the part is drawn, written as one id
    /// or a list; without them the scope and the place decide.
    #[serde(default, deserialize_with = "one_or_more")]
    pub place_rule: Vec<String>,
    /// For a service inference adds: the part it plays at the VPC's edge.
    #[serde(default)]
    pub derived_role: Option<DerivedRole>,
    /// A main flow to this service is traffic leaving the VPC to the internet; it is not drawn as a part.
    #[serde(default)]
    pub egress: bool,
    /// The reasons the VPC and its zones get when this part is the first in the definition that has them.
    #[serde(default)]
    pub vpc_reasons: Option<VpcReasons>,
    /// The reason a part of this service gets when its traffic leaves the VPC through a NAT gateway.
    #[serde(default)]
    pub nat_rule: Option<String>,
    /// The group, a key of the `[[group]]` entries, whose frame holds the parts of this service
    /// when the diagram has a VPC.
    #[serde(default)]
    pub group: Option<String>,
    /// The routes a main flow from a private subnet to a part of this service may take, a part of
    /// `ROUTE_CHOICES` in its order; all of them when not given. A kind may give its own.
    #[serde(default)]
    pub routes: Option<Vec<String>>,
    /// The rule that says why `routes` leaves out a route; required when it does.
    #[serde(default)]
    pub route_rule: Option<String>,
}

impl Service {
    /// The routes a main flow from a private subnet to a part of this service, of the kind
    /// `option` when it has one, may take, and the rule that says why a route is left out: those
    /// of the kind when it gives them, else those of the service, else every route and no rule.
    pub fn routes(&self, option: Option<&str>) -> (Vec<String>, Option<&str>) {
        let kind = option.and_then(|o| self.options.get(o)).filter(|o| o.routes.is_some());
        let (routes, rule) = match kind {
            Some(o) => (o.routes.as_ref(), o.route_rule.as_deref()),
            None => (self.routes.as_ref(), self.route_rule.as_deref()),
        };
        match routes {
            Some(r) => (r.clone(), rule),
            None => (ROUTE_CHOICES.iter().map(|c| c.to_string()).collect(), None),
        }
    }
}

/// Problems with the routes a service or one of its kinds gives, reported at `at`: a route not in
/// `ROUTE_CHOICES`, out of its order or given twice, none at all, a route left out without a rule
/// that says why, a rule without routes, and a rule not in rules.toml.
fn check_routes(at: &str, routes: Option<&Vec<String>>, rule: Option<&String>, rule_map: &BTreeMap<String, Rule>, problems: &mut Vec<Problem>) {
    if let Some(routes) = routes {
        let places: Vec<Option<usize>> = routes.iter().map(|r| ROUTE_CHOICES.iter().position(|c| c == r)).collect();
        let in_order = places.windows(2).all(|w| matches!((w[0], w[1]), (Some(a), Some(b)) if a < b));
        if routes.is_empty() || places.contains(&None) || !in_order {
            let allowed = ROUTE_CHOICES.join("`, `");
            problems.push(problem("SERVICE_BAD_ROUTES", at, format!("`routes` must name one or more of `{allowed}`, once each and in that order")));
        } else if routes.len() < ROUTE_CHOICES.len() && rule.is_none() {
            problems.push(problem("SERVICE_ROUTES_NO_RULE", at, "`routes` that leave out a route need `route_rule`".into()));
        }
    } else if rule.is_some() {
        problems.push(problem("SERVICE_ROUTE_RULE_WITHOUT_ROUTES", at, "`route_rule` needs `routes`".into()));
    }
    if let Some(id) = rule.filter(|id| !rule_map.contains_key(*id)) {
        problems.push(problem("SERVICE_UNKNOWN_RULE", at, format!("route_rule `{id}` is not in rules.toml")));
    }
}

/// Parts drawn together in one frame inside the Region when the diagram has a VPC: the frame's
/// name (a key of labels.toml) and the rule that gives the frame its reason.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub key: String,
    pub label: String,
    pub rule: String,
}

/// Rule ids: why a VPC is drawn, why it has its zones, and why it has the default number of them.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VpcReasons {
    pub vpc: String,
    pub az: Vec<String>,
    pub default_azs: String,
}

/// The roles a line inference adds may join.
const DERIVED_ROLES: [&str; 7] = ["private", "egress_nat", "entry_gateway", "writer", "reader", "primary", "standby"];

/// The roles a connection may give a label for, per role of its `to` part.
const TO_ROLES: [&str; 2] = ["writer", "reader"];

/// A line between parts inference adds: `from` and `to` are roles ("private", "egress_nat", "entry_gateway", "writer", "reader", "primary", "standby").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DerivedLink {
    pub from: String,
    pub to: String,
    pub rel: Rel,
    /// A key of labels.toml.
    pub label: String,
}

/// The label and the reason a connection gets when its target has a given kind.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KindNote {
    pub label: String,
    pub rule: String,
}

/// One accepted connection between two services, from links.toml.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkRule {
    pub from: String,
    pub to: String,
    pub rel: Rel,
    /// A key of labels.toml, also used while the kind of `to` is not decided.
    pub label: String,
    /// Per kind of `to`: the label of the connection and the reason given to `to`.
    pub to_kind: BTreeMap<String, KindNote>,
    /// How many `from` parts one `to` part may have, and the rule that says so.
    pub max_from: Option<usize>,
    pub max_rule: Option<String>,
    /// The Region the `from` part lives in, and the rule that places it there.
    pub from_region: Option<String>,
    pub from_rule: Option<String>,
    /// With this connection the `from` part takes this scope (and so its frame) instead of its
    /// service's, with `from_rule` saying why. Only `regional` and `global` may be written.
    pub from_scope: Option<Scope>,
    /// Per role of `to` ("writer", "reader"): the label key of the connection.
    pub to_role: BTreeMap<String, String>,
    /// With this connection the `from` part is placed in this subnet tier of the VPC, one copy per zone,
    /// with `from_subnet_rule` giving why it is in the VPC and `from_copies_rule` why there is one per zone.
    pub from_subnet: Option<Subnet>,
    pub from_subnet_rule: Option<String>,
    pub from_copies_rule: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub id: String,
    pub kind: DerivedKind,
    pub source: Option<String>,
    pub reason_en: String,
    pub reason_ja: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ServicesFile {
    #[serde(default)]
    service: Vec<Service>,
    #[serde(default)]
    group: Vec<Group>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleRaw {
    id: String,
    kind: String,
    #[serde(default)]
    source: Option<String>,
    reason_en: String,
    reason_ja: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RulesFile {
    version: String,
    #[serde(default)]
    rule: Vec<RuleRaw>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkRaw {
    from: String,
    to: String,
    rel: String,
    label: String,
    #[serde(default)]
    to_kind: BTreeMap<String, KindNote>,
    #[serde(default)]
    max_from: Option<usize>,
    #[serde(default)]
    max_rule: Option<String>,
    #[serde(default)]
    from_region: Option<String>,
    #[serde(default)]
    from_rule: Option<String>,
    #[serde(default)]
    from_scope: Option<Scope>,
    #[serde(default)]
    to_role: BTreeMap<String, String>,
    #[serde(default)]
    from_subnet: Option<Subnet>,
    #[serde(default)]
    from_subnet_rule: Option<String>,
    #[serde(default)]
    from_copies_rule: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DerivedLinkRaw {
    from: String,
    to: String,
    rel: String,
    label: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LinksFile {
    #[serde(default)]
    link: Vec<LinkRaw>,
    #[serde(default)]
    derived_link: Vec<DerivedLinkRaw>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LabelRaw {
    en: String,
    ja: String,
}

pub struct Rules {
    pub version: String,
    services: BTreeMap<String, Service>,
    rules: BTreeMap<String, Rule>,
    labels: BTreeMap<String, LabelRaw>,
    links: Vec<LinkRule>,
    derived_links: Vec<DerivedLink>,
    groups: Vec<Group>,
}

fn problem(code: &str, at: &str, message: String) -> Problem {
    Problem { code: code.into(), at: Some(at.into()), message, ..Default::default() }
}

impl Rules {
    pub fn builtin() -> Rules {
        Rules::load(
            include_str!("../../../rules/aws/services.toml"),
            include_str!("../../../rules/aws/rules.toml"),
            include_str!("../../../rules/aws/labels.toml"),
            include_str!("../../../rules/aws/links.toml"),
        )
        .unwrap_or_else(|e| panic!("built-in rules are invalid: {e:?}"))
    }

    /// Empty `services`, `labels` or `links` are accepted; `rules` is always validated.
    pub fn load(services: &str, rules: &str, labels: &str, links: &str) -> Result<Rules, Vec<Problem>> {
        let mut problems = Vec::new();

        let (services, groups) = match toml::from_str::<ServicesFile>(services) {
            Ok(f) => (f.service, f.group),
            Err(e) => {
                problems.push(problem("SERVICES_PARSE", "services.toml", e.to_string()));
                (Vec::new(), Vec::new())
            }
        };
        let labels = match toml::from_str::<BTreeMap<String, LabelRaw>>(labels) {
            Ok(m) => m,
            Err(e) => {
                problems.push(problem("LABELS_PARSE", "labels.toml", e.to_string()));
                BTreeMap::new()
            }
        };
        let (version, raw_rules) = match toml::from_str::<RulesFile>(rules) {
            Ok(f) => (f.version, f.rule),
            Err(e) => {
                problems.push(problem("RULES_PARSE", "rules.toml", e.to_string()));
                (String::new(), Vec::new())
            }
        };

        let mut rule_map = BTreeMap::new();
        for r in raw_rules {
            let kind = match r.kind.as_str() {
                "constraint" => DerivedKind::Constraint,
                "default" => DerivedKind::Default,
                other => {
                    problems.push(problem("RULE_BAD_KIND", &r.id, format!("unknown rule kind `{other}`")));
                    continue;
                }
            };
            if kind == DerivedKind::Constraint && r.source.as_deref().is_none_or(|s| s.trim().is_empty()) {
                problems.push(problem(
                    "RULE_WITHOUT_SOURCE",
                    &r.id,
                    "a constraint rule must have the URL of the AWS documentation that states it".into(),
                ));
            }
            let id = r.id.clone();
            let rule = Rule { id: r.id, kind, source: r.source, reason_en: r.reason_en, reason_ja: r.reason_ja };
            if rule_map.insert(id.clone(), rule).is_some() {
                problems.push(problem("RULE_DUPLICATE", &id, "duplicate rule id".into()));
            }
        }

        let mut service_map = BTreeMap::new();
        for s in services {
            let key = s.key.clone();
            if service_map.insert(key.clone(), s).is_some() {
                problems.push(problem("SERVICE_DUPLICATE", &key, "duplicate service key".into()));
            }
        }

        for s in service_map.values() {
            let named = s
                .place_rule
                .iter()
                .map(|id| ("place_rule", id))
                .chain(s.nat_rule.iter().map(|id| ("nat_rule", id)))
                .chain(s.vpc_reasons.iter().flat_map(|v| {
                    std::iter::once(&v.vpc).chain(v.az.iter()).chain(std::iter::once(&v.default_azs)).map(|id| ("vpc_reasons", id))
                }));
            for (field, id) in named.filter(|(_, id)| !rule_map.contains_key(*id)) {
                problems.push(problem("SERVICE_UNKNOWN_RULE", &s.key, format!("{field} `{id}` is not in rules.toml")));
            }
            // A part in the VPC is drawn in a subnet tier unless it is a gateway on the VPC's edge.
            let in_vpc = s.scope == Scope::Vpc;
            if in_vpc && s.place != Place::Gateway && s.subnet.is_none() {
                problems.push(problem("SERVICE_NO_SUBNET", &s.key, "a VPC service that is not a gateway needs `subnet`".into()));
            }
            if !in_vpc && s.subnet.is_some() {
                problems.push(problem("SERVICE_SUBNET_OUTSIDE_VPC", &s.key, "only a VPC service may have `subnet`".into()));
            }
            // A definition whose only part in the VPC is this service draws the VPC and its zones,
            // which are added frames and need a reason. The parts only inference adds never are.
            if in_vpc && !s.derived_only && s.vpc_reasons.is_none() {
                problems.push(problem("SERVICE_NO_VPC_REASONS", &s.key, "a VPC service that a definition can write needs `vpc_reasons`".into()));
            }
            if !in_vpc && s.vpc_reasons.is_some() {
                problems.push(problem("SERVICE_VPC_REASONS_OUTSIDE_VPC", &s.key, "only a VPC service may have `vpc_reasons`".into()));
            }
            // The zones are frames archwire adds, and every one needs a reason, also when the
            // definition gives their number and the default's reason is not used.
            if s.vpc_reasons.as_ref().is_some_and(|v| v.az.is_empty()) {
                problems.push(problem("SERVICE_VPC_REASONS_NO_AZ", &s.key, "`vpc_reasons.az` must name at least one rule".into()));
            }
            check_routes(&s.key, s.routes.as_ref(), s.route_rule.as_ref(), &rule_map, &mut problems);
            for (kind, o) in &s.options {
                let at = format!("{}({kind})", s.key);
                check_routes(&at, o.routes.as_ref(), o.route_rule.as_ref(), &rule_map, &mut problems);
                // Routes are looked up by the kind the definition writes, not by one answered in
                // `choose`, so a service whose kind is a hole cannot narrow them per kind.
                if s.kind_hole && (o.routes.is_some() || o.route_rule.is_some()) {
                    problems.push(problem("SERVICE_ROUTES_ON_KIND_HOLE", &at, "a kind of a service with `kind_hole` cannot have `routes` or `route_rule`".into()));
                }
            }
            if let Some(g) = &s.group {
                if !groups.iter().any(|x| &x.key == g) {
                    problems.push(problem("SERVICE_UNKNOWN_GROUP", &s.key, format!("group `{g}` is not a `[[group]]` in services.toml")));
                }
                if s.scope != Scope::Regional {
                    problems.push(problem("SERVICE_GROUP_OUTSIDE_REGION", &s.key, "only a regional service may have `group`".into()));
                }
            }
        }
        // A group names its frame and the reason the frame is drawn.
        for (k, g) in groups.iter().enumerate() {
            if groups[..k].iter().any(|x| x.key == g.key) {
                problems.push(problem("GROUP_DUPLICATE", &g.key, "duplicate group key".into()));
            }
            if !labels.contains_key(&g.label) {
                problems.push(problem("GROUP_UNKNOWN_LABEL", &g.key, format!("label `{}` is not in labels.toml", g.label)));
            }
            if !rule_map.contains_key(&g.rule) {
                problems.push(problem("GROUP_UNKNOWN_RULE", &g.key, format!("rule `{}` is not in rules.toml", g.rule)));
            }
        }
        // Inference finds the part it adds by its role, so a role names one service.
        let mut roles: Vec<(DerivedRole, &str)> = Vec::new();
        for s in service_map.values() {
            let Some(role) = s.derived_role else { continue };
            match roles.iter().find(|(r, _)| *r == role) {
                Some((_, first)) => problems.push(problem(
                    "SERVICE_DUPLICATE_ROLE",
                    &s.key,
                    format!("`derived_role = \"{}\"` is already on `{first}`", role.name()),
                )),
                None => roles.push((role, &s.key)),
            }
        }

        let (raw_links, raw_derived) = match toml::from_str::<LinksFile>(links) {
            Ok(f) => (f.link, f.derived_link),
            Err(e) => {
                problems.push(problem("LINKS_PARSE", "links.toml", e.to_string()));
                (Vec::new(), Vec::new())
            }
        };
        let link_list = check_links(raw_links, &service_map, &rule_map, &labels, &mut problems);
        let derived_links = check_derived_links(raw_derived, &labels, &mut problems);

        if !problems.is_empty() {
            return Err(problems);
        }
        Ok(Rules { version, services: service_map, rules: rule_map, labels, links: link_list, derived_links, groups })
    }

    /// The groups, in the order services.toml lists them.
    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    /// The group of a service, if it has one.
    pub fn group_of(&self, service: &str) -> Option<&Group> {
        let key = self.service(service)?.group.as_ref()?;
        self.groups.iter().find(|g| &g.key == key)
    }

    pub fn service(&self, key: &str) -> Option<&Service> {
        self.services.get(key)
    }

    /// Keys in lexicographic order.
    pub fn service_keys(&self) -> Vec<String> {
        self.services.keys().cloned().collect()
    }

    /// The services, in the order of their keys.
    pub fn services(&self) -> impl Iterator<Item = &Service> {
        self.services.values()
    }

    /// The accepted connections, in the order links.toml lists them.
    pub fn links(&self) -> &[LinkRule] {
        &self.links
    }

    /// Panics on an unknown id: that is a bug in the program, not in the input.
    pub fn rule(&self, id: &str) -> &Rule {
        self.rules.get(id).unwrap_or_else(|| panic!("unknown rule id `{id}`"))
    }

    /// RULE_MISSING for every id that rules.toml does not have. Inference calls this with the ids
    /// its code names, before it uses any of them, so missing data is an error instead of a panic.
    pub fn require(&self, ids: &[&str]) -> Vec<Problem> {
        ids.iter()
            .filter(|id| !self.rules.contains_key(**id))
            .map(|id| problem("RULE_MISSING", id, format!("rule `{id}` is not in rules.toml")))
            .collect()
    }

    /// The accepted connection from one service to another, if there is one.
    pub fn link(&self, from_service: &str, to_service: &str, rel: Rel) -> Option<&LinkRule> {
        self.links.iter().find(|l| l.from == from_service && l.to == to_service && l.rel == rel)
    }

    /// The line inference adds from a part of one role to a part of another, if there is one.
    pub fn derived_link(&self, from_role: &str, to_role: &str) -> Option<&DerivedLink> {
        self.derived_links.iter().find(|l| l.from == from_role && l.to == to_role)
    }

    /// Whether labels.toml has this key.
    pub fn has_text(&self, key: &str) -> bool {
        self.labels.contains_key(key)
    }

    /// A word from labels.toml; an unknown key comes back unchanged.
    pub fn text(&self, key: &str, lang: Lang) -> String {
        match self.labels.get(key) {
            Some(l) => match lang {
                Lang::En => l.en.clone(),
                Lang::Ja => l.ja.clone(),
            },
            None => key.to_string(),
        }
    }
}

/// Every name a link uses must exist in the other files, and each pair and relation is listed once.
fn parse_rel(rel: &str, at: &str, problems: &mut Vec<Problem>) -> Option<Rel> {
    match rel {
        "main" => Some(Rel::Main),
        "aux" => Some(Rel::Aux),
        "assoc" => Some(Rel::Assoc),
        other => {
            problems.push(problem("LINK_BAD_REL", at, format!("unknown relation `{other}`; use main, aux or assoc")));
            None
        }
    }
}

fn check_links(
    raw: Vec<LinkRaw>,
    services: &BTreeMap<String, Service>,
    rules: &BTreeMap<String, Rule>,
    labels: &BTreeMap<String, LabelRaw>,
    problems: &mut Vec<Problem>,
) -> Vec<LinkRule> {
    let mut links: Vec<LinkRule> = Vec::new();
    for l in raw {
        let at = format!("{} {} {}", l.from, l.rel, l.to);
        let before = problems.len();
        for key in [&l.from, &l.to] {
            if !services.contains_key(key) {
                problems.push(problem("LINK_UNKNOWN_SERVICE", &at, format!("unknown service `{key}`")));
            }
        }
        let rel = parse_rel(&l.rel, &at, problems);
        for label in std::iter::once(&l.label).chain(l.to_kind.values().map(|k| &k.label)).chain(l.to_role.values()) {
            if !labels.contains_key(label) {
                problems.push(problem("LINK_UNKNOWN_LABEL", &at, format!("label `{label}` is not in labels.toml")));
            }
        }
        if let Some(to) = services.get(&l.to) {
            for kind in l.to_kind.keys().filter(|k| !to.options.contains_key(*k)) {
                problems.push(problem("LINK_UNKNOWN_KIND", &at, format!("`{}` has no kind `{kind}`", l.to)));
            }
        }
        for role in l.to_role.keys().filter(|r| !TO_ROLES.contains(&r.as_str())) {
            problems.push(problem("LINK_BAD_ROLE", &at, format!("unknown role `{role}` in `to_role`; use writer or reader")));
        }
        let named = l
            .to_kind
            .values()
            .map(|k| &k.rule)
            .chain(l.max_rule.iter())
            .chain(l.from_rule.iter())
            .chain(l.from_subnet_rule.iter())
            .chain(l.from_copies_rule.iter());
        for rule in named {
            if !rules.contains_key(rule) {
                problems.push(problem("LINK_UNKNOWN_RULE", &at, format!("rule `{rule}` is not in rules.toml")));
            }
        }
        if let Some(rel) = rel {
            if links.iter().any(|k| k.from == l.from && k.to == l.to && k.rel == rel) {
                problems.push(problem("LINK_DUPLICATE", &at, "the same pair and relation is listed twice".into()));
            }
        }
        let moves = l.from_region.is_some() || l.from_scope.is_some();
        if l.max_from.is_some() != l.max_rule.is_some() || moves != l.from_rule.is_some() {
            problems.push(problem(
                "LINK_BAD_LIMIT",
                &at,
                "`max_from` needs `max_rule`, and `from_region` or `from_scope` needs `from_rule`, and the other way round".into(),
            ));
        }
        // A connection puts its `from` part in the VPC with `from_subnet`, never with its scope.
        if matches!(l.from_scope, Some(Scope::Vpc | Scope::Outside)) {
            problems.push(problem("LINK_BAD_SCOPE", &at, "`from_scope` may be `regional` or `global`; a part goes into the VPC with `from_subnet`".into()));
        }
        if l.from_scope.is_some() && l.from_subnet.is_some() {
            problems.push(problem("LINK_BAD_SCOPE", &at, "`from_scope` and `from_subnet` are not written together".into()));
        }
        let tier = [l.from_subnet.is_some(), l.from_subnet_rule.is_some(), l.from_copies_rule.is_some()];
        if tier.contains(&true) && tier.contains(&false) {
            problems.push(problem(
                "LINK_BAD_LIMIT",
                &at,
                "`from_subnet`, `from_subnet_rule` and `from_copies_rule` are written together or not at all".into(),
            ));
        }
        // The label of a line is chosen by the kind of `to` or by its role, never both.
        if !l.to_kind.is_empty() && !l.to_role.is_empty() {
            problems.push(problem("LINK_KIND_AND_ROLE", &at, "`to_kind` and `to_role` are not written together".into()));
        }
        if l.from_subnet.is_some() && services.get(&l.to).is_some_and(|to| to.scope != Scope::Vpc) {
            problems.push(problem("LINK_SUBNET_WITHOUT_VPC", &at, format!("`from_subnet` needs `{}` to be a VPC service", l.to)));
        }
        if let (Some(rel), true) = (rel, problems.len() == before) {
            links.push(LinkRule {
                from: l.from,
                to: l.to,
                rel,
                label: l.label,
                to_kind: l.to_kind,
                max_from: l.max_from,
                max_rule: l.max_rule,
                from_region: l.from_region,
                from_rule: l.from_rule,
                from_scope: l.from_scope,
                to_role: l.to_role,
                from_subnet: l.from_subnet,
                from_subnet_rule: l.from_subnet_rule,
                from_copies_rule: l.from_copies_rule,
            });
        }
    }
    links
}

/// Every line inference adds joins two known roles, is listed once per pair and has a known label.
fn check_derived_links(raw: Vec<DerivedLinkRaw>, labels: &BTreeMap<String, LabelRaw>, problems: &mut Vec<Problem>) -> Vec<DerivedLink> {
    let mut links: Vec<DerivedLink> = Vec::new();
    for l in raw {
        let at = format!("derived_link {} {} {}", l.from, l.rel, l.to);
        let before = problems.len();
        for role in [&l.from, &l.to].into_iter().filter(|r| !DERIVED_ROLES.contains(&r.as_str())) {
            let allowed = DERIVED_ROLES.join(", ");
            problems.push(problem("DERIVED_LINK_BAD_ROLE", &at, format!("unknown role `{role}`; use one of {allowed}")));
        }
        let rel = parse_rel(&l.rel, &at, problems);
        if !labels.contains_key(&l.label) {
            problems.push(problem("LINK_UNKNOWN_LABEL", &at, format!("label `{}` is not in labels.toml", l.label)));
        }
        if links.iter().any(|k| k.from == l.from && k.to == l.to) {
            problems.push(problem("DERIVED_LINK_DUPLICATE", &at, "the same pair of roles is listed twice".into()));
        }
        if let (Some(rel), true) = (rel, problems.len() == before) {
            links.push(DerivedLink { from: l.from, to: l.to, rel, label: l.label });
        }
    }
    links
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_has_the_v01_services() {
        let r = Rules::builtin();
        assert_eq!(
            r.service_keys(),
            [
                "acm", "alb", "apigateway", "athena", "aurora", "bedrock", "bedrockagent", "bedrockkb", "cloudfront", "cloudtrail", "cloudwatch", "codebuild", "codedeploy",
                "codepipeline", "cognito", "config", "dynamodb", "ec2", "ecr", "ecs", "eks", "eventbridge", "firehose", "glue", "gluecrawler", "gluejob", "guardduty", "igw",
                "inspector", "internet", "kms", "lambda", "nat", "opensearch", "rds", "route53", "s3",
                "secretsmanager", "securityhub", "securitylake", "sns", "sqs", "ssm", "stepfunctions", "user", "waf",
            ]
        );
        let alb = r.service("alb").unwrap();
        assert_eq!((alb.scope, alb.subnet, alb.place), (Scope::Vpc, Some(Subnet::Public), Place::Span));
        assert_eq!(r.service("ecs").unwrap().options["fargate"].shape, "fargate");
        let aurora = r.service("aurora").unwrap();
        assert_eq!(aurora.options.keys().collect::<Vec<_>>(), ["mysql", "postgresql"]);
        for (kind, label) in [("mysql", "Amazon Aurora MySQL"), ("postgresql", "Amazon Aurora PostgreSQL")] {
            assert_eq!((aurora.options[kind].shape.as_str(), aurora.options[kind].label.as_str()), ("aurora", label));
        }
        assert!(!aurora.kind_hole);
        assert_eq!(r.text("public_subnet", Lang::Ja), "パブリックサブネット");
        assert_eq!(r.text("public_subnet", Lang::En), "Public subnet");
        assert!(!r.version.is_empty());
    }

    #[test]
    fn every_constraint_rule_has_an_https_source() {
        let r = Rules::builtin();
        for id in ["cloudfront-certificate-in-us-east-1","load-balancer-in-vpc","alb-spans-two-azs","internet-facing-alb-in-vpc-with-igw","private-egress-through-nat","cognito-user-pool-in-one-region","one-web-acl-per-resource","alb-certificate-in-load-balancer-region","regional-web-acl-in-resource-region"] {
            let rule = r.rule(id);
            assert_eq!(rule.kind, DerivedKind::Constraint);
            assert!(rule.source.as_deref().unwrap().starts_with("https://docs.aws.amazon.com/"), "{id}");
        }
    }

    // Fails if the global placement is made a constraint again or loses its source.
    #[test]
    fn global_placement_is_a_default_with_its_source() {
        let r = Rules::builtin();
        let rule = r.rule("global-service-outside-region");
        assert_eq!(rule.kind, DerivedKind::Default);
        assert_eq!(rule.source.as_deref(), Some("https://docs.aws.amazon.com/whitepapers/latest/aws-fault-isolation-boundaries/global-services.html"));
    }

    const NAT_DEVICES: &str = "https://docs.aws.amazon.com/vpc/latest/userguide/vpc-nat.html";

    // Fails if the constraint on the route through NAT names one kind of NAT device, says more than
    // that resources can connect through one, or cites another page.
    #[test]
    fn the_nat_route_reason_names_no_device() {
        let rule = Rules::builtin().rule("private-egress-through-nat").clone();
        assert_eq!(rule.kind, DerivedKind::Constraint);
        assert_eq!(rule.source.as_deref(), Some(NAT_DEVICES));
        for word in ["NAT device", "IPv4"] {
            assert!(rule.reason_en.contains(word), "{word}: {}", rule.reason_en);
        }
        for word in ["NAT gateway", "NAT Gateway", "must", "require"] {
            assert!(!rule.reason_en.contains(word), "{word}: {}", rule.reason_en);
        }
        assert!(rule.reason_ja.contains("NAT デバイス"), "{}", rule.reason_ja);
        for word in ["NAT ゲートウェイ", "NAT Gateway", "必須", "要る"] {
            assert!(!rule.reason_ja.contains(word), "{word}: {}", rule.reason_ja);
        }
    }

    // Fails if drawing a NAT gateway is made a constraint, or the choice loses its source.
    #[test]
    fn the_nat_device_choice_is_a_default_with_its_source() {
        let rule = Rules::builtin().rule("nat-device-is-nat-gateway").clone();
        assert_eq!(rule.kind, DerivedKind::Default);
        assert_eq!(rule.source.as_deref(), Some(NAT_DEVICES));
    }

    #[test]
    fn constraint_without_source_is_rejected_at_load() {
        let rules = "version = \"t\"\n[[rule]]\nid = \"x\"\nkind = \"constraint\"\nreason_en = \"a\"\nreason_ja = \"b\"\n";
        let e = Rules::load("", rules, "", "").err().unwrap();
        assert_eq!(e[0].code, "RULE_WITHOUT_SOURCE");
    }

    #[test]
    fn duplicate_rules_bad_kinds_and_duplicate_services_are_rejected_at_load() {
        let rule = |id: &str, kind: &str| format!("[[rule]]\nid = \"{id}\"\nkind = \"{kind}\"\nreason_en = \"a\"\nreason_ja = \"b\"\n");
        let codes = |e: Vec<Problem>| e.into_iter().map(|p| (p.code, p.at.unwrap_or_default())).collect::<Vec<_>>();
        let dup = format!("version = \"t\"\n{}{}", rule("x", "default"), rule("x", "default"));
        assert_eq!(codes(Rules::load("", &dup, "", "").err().unwrap()), [("RULE_DUPLICATE".to_string(), "x".to_string())]);
        let bad = format!("version = \"t\"\n{}", rule("y", "guess"));
        assert_eq!(codes(Rules::load("", &bad, "", "").err().unwrap()), [("RULE_BAD_KIND".to_string(), "y".to_string())]);
        let service = "[[service]]\nkey = \"s3\"\nscope = \"regional\"\nplace = \"single\"\nicon = \"service\"\nshape = \"s3\"\ncolor = \"#7AA116\"\nlabel = \"Amazon S3\"\n";
        let services = format!("{service}{service}");
        assert_eq!(codes(Rules::load(&services, "version = \"t\"\n", "", "").err().unwrap()), [("SERVICE_DUPLICATE".to_string(), "s3".to_string())]);
    }

    #[test]
    fn regional_placement_is_a_default_without_source() {
        let rule = Rules::builtin().rule("regional-service-outside-vpc").clone();
        assert_eq!(rule.kind, DerivedKind::Default);
        assert_eq!(rule.source, None);
    }

    #[test]
    fn derived_only_marks_igw_and_nat() {
        let r = Rules::builtin();
        let only: Vec<_> = r.service_keys().into_iter().filter(|k| r.service(k).unwrap().derived_only).collect();
        assert_eq!(only, ["igw", "nat"]);
    }

    #[test]
    fn unknown_label_key_comes_back_unchanged() {
        assert_eq!(Rules::builtin().text("Amazon S3", Lang::Ja), "Amazon S3");
        assert_eq!(Rules::builtin().text("Amazon ECS (Fargate)", Lang::Ja), "Amazon ECS（Fargate）");
    }

    #[test]
    fn links_are_checked_at_load() {
        let services = include_str!("../../../rules/aws/services.toml");
        let rules = include_str!("../../../rules/aws/rules.toml");
        let labels = include_str!("../../../rules/aws/labels.toml");
        let links = include_str!("../../../rules/aws/links.toml");
        assert!(Rules::load(services, rules, labels, links).is_ok());
        let waf = "from = \"waf\"\nto = \"cloudfront\"\nrel = \"assoc\"\nlabel = \"web_acl\"\n";
        let acm = "from = \"acm\"\nto = \"cloudfront\"\nrel = \"assoc\"\nlabel = \"certificate\"\n";
        let broken = |from: &str, to: &str| {
            assert!(links.contains(from), "{from}");
            links.replacen(from, to, 1)
        };
        let cases = [
            (broken("from = \"cognito\"", "from = \"cognitoo\""), "LINK_UNKNOWN_SERVICE"),
            (broken("rel = \"assoc\"", "rel = \"near\""), "LINK_BAD_REL"),
            (broken("label = \"verify_token\"", "label = \"verify\""), "LINK_UNKNOWN_LABEL"),
            (broken("to_kind.http =", "to_kind.websocket ="), "LINK_UNKNOWN_KIND"),
            (broken("rule = \"http-api-jwt-authorizer\"", "rule = \"http-api-jwt\""), "LINK_UNKNOWN_RULE"),
            (format!("{links}\n[[link]]\n{waf}"), "LINK_DUPLICATE"),
            (broken(&format!("{acm}from_region = \"us-east-1\"\n"), acm), "LINK_BAD_LIMIT"),
            (broken("label = \"jwt_authorizer\"", "label = \"jwt_auth\""), "LINK_UNKNOWN_LABEL"),
            (broken("max_rule = \"one-web-acl-per-resource\"", "max_rule = \"one-web-acl\""), "LINK_UNKNOWN_RULE"),
            (broken("from_rule = \"cloudfront-certificate-in-us-east-1\"", "from_rule = \"cloudfront-certificate\""), "LINK_UNKNOWN_RULE"),
            (broken("from_rule = \"cloudfront-certificate-in-us-east-1\"\n", ""), "LINK_BAD_LIMIT"),
            (broken("max_from = 1\n", ""), "LINK_BAD_LIMIT"),
            (broken("max_rule = \"one-web-acl-per-resource\"\n", ""), "LINK_BAD_LIMIT"),
        ];
        assert_eq!(cases.len(), 13);
        for (text, code) in &cases {
            let e = Rules::load(services, rules, labels, text).err().unwrap_or_else(|| panic!("{code} not reported"));
            assert_eq!(e[0].code, *code);
        }
        let r = Rules::builtin();
        assert_eq!(r.link("cognito", "apigateway", Rel::Assoc).unwrap().to_kind["http"].rule, "http-api-jwt-authorizer");
        assert_eq!(r.link("cloudfront", "lambda", Rel::Main), None);
        assert!(r.has_text("invoke") && !r.has_text("Amazon S3"));
    }

    // Fails if the web ACL rule goes back to saying only CloudFront distributions share a web ACL,
    // or stops saying one resource has only one.
    #[test]
    fn the_web_acl_rule_does_not_say_only_cloudfront_shares() {
        let rule = Rules::builtin().rule("one-web-acl-per-resource").clone();
        assert_eq!(rule.kind, DerivedKind::Constraint);
        for word in ["one or more AWS resources", "only one web ACL"] {
            assert!(rule.reason_en.contains(word), "{word}: {}", rule.reason_en);
        }
        assert!(!rule.reason_en.contains("CloudFront"), "{}", rule.reason_en);
        for word in ["1つ以上の AWS リソース", "1つだけ"] {
            assert!(rule.reason_ja.contains(word), "{word}: {}", rule.reason_ja);
        }
        assert!(!rule.reason_ja.contains("CloudFront"), "{}", rule.reason_ja);
    }

    // Fails if the certificate rule of a load balancer cites another page, is made a default, or
    // says more than its page does about the Region of the load balancer.
    #[test]
    fn a_load_balancer_certificate_rule_stays_within_its_source() {
        let rule = Rules::builtin().rule("alb-certificate-in-load-balancer-region").clone();
        assert_eq!(rule.kind, DerivedKind::Constraint);
        assert_eq!(rule.source.as_deref(), Some("https://docs.aws.amazon.com/acm/latest/userguide/acm-overview.html"));
        for word in ["same Region as the load balancer", "same Region as the Application Load Balancer"] {
            assert!(!rule.reason_en.contains(word), "{word}: {}", rule.reason_en);
        }
        for word in ["regional resources", "for each Region", "cannot be copied between Regions"] {
            assert!(rule.reason_en.contains(word), "{word}: {}", rule.reason_en);
        }
        assert!(!rule.reason_ja.contains("ロードバランサーと同じリージョン"), "{}", rule.reason_ja);
        for word in ["リージョンのリソース", "リージョンごと", "コピーできない"] {
            assert!(rule.reason_ja.contains(word), "{word}: {}", rule.reason_ja);
        }
    }

    // Fails if the web ACL of a load balancer cites another page or is made a default.
    #[test]
    fn a_load_balancer_web_acl_rule_has_its_source() {
        let rule = Rules::builtin().rule("regional-web-acl-in-resource-region").clone();
        assert_eq!(rule.kind, DerivedKind::Constraint);
        assert_eq!(rule.source.as_deref(), Some("https://docs.aws.amazon.com/waf/latest/developerguide/how-aws-waf-works-resources.html"));
        assert!(rule.reason_en.contains("same Region as the resources it protects"), "{}", rule.reason_en);
    }

    // Fails if a connection may move its `from` part to another scope or Region without a rule
    // saying why, give a reason without moving it, move it into the VPC by its scope, write its
    // place twice, or name a rule rules.toml does not have.
    #[test]
    fn a_scope_override_needs_its_rule() {
        let services = include_str!("../../../rules/aws/services.toml");
        let rules = include_str!("../../../rules/aws/rules.toml");
        let labels = include_str!("../../../rules/aws/labels.toml");
        let links = include_str!("../../../rules/aws/links.toml");
        let alb_cert = "from = \"acm\"\nto = \"alb\"\nrel = \"assoc\"\nlabel = \"certificate\"\n";
        let scope = "from_scope = \"regional\"\n";
        let why = "from_rule = \"alb-certificate-in-load-balancer-region\"\n";
        let user_alb = "from = \"user\"\nto = \"alb\"\nrel = \"main\"\nlabel = \"https\"\n";
        let lambda = "from = \"lambda\"\nto = \"aurora\"\nrel = \"main\"\nlabel = \"read_write\"\n";
        let edit = |from: &str, to: &str| {
            assert_eq!(links.matches(from).count(), 1, "{from}");
            links.replacen(from, to, 1)
        };
        // The data as written has a connection with each override: a scope, and a Region.
        assert!(links.contains(&format!("{alb_cert}{scope}{why}")));
        assert!(links.contains("from_region = \"us-east-1\"\nfrom_rule = \"cloudfront-certificate-in-us-east-1\""));
        let load = |text: &str| Rules::load(services, rules, labels, text).err().map(|e| e[0].code.clone());
        let cases: [(String, Option<&str>); 7] = [
            // Neither override nor reason.
            (links.to_string(), None),
            // An override with its reason: a scope, and a scope with a Region.
            (edit(&format!("{alb_cert}{scope}{why}"), &format!("{alb_cert}{scope}from_region = \"us-east-1\"\n{why}")), None),
            // An override without its reason.
            (edit(&format!("{alb_cert}{scope}{why}"), &format!("{alb_cert}{scope}")), Some("LINK_BAD_LIMIT")),
            // A reason without an override.
            (edit(user_alb, &format!("{user_alb}{why}")), Some("LINK_BAD_LIMIT")),
            // A scope that would put the part in the VPC or outside AWS.
            (edit(&format!("{alb_cert}{scope}"), &format!("{alb_cert}from_scope = \"vpc\"\n")), Some("LINK_BAD_SCOPE")),
            // A scope next to a subnet tier.
            (edit(lambda, &format!("{lambda}{scope}{why}")), Some("LINK_BAD_SCOPE")),
            // A reason rules.toml does not have.
            (edit(why, "from_rule = \"alb-certificate\"\n"), Some("LINK_UNKNOWN_RULE")),
        ];
        for (text, want) in &cases {
            assert_eq!(load(text).as_deref(), *want, "{want:?}");
        }
        let outside = edit(&format!("{alb_cert}{scope}"), &format!("{alb_cert}from_scope = \"outside\"\n"));
        assert_eq!(load(&outside).as_deref(), Some("LINK_BAD_SCOPE"));
        let r = Rules::builtin();
        assert_eq!(r.link("acm", "alb", Rel::Assoc).unwrap().from_scope, Some(Scope::Regional));
        assert_eq!(r.link("waf", "alb", Rel::Assoc).unwrap().from_scope, Some(Scope::Regional));
        assert_eq!(r.link("acm", "cloudfront", Rel::Assoc).unwrap().from_scope, None);
    }

    #[test]
    fn the_api_services_carry_their_properties() {
        let r = Rules::builtin();
        let api = r.service("apigateway").unwrap();
        assert!(api.kind_hole && !api.origin);
        assert_eq!(api.options.keys().collect::<Vec<_>>(), ["http", "rest"]);
        assert_eq!(api.options["http"].label, "Amazon API Gateway\nHTTP API");
        assert_eq!(r.service("cognito").unwrap().place_rule, ["cognito-user-pool-in-one-region"]);
        assert!(r.service("user").unwrap().origin);
        let origins: Vec<_> = r.service_keys().into_iter().filter(|k| r.service(k).unwrap().origin).collect();
        assert_eq!(origins, ["cloudtrail", "cloudwatch", "codepipeline", "config", "ec2", "eventbridge", "guardduty", "inspector", "s3", "securityhub", "user"]);
        assert!(!r.service("ecs").unwrap().kind_hole);
    }

    // Breaks when a gateway loses its derived role in the data, or a misspelt `derived_role` is silently dropped.
    #[test]
    fn derived_roles_mark_the_gateways() {
        let r = Rules::builtin();
        let marked: Vec<_> = r
            .service_keys()
            .into_iter()
            .filter_map(|k| r.service(&k).unwrap().derived_role.map(|role| (k, role)))
            .collect();
        assert_eq!(marked, [("igw".to_string(), DerivedRole::EntryGateway), ("nat".to_string(), DerivedRole::EgressNat)]);
        assert!(marked.iter().all(|(k, _)| r.service(k).unwrap().derived_only));

        let [services, rules, labels, links] = builtin_files();
        let from = "\nderived_role = \"entry_gateway\"";
        assert!(services.contains(from));
        let broken = services.replacen(from, "\nderived_roles = \"entry_gateway\"", 1);
        let e = Rules::load(&broken, rules, labels, links).err().expect("a misspelt field was accepted");
        assert_eq!(e[0].code, "SERVICES_PARSE");
    }

    fn builtin_files() -> [&'static str; 4] {
        [
            include_str!("../../../rules/aws/services.toml"),
            include_str!("../../../rules/aws/rules.toml"),
            include_str!("../../../rules/aws/labels.toml"),
            include_str!("../../../rules/aws/links.toml"),
        ]
    }

    #[test]
    fn a_place_rule_must_be_in_the_rules() {
        let [services, rules, labels, links] = builtin_files();
        let from = "place_rule = \"cognito-user-pool-in-one-region\"";
        assert!(services.contains(from));
        let broken = services.replacen(from, "place_rule = \"cognito-user-pool\"", 1);
        let e = Rules::load(&broken, rules, labels, links).err().unwrap();
        assert_eq!((e[0].code.as_str(), e[0].at.as_deref()), ("SERVICE_UNKNOWN_RULE", Some("cognito")));
    }

    // Fails if the routes OpenSearch and its kind allow are not kept when loaded, if a service
    // without `routes` does not allow every route, or if routes that are not some of
    // `ROUTE_CHOICES` once each in that order, routes left out without a rule, a rule without
    // routes, or a rule that is not in rules.toml load, on a service or on a kind.
    #[test]
    fn routes_are_checked_when_loaded() {
        let r = Rules::builtin();
        let os = r.service("opensearch").unwrap();
        let all: Vec<String> = ROUTE_CHOICES.iter().map(|c| c.to_string()).collect();
        assert_eq!(os.routes(None), (vec!["nat".to_string()], Some("opensearch-public-domain-no-vpc-endpoint")));
        assert_eq!(os.routes(Some("serverless")), (all.clone(), None));
        assert_eq!(r.rule("opensearch-public-domain-no-vpc-endpoint").kind, DerivedKind::Constraint);
        for s in r.services().filter(|s| s.key != "opensearch") {
            assert_eq!(s.routes(None), (all.clone(), None), "{}", s.key);
        }
        let [services, rules, labels, links] = builtin_files();
        let public = "routes = [\"nat\"]\nroute_rule = \"opensearch-public-domain-no-vpc-endpoint\"\n";
        let serverless = "label = \"Amazon OpenSearch Serverless\"\nroutes = [\"endpoint\", \"nat\"]\n";
        assert!(services.contains(public) && services.contains(serverless));
        let kind = "label = \"Amazon OpenSearch Serverless\"\n";
        let rest = "label = \"Amazon API Gateway\\nREST API\"\n";
        assert!(services.contains(rest));
        let cases = [
            (public, "routes = [\"nat\", \"endpoint\"]\nroute_rule = \"opensearch-public-domain-no-vpc-endpoint\"\n", "SERVICE_BAD_ROUTES", "opensearch"),
            (public, "routes = [\"nat\", \"nat\"]\nroute_rule = \"opensearch-public-domain-no-vpc-endpoint\"\n", "SERVICE_BAD_ROUTES", "opensearch"),
            (public, "routes = [\"vpn\"]\nroute_rule = \"opensearch-public-domain-no-vpc-endpoint\"\n", "SERVICE_BAD_ROUTES", "opensearch"),
            (public, "routes = []\nroute_rule = \"opensearch-public-domain-no-vpc-endpoint\"\n", "SERVICE_BAD_ROUTES", "opensearch"),
            (public, "routes = [\"nat\"]\n", "SERVICE_ROUTES_NO_RULE", "opensearch"),
            (public, "route_rule = \"opensearch-public-domain-no-vpc-endpoint\"\n", "SERVICE_ROUTE_RULE_WITHOUT_ROUTES", "opensearch"),
            (public, "routes = [\"nat\"]\nroute_rule = \"no-such-rule\"\n", "SERVICE_UNKNOWN_RULE", "opensearch"),
            (serverless, &format!("{kind}routes = [\"endpoint\"]\n"), "SERVICE_ROUTES_NO_RULE", "opensearch(serverless)"),
            (serverless, &format!("{kind}routes = [\"nat\", \"endpoint\"]\n"), "SERVICE_BAD_ROUTES", "opensearch(serverless)"),
            // A kind answered in `choose` is not what the route is looked up by.
            (rest, &format!("{rest}routes = [\"endpoint\", \"nat\"]\n"), "SERVICE_ROUTES_ON_KIND_HOLE", "apigateway(rest)"),
        ];
        for (from, to, code, at) in cases {
            let broken = services.replacen(from, to, 1);
            let e = Rules::load(&broken, rules, labels, links).err().unwrap_or_else(|| panic!("{code} not reported for {to}"));
            let found: Vec<_> = e.iter().map(|p| (p.code.as_str(), p.at.as_deref())).collect();
            assert_eq!(found, [(code, Some(at))], "{to}");
        }
    }

    // Fails if a group or a service's group naming something the data does not have, a repeated
    // group, or a group on a service outside the Region, loads.
    #[test]
    fn groups_are_checked_at_load() {
        let [services, rules, labels, links] = builtin_files();
        let group = "[[group]]\nkey = \"cicd\"\nlabel = \"group_cicd\"\nrule = \"cicd-parts-in-one-frame\"\n";
        assert!(services.contains(group));
        let cases = [
            (services.replacen("group = \"cicd\"", "group = \"cd\"", 1), "SERVICE_UNKNOWN_GROUP", "codepipeline"),
            (services.replacen("label = \"group_cicd\"", "label = \"group_cd\"", 1), "GROUP_UNKNOWN_LABEL", "cicd"),
            (services.replacen("rule = \"cicd-parts-in-one-frame\"", "rule = \"cicd-frame\"", 1), "GROUP_UNKNOWN_RULE", "cicd"),
            (format!("{services}\n{group}"), "GROUP_DUPLICATE", "cicd"),
            (services.replacen("label = \"Amazon CloudFront\"\n", "label = \"Amazon CloudFront\"\ngroup = \"cicd\"\n", 1), "SERVICE_GROUP_OUTSIDE_REGION", "cloudfront"),
        ];
        for (broken, code, at) in cases {
            assert_ne!(broken, services, "{code}");
            let e = Rules::load(&broken, rules, labels, links).err().unwrap_or_else(|| panic!("{code} loaded"));
            assert_eq!((e[0].code.as_str(), e[0].at.as_deref()), (code, Some(at)), "{e:?}");
        }
        let r = Rules::builtin();
        let grouped: Vec<&str> = r.services().filter(|s| s.group.is_some()).map(|s| s.key.as_str()).collect();
        assert_eq!(grouped, ["codebuild", "codedeploy", "codepipeline", "ecr"]);
        assert_eq!(r.group_of("ecr").map(|g| (g.label.as_str(), g.rule.as_str())), Some(("group_cicd", "cicd-parts-in-one-frame")));
        assert!(r.group_of("ecs").is_none());
    }

    // Breaks when a VPC part without a subnet tier is loaded, or a gateway is made to need one.
    #[test]
    fn a_vpc_service_outside_a_gateway_must_name_its_subnet() {
        let [services, rules, labels, links] = builtin_files();
        let r = Rules::load(services, rules, labels, links).expect("the builtin data loads");
        let igw = r.service("igw").unwrap();
        assert_eq!((igw.scope, igw.place, igw.subnet), (Scope::Vpc, Place::Gateway, None));
        let from = "key = \"ecs\"\nscope = \"vpc\"\nsubnet = \"private\"\n";
        assert!(services.contains(from));
        let broken = services.replacen(from, "key = \"ecs\"\nscope = \"vpc\"\n", 1);
        let e = Rules::load(&broken, rules, labels, links).err().expect("a VPC service without a subnet was accepted");
        assert_eq!(e.len(), 1, "{e:?}");
        assert_eq!((e[0].code.as_str(), e[0].at.as_deref()), ("SERVICE_NO_SUBNET", Some("ecs")));
    }

    // Breaks when a subnet tier written on a service outside the VPC is silently ignored.
    #[test]
    fn a_service_outside_the_vpc_may_not_name_a_subnet() {
        let [services, rules, labels, links] = builtin_files();
        let from = "key = \"s3\"\nscope = \"regional\"\n";
        assert!(services.contains(from));
        let broken = services.replacen(from, "key = \"s3\"\nscope = \"regional\"\nsubnet = \"private\"\n", 1);
        let e = Rules::load(&broken, rules, labels, links).err().expect("a subnet outside the VPC was accepted");
        assert_eq!(e.len(), 1, "{e:?}");
        assert_eq!((e[0].code.as_str(), e[0].at.as_deref()), ("SERVICE_SUBNET_OUTSIDE_VPC", Some("s3")));
    }

    #[test]
    fn a_misspelt_field_is_a_load_error() {
        let [services, rules, labels, links] = builtin_files();
        let cases = [
            (0, "\nto_kind.http =", "\nto_kinds.http =", "LINKS_PARSE"),
            (0, "\nmax_from = 1", "\nmax_form = 1", "LINKS_PARSE"),
            (1, "\nkind_hole = true", "\nkind_holes = true", "SERVICES_PARSE"),
            (1, "\nplace_rule =", "\nplace_rules =", "SERVICES_PARSE"),
            (1, "\nderived_only = true", "\nderived_onlys = true", "SERVICES_PARSE"),
            (1, "\norigin = true", "\norigins = true", "SERVICES_PARSE"),
            (2, "\nreason_en =", "\nreason_eng =", "RULES_PARSE"),
            (3, "ja = \"利用者\"", "jp = \"利用者\"", "LABELS_PARSE"),
        ];
        for (file, from, to, code) in cases {
            let mut files = [links.to_string(), services.to_string(), rules.to_string(), labels.to_string()];
            assert!(files[file].contains(from), "{from}");
            files[file] = files[file].replacen(from, to, 1);
            let [l, sv, r, lb] = &files;
            let e = Rules::load(sv, r, lb, l).err().unwrap_or_else(|| panic!("{to} was accepted"));
            assert_eq!(e[0].code, code, "{to}");
        }
    }

    // Fails if a connection with a VPC part, or its label, is left out of links.toml.
    #[test]
    fn vpc_links_are_listed_once_with_their_labels() {
        let r = Rules::builtin();
        let (m, a) = (Rel::Main, Rel::Aux);
        let want = [
            ("user", "alb", m, "https"),
            ("cloudfront", "alb", m, "https"),
            ("alb", "ecs", m, "http"),
            ("ecs", "aurora", m, "read_write"),
            ("ecs", "s3", m, "read_write"),
            ("ecs", "cloudwatch", m, "logs_metrics"),
            ("aurora", "s3", m, "read_write"),
            ("ecs", "internet", m, "outbound"),
            ("aurora", "internet", m, "outbound"),
            ("cloudfront", "s3", a, "logs"),
            ("cloudfront", "cloudwatch", a, "logs_metrics"),
            ("alb", "s3", a, "logs"),
            ("alb", "cloudwatch", a, "logs_metrics"),
            ("ecs", "s3", a, "logs"),
            ("ecs", "cloudwatch", a, "logs_metrics"),
            ("aurora", "cloudwatch", a, "logs_metrics"),
            ("alb", "ec2", m, "http"),
            ("ec2", "aurora", m, "read_write"),
            ("ec2", "s3", m, "read_write"),
            ("ec2", "dynamodb", m, "read_write"),
            ("ec2", "cloudwatch", m, "logs_metrics"),
            ("ec2", "internet", m, "outbound"),
            ("ec2", "ssm", m, "https"),
            ("ec2", "s3", a, "logs"),
            ("ec2", "cloudwatch", a, "logs_metrics"),
        ];
        assert_eq!(want.len(), 25);
        for (from, to, rel, label) in want {
            let listed = r.links.iter().filter(|l| l.from == from && l.to == to && l.rel == rel).count();
            assert_eq!(listed, 1, "{from} {rel:?} {to}");
            assert_eq!(r.link(from, to, rel).unwrap_or_else(|| panic!("{from} {rel:?} {to}")).label, label, "{from} {rel:?} {to}");
        }
        // Aurora starts no traffic to an application, writes no logs or metrics of its own to S3,
        // and its metrics reach CloudWatch as an auxiliary flow only.
        for (to, rel) in [("ecs", m), ("ec2", m), ("s3", a), ("cloudwatch", m)] {
            assert!(r.link("aurora", to, rel).is_none(), "aurora {rel:?} {to}");
        }
        for from in ["ecs", "ec2"] {
            let roles = &r.link(from, "aurora", Rel::Main).unwrap().to_role;
            let roles: Vec<_> = roles.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            assert_eq!(roles, [("reader", "read"), ("writer", "read_write")], "{from}");
        }
    }

    // Fails if an auxiliary line from CloudFront is stopped, or drawn with a note, in a definition without a VPC.
    #[test]
    fn a_cloudfront_side_line_needs_no_vpc() {
        let defs = [
            "flows:\n  - user -> cloudfront -> s3\n  - cloudfront ~> cloudwatch\n",
            "flows:\n  - user -> cloudfront -> s3\n  - cloudfront ~> s3.logs\n",
        ];
        for def in defs {
            for direction in ["down", "right"] {
                let src = format!("{def}set:\n  direction: {direction}\n");
                let out = crate::compile(&src);
                assert_eq!(out.diagnostics.exit_code(), 0, "{src}{:?}", out.diagnostics.errors);
                assert!(out.drawio.is_some(), "{src}");
                assert!(out.diagnostics.notes.is_empty(), "{src}{:?}", out.diagnostics.notes);
            }
        }
    }

    // Fails if a line inference adds between roles loses its relation or label.
    #[test]
    fn derived_links_join_roles() {
        let r = Rules::builtin();
        let pairs = [("private", "egress_nat"), ("egress_nat", "entry_gateway"), ("writer", "reader"), ("primary", "standby")];
        let got: Vec<_> = pairs
            .iter()
            .map(|(from, to)| {
                let d = r.derived_link(from, to).unwrap_or_else(|| panic!("{from} {to}"));
                (d.from.as_str(), d.to.as_str(), d.rel, d.label.as_str())
            })
            .collect();
        assert_eq!(
            got,
            [
                ("private", "egress_nat", Rel::Main, "outbound"),
                ("egress_nat", "entry_gateway", Rel::Main, "outbound"),
                ("writer", "reader", Rel::Aux, "replication"),
                ("primary", "standby", Rel::Aux, "sync_replication"),
            ]
        );
        assert!(r.derived_link("reader", "writer").is_none());
        assert!(r.derived_link("standby", "primary").is_none());
    }

    // Fails if RDS is not a private VPC part with a primary and a standby, loses its engines or
    // its reasons, or is reached or left by other connections than those Aurora keeps.
    #[test]
    fn rds_is_a_primary_and_a_standby_in_the_private_subnets() {
        let r = Rules::builtin();
        let rds = r.service("rds").unwrap();
        assert_eq!((rds.scope, rds.subnet, rds.place), (Scope::Vpc, Some(Subnet::Private), Place::PrimaryStandby));
        assert_eq!((rds.shape.as_str(), rds.label.as_str()), ("rds", "Amazon RDS"));
        assert_eq!(rds.options.keys().collect::<Vec<_>>(), ["mariadb", "mysql", "oracle", "postgresql", "sqlserver"]);
        assert!(rds.options.values().all(|o| o.shape == "rds"));
        assert!(!rds.kind_hole && !rds.origin);
        assert_eq!(rds.place_rule, ["db-instance-in-private", "multi-az-db-instance-by-default", "multi-az-standby-serves-no-reads"]);
        let mut from: Vec<_> = r.links().iter().filter(|l| l.to == "rds").map(|l| (l.from.as_str(), l.rel, l.label.as_str())).collect();
        from.sort_by_key(|(f, _, _)| *f);
        assert_eq!(from, [("ec2", Rel::Main, "read_write"), ("ecs", Rel::Main, "read_write"), ("eks", Rel::Main, "read_write"), ("lambda", Rel::Main, "read_write")]);
        assert!(r.links().iter().filter(|l| l.to == "rds").all(|l| l.to_role.is_empty()));
        let function = r.link("lambda", "rds", Rel::Main).unwrap();
        let aurora = r.link("lambda", "aurora", Rel::Main).unwrap();
        assert_eq!(
            (&function.from_subnet, &function.from_subnet_rule, &function.from_copies_rule),
            (&aurora.from_subnet, &aurora.from_subnet_rule, &aurora.from_copies_rule)
        );
        let to: Vec<_> = r.links().iter().filter(|l| l.from == "rds").map(|l| (l.to.as_str(), l.rel, l.label.as_str())).collect();
        assert_eq!(to, [("cloudwatch", Rel::Aux, "logs_metrics")]);
    }

    // Fails if a service's `place_rule` written as one id or as a list is not kept in order, or
    // an unknown id in the list is not reported.
    #[test]
    fn a_place_rule_is_one_id_or_a_list() {
        let r = Rules::builtin();
        assert_eq!(r.service("ec2").unwrap().place_rule, ["instances-in-private"]);
        assert!(r.service("ecs").unwrap().place_rule.is_empty());
        let [services, rules, labels, links] = builtin_files();
        let bad = services.replace("place_rule = \"instances-in-private\"", "place_rule = [\"instances-in-private\", \"no-such-rule\"]");
        assert_ne!(bad, services);
        let e = Rules::load(&bad, &rules, &labels, &links).err().unwrap();
        assert_eq!((e[0].code.as_str(), e[0].at.as_deref()), ("SERVICE_UNKNOWN_RULE", Some("ec2")), "{e:?}");
    }

    // Fails if a VPC service that a definition can write loads without `vpc_reasons`, so that a
    // definition with only that service in the VPC would draw the VPC and its zones without a
    // reason (issue #68), or if the services only inference adds are asked for them.
    #[test]
    fn every_writable_vpc_service_has_vpc_reasons() {
        let [services, rules, labels, links] = builtin_files();
        let r = Rules::builtin();
        let vpc: Vec<_> = r.services().filter(|s| s.scope == Scope::Vpc).collect();
        let writable: Vec<_> = vpc.iter().filter(|s| !s.derived_only).map(|s| s.key.as_str()).collect();
        assert_eq!(writable, ["alb", "aurora", "ec2", "ecs", "eks", "rds"]);
        assert!(vpc.iter().filter(|s| s.derived_only).all(|s| s.vpc_reasons.is_none()));
        for key in writable {
            let start = services.find(&format!("[[service]]\nkey = \"{key}\"\n")).unwrap();
            let end = start + 1 + services[start + 1..].find("[[service]]").unwrap();
            let line_start = start + services[start..end].find("vpc_reasons = ").unwrap();
            let line_end = line_start + services[line_start..].find('\n').unwrap() + 1;
            let without = format!("{}{}", &services[..line_start], &services[line_end..]);
            let e = Rules::load(&without, rules, labels, links).err().unwrap_or_else(|| panic!("{key} loaded without vpc_reasons"));
            let found: Vec<_> = e.iter().map(|p| (p.code.as_str(), p.at.as_deref())).collect();
            assert_eq!(found, [("SERVICE_NO_VPC_REASONS", Some(key))], "{e:?}");
        }
    }

    // Fails if a subnet tier written on a connection, or the NAT rule of a service, is read but not kept.
    #[test]
    fn subnet_tiers_and_nat_rules_are_kept_when_loaded() {
        let [services, rules, labels, links] = builtin_files();
        let alb = "from = \"alb\"\nto = \"ecs\"\nrel = \"main\"\nlabel = \"http\"\n";
        let tier = "from_subnet = \"private\"\nfrom_subnet_rule = \"private-subnet-per-az\"\nfrom_copies_rule = \"public-and-private-subnet-per-az\"\n";
        let ecs = "label = \"Amazon ECS\"\n";
        assert!(links.contains(alb) && services.contains(ecs));
        let links = links.replacen(alb, &format!("{alb}{tier}"), 1);
        let services = services.replacen(ecs, &format!("{ecs}nat_rule = \"private-egress-through-nat\"\n"), 1);
        let r = Rules::load(&services, rules, labels, &links).expect("the written fields load");
        let l = r.link("alb", "ecs", Rel::Main).unwrap();
        assert_eq!(
            (l.from_subnet, l.from_subnet_rule.as_deref(), l.from_copies_rule.as_deref()),
            (Some(Subnet::Private), Some("private-subnet-per-az"), Some("public-and-private-subnet-per-az"))
        );
        assert_eq!(r.service("ecs").unwrap().nat_rule.as_deref(), Some("private-egress-through-nat"));
        let other = r.link("ecs", "aurora", Rel::Main).unwrap();
        assert_eq!((other.from_subnet, other.from_subnet_rule.as_deref(), other.from_copies_rule.as_deref()), (None, None, None));
        assert_eq!(r.service("alb").unwrap().nat_rule, None);
    }

    // Fails if a misspelt role, a subnet tier on a connection outside the VPC, a half-written subnet
    // tier, a derived line with a bad role, relation or label or listed twice, VPC reasons on a service
    // outside the VPC, a label or rule missing from the other files, or an unknown field in VPC
    // reasons or a derived line, two services with one derived role, or a connection with both
    // `to_kind` and `to_role` is loaded without an error.
    #[test]
    fn bad_link_fields_stop_loading() {
        let [services, rules, labels, links] = builtin_files();
        let edit = |text: &str, from: &str, to: &str| {
            assert!(text.contains(from), "{from}");
            text.replacen(from, to, 1)
        };
        let lambda = "from = \"lambda\"\nto = \"dynamodb\"\nrel = \"main\"\nlabel = \"read_write\"\n";
        let alb = "from = \"alb\"\nto = \"ecs\"\nrel = \"main\"\nlabel = \"http\"\n";
        let tier = "from_subnet = \"private\"\nfrom_subnet_rule = \"private-subnet-per-az\"\nfrom_copies_rule = \"private-subnet-per-az\"\n";
        let derived = |from: &str, to: &str, rel: &str, label: &str| {
            format!("{links}\n[[derived_link]]\nfrom = \"{from}\"\nto = \"{to}\"\nrel = \"{rel}\"\nlabel = \"{label}\"\n")
        };
        let s3 = "label = \"Amazon S3\"\n";
        let ecs = "label = \"Amazon ECS\"\n";
        // Only the subnet tier fields at these places (0 `from_subnet`, 1 `from_subnet_rule`, 2 `from_copies_rule`).
        let half = |keep: &[usize]| tier.lines().enumerate().filter(|(i, _)| keep.contains(i)).map(|(_, l)| format!("{l}\n")).collect::<String>();
        let reasons = "vpc_reasons = { vpc = \"load-balancer-in-vpc\", az = [\"alb-spans-two-azs\"], default_azs = \"default-two-azs\" }\n";
        // A second service with the Internet Gateway's role.
        let igw_start = services.find("[[service]]\nkey = \"igw\"").unwrap();
        let igw_end = igw_start + 1 + services[igw_start + 1..].find("[[service]]").unwrap();
        let door = services[igw_start..igw_end].replacen("key = \"igw\"", "key = \"door\"", 1);
        assert!(door.contains("derived_role = \"entry_gateway\""));
        let cognito = "to_kind.rest = { label = \"cognito_authorizer\", rule = \"rest-api-cognito-authorizer\" }\n";
        let cases = [
            (services.to_string(), edit(links, "to_role.writer =", "to_role.primary ="), "LINK_BAD_ROLE"),
            (services.to_string(), edit(links, lambda, &format!("{lambda}{tier}")), "LINK_SUBNET_WITHOUT_VPC"),
            (services.to_string(), edit(links, alb, &format!("{alb}from_subnet = \"public\"\n")), "LINK_BAD_LIMIT"),
            (services.to_string(), derived("public", "reader", "aux", "replication"), "DERIVED_LINK_BAD_ROLE"),
            (services.to_string(), derived("writer", "reader", "aux", "replication"), "DERIVED_LINK_DUPLICATE"),
            (services.to_string(), derived("private", "reader", "near", "replication"), "LINK_BAD_REL"),
            (services.to_string(), derived("private", "reader", "aux", "replicate"), "LINK_UNKNOWN_LABEL"),
            (
                services.to_string(),
                edit(links, alb, &format!("{alb}{}", tier.replacen("from_subnet_rule = \"private-subnet-per-az\"", "from_subnet_rule = \"no-such-rule\"", 1))),
                "LINK_UNKNOWN_RULE",
            ),
            (edit(services, "vpc = \"load-balancer-in-vpc\"", "vpc = \"load-balancer\""), links.to_string(), "SERVICE_UNKNOWN_RULE"),
            (edit(services, ecs, &format!("{ecs}nat_rule = \"no-such-rule\"\n")), links.to_string(), "SERVICE_UNKNOWN_RULE"),
            (edit(services, s3, &format!("{s3}{reasons}")), links.to_string(), "SERVICE_VPC_REASONS_OUTSIDE_VPC"),
            (
                services.to_string(),
                edit(links, alb, &format!("{alb}{}", tier.replacen("from_copies_rule = \"private-subnet-per-az\"", "from_copies_rule = \"no-such-rule\"", 1))),
                "LINK_UNKNOWN_RULE",
            ),
            (services.to_string(), edit(links, "to_role.reader = \"read\"", "to_role.reader = \"reed\""), "LINK_UNKNOWN_LABEL"),
            (edit(services, "az = [\"alb-spans-two-azs\"]", "az = [\"no-such-rule\"]"), links.to_string(), "SERVICE_UNKNOWN_RULE"),
            (edit(services, "az = [\"alb-spans-two-azs\"]", "az = []"), links.to_string(), "SERVICE_VPC_REASONS_NO_AZ"),
            (edit(services, "default_azs = \"default-two-azs\"", "default_azs = \"no-such-rule\""), links.to_string(), "SERVICE_UNKNOWN_RULE"),
            (services.to_string(), edit(links, alb, &format!("{alb}{}", half(&[1]))), "LINK_BAD_LIMIT"),
            (services.to_string(), edit(links, alb, &format!("{alb}{}", half(&[2]))), "LINK_BAD_LIMIT"),
            (services.to_string(), edit(links, alb, &format!("{alb}{}", half(&[0, 1]))), "LINK_BAD_LIMIT"),
            (services.to_string(), edit(links, alb, &format!("{alb}{}", half(&[0, 2]))), "LINK_BAD_LIMIT"),
            (services.to_string(), edit(links, alb, &format!("{alb}{}", half(&[1, 2]))), "LINK_BAD_LIMIT"),
            // Without links, so the services that fail to parse leave no connection naming them.
            (edit(services, "default_azs = \"default-two-azs\"", "default_azs = \"default-two-azs\", zones = 2"), String::new(), "SERVICES_PARSE"),
            (services.to_string(), format!("{}weight = 1\n", derived("private", "reader", "aux", "replication")), "LINKS_PARSE"),
            (format!("{services}\n{}", door), links.to_string(), "SERVICE_DUPLICATE_ROLE"),
            (services.to_string(), edit(links, cognito, &format!("{cognito}to_role.writer = \"read\"\n")), "LINK_KIND_AND_ROLE"),
        ];
        assert_eq!(cases.len(), 25);
        for (services, links, code) in &cases {
            let e = Rules::load(services, rules, labels, links).err().unwrap_or_else(|| panic!("{code} not reported"));
            let codes: Vec<_> = e.iter().map(|p| p.code.as_str()).collect();
            assert_eq!(codes, [*code], "{e:?}");
        }
    }

    // Fails if the place traffic leaves the VPC for cannot be told from the data.
    #[test]
    fn the_internet_is_where_traffic_leaves() {
        let r = Rules::builtin();
        let egress: Vec<_> = r.service_keys().into_iter().filter(|k| r.service(k).unwrap().egress).collect();
        assert_eq!(egress, ["internet"]);
    }

    // Fails if the reasons the VPC and its zones get cannot be read from the data of the load
    // balancer, of Aurora, of EC2, of ECS, of EKS or of RDS, if one is written wrong, or if another
    // service is given them.
    #[test]
    fn the_load_balancer_and_aurora_give_the_vpc_its_reasons() {
        let r = Rules::builtin();
        let alb = VpcReasons { vpc: "load-balancer-in-vpc".into(), az: vec!["alb-spans-two-azs".into()], default_azs: "default-two-azs".into() };
        let aurora = VpcReasons {
            vpc: "aurora-cluster-in-vpc".into(),
            az: vec!["aurora-subnet-group-two-azs".into()],
            default_azs: "default-two-azs-for-database".into(),
        };
        assert_eq!(r.service("alb").unwrap().vpc_reasons.as_ref(), Some(&alb));
        assert_eq!(r.service("aurora").unwrap().vpc_reasons.as_ref(), Some(&aurora));
        let ec2 = VpcReasons {
            vpc: "ec2-instance-in-subnet".into(),
            az: vec!["subnet-in-one-az".into()],
            default_azs: "default-two-azs-for-instances".into(),
        };
        assert_eq!(r.service("ec2").unwrap().vpc_reasons.as_ref(), Some(&ec2));
        let rds = VpcReasons {
            vpc: "db-instance-in-vpc".into(),
            az: vec!["db-subnet-group-two-azs".into()],
            default_azs: "default-two-azs-for-database".into(),
        };
        assert_eq!(r.service("rds").unwrap().vpc_reasons.as_ref(), Some(&rds));
        let eks = VpcReasons {
            vpc: "eks-cluster-in-vpc".into(),
            az: vec!["eks-subnets-two-azs".into()],
            default_azs: "default-two-azs-for-cluster".into(),
        };
        assert_eq!(r.service("eks").unwrap().vpc_reasons.as_ref(), Some(&eks));
        let ecs = VpcReasons {
            vpc: "ecs-tasks-in-subnet".into(),
            az: vec!["subnet-in-one-az".into()],
            default_azs: "default-two-azs-for-tasks".into(),
        };
        assert_eq!(r.service("ecs").unwrap().vpc_reasons.as_ref(), Some(&ecs));
        for k in r.service_keys().into_iter().filter(|k| !["alb", "aurora", "ec2", "ecs", "eks", "rds"].contains(&k.as_str())) {
            assert_eq!(r.service(&k).unwrap().vpc_reasons, None, "{k}");
        }
    }

    #[test]
    fn require_lists_the_missing_rules() {
        let r = Rules::builtin();
        assert!(r.require(&["default-region"]).is_empty());
        let e = r.require(&["default-region", "no-such-rule"]);
        assert_eq!(e.len(), 1);
        assert_eq!((e[0].code.as_str(), e[0].at.as_deref()), ("RULE_MISSING", Some("no-such-rule")));
    }
}
