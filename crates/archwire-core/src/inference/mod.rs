//! Inference: checks a definition against the rules data and derives the semantic model.
//!
//! The same checks run for every definition, in this order: names, settings, connections,
//! whether the main flows are reached, limits, and the answers given to holes. Whether a
//! definition has a VPC is decided before them, from the scope of the services it writes.
//! A definition without a VPC part is then built with every written part as one node and every
//! connection as one edge, with the labels, limits and reasons of links.toml. A definition with
//! one also gets per-zone copies of its private parts, the gateways its traffic needs, and the
//! reasons for the VPC, its zones and subnets and every part added, from the same checked result.

mod build;
mod links;
mod reasons;

pub(crate) use links::check_names;

/// True when the definition's accepted main flows hold a loop that stays inside the subnets of
/// the VPC, which is drawn. For the tests that count such definitions.
#[cfg(test)]
pub(crate) fn main_flow_loop_inside_subnets(def: &Definition, rules: &Rules) -> bool {
    let accepted: Vec<(&Link, &LinkRule)> =
        def.links.iter().filter_map(|l| rules.link(&l.from.service, &l.to.service, l.rel).map(|rule| (l, rule))).collect();
    links::main_flow_loops(rules, &accepted).iter().any(|lp| lp.in_subnets)
}

use crate::def::{Definition, Link, Ref, Rel};
use crate::diag::{Diagnostics, Problem, Versions};
use crate::model::{Area, Axis, Model, Tier};
use crate::rules::{Lang, LinkRule, Place, Rules, Scope, Service, Subnet};

/// The rules this module's code names itself; the rest come from the data, which loading checks.
pub(crate) const RULES: [&str; 15] = [
    "resources-inside-aws-cloud-frame",
    "resources-inside-region-frame",
    "default-region",
    "global-service-outside-region",
    "regional-service-outside-vpc",
    "public-and-private-subnet-per-az",
    "public-subnet-per-az",
    "private-subnet-per-az",
    "compute-in-private",
    "database-in-private",
    "aurora-writer-reader",
    "internet-facing-alb-in-vpc-with-igw",
    "private-egress-through-nat",
    "nat-device-is-nat-gateway",
    "nat-per-az",
];

/// The settings a definition with a VPC may write.
const VPC_SETTINGS: [&str; 6] = ["azs", "direction", "lang", "nat", "readers", "region"];
/// The settings a definition without a VPC may write.
const FLOW_SETTINGS: [&str; 3] = ["direction", "lang", "region"];
const AZ_COUNTS: [&str; 2] = ["2", "3"];
const REGIONS: [&str; 1] = ["ap-northeast-1"];
const LANGS: [&str; 2] = ["en", "ja"];
const DIRECTIONS: [&str; 2] = ["down", "right"];
const NAT_MODES: [&str; 2] = ["per-az", "single"];

/// Every setting a definition may write, in key order, with the values the checks below accept
/// and whether only a definition with a VPC may write it.
pub fn settings() -> Vec<(&'static str, Vec<String>, bool)> {
    let most_azs: usize = AZ_COUNTS.iter().map(|n| n.parse::<usize>().expect("listed value")).max().expect("listed values");
    VPC_SETTINGS
        .iter()
        .map(|&key| {
            let values = match key {
                "azs" => strings(&AZ_COUNTS),
                "direction" => strings(&DIRECTIONS),
                "lang" => strings(&LANGS),
                "nat" => strings(&NAT_MODES),
                "readers" => (1..most_azs).map(|n| n.to_string()).collect(),
                "region" => strings(&REGIONS),
                other => unreachable!("no values for the setting `{other}`"),
            };
            (key, values, !FLOW_SETTINGS.contains(&key))
        })
        .collect()
}

/// The settings a model is built with.
pub(crate) struct Settings {
    region: String,
    lang: Lang,
    direction: Option<Axis>,
    /// The number of Availability Zones: 2 unless a definition with a VPC writes `azs`.
    azs: usize,
    /// The number of Readers of a Writer: one fewer than the zones unless `readers` is written.
    readers: usize,
    /// `nat: single`: one NAT gateway in the first zone instead of one in every zone.
    nat_single: bool,
}

/// What the checks found in a definition that passed them.
struct Checked<'a> {
    /// The definition writes a part of a service whose scope is the VPC.
    vpc: bool,
    settings: Settings,
    parts: Vec<&'a Ref>,
    accepted: Vec<(&'a Link, &'a LinkRule)>,
    /// Kind holes, answered or not, in the order the parts are drawn in.
    kinds: Vec<(String, &'a Ref)>,
    /// Routes of the lines from a private subnet out of the VPC, in the order written.
    routes: Vec<Route<'a>>,
}

/// The route of a main flow from a part in a private subnet to a Regional part outside the VPC.
struct Route<'a> {
    /// `route.<from>.<to>`, the key an answer is given under.
    id: String,
    link: &'a Link,
    /// The routes the target's service and kind allow, in the order of `ROUTE_CHOICES`.
    choices: Vec<String>,
    /// The rule that says why a route is left out of `choices`.
    rule: Option<String>,
}

impl Route<'_> {
    /// The one route the target allows: then the route is not a hole, and is taken without an answer.
    fn only(&self) -> Option<&str> {
        match self.choices.as_slice() {
            [one] => Some(one),
            _ => None,
        }
    }

    /// The route taken: the answer given in `choose`, else the only route allowed.
    fn taken<'d>(&'d self, def: &'d Definition) -> Option<&'d str> {
        def.choose.get(&self.id).map(String::as_str).or(self.only())
    }
}

fn problem(code: &str, at: &str, got: &str, allowed: Vec<String>, message: String) -> Problem {
    Problem { code: code.into(), at: Some(at.into()), got: Some(got.into()), allowed, rule: None, message }
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|s| s.to_string()).collect()
}

fn bad_setting(errors: &mut Vec<Problem>, key: &str, got: &str, allowed: Vec<String>) {
    errors.push(problem("BAD_SETTING", &format!("set.{key}"), got, allowed, format!("`{got}` is not a valid value for `{key}`")));
}

pub fn infer(def: &Definition, rules: &Rules) -> (Option<Model>, Diagnostics) {
    let mut diag = Diagnostics {
        versions: Versions { archwire: env!("CARGO_PKG_VERSION").to_string(), rules: rules.version.clone() },
        ..Default::default()
    };
    let Some(checked) = check(def, rules, &mut diag) else { return (None, diag) };
    // Every service a definition can write in the VPC has `vpc_reasons`, which loading checks, so
    // the VPC and its zones always get the reasons of the parts in it.
    let model = if checked.vpc {
        match build::vpc_model(def, rules, &checked) {
            Ok(m) => m,
            Err(errors) => {
                diag.errors = errors;
                return (None, diag);
            }
        }
    } else {
        build::build(def, rules, &checked.parts, &checked.accepted, &checked.kinds, &checked.settings)
    };
    reasons::explain(def, rules, &model, &checked, &mut diag);
    (Some(model), diag)
}

/// The checked parts and connections in the order the model is built and explained in, which
/// does not depend on where the auxiliary lines are written, or where the association lines are
/// written among the other lines. Every later stage reads the model's order as its last
/// tie-break, so lines written in another order once took other lanes and other places.
///
/// The main connections stay as written: the order of the main flows is the order the diagram
/// reads. The other connections come after them, by the first place in the main connections of
/// the end that comes first there and then of the other end (a part no main connection names
/// comes after every part one names), then associations before auxiliary flows (an attached
/// part takes the rank of its part first). Associations then keep the order they are written in,
/// which says where the parts attached to one part go; auxiliary flows go by the names of their
/// ends. The parts are those the main connections name, as they first appear there, then the
/// others, as they first appear in the other connections in that order. The kind holes follow the
/// order of the parts, so they do not depend on those lines either. Every hole keeps the place
/// it was found at.
fn drawing_order<'a>(parts: Vec<&'a Ref>, accepted: Vec<(&'a Link, &'a LinkRule)>) -> (Vec<&'a Ref>, Vec<(&'a Link, &'a LinkRule)>) {
    let (main, mut side): (Vec<_>, Vec<_>) = accepted.into_iter().enumerate().partition(|(_, (l, _))| l.rel == Rel::Main);
    let mut names: Vec<&str> = Vec::new();
    for (_, (l, _)) in &main {
        for n in [l.from.name.as_str(), l.to.name.as_str()] {
            if !names.contains(&n) {
                names.push(n);
            }
        }
    }
    let place = |n: &str| names.iter().position(|m| *m == n).unwrap_or(usize::MAX);
    side.sort_by_key(|&(written, (l, _))| {
        let (a, b) = (place(&l.from.name), place(&l.to.name));
        let assoc = l.rel == Rel::Assoc;
        (a.min(b), a.max(b), !assoc, if assoc { written } else { 0 }, l.from.name.clone(), l.to.name.clone())
    });
    let accepted: Vec<_> = main.into_iter().chain(side).map(|(_, a)| a).collect();
    let mut ordered: Vec<&Ref> = Vec::new();
    let names = accepted.iter().flat_map(|(l, _)| [l.from.name.as_str(), l.to.name.as_str()]);
    for r in names.filter_map(|n| parts.iter().find(|r| r.name == n)).chain(&parts) {
        if !ordered.iter().any(|o| o.name == r.name) {
            ordered.push(r);
        }
    }
    (ordered, accepted)
}

/// Every check, in order, adding its errors to `diag`; None if any check stopped the definition.
fn check<'a>(def: &'a Definition, rules: &'a Rules, diag: &mut Diagnostics) -> Option<Checked<'a>> {
    diag.errors = rules.require(&RULES);
    if !diag.errors.is_empty() {
        return None;
    }
    let vpc = def
        .links
        .iter()
        .flat_map(|l| [&l.from, &l.to])
        .any(|r| rules.service(&r.service).is_some_and(|s| s.scope == Scope::Vpc));
    let errors = &mut diag.errors;

    let names_ok = check_names(def, rules, errors);
    let settings = check_settings(def, vpc, errors);
    let parts = links::parts(def);
    let accepted = if names_ok { links::check_links(def, rules, &parts, errors) } else { Vec::new() };
    let (parts, accepted) = drawing_order(parts, accepted);
    let kinds = links::kind_holes(rules, &parts);
    let routes = links::route_holes(def, rules, &accepted);
    links::check_choices(def, rules, &kinds, &routes, errors);
    if !diag.errors.is_empty() {
        return None;
    }
    Some(Checked { vpc, settings, parts, accepted, kinds, routes })
}

/// The settings in this order: `azs`, `region`, `lang`, `direction`, `nat`, `readers`, then
/// the keys the definition may not write. Without a VPC only `direction`, `lang` and `region`
/// may be written.
fn check_settings(def: &Definition, vpc: bool, errors: &mut Vec<Problem>) -> Settings {
    let get = |key: &str| def.set.get(key).map(String::as_str);
    let allowed: &[&str] = if vpc { &VPC_SETTINGS } else { &FLOW_SETTINGS };

    let mut azs = 2;
    if vpc {
        match get("azs") {
            None => {}
            Some(v) if AZ_COUNTS.contains(&v) => azs = v.parse().expect("listed value"),
            Some(v) => bad_setting(errors, "azs", v, strings(&AZ_COUNTS)),
        }
    }
    let region = check_region(def, errors);
    let lang = check_lang(def, errors);
    let direction = check_direction(def, errors);
    let mut readers = azs - 1;
    let mut nat_single = false;
    if vpc {
        match get("nat") {
            None | Some("per-az") => {}
            Some("single") => nat_single = true,
            Some(v) => bad_setting(errors, "nat", v, strings(&NAT_MODES)),
        }
        if let Some(v) = get("readers") {
            match v.parse::<usize>() {
                Ok(n) if (1..azs).contains(&n) => readers = n,
                _ => bad_setting(errors, "readers", v, (1..azs).map(|n| n.to_string()).collect()),
            }
        }
    }
    for key in def.set.keys().filter(|k| !allowed.contains(&k.as_str())) {
        errors.push(problem("UNKNOWN_SETTING", &format!("set.{key}"), key, strings(allowed), format!("unknown setting `{key}`")));
    }
    Settings { region, lang, direction, azs, readers, nat_single }
}

/// The value of `set.region`, ap-northeast-1 when it is not written. A value outside the list
/// adds BAD_SETTING.
pub(crate) fn check_region(def: &Definition, errors: &mut Vec<Problem>) -> String {
    match def.set.get("region").map(String::as_str) {
        Some(v) if !REGIONS.contains(&v) => {
            bad_setting(errors, "region", v, strings(&REGIONS));
            REGIONS[0].to_string()
        }
        v => v.unwrap_or(REGIONS[0]).to_string(),
    }
}

/// The value of `set.lang`, English when it is not written. A value outside the list adds BAD_SETTING.
pub(crate) fn check_lang(def: &Definition, errors: &mut Vec<Problem>) -> Lang {
    match def.set.get("lang").map(String::as_str) {
        None | Some("en") => Lang::En,
        Some("ja") => Lang::Ja,
        Some(v) => {
            bad_setting(errors, "lang", v, strings(&LANGS));
            Lang::En
        }
    }
}

/// `set.direction`: None when it is not written; a value other than `down` and `right` adds BAD_SETTING.
pub(crate) fn check_direction(def: &Definition, errors: &mut Vec<Problem>) -> Option<Axis> {
    match def.set.get("direction").map(String::as_str) {
        None => None,
        Some("down") => Some(Axis::Down),
        Some("right") => Some(Axis::Right),
        Some(v) => {
            bad_setting(errors, "direction", v, strings(&DIRECTIONS));
            None
        }
    }
}

/// The area a part of this service belongs to, from its scope, subnet and place in the rules data.
pub(crate) fn area_of(service: &Service) -> Area {
    match (service.scope, service.place, service.subnet) {
        (Scope::Outside, _, _) => Area::Outside,
        (Scope::Global, _, _) => Area::Cloud,
        (Scope::Regional, _, _) => Area::Region,
        (Scope::Vpc, Place::Gateway, _) => Area::VpcEdge,
        (Scope::Vpc, _, Some(Subnet::Private)) => Area::Subnet(Tier::Private),
        // Loading the rules data stops a VPC service that is neither a gateway nor in a subnet,
        // so `None` never reaches here.
        (Scope::Vpc, _, Some(Subnet::Public) | None) => Area::Subnet(Tier::Public),
    }
}

#[cfg(test)]
mod tests {
    use super::reasons::derived;
    use super::*;
    use crate::def::Rel::{self, Aux, Main};

    fn run(src: &str) -> (Option<Model>, Diagnostics) { infer(&crate::def::parse(src).unwrap(), &Rules::builtin()) }
    fn label(m: &Model, a: &str, b: &str) -> String { m.edges.iter().find(|e| e.from == a && e.to == b).unwrap().label.clone() }
    fn rules_of(d: &Diagnostics, t: &str) -> Vec<String> { d.derived.iter().filter(|x| x.target == t).map(|x| x.rule.clone()).collect() }
    fn first(d: &Diagnostics) -> (&str, Option<&str>, Option<&str>) {
        let e = &d.errors[0];
        (e.code.as_str(), e.at.as_deref(), e.got.as_deref())
    }
    const API: &str = "flows:\n  - user -> cloudfront -> s3\n  - user -> apigateway(http) -> lambda -> dynamodb\n  - cognito -- apigateway\n  - lambda ~> cloudwatch\nset:\n  lang: ja\n";
    const B: &str = "flows:\n  - user -> apigateway(http) -> lambda\n";

    #[test]
    fn the_target_definition_infers_parts_labels_and_reasons() {
        let (m, d) = run(API);
        let m = m.unwrap();
        assert_eq!(d.exit_code(), 0);
        let ids: Vec<_> = m.nodes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, ["user","cloudfront","s3","apigateway","lambda","dynamodb","cognito","cloudwatch"]);
        let areas: Vec<_> = m.nodes.iter().map(|n| (n.id.as_str(), n.area)).collect();
        let (o, c, r) = (Area::Outside, Area::Cloud, Area::Region);
        assert_eq!(areas, [("user", o), ("cloudfront", c), ("s3", r), ("apigateway", r), ("lambda", r), ("dynamodb", r), ("cognito", r), ("cloudwatch", r)]);
        assert!(m.azs.is_empty());
        assert_eq!([label(&m,"user","apigateway"), label(&m,"apigateway","lambda"), label(&m,"lambda","dynamodb"), label(&m,"cloudfront","s3"), label(&m,"cognito","apigateway"), label(&m,"lambda","cloudwatch")],
                   ["https", "invoke", "read_write", "static_files", "jwt_authorizer", "logs_metrics"]);
        assert_eq!(rules_of(&d, "apigateway"), ["regional-service-outside-vpc", "http-api-jwt-authorizer"]);
        assert_eq!(rules_of(&d, "cognito"), ["cognito-user-pool-in-one-region"]);
        assert_eq!(rules_of(&d, "lambda"), ["regional-service-outside-vpc"]);
        assert_eq!(rules_of(&d, "cloudfront"), ["global-service-outside-region"]);
        assert_eq!(rules_of(&d, "aws-cloud"), ["resources-inside-aws-cloud-frame"]);
        assert_eq!(rules_of(&d, "region"), ["resources-inside-region-frame", "default-region"]);
        assert!(["vpc", "az", "subnet"].iter().all(|t| rules_of(&d, t).is_empty()));
        assert!(d.notes.is_empty());
        // The frames are added by archwire; the parts were written in the definition.
        for x in &d.derived {
            assert_eq!(x.added, ["aws-cloud", "region"].contains(&x.target.as_str()), "{} {}", x.target, x.rule);
        }
        assert!(d.derived.iter().any(|x| x.added) && d.derived.iter().any(|x| !x.added));
    }

    #[test]
    fn an_authorizer_reason_goes_only_to_the_api_it_is_on() {
        let (m, d) = run("flows:\n  - user -> apigateway(http) -> lambda\n  - user -> apigateway.admin(rest) -> lambda.admin\n  - cognito -- apigateway.admin\n");
        let m = m.unwrap();
        assert_eq!(rules_of(&d, "apigateway"), ["regional-service-outside-vpc"]);
        assert_eq!(rules_of(&d, "apigateway.admin"), ["regional-service-outside-vpc", "rest-api-cognito-authorizer"]);
        assert_eq!(label(&m, "cognito", "apigateway.admin"), "cognito_authorizer");
        assert!(d.derived.iter().filter(|x| x.target.starts_with("apigateway")).all(|x| !x.added));
    }

    /// The built-in rules.toml without one rule.
    fn rules_without(id: &str) -> Result<Rules, Vec<crate::diag::Problem>> {
        let text = include_str!("../../../../rules/aws/rules.toml");
        let start = text.find(&format!("[[rule]]\nid = \"{id}\"")).unwrap();
        let end = text[start + 1..].find("[[rule]]").map_or(text.len(), |e| start + 1 + e);
        let rules = format!("{}{}", &text[..start], &text[end..]);
        Rules::load(
            include_str!("../../../../rules/aws/services.toml"),
            &rules,
            include_str!("../../../../rules/aws/labels.toml"),
            include_str!("../../../../rules/aws/links.toml"),
        )
    }

    #[test]
    fn a_rule_the_code_names_but_the_data_lacks_is_an_error_not_a_panic() {
        type Infer = fn(&Definition, &Rules) -> (Option<Model>, Diagnostics);
        let api = crate::def::parse(API).unwrap();
        let web = crate::def::parse("flows:\n  - user -> alb -> ecs -> aurora\n  - ecs -> internet\n").unwrap();
        let runs: [(&[&str], &Definition, Infer); 2] = [(&RULES, &api, infer), (&RULES, &web, infer)];
        // The rules the data names too, so loading already stops: by where in the data they are named.
        let named_by_links = ["cloudfront-certificate-in-us-east-1"];
        let named_by_services = ["load-balancer-in-vpc", "alb-spans-two-azs", "default-two-azs"];
        for (ids, def, run) in runs {
            for id in ids {
                let stops_loading = if named_by_links.contains(id) {
                    Some("LINK_UNKNOWN_RULE")
                } else if named_by_services.contains(id) {
                    Some("SERVICE_UNKNOWN_RULE")
                } else {
                    None
                };
                match (rules_without(id), stops_loading) {
                    (Err(e), Some(code)) => assert_eq!(e[0].code, code, "{id}"),
                    (Ok(rules), None) => {
                        let (m, d) = run(def, &rules);
                        assert!(m.is_none(), "{id}");
                        assert_eq!((d.errors[0].code.as_str(), d.errors[0].at.as_deref()), ("RULE_MISSING", Some(*id)));
                    }
                    (Err(e), None) => panic!("loading stopped without {id}: {e:?}"),
                    (Ok(_), Some(code)) => panic!("loading did not stop with {code} without {id}"),
                }
            }
        }
    }

    /// Every file of this module, so the rules its code names are all looked at.
    const SOURCES: [(&str, &str); 4] = [
        ("build.rs", include_str!("build.rs")),
        ("links.rs", include_str!("links.rs")),
        ("mod.rs", include_str!("mod.rs")),
        ("reasons.rs", include_str!("reasons.rs")),
    ];

    /// Rust source read once: the code without its line comments, and each ordinary string in
    /// it, with the place in that code where the string opens.
    struct Code {
        text: String,
        strings: Vec<(usize, String)>,
    }

    /// Reads Rust source in one pass. Line comments (`//` to the end of the line, outside a string
    /// or a character literal) are left out, and each ordinary string is kept as written between
    /// its quotes. Only line comments, ordinary strings closed on their own line and character
    /// literals without a `"` are read; any other way of writing that could hide or split a string
    /// (`/*`, a raw string `r"` or `r#"`, a string left open at the end of its line, a character
    /// literal holding `"`) is an error naming the file and the line. A `'` opens a character
    /// literal when one character, or one escape, and a `'` follow it; otherwise it is a lifetime
    /// or a label.
    fn read_code(file: &str, src: &str) -> Result<Code, String> {
        let ident = |c: Option<&u8>| c.is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_');
        let mut code = Code { text: String::new(), strings: Vec::new() };
        for (n, line) in src.lines().enumerate() {
            let at = |what: &str| format!("{file}:{}: {what} is not read by this test; write it with `//` and strings on one line", n + 1);
            let bytes = line.as_bytes();
            let base = code.text.len();
            let (mut open, mut escaped, mut end) = (None::<usize>, false, line.len());
            let mut i = 0;
            while i < bytes.len() {
                let c = bytes[i];
                if let Some(from) = open {
                    match c {
                        _ if escaped => escaped = false,
                        b'\\' => escaped = true,
                        b'"' => {
                            code.strings.push((base + from, line[from + 1..i].to_string()));
                            open = None;
                        }
                        _ => {}
                    }
                    i += 1;
                    continue;
                }
                let before = |k: usize| if i >= k { bytes.get(i - k) } else { None };
                match c {
                    b'"' => open = Some(i),
                    b'\'' => {
                        let close = if bytes.get(i + 1) == Some(&b'\\') {
                            bytes.get(i + 3..).and_then(|rest| rest.iter().position(|&b| b == b'\'')).map(|p| i + 3 + p)
                        } else {
                            let len = line[i + 1..].chars().next().map_or(0, char::len_utf8);
                            (len > 0 && bytes.get(i + 1 + len) == Some(&b'\'')).then_some(i + 1 + len)
                        };
                        if let Some(close) = close {
                            if line[i + 1..close].contains('"') {
                                return Err(at("a character literal holding `\"`"));
                            }
                            i = close + 1;
                            continue;
                        }
                    }
                    b'/' if bytes.get(i + 1) == Some(&b'/') => {
                        end = i;
                        break;
                    }
                    b'/' if bytes.get(i + 1) == Some(&b'*') => return Err(at("a block comment `/*`")),
                    b'*' if bytes.get(i + 1) == Some(&b'/') => return Err(at("the end of a block comment `*/`")),
                    b'r' if matches!(bytes.get(i + 1), Some(b'"') | Some(b'#'))
                        && (!ident(before(1)) || (before(1) == Some(&b'b') && !ident(before(2)))) =>
                    {
                        return Err(at("a raw string"))
                    }
                    _ => {}
                }
                i += 1;
            }
            if open.is_some() {
                return Err(at("a string that goes on past its line"));
            }
            code.text.push_str(&line[..end]);
            code.text.push('\n');
        }
        Ok(code)
    }

    // Fails if a rule id written only in a line comment is counted as one the code names, a string
    // is read apart from the comments around it, or a way of writing the reading does not follow
    // (`/*`, raw strings, strings over lines, a `"` in a character literal) passes.
    #[test]
    fn a_rule_named_only_in_a_comment_is_not_used() {
        let strings = |src: &str| read_code("x.rs", src).unwrap().strings.into_iter().map(|(_, s)| s).collect::<Vec<_>>();
        let src = "let a = \"nat-per-az\"; // \"default-region\"\n/// \"compute-in-private\"\nlet b = \"a // b \\\" c\";\n";
        let code = read_code("x.rs", src).unwrap();
        assert_eq!(code.text, "let a = \"nat-per-az\"; \n\nlet b = \"a // b \\\" c\";\n");
        assert_eq!(code.strings, [(8, "nat-per-az".to_string()), (32, "a // b \\\" c".to_string())]);
        let fails = [
            ("let a = 1;\nlet b = 2; /* \"default-region\" */\n", "x.rs:2: a block comment `/*`"),
            ("let a = r\"default-region\";\n", "x.rs:1: a raw string"),
            ("let a = r#\"de\"fault\"#;\n", "x.rs:1: a raw string"),
            ("let a = br\"x\";\n", "x.rs:1: a raw string"),
            ("let a = 1;\n\nlet b = \"one\ntwo\";\n", "x.rs:3: a string that goes on past its line"),
            ("let a = '\"'; /* comment */ let b = '\"';\n", "x.rs:1: a character literal holding `\"`"),
            ("let a = 1;\nlet b = b'\"';\n", "x.rs:2: a character literal holding `\"`"),
            ("let a = '\\\"';\n", "x.rs:1: a character literal holding `\"`"),
        ];
        for (src, want) in fails {
            let e = read_code("x.rs", src).err().unwrap_or_else(|| panic!("{src:?} was read"));
            assert!(e.starts_with(want), "{src:?}: {e}");
        }
        // Names that only end in `r` before a string are not raw strings.
        assert!(read_code("x.rs", "let a = for_r(\"x\"); let b = matches!(c, br);\n").is_ok());
        // Lifetimes, labels and character literals without `"` are read past, and a `/` or a `'`
        // in a character literal neither starts a comment nor hides a string.
        assert_eq!(strings("fn f<'a>(x: &'a str) -> &'a str { 'outer: loop { break 'outer; } x }\n"), Vec::<String>::new());
        assert_eq!(strings("let c = '/'; let d = '\\''; let s = \"nat-per-az\"; // \"default-region\"\n"), ["nat-per-az"]);
        assert_eq!(strings("let c = 'é'; let s = \"nat-per-az\"; let u = '\\u{1F600}';\n"), ["nat-per-az"]);
    }

    // Fails if the code names a rule missing from RULES, or a file of this module is not read for it,
    // or a rule id in a comment is counted as named.
    #[test]
    fn the_rule_lists_hold_every_rule_the_code_names() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("inference");
        let mut files: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".rs"))
            .collect();
        files.sort();
        assert_eq!(files, SOURCES.iter().map(|(n, _)| n.to_string()).collect::<Vec<_>>());
        let r = Rules::builtin();
        // The rules the code uses: every string the rules data knows as a rule, outside the tests
        // and outside the declaration of RULES itself.
        let mut used: Vec<String> = Vec::new();
        for (name, src) in SOURCES {
            let code = read_code(name, src.find("#[cfg(test)]").map_or(src, |i| &src[..i])).unwrap_or_else(|e| panic!("{e}"));
            let declared = code.text.find("pub(crate) const RULES").map(|start| {
                let end = start + code.text[start..].find("];").expect("the list ends") + 2;
                assert!(name == "mod.rs" && code.text[end..].find("const RULES").is_none(), "RULES is declared once, in mod.rs");
                start..end
            });
            for (_, lit) in code.strings.iter().filter(|(at, _)| !declared.as_ref().is_some_and(|d| d.contains(at))) {
                let lit = lit.as_str();
                if r.require(&[lit]).is_empty() && !used.iter().any(|u| u == lit) {
                    used.push(lit.to_string());
                }
            }
        }
        let mut listed: Vec<String> = RULES.iter().map(|s| s.to_string()).collect();
        listed.sort();
        let n = listed.len();
        listed.dedup();
        assert_eq!(listed.len(), n, "a rule is listed twice in RULES");
        used.sort();
        assert_eq!(used, listed, "RULES must hold exactly the rules the code names");
        assert!(r.require(&RULES).is_empty());
    }

    #[test]
    fn a_rest_api_gets_the_cognito_authorizer() {
        let (m, d) = run("flows:\n  - user -> apigateway(rest) -> lambda\n  - cognito -- apigateway\n");
        assert_eq!(label(&m.unwrap(), "cognito", "apigateway"), "cognito_authorizer");
        assert_eq!(rules_of(&d, "apigateway"), ["regional-service-outside-vpc", "rest-api-cognito-authorizer"]);
    }

    #[test]
    fn a_written_region_still_gives_the_frame_a_reason() {
        let (_, d) = run(&format!("{B}set:\n  region: ap-northeast-1\n"));
        assert_eq!(rules_of(&d, "region"), ["resources-inside-region-frame"]);
    }

    // Fails if an association to a part off the main flows is accepted.
    #[test]
    fn a_web_acl_on_an_unreached_distribution_stops() {
        let (m, d) = run("flows:\n  - user -> alb -> ecs\n  - waf -- cloudfront\n");
        assert!(m.is_none());
        assert_eq!(d.errors.len(), 1, "{:?}", d.errors);
        assert_eq!(first(&d), ("UNSUPPORTED", Some("flows[1]"), Some("waf -- cloudfront")));
        assert_eq!(d.errors[0].message, "`waf -- cloudfront` needs `cloudfront` on a main flow (->) from `cloudtrail`, `cloudwatch`, `codepipeline`, `config`, `ec2`, `eventbridge`, `guardduty`, `inspector`, `s3`, `securityhub`, `user`");
    }

    #[test]
    fn pairs_outside_the_list_stop() {
        for line in [
            "user -> dynamodb",
            "cloudfront -> lambda",
            "apigateway -- cognito",
            "waf -- apigateway",
            "sns -> eventbridge",
            "securityhub -> guardduty",
            "guardduty ~> eventbridge",
            "s3 -> athena",
            "athena -- glue",
            "athena -> glue",
            "s3 -> securitylake",
            "sqs -> securitylake",
            "securitylake -> athena",
            "guardduty -> securitylake",
            "waf -> securitylake",
            "cognito -> user",
            "user -> sqs",
            "user -> securitylake",
        ] {
            let (m, d) = run(&format!("{B}  - {line}\n"));
            assert!(m.is_none(), "{line}");
            assert_eq!(first(&d), ("UNSUPPORTED", Some("flows[1]"), Some(line)), "{line}");
            assert_eq!(d.errors[0].message, format!("`{line}` is not a supported connection"));
        }
    }

    // Fails if an auxiliary line from CloudFront is accepted while CloudFront is not on a main flow,
    // or stopped while it is.
    #[test]
    fn a_cloudfront_side_line_needs_cloudfront_on_a_main_flow() {
        let (m, d) = run(&format!("{B}  - cloudfront ~> cloudwatch\n"));
        assert!(m.is_none());
        assert_eq!(d.errors.len(), 1, "{:?}", d.errors);
        assert_eq!(first(&d), ("UNSUPPORTED", Some("flows[1]"), Some("cloudfront ~> cloudwatch")));
        assert_eq!(d.errors[0].message, "`cloudfront ~> cloudwatch` needs `cloudfront` on a main flow (->) from `cloudtrail`, `cloudwatch`, `codepipeline`, `config`, `ec2`, `eventbridge`, `guardduty`, `inspector`, `s3`, `securityhub`, `user`");
        let (m, d) = run("flows:\n  - user -> cloudfront -> s3\n  - cloudfront ~> cloudwatch\n");
        assert!(d.errors.is_empty(), "{:?}", d.errors);
        assert!(m.is_some());
        assert_eq!(d.exit_code(), 0);
    }

    #[test]
    fn every_main_flow_starts_from_the_user() {
        let (m, d) = run("flows:\n  - lambda -> dynamodb\n");
        assert!(m.is_none());
        assert_eq!((d.errors[0].code.as_str(), d.errors[0].at.as_deref()), ("UNSUPPORTED", Some("flows[0]")));
        let (m, d) = run("flows:\n  - cognito -- apigateway(http)\n");
        assert!(m.is_none());
        assert_eq!((d.errors[0].code.as_str(), d.errors[0].at.as_deref()), ("UNSUPPORTED", Some("flows")));
    }

    // Fails if a detection service stops being a starting point, or the list of starting points grows by accident.
    #[test]
    fn the_detection_flows_start_from_their_services() {
        let defs = [
            "flows:\n  - guardduty -> securityhub -> eventbridge -> sns\n  - inspector -> securityhub\n  - config -> securityhub\nset:\n  lang: ja\n",
            "flows:\n  - guardduty -> securityhub -> eventbridge -> stepfunctions\n  - stepfunctions -> ssm\n  - stepfunctions -> sns\n",
            "flows:\n  - cloudtrail -> cloudwatch -> sns\n  - cloudtrail -> s3\n",
            "flows:\n  - config -> ssm\n",
        ];
        for src in defs {
            let (m, d) = run(src);
            assert!(d.errors.is_empty(), "{src}: {:?}", d.errors);
            assert!(m.is_some(), "{src}");
            assert_eq!(d.exit_code(), 0, "{src}");
        }
    }

    // Fails if a service that only receives starts a flow.
    #[test]
    fn a_flow_from_a_receiving_service_still_stops() {
        let (m, d) = run("flows:\n  - stepfunctions -> sns\n");
        assert!(m.is_none());
        assert_eq!(first(&d), ("UNSUPPORTED", Some("flows[0]"), Some("stepfunctions -> sns")));
        assert_eq!(
            d.errors[0].message,
            "`stepfunctions -> sns` is not reached by main flows (->) from `cloudtrail`, `cloudwatch`, `codepipeline`, `config`, `ec2`, `eventbridge`, `guardduty`, `inspector`, `s3`, `securityhub`, `user`"
        );
        let (m, d) = run("flows:\n  - lambda -> dynamodb\n");
        assert!(m.is_none());
        assert_eq!(first(&d), ("UNSUPPORTED", Some("flows[0]"), Some("lambda -> dynamodb")));
    }

    // Fails if an alarm reached only by a side line cannot start the notification.
    // Fails if one of the pairs of the detection flows stops, gets another label, or is drawn
    // without its label in English or Japanese. A pair from Step Functions, which starts no flow,
    // is reached through EventBridge.
    #[test]
    fn every_detection_pair_is_accepted_with_its_label() {
        let r = Rules::builtin();
        let pairs = [
            ("guardduty", "eventbridge", "findings", "Findings", "検出結果"),
            ("guardduty", "securityhub", "findings", "Findings", "検出結果"),
            ("inspector", "eventbridge", "findings", "Findings", "検出結果"),
            ("inspector", "securityhub", "findings", "Findings", "検出結果"),
            ("securityhub", "eventbridge", "findings", "Findings", "検出結果"),
            ("config", "eventbridge", "compliance_changes", "Compliance changes", "準拠状態の変化"),
            ("config", "securityhub", "findings", "Findings", "検出結果"),
            ("config", "sns", "notifications", "Notifications", "通知"),
            ("config", "ssm", "remediation", "Remediation", "自動修復"),
            ("cloudtrail", "s3", "log_files", "Log files", "ログファイル"),
            ("cloudtrail", "cloudwatch", "logs", "Logs", "ログ"),
            ("cloudtrail", "eventbridge", "api_calls", "API calls", "API 呼び出し"),
            ("cloudwatch", "sns", "alarms", "Alarms", "アラーム"),
            ("eventbridge", "sns", "by_rule", "Rule", "ルール"),
            ("eventbridge", "stepfunctions", "by_rule", "Rule", "ルール"),
            ("eventbridge", "ssm", "by_rule", "Rule", "ルール"),
            ("stepfunctions", "sns", "publish", "Publish", "発行"),
            ("stepfunctions", "lambda", "invoke", "Invoke", "呼び出し"),
            ("stepfunctions", "ssm", "call", "Call", "呼び出し"),
        ];
        assert_eq!(pairs.len(), 19);
        for (from, to, key, en, ja) in pairs {
            let flows = if from == "stepfunctions" {
                format!("flows:\n  - eventbridge -> stepfunctions\n  - stepfunctions -> {to}\n")
            } else {
                format!("flows:\n  - {from} -> {to}\n")
            };
            let (m, d) = run(&flows);
            assert!(d.errors.is_empty(), "{from} -> {to}: {:?}", d.errors);
            let m = m.unwrap_or_else(|| panic!("{from} -> {to}: no model"));
            assert_eq!(label(&m, from, to), key, "{from} -> {to}");
            assert_eq!((r.text(key, Lang::En).as_str(), r.text(key, Lang::Ja).as_str()), (en, ja), "{from} -> {to}");
            for (lang, text) in [("en", en), ("ja", ja)] {
                let out = crate::compile(&format!("{flows}set:\n  lang: {lang}\n"));
                assert_eq!(out.diagnostics.exit_code(), 0, "{from} -> {to} {lang}: {:?}", out.diagnostics.errors);
                let drawio = out.drawio.unwrap_or_else(|| panic!("{from} -> {to} {lang}: no diagram"));
                assert!(drawio.contains(&format!("value=\"{text}\"")), "{from} -> {to} {lang}: no label {text}");
            }
        }
    }

    // Fails if one of the pairs of the sign-in and log analysis flows stops, gets another label,
    // or is drawn without its label in English or Japanese. A pair whose sender starts no flow is
    // reached from the user or from CloudTrail; the Glue Data Catalog hangs on an Athena that the
    // user reaches.
    #[test]
    fn every_log_analysis_pair_is_accepted_with_its_label() {
        let r = Rules::builtin();
        let pairs = [
            ("user", "cognito", "sign_in", "Sign-in", "サインイン"),
            ("user", "s3", "upload_download", "Upload/Download", "アップロード・ダウンロード"),
            ("user", "athena", "query", "Query", "クエリ"),
            ("athena", "s3", "query", "Query", "クエリ"),
            ("glue", "athena", "table_definitions", "Table definitions", "テーブル定義"),
            ("cloudtrail", "securitylake", "logs", "Logs", "ログ"),
            ("securityhub", "securitylake", "findings", "Findings", "検出結果"),
            ("securitylake", "s3", "data_lake", "Data lake", "データレイク"),
            ("securitylake", "sqs", "new_objects", "New objects", "新しいオブジェクトの通知"),
            ("athena", "securitylake", "query", "Query", "クエリ"),
        ];
        assert_eq!(pairs.len(), 10);
        for (from, to, key, en, ja) in pairs {
            let flows = match from {
                "athena" => format!("flows:\n  - user -> athena -> {to}\n"),
                "glue" => "flows:\n  - user -> athena -> s3\n  - glue -- athena\n".to_string(),
                "securitylake" => format!("flows:\n  - cloudtrail -> securitylake -> {to}\n"),
                _ => format!("flows:\n  - {from} -> {to}\n"),
            };
            let (m, d) = run(&flows);
            assert!(d.errors.is_empty(), "{from} -> {to}: {:?}", d.errors);
            let m = m.unwrap_or_else(|| panic!("{from} -> {to}: no model"));
            assert_eq!(label(&m, from, to), key, "{from} -> {to}");
            assert_eq!((r.text(key, Lang::En).as_str(), r.text(key, Lang::Ja).as_str()), (en, ja), "{from} -> {to}");
            for (lang, text) in [("en", en), ("ja", ja)] {
                let out = crate::compile(&format!("{flows}set:\n  lang: {lang}\n"));
                assert_eq!(out.diagnostics.exit_code(), 0, "{from} -> {to} {lang}: {:?}", out.diagnostics.errors);
                let drawio = out.drawio.unwrap_or_else(|| panic!("{from} -> {to} {lang}: no diagram"));
                assert!(drawio.contains(&format!("value=\"{text}\"")), "{from} -> {to} {lang}: no label {text}");
            }
        }
    }

    // Fails if a definition of the sign-in or log analysis shapes stops or leaves a hole.
    #[test]
    fn the_sign_in_and_log_analysis_shapes_are_drawn() {
        let defs = [
            "flows:\n  - user -> cloudfront -> apigateway(rest) -> lambda -> dynamodb\n  - user -> cognito\n  - cognito -- apigateway\nset:\n  lang: ja\n",
            "flows:\n  - user -> cognito\n  - user -> s3\n",
            "flows:\n  - cloudtrail -> s3\n  - user -> athena -> s3\n  - glue -- athena\nset:\n  lang: ja\n",
            "flows:\n  - cloudtrail -> securitylake\n  - securityhub -> securitylake\n  - securitylake -> s3\n  - securitylake -> sqs\n  - user -> athena -> securitylake\n",
        ];
        for src in defs {
            let (m, d) = run(src);
            assert!(d.errors.is_empty(), "{src}: {:?}", d.errors);
            assert!(m.is_some(), "{src}");
            assert_eq!(d.exit_code(), 0, "{src}");
        }
    }

    // Fails if a service added for log analysis starts a flow, or a pair left out on purpose is accepted.
    #[test]
    fn log_analysis_services_only_receive() {
        for src in ["flows:\n  - athena -> s3\n", "flows:\n  - securitylake -> sqs\n"] {
            let (m, d) = run(src);
            assert!(m.is_none(), "{src}");
            assert_eq!((d.errors[0].code.as_str(), d.errors[0].at.as_deref()), ("UNSUPPORTED", Some("flows[0]")), "{src}");
        }
        let (m, d) = run("flows:\n  - glue -- athena\n");
        assert!(m.is_none());
        assert_eq!(d.errors[0].code, "UNSUPPORTED");
    }

    // Fails if one of the pairs with a KMS key stops, gets another label, or is drawn without its
    // label in English or Japanese, with or without a VPC. The key hangs on a part that a main flow
    // reaches.
    #[test]
    fn every_kms_pair_is_accepted_with_its_label() {
        let r = Rules::builtin();
        let pairs = [
            ("s3", "flows:\n  - user -> cloudfront -> s3\n  - kms -- s3\n"),
            ("dynamodb", "flows:\n  - user -> apigateway(http) -> lambda -> dynamodb\n  - kms -- dynamodb\n"),
            ("s3", "flows:\n  - user -> cloudfront -> alb -> ecs(fargate) -> aurora\n  - cloudfront -> s3\n  - kms -- s3\n"),
            ("dynamodb", "flows:\n  - user -> apigateway(http) -> lambda -> aurora\n  - lambda -> dynamodb\n  - kms -- dynamodb\nchoose:\n  route.lambda.dynamodb: endpoint\n"),
        ];
        assert_eq!(r.link("kms", "s3", Rel::Assoc).map(|l| l.label.as_str()), Some("encryption_key"));
        assert_eq!(r.link("kms", "dynamodb", Rel::Assoc).map(|l| l.label.as_str()), Some("encryption_key"));
        let (en, ja) = ("Encryption key", "暗号化キー");
        assert_eq!((r.text("encryption_key", Lang::En).as_str(), r.text("encryption_key", Lang::Ja).as_str()), (en, ja));
        for (to, flows) in pairs {
            let (m, d) = run(flows);
            assert!(d.errors.is_empty(), "{flows}: {:?}", d.errors);
            let m = m.unwrap_or_else(|| panic!("{flows}: no model"));
            let e = m.edges.iter().find(|e| e.from == "kms" && e.to == to).unwrap_or_else(|| panic!("{flows}: no edge kms -- {to}"));
            assert_eq!((e.rel, e.label.as_str()), (Rel::Assoc, "encryption_key"), "{flows}");
            for (lang, text) in [("en", en), ("ja", ja)] {
                let out = crate::compile(&format!("{flows}set:\n  lang: {lang}\n"));
                assert_eq!(out.diagnostics.exit_code(), 0, "{flows} {lang}: {:?}", out.diagnostics.errors);
                let drawio = out.drawio.unwrap_or_else(|| panic!("{flows} {lang}: no diagram"));
                assert!(drawio.contains(&format!("value=\"{text}\"")), "{flows} {lang}: no label {text}");
            }
        }
    }

    // Fails if one key cannot serve both S3 and DynamoDB, or a named key stops.
    #[test]
    fn one_kms_key_serves_s3_and_dynamodb() {
        let defs = [
            "flows:\n  - user -> apigateway(http) -> lambda -> dynamodb\n  - user -> cloudfront -> s3\n  - kms -- dynamodb\n  - kms -- s3\nset:\n  lang: ja\n",
            "flows:\n  - user -> cloudfront -> s3\n  - kms.assets -- s3\n",
        ];
        for src in defs {
            let (m, d) = run(src);
            assert!(d.errors.is_empty(), "{src}: {:?}", d.errors);
            assert!(m.is_some(), "{src}");
            assert_eq!(d.exit_code(), 0, "{src}");
        }
    }

    // Fails if a KMS key is accepted on a part or in a direction left out on purpose. The list of
    // connections is asked directly as well, because a reversed or flowing line would also stop
    // later, for not being on a main flow, with the same code, place and text.
    #[test]
    fn kms_attaches_only_to_s3_and_dynamodb() {
        let r = Rules::builtin();
        let web = "flows:\n  - user -> cloudfront -> alb -> ecs(fargate) -> aurora\n";
        let api = "flows:\n  - user -> apigateway(http) -> lambda -> dynamodb\n";
        let edge = "flows:\n  - user -> cloudfront -> s3\n";
        let defs = [
            (web, "kms -- aurora", "kms", "aurora", Rel::Assoc),
            (web, "kms -- ecs", "kms", "ecs", Rel::Assoc),
            (api, "kms -- lambda", "kms", "lambda", Rel::Assoc),
            (edge, "s3 -- kms", "s3", "kms", Rel::Assoc),
            (edge, "kms -> s3", "kms", "s3", Rel::Main),
            (edge, "kms ~> s3", "kms", "s3", Rel::Aux),
        ];
        for (base, line, from, to, rel) in defs {
            assert!(r.link(from, to, rel).is_none(), "links.toml accepts `{line}`");
            let src = format!("{base}  - {line}\n");
            let (m, d) = run(&src);
            assert!(m.is_none(), "{src}");
            assert_eq!(first(&d), ("UNSUPPORTED", Some("flows[1]"), Some(line)), "{src}: {:?}", d.errors);
            assert_eq!(d.errors[0].message, format!("`{line}` is not a supported connection"), "{src}");
        }
    }

    // Fails if the Route 53 pair stops, gets another label, or is drawn without its label in
    // English or Japanese, on a static site or a web stack. Route 53 only hangs on CloudFront.
    #[test]
    fn the_route53_pair_is_accepted_with_its_label() {
        let r = Rules::builtin();
        let defs = [
            "flows:\n  - user -> cloudfront -> s3\n  - route53 -- cloudfront\n",
            "flows:\n  - user -> cloudfront -> alb -> ecs(fargate) -> aurora\n  - route53 -- cloudfront\n",
        ];
        assert_eq!(r.link("route53", "cloudfront", Rel::Assoc).map(|l| l.label.as_str()), Some("alias_record"));
        let (en, ja) = ("Alias record", "エイリアスレコード");
        assert_eq!((r.text("alias_record", Lang::En).as_str(), r.text("alias_record", Lang::Ja).as_str()), (en, ja));
        for flows in defs {
            let (m, d) = run(flows);
            assert!(d.errors.is_empty(), "{flows}: {:?}", d.errors);
            let m = m.unwrap_or_else(|| panic!("{flows}: no model"));
            let e = m
                .edges
                .iter()
                .find(|e| e.from == "route53" && e.to == "cloudfront")
                .unwrap_or_else(|| panic!("{flows}: no edge route53 -- cloudfront"));
            assert_eq!((e.rel, e.label.as_str()), (Rel::Assoc, "alias_record"), "{flows}");
            for (lang, text) in [("en", en), ("ja", ja)] {
                let out = crate::compile(&format!("{flows}set:\n  lang: {lang}\n"));
                assert_eq!(out.diagnostics.exit_code(), 0, "{flows} {lang}: {:?}", out.diagnostics.errors);
                let drawio = out.drawio.unwrap_or_else(|| panic!("{flows} {lang}: no diagram"));
                assert!(drawio.contains(&format!("value=\"{text}\"")), "{flows} {lang}: no label {text}");
            }
        }
    }

    // Fails if Route 53 next to a certificate and a web ACL, one Route 53 on two distributions, or a
    // named Route 53 stops or draws with a note the same definition without Route 53 does not have.
    // Route 53 is written by the user, so its cell must not be marked as added.
    #[test]
    fn route53_sits_with_other_cloudfront_parts_without_notes() {
        let defs = [
            "flows:\n  - user -> cloudfront -> alb -> ecs(fargate) -> aurora\n  - route53 -- cloudfront\n  - acm -- cloudfront\n  - waf -- cloudfront\nset:\n  lang: ja\n",
            "flows:\n  - user -> cloudfront.site -> s3.site\n  - user -> cloudfront.docs -> s3.docs\n  - route53 -- cloudfront.site\n  - route53 -- cloudfront.docs\n",
            "flows:\n  - user -> cloudfront -> s3\n  - route53.apex -- cloudfront\nset:\n  direction: right\n",
        ];
        for src in defs {
            let out = crate::compile(src);
            assert_eq!(out.diagnostics.exit_code(), 0, "{src}: {:?}", out.diagnostics.errors);
            let without: String = src.lines().filter(|l| !l.contains("route53")).map(|l| format!("{l}\n")).collect();
            assert_eq!(out.diagnostics.notes, crate::compile(&without).diagnostics.notes, "{src}");
            let drawio = out.drawio.unwrap_or_else(|| panic!("{src}: no diagram"));
            let tags: Vec<&str> = drawio.split('<').filter(|t| t.starts_with("object ") && t.contains("route53")).collect();
            assert!(!tags.is_empty(), "{src}: no Route 53 cell");
            for tag in tags {
                assert!(!tag.contains(" added=\"1\""), "{src}: {tag}");
            }
        }
    }

    // Fails if Route 53 is accepted on a part or in a direction left out on purpose. The list of
    // connections is asked directly as well, because a reversed or flowing line would also stop
    // later, for not being on a main flow, with the same code, place and text.
    #[test]
    fn route53_attaches_only_to_cloudfront() {
        let r = Rules::builtin();
        let web = "flows:\n  - user -> cloudfront -> alb -> ecs(fargate) -> aurora\n";
        let api = "flows:\n  - user -> apigateway(http) -> lambda -> dynamodb\n";
        let edge = "flows:\n  - user -> cloudfront -> s3\n";
        let defs = [
            (web, "route53 -- alb", "route53", "alb", Rel::Assoc),
            (api, "route53 -- apigateway", "route53", "apigateway", Rel::Assoc),
            (edge, "cloudfront -- route53", "cloudfront", "route53", Rel::Assoc),
            (edge, "user -> route53", "user", "route53", Rel::Main),
            (edge, "route53 -> cloudfront", "route53", "cloudfront", Rel::Main),
            (edge, "route53 ~> cloudfront", "route53", "cloudfront", Rel::Aux),
        ];
        for (base, line, from, to, rel) in defs {
            assert!(r.link(from, to, rel).is_none(), "links.toml accepts `{line}`");
            let src = format!("{base}  - {line}\n");
            let (m, d) = run(&src);
            assert!(m.is_none(), "{src}");
            assert_eq!(first(&d), ("UNSUPPORTED", Some("flows[1]"), Some(line)), "{src}: {:?}", d.errors);
            assert_eq!(d.errors[0].message, format!("`{line}` is not a supported connection"), "{src}");
        }
    }

    // Fails if one of the event pairs between EventBridge, SNS, SQS, Lambda and S3 stops, gets
    // another label, or is drawn without its label in English or Japanese. Each definition reaches
    // the pair from a starting point, and the pair's label is the only one with that text.
    #[test]
    fn every_event_pair_is_accepted_with_its_label() {
        let r = Rules::builtin();
        let pairs = [
            ("eventbridge", "lambda", "by_rule", "flows:\n  - eventbridge -> lambda -> dynamodb\n"),
            ("eventbridge", "sqs", "by_rule", "flows:\n  - eventbridge -> sqs -> lambda\n"),
            ("sns", "lambda", "notifications", "flows:\n  - user -> apigateway(http) -> lambda.api -> sns -> lambda\n"),
            ("sns", "sqs", "notifications", "flows:\n  - user -> apigateway(http) -> lambda.api -> sns -> sqs -> lambda\n"),
            ("sqs", "lambda", "messages", "flows:\n  - eventbridge -> sqs -> lambda\n"),
            ("lambda", "sqs", "send_messages", "flows:\n  - user -> apigateway(http) -> lambda -> sqs -> lambda.worker\n"),
            ("lambda", "sns", "publish", "flows:\n  - user -> apigateway(http) -> lambda -> sns\n"),
            ("s3", "lambda", "event_notifications", "flows:\n  - user -> s3 -> lambda -> dynamodb\n"),
            ("s3", "sqs", "event_notifications", "flows:\n  - user -> s3 -> sqs -> lambda\n"),
            ("s3", "sns", "event_notifications", "flows:\n  - user -> s3 -> sns -> lambda\n"),
        ];
        for (from, to, key, flows) in pairs {
            assert_eq!(r.link(from, to, Rel::Main).map(|l| l.label.as_str()), Some(key), "{from} -> {to}");
            let (m, d) = run(flows);
            assert!(d.errors.is_empty(), "{flows}: {:?}", d.errors);
            let m = m.unwrap_or_else(|| panic!("{flows}: no model"));
            let e = m.edges.iter().find(|e| e.from == from && e.to == to).unwrap_or_else(|| panic!("{flows}: no edge {from} -> {to}"));
            assert_eq!((e.rel, e.label.as_str()), (Rel::Main, key), "{flows}");
            for lang in [Lang::En, Lang::Ja] {
                let text = r.text(key, lang);
                let code = if lang == Lang::En { "en" } else { "ja" };
                let out = crate::compile(&format!("{flows}set:\n  lang: {code}\n"));
                assert_eq!(out.diagnostics.exit_code(), 0, "{flows} {code}: {:?}", out.diagnostics.errors);
                let drawio = out.drawio.unwrap_or_else(|| panic!("{flows} {code}: no diagram"));
                assert!(drawio.contains(&format!("value=\"{text}\"")), "{flows} {code}: no label {text}");
            }
        }
        let texts = |key: &str| (r.text(key, Lang::En), r.text(key, Lang::Ja));
        assert_eq!(texts("messages"), ("Messages".to_string(), "メッセージ".to_string()));
        assert_eq!(texts("send_messages"), ("Send messages".to_string(), "メッセージ送信".to_string()));
        assert_eq!(texts("event_notifications"), ("Event notifications".to_string(), "イベント通知".to_string()));
    }

    // Fails if a DynamoDB stream that invokes a function, or a function that sends events to an
    // EventBridge event bus, stops, gets another label, or is drawn without its label in English
    // or Japanese, in either direction.
    #[test]
    fn stream_and_event_bus_pairs_are_accepted_with_their_labels() {
        let r = Rules::builtin();
        let pairs = [
            ("dynamodb", "lambda", "stream_records", "flows:\n  - user -> apigateway(http) -> lambda.api -> dynamodb -> lambda -> sns\n"),
            ("lambda", "eventbridge", "events", "flows:\n  - user -> apigateway(http) -> lambda -> eventbridge\n  - eventbridge -> lambda.ship\n  - eventbridge -> sqs -> lambda.bill\n"),
        ];
        for (from, to, key, flows) in pairs {
            assert_eq!(r.link(from, to, Rel::Main).map(|l| l.label.as_str()), Some(key), "{from} -> {to}");
            let (m, d) = run(flows);
            assert!(d.errors.is_empty(), "{flows}: {:?}", d.errors);
            let m = m.unwrap_or_else(|| panic!("{flows}: no model"));
            let e = m.edges.iter().find(|e| e.from == from && e.to == to).unwrap_or_else(|| panic!("{flows}: no edge {from} -> {to}"));
            assert_eq!((e.rel, e.label.as_str()), (Rel::Main, key), "{flows}");
            for (lang, code) in [(Lang::En, "en"), (Lang::Ja, "ja")] {
                let text = r.text(key, lang);
                for direction in ["down", "right"] {
                    let out = crate::compile(&format!("{flows}set:\n  lang: {code}\n  direction: {direction}\n"));
                    assert_eq!(out.diagnostics.exit_code(), 0, "{flows} {code} {direction}: {:?}", out.diagnostics.errors);
                    assert!(out.diagnostics.notes.iter().all(|n| !n.contains("edge-")), "{flows} {code} {direction}: {:?}", out.diagnostics.notes);
                    let drawio = out.drawio.unwrap_or_else(|| panic!("{flows} {code}: no diagram"));
                    assert!(drawio.contains(&format!("value=\"{text}\"")), "{flows} {code}: no label {text}");
                }
            }
        }
        let texts = |key: &str| (r.text(key, Lang::En), r.text(key, Lang::Ja));
        assert_eq!(texts("stream_records"), ("Stream records".to_string(), "ストリームのレコード".to_string()));
        assert_eq!(texts("events"), ("Events".to_string(), "イベント".to_string()));
    }

    // Fails if a reversed or unlisted pair around the stream and the event bus is accepted. The
    // list of connections is asked directly as well, as for the other event pairs.
    #[test]
    fn stream_and_event_bus_pairs_left_out_stop() {
        let r = Rules::builtin();
        let base = "flows:\n  - user -> apigateway(http) -> lambda -> dynamodb\n  - lambda -> eventbridge\n  - lambda -> sqs\n  - lambda -> sns\n";
        let defs = [
            ("eventbridge -> dynamodb", "eventbridge", "dynamodb", Main),
            ("dynamodb -> sqs", "dynamodb", "sqs", Main),
            ("dynamodb -> sns", "dynamodb", "sns", Main),
            ("dynamodb -> eventbridge", "dynamodb", "eventbridge", Main),
            ("sqs -> eventbridge", "sqs", "eventbridge", Main),
            ("dynamodb ~> lambda", "dynamodb", "lambda", Aux),
            ("dynamodb -- lambda", "dynamodb", "lambda", Rel::Assoc),
        ];
        for (line, from, to, rel) in defs {
            assert!(r.link(from, to, rel).is_none(), "links.toml accepts `{line}`");
            let src = format!("{base}  - {line}\n");
            let (m, d) = run(&src);
            assert!(m.is_none(), "{src}");
            assert_eq!(first(&d), ("UNSUPPORTED", Some("flows[4]"), Some(line)), "{src}: {:?}", d.errors);
            assert_eq!(d.errors[0].message, format!("`{line}` is not a supported connection"), "{src}");
        }
        // The base already joins the function to the bus, so the side line is asked of the list only.
        assert!(r.link("lambda", "eventbridge", Aux).is_none(), "links.toml accepts `lambda ~> eventbridge`");
        // Back to the same function through the stream or the event bus: a loop.
        for (src, got) in [
            ("flows:\n  - user -> apigateway(http) -> lambda -> dynamodb -> lambda\n", "dynamodb -> lambda"),
            ("flows:\n  - guardduty -> eventbridge -> lambda -> eventbridge\n", "lambda -> eventbridge"),
        ] {
            let (m, d) = run(src);
            assert!(m.is_none(), "{src}");
            assert_eq!(first(&d), ("UNSUPPORTED", Some("flows[0]"), Some(got)), "{src}: {:?}", d.errors);
            assert!(d.errors[0].message.contains("closes a loop of main flows"), "{src}: {}", d.errors[0].message);
        }
    }

    // Fails if a function in the VPC sends events without the choice of a route, or a stream that
    // invokes a function in the VPC is given a route to choose or adds a gateway.
    #[test]
    fn the_stream_and_the_event_bus_with_a_function_in_the_vpc() {
        let (m, d) = run("flows:\n  - user -> apigateway(http) -> lambda -> aurora\n  - lambda -> eventbridge -> sns\n");
        assert!(m.is_some(), "{:?}", d.errors);
        let holes: Vec<_> = d.holes.iter().map(|h| (h.hole.as_str(), h.choices.clone())).collect();
        assert_eq!(holes, [("route.lambda.eventbridge", strings(&["endpoint", "nat"]))]);
        let (m, d) = passes("flows:\n  - user -> apigateway(http) -> lambda.api -> dynamodb -> lambda -> aurora\n");
        assert_eq!(spot(&m, "lambda-1a"), (PRIVATE, Some(0), None));
        assert!(d.holes.is_empty(), "{:?}", hole_ids(&d));
        assert_eq!(d.exit_code(), 0);
        assert!(m.edges.iter().any(|e| e.from == "dynamodb" && e.to == "lambda-1a" && e.label == "stream_records"));
        let added: Vec<_> = m.nodes.iter().filter(|n| n.added).map(|n| n.id.as_str()).collect();
        assert!(added.iter().all(|id| !id.starts_with("igw") && !id.starts_with("nat")), "{added:?}");
        // Written from the subnets and read back into them, the stream leaves and comes back.
        let src = "flows:\n  - user -> cloudfront -> alb -> ecs -> aurora\n  - ecs -> dynamodb -> lambda -> aurora\nchoose:\n  route.ecs.dynamodb: endpoint\n";
        let (m, d) = run(src);
        assert!(m.is_none(), "{src}");
        assert_eq!(first(&d), ("UNSUPPORTED", Some("flows[1]"), Some("dynamodb -> lambda")), "{src}: {:?}", d.errors);
    }

    // Fails if a reversed or unlisted event pair is accepted. The list of connections is asked
    // directly as well, because a line whose start is not reached would also stop later with the
    // same code, place and text.
    #[test]
    fn event_pairs_left_out_stop() {
        let r = Rules::builtin();
        let base = "flows:\n  - user -> apigateway(http) -> lambda -> sqs\n  - lambda -> sns\n  - user -> s3 -> lambda.files\n  - eventbridge -> lambda.timer\n";
        let defs = [
            ("sqs -> sns", "sqs", "sns", Main),
            ("sqs -> s3", "sqs", "s3", Main),
            ("sns -> s3", "sns", "s3", Main),
            ("s3 -> stepfunctions", "s3", "stepfunctions", Main),
            ("sns -> eventbridge", "sns", "eventbridge", Main),
            ("sqs -> sqs.next", "sqs", "sqs", Main),
            ("sqs ~> lambda", "sqs", "lambda", Aux),
            ("sqs -- lambda", "sqs", "lambda", Rel::Assoc),
        ];
        for (line, from, to, rel) in defs {
            assert!(r.link(from, to, rel).is_none(), "links.toml accepts `{line}`");
            let src = format!("{base}  - {line}\n");
            let (m, d) = run(&src);
            assert!(m.is_none(), "{src}");
            assert_eq!(first(&d), ("UNSUPPORTED", Some("flows[4]"), Some(line)), "{src}: {:?}", d.errors);
            assert_eq!(d.errors[0].message, format!("`{line}` is not a supported connection"), "{src}");
        }
    }

    // Fails if one of the pairs with Step Functions, the bucket that sends events to EventBridge, or
    // the configuration history AWS Config delivers to S3 stops, gets another label, or is drawn
    // without its label or with a note naming a line, in English or Japanese, in either direction.
    // API Gateway starts an execution whether it is an HTTP API or a REST API.
    #[test]
    fn step_functions_bucket_events_and_config_delivery_are_accepted_with_their_labels() {
        let r = Rules::builtin();
        let pairs = [
            ("stepfunctions", "dynamodb", "read_write", "flows:\n  - eventbridge -> stepfunctions -> dynamodb\n"),
            ("stepfunctions", "sqs", "send_messages", "flows:\n  - eventbridge -> stepfunctions -> sqs -> lambda\n"),
            ("apigateway", "stepfunctions", "start_execution", "flows:\n  - user -> apigateway(http) -> stepfunctions -> dynamodb\n"),
            ("apigateway", "stepfunctions", "start_execution", "flows:\n  - user -> apigateway(rest) -> stepfunctions -> lambda\n  - stepfunctions -> sqs\n"),
            ("s3", "eventbridge", "events", "flows:\n  - user -> s3 -> eventbridge -> stepfunctions -> dynamodb\n"),
            ("config", "s3", "configuration_history", "flows:\n  - config -> s3\n  - config -> sns\n"),
        ];
        for (from, to, key, flows) in pairs {
            assert_eq!(r.link(from, to, Rel::Main).map(|l| l.label.as_str()), Some(key), "{from} -> {to}");
            let (m, d) = run(flows);
            assert!(d.errors.is_empty(), "{flows}: {:?}", d.errors);
            assert!(d.holes.is_empty(), "{flows}: {:?}", hole_ids(&d));
            let m = m.unwrap_or_else(|| panic!("{flows}: no model"));
            let e = m.edges.iter().find(|e| e.from == from && e.to == to).unwrap_or_else(|| panic!("{flows}: no edge {from} -> {to}"));
            assert_eq!((e.rel, e.label.as_str()), (Rel::Main, key), "{flows}");
            for (lang, code) in [(Lang::En, "en"), (Lang::Ja, "ja")] {
                let text = r.text(key, lang);
                for direction in ["down", "right"] {
                    let out = crate::compile(&format!("{flows}set:\n  lang: {code}\n  direction: {direction}\n"));
                    assert_eq!(out.diagnostics.exit_code(), 0, "{flows} {code} {direction}: {:?}", out.diagnostics.errors);
                    assert!(out.diagnostics.notes.iter().all(|n| !n.contains("edge-")), "{flows} {code} {direction}: {:?}", out.diagnostics.notes);
                    let drawio = out.drawio.unwrap_or_else(|| panic!("{flows} {code}: no diagram"));
                    assert!(drawio.contains(&format!("value=\"{text}\"")), "{flows} {code}: no label {text}");
                }
            }
        }
        // A function on Aurora reached through a state machine is drawn in the VPC without a route to choose.
        let (m, d) = passes("flows:\n  - user -> apigateway(http) -> stepfunctions -> lambda -> aurora\n  - stepfunctions -> sqs\n");
        assert_eq!(spot(&m, "lambda-1a"), (PRIVATE, Some(0), None));
        assert!(d.holes.is_empty(), "{:?}", hole_ids(&d));
        let texts = |key: &str| (r.text(key, Lang::En), r.text(key, Lang::Ja));
        assert_eq!(texts("start_execution"), ("Start execution".to_string(), "実行の開始".to_string()));
        assert_eq!(texts("configuration_history"), ("Configuration history".to_string(), "設定の履歴".to_string()));
    }

    // Fails if a function behind the load balancer stops, gets another label, is drawn in the VPC
    // although it reaches no Aurora, leaves a route to choose, or is drawn with a note naming a line,
    // with two or three zones, in English or Japanese, in either direction; or if a function behind
    // the load balancer that reaches Aurora is not drawn once per zone in the private subnets.
    #[test]
    fn a_function_behind_the_load_balancer_is_invoked() {
        let r = Rules::builtin();
        assert_eq!(r.link("alb", "lambda", Rel::Main).map(|l| l.label.as_str()), Some("invoke"));
        for flows in [
            "flows:\n  - user -> alb -> lambda -> dynamodb\n",
            "flows:\n  - user -> cloudfront -> alb -> ecs -> aurora\n  - alb -> lambda -> dynamodb\n",
            "flows:\n  - user -> alb.web -> ecs\n  - user -> alb.api -> lambda.api -> s3\n  - acm -- alb.api\n  - waf -- alb.api\n",
        ] {
            let (m, d) = passes(flows);
            assert!(d.holes.is_empty(), "{flows}: {:?}", hole_ids(&d));
            let to = if flows.contains("lambda.api") { "lambda.api" } else { "lambda" };
            assert_eq!(node_of(&m, to), (Area::Region, None), "{flows}");
            assert!(m.edges.iter().any(|e| e.to == to && e.from.starts_with("alb") && e.label == "invoke"), "{flows}: no alb -> {to}");
            for (lang, code) in [(Lang::En, "en"), (Lang::Ja, "ja")] {
                let text = r.text("invoke", lang);
                for set in ["direction: down\n  azs: 2", "direction: right\n  azs: 3"] {
                    let out = crate::compile(&format!("{flows}set:\n  lang: {code}\n  {set}\n"));
                    assert_eq!(out.diagnostics.exit_code(), 0, "{flows} {code} {set}: {:?}", out.diagnostics.errors);
                    assert!(out.diagnostics.notes.iter().all(|n| !n.contains("edge-")), "{flows} {code} {set}: {:?}", out.diagnostics.notes);
                    let drawio = out.drawio.unwrap_or_else(|| panic!("{flows} {code}: no diagram"));
                    assert!(drawio.contains(&format!("value=\"{text}\"")), "{flows} {code}: no label {text}");
                }
            }
        }
        let (m, d) = passes("flows:\n  - user -> alb -> lambda -> aurora\n");
        assert!(d.holes.is_empty(), "{:?}", hole_ids(&d));
        assert_eq!(spot(&m, "lambda-1a"), (PRIVATE, Some(0), None));
        assert_eq!(spot(&m, "lambda-1c"), (PRIVATE, Some(1), None));
        for to in ["lambda-1a", "lambda-1c"] {
            assert!(m.edges.iter().any(|e| e.from == "alb" && e.to == to && e.label == "invoke"), "no alb -> {to}");
        }
    }

    // Fails if a bucket cannot start a flow without users, or if being a starting point lets
    // through what the other checks stop: a loop back to the bucket, a function outside the VPC
    // going to the internet, a key on a bucket that is on no main flow.
    #[test]
    fn a_bucket_starts_a_flow_without_users() {
        for src in [
            "flows:\n  - s3 -> lambda -> dynamodb\n",
            "flows:\n  - s3 -> sqs -> lambda\n",
            "flows:\n  - s3 -> sns -> lambda\n",
            "flows:\n  - s3 -> eventbridge -> lambda\n",
            "flows:\n  - s3.uploads -> lambda -> s3.thumbnails\n  - kms -- s3.uploads\n",
            "flows:\n  - user -> cloudfront -> alb -> ecs -> aurora\n  - s3 -> sqs -> lambda -> aurora\n",
        ] {
            let (m, d) = passes(src);
            assert!(d.holes.is_empty(), "{src}: {:?}", hole_ids(&d));
            assert_eq!(d.exit_code(), 0, "{src}");
            assert_eq!(m.nodes.iter().any(|n| n.id == "user"), src.contains("user"), "{src}: {:?}", node_ids(&m));
            for direction in ["down", "right"] {
                let out = crate::compile(&format!("{src}set:\n  direction: {direction}\n"));
                assert_eq!(out.diagnostics.exit_code(), 0, "{src} {direction}: {:?}", out.diagnostics.errors);
                assert!(out.diagnostics.notes.iter().all(|n| !n.contains("edge-")), "{src} {direction}: {:?}", out.diagnostics.notes);
            }
        }
        for (src, got, part) in [
            ("flows:\n  - s3 -> lambda -> s3\n", "lambda -> s3", "closes a loop of main flows"),
            ("flows:\n  - s3 -> sqs -> lambda -> s3\n", "lambda -> s3", "closes a loop of main flows"),
            ("flows:\n  - s3 -> lambda -> internet\n", "lambda -> internet", "needs `lambda` in a VPC"),
            ("flows:\n  - s3.a -> lambda\n  - kms -- s3.b\n", "kms -- s3.b", "needs `s3.b` on a main flow"),
        ] {
            let (m, d) = run(src);
            assert!(m.is_none(), "{src}");
            assert_eq!((d.errors[0].code.as_str(), d.errors[0].got.as_deref()), ("UNSUPPORTED", Some(got)), "{src}: {:?}", d.errors);
            assert!(d.errors[0].message.contains(part), "{src}: {}", d.errors[0].message);
        }
    }

    // Fails if a pair left out on purpose is accepted: ECS calling the load balancer, the users resolving names in Route 53, API Gateway to ECS, the
    // reverse of a new pair, or Config delivering to S3 on an auxiliary flow. The list of
    // connections is asked directly as well. The load balancer does not start a flow.
    #[test]
    fn pairs_left_out_with_step_functions_and_the_bucket_stop() {
        let r = Rules::builtin();
        let base = "flows:\n  - user -> cloudfront -> alb -> ecs -> aurora\n  - user -> apigateway(http) -> stepfunctions -> sqs\n  - stepfunctions -> dynamodb\n  - config -> sns\n";
        let defs = [
            ("ecs -> alb", "ecs", "alb", Main),
            ("user -> route53", "user", "route53", Main),
            ("apigateway -> ecs", "apigateway", "ecs", Main),
            ("stepfunctions -> apigateway", "stepfunctions", "apigateway", Main),
            ("sqs -> stepfunctions", "sqs", "stepfunctions", Main),
            ("dynamodb -> stepfunctions", "dynamodb", "stepfunctions", Main),
            ("eventbridge -> s3", "eventbridge", "s3", Main),
            ("s3 -> config", "s3", "config", Main),
            ("config ~> s3", "config", "s3", Aux),
            ("stepfunctions -> s3", "stepfunctions", "s3", Main),
        ];
        for (line, from, to, rel) in defs {
            assert!(r.link(from, to, rel).is_none(), "links.toml accepts `{line}`");
            let src = format!("{base}  - {line}\n");
            let (m, d) = run(&src);
            assert!(m.is_none(), "{src}");
            assert_eq!(first(&d), ("UNSUPPORTED", Some("flows[4]"), Some(line)), "{src}: {:?}", d.errors);
            assert_eq!(d.errors[0].message, format!("`{line}` is not a supported connection"), "{src}");
        }
        assert!(!r.service("alb").unwrap().origin);
        let (m, d) = run("flows:\n  - alb -> ecs -> aurora\n");
        assert!(m.is_none());
        assert_eq!(first(&d), ("UNSUPPORTED", Some("flows[0]"), Some("alb -> ecs")), "{:?}", d.errors);
        assert!(d.errors[0].message.contains("is not reached by main flows"), "{}", d.errors[0].message);
    }

    // Fails if a queue becomes a starting point: nothing sends to it, so the flow still stops.
    #[test]
    fn a_queue_alone_does_not_start_a_flow() {
        let (m, d) = run("flows:\n  - sqs -> lambda -> dynamodb\n");
        assert!(m.is_none());
        assert_eq!((d.errors[0].code.as_str(), d.errors[0].at.as_deref()), ("UNSUPPORTED", Some("flows[0]")));
    }

    // Fails if a main flow back to a part it left is not stopped by the checks, at the line that
    // closes the loop, with the parts of the loop in order, with or without a VPC; or if such a
    // definition still reaches the layout.
    #[test]
    fn a_main_flow_back_to_a_part_stops() {
        let cases = [
            ("flows:\n  - user -> apigateway(http) -> lambda.a -> sqs -> lambda.a\n", "flows[0]", "sqs -> lambda.a", "`lambda.a`, `sqs`"),
            ("flows:\n  - user -> apigateway(http) -> lambda -> sqs\n  - sqs -> lambda\n", "flows[1]", "sqs -> lambda", "`lambda`, `sqs`"),
            ("flows:\n  - user -> s3 -> lambda -> sns -> sqs -> lambda\n", "flows[0]", "sqs -> lambda", "`lambda`, `sns`, `sqs`"),
            (
                "flows:\n  - user -> apigateway(http) -> lambda -> aurora\n  - lambda -> sqs -> lambda\nchoose:\n  route.lambda.sqs: endpoint\n",
                "flows[1]",
                "sqs -> lambda",
                "`lambda`, `sqs`",
            ),
            // The line written later closes the loop, whichever part it starts from.
            ("flows:\n  - sqs -> lambda\n  - user -> apigateway(http) -> lambda -> sqs\n", "flows[1]", "lambda -> sqs", "`sqs`, `lambda`"),
        ];
        for (src, at, got, through) in cases {
            let (m, d) = run(src);
            assert!(m.is_none(), "{src}");
            assert_eq!(d.errors.len(), 1, "{src}: {:?}", d.errors);
            assert_eq!(first(&d), ("UNSUPPORTED", Some(at), Some(got)), "{src}: {:?}", d.errors);
            assert_eq!(
                d.errors[0].message,
                format!("`{got}` closes a loop of main flows (->) through {through}; this version does not draw main flows that come back to a part"),
                "{src}"
            );
            for direction in ["down", "right"] {
                let out = crate::compile(&format!("{src}set:\n  direction: {direction}\n"));
                let codes: Vec<_> = out.diagnostics.errors.iter().map(|e| e.code.as_str()).collect();
                assert_eq!(codes, ["UNSUPPORTED"], "{src} {direction}");
                assert!(out.drawio.is_none(), "{src} {direction}");
                assert_eq!(out.diagnostics.exit_code(), 1, "{src} {direction}");
            }
        }
    }

    // Fails if a main flow that leaves the subnets of the VPC and comes back into them is not
    // stopped by the checks, at the line that comes back, naming the part it left from, with
    // two or three zones and in either direction; or if such a definition still reaches the layout.
    #[test]
    fn a_main_flow_back_into_the_subnets_stops() {
        let web = "flows:\n  - user -> cloudfront -> alb -> ecs -> aurora\n";
        let api = "flows:\n  - user -> apigateway(http) -> lambda.api -> aurora\n";
        let cases = [
            (format!("{web}  - ecs -> s3 -> lambda -> aurora\nchoose:\n  route.ecs.s3: endpoint\n"), "s3 -> lambda", "ecs"),
            (format!("{web}  - ecs -> sqs -> lambda -> aurora\nchoose:\n  route.ecs.sqs: endpoint\n"), "sqs -> lambda", "ecs"),
            (format!("{web}  - ecs -> sns -> lambda -> aurora\nchoose:\n  route.ecs.sns: nat\n"), "sns -> lambda", "ecs"),
            (format!("{web}  - ecs -> sns -> sqs -> lambda -> aurora\nchoose:\n  route.ecs.sns: endpoint\n"), "sqs -> lambda", "ecs"),
            ("flows:\n  - user -> alb -> ec2 -> aurora\n  - ec2 -> sqs -> lambda -> aurora\nchoose:\n  route.ec2.sqs: endpoint\n".to_string(), "sqs -> lambda", "ec2"),
            (format!("{api}  - lambda.api -> sqs -> lambda.w -> aurora\nchoose:\n  route.[lambda.api].sqs: endpoint\n"), "sqs -> lambda.w", "lambda.api"),
        ];
        for (src, got, left) in &cases {
            let (m, d) = run(src);
            assert!(m.is_none(), "{src}");
            assert_eq!(d.errors.len(), 1, "{src}: {:?}", d.errors);
            assert_eq!(first(&d), ("UNSUPPORTED", Some("flows[1]"), Some(*got)), "{src}: {:?}", d.errors);
            assert_eq!(
                d.errors[0].message,
                format!("`{got}` brings a main flow (->) that left the subnets of the VPC at `{left}` back into them; this version does not draw main flows that leave the subnets and come back"),
                "{src}"
            );
            for set in ["direction: down\n  azs: 2", "direction: right\n  azs: 3"] {
                let out = crate::compile(&format!("{src}set:\n  {set}\n"));
                let codes: Vec<_> = out.diagnostics.errors.iter().map(|e| e.code.as_str()).collect();
                assert_eq!(codes, ["UNSUPPORTED"], "{src} {set}");
                assert!(out.drawio.is_none(), "{src} {set}");
            }
        }
        // Leaving the subnets without coming back, and coming in from outside, are drawn.
        for src in [
            format!("{web}  - ecs -> s3\nchoose:\n  route.ecs.s3: endpoint\n"),
            format!("{web}  - ecs -> sqs -> lambda.x\nchoose:\n  route.ecs.sqs: endpoint\n"),
            format!("{web}  - eventbridge -> sqs -> lambda -> aurora\n"),
        ] {
            for set in ["direction: down\n  azs: 2", "direction: right\n  azs: 3"] {
                let out = crate::compile(&format!("{src}set:\n  {set}\n"));
                assert_eq!(out.diagnostics.exit_code(), 0, "{src} {set}: {:?}", out.diagnostics.errors);
                assert!(out.drawio.is_some(), "{src} {set}");
            }
        }
    }

    // Fails if a loop of main flows that stays inside the subnets of the VPC, which is drawn, is
    // stopped as a loop. No accepted pair closes such a loop, so the test rules accept the pairs
    // from Aurora back.
    #[test]
    fn a_loop_inside_the_subnets_is_still_drawn() {
        for src in [
            "flows:\n  - ec2 -> aurora\n  - aurora -> ec2\n",
            "flows:\n  - user -> alb -> ecs -> aurora\n  - aurora -> ecs\n",
            "flows:\n  - user -> alb -> ecs.a -> aurora.a\n  - aurora.a -> ecs.a\n  - alb -> ecs.b\n",
        ] {
            for direction in ["down", "right"] {
                let out = crate::compile_with(&format!("{src}set:\n  direction: {direction}\n"), &crate::test_inputs::rules_with_test_links());
                assert_eq!(out.diagnostics.exit_code(), 0, "{src} {direction}: {:?}", out.diagnostics.errors);
                assert!(out.drawio.is_some(), "{src} {direction}");
            }
        }
    }

    // Fails if a function in the VPC sends to a queue or a topic without the choice of a route, or
    // a queue that invokes a function in the VPC is given a route to choose.
    #[test]
    fn a_function_in_the_vpc_needs_a_route_to_send_but_not_to_be_invoked() {
        let (m, d) = run("flows:\n  - user -> apigateway(http) -> lambda -> aurora\n  - lambda -> sqs -> lambda.worker -> dynamodb\n  - lambda -> sns\n");
        let m = m.unwrap_or_else(|| panic!("{:?}", d.errors));
        assert_eq!(spot(&m, "lambda-1a"), (PRIVATE, Some(0), None));
        let mut holes: Vec<_> = d.holes.iter().map(|h| (h.hole.as_str(), h.choices.clone())).collect();
        holes.sort();
        assert_eq!(holes, [("route.lambda.sns", strings(&["endpoint", "nat"])), ("route.lambda.sqs", strings(&["endpoint", "nat"]))]);
        assert_eq!(d.exit_code(), 2);
        let (m, d) = passes("flows:\n  - user -> cloudfront -> alb -> ecs -> aurora\n  - sqs -> lambda -> aurora\n  - eventbridge -> sqs\n");
        assert_eq!(spot(&m, "lambda-1a"), (PRIVATE, Some(0), None));
        assert!(d.holes.is_empty(), "{:?}", hole_ids(&d));
        assert_eq!(d.exit_code(), 0);
        assert!(m.edges.iter().any(|e| e.from == "sqs" && e.to == "lambda-1a" && e.label == "messages"));
    }

    // Fails if a line from a queue, a topic, an EventBridge rule or a bucket to a function in the
    // VPC leaves a route to choose, or adds an Internet Gateway or a NAT gateway: the services
    // invoke the function, it sends nothing out of the VPC.
    #[test]
    fn invoking_a_function_in_the_vpc_needs_no_route() {
        let cases = [
            ("sqs", "messages", "flows:\n  - eventbridge -> sqs -> lambda -> aurora\n"),
            ("sns", "notifications", "flows:\n  - eventbridge -> sns -> lambda -> aurora\n"),
            ("eventbridge", "by_rule", "flows:\n  - eventbridge -> lambda -> aurora\n"),
            ("s3", "event_notifications", "flows:\n  - user -> s3 -> lambda -> aurora\n"),
        ];
        for (from, label, src) in cases {
            let (m, d) = passes(src);
            assert_eq!(spot(&m, "lambda-1a"), (PRIVATE, Some(0), None), "{src}");
            assert_eq!(spot(&m, "lambda-1c"), (PRIVATE, Some(1), None), "{src}");
            assert!(d.holes.is_empty(), "{src}: {:?}", hole_ids(&d));
            assert_eq!(d.exit_code(), 0, "{src}");
            for to in ["lambda-1a", "lambda-1c"] {
                assert!(m.edges.iter().any(|e| e.from == from && e.to == to && e.label == label), "{src}: no {from} -> {to}");
            }
            let added: Vec<_> = m.nodes.iter().filter(|n| n.added).map(|n| n.id.as_str()).collect();
            assert!(added.iter().all(|id| !id.starts_with("igw") && !id.starts_with("nat")), "{src}: {added:?}");
            assert!(m.nodes.iter().all(|n| !matches!(n.area, Area::Subnet(Tier::Public) | Area::VpcEdge)), "{src}: {:?}", node_ids(&m));
        }
    }

    // Fails if ECS or EC2 in a private subnet cannot send to a queue or a topic, if such a line
    // leaves no route to choose, if it is drawn without its label once the route is chosen, or if
    // a part that sends nothing of its own (the database, the load balancer) is accepted to send.
    #[test]
    fn ecs_and_ec2_send_to_queues_and_topics_through_a_route_to_choose() {
        let r = Rules::builtin();
        let web = "flows:\n  - user -> cloudfront -> alb -> ecs -> aurora\n";
        let ec2 = "flows:\n  - user -> alb -> ec2 -> aurora\n";
        let cases = [
            (web, "ecs", "sqs", "send_messages"),
            (web, "ecs", "sns", "publish"),
            (ec2, "ec2", "sqs", "send_messages"),
            (ec2, "ec2", "sns", "publish"),
        ];
        for (base, from, to, label) in cases {
            assert_eq!(r.link(from, to, Main).map(|l| l.label.as_str()), Some(label), "{from} -> {to}");
            let hole = format!("route.{from}.{to}");
            let src = format!("{base}  - {from} -> {to}\n");
            let (_, d) = run(&src);
            assert!(d.errors.is_empty(), "{src}: {:?}", d.errors);
            assert_eq!(hole_ids(&d), [hole.as_str()], "{src}");
            assert_eq!(d.exit_code(), 2, "{src}");
            for answer in ["endpoint", "nat"] {
                let src = format!("{src}choose:\n  {hole}: {answer}\n");
                let (m, d) = passes(&src);
                assert!(d.holes.is_empty(), "{src}: {:?}", hole_ids(&d));
                assert_eq!(d.exit_code(), 0, "{src}");
                for zone in ["1a", "1c"] {
                    let part = format!("{from}-{zone}");
                    assert!(m.edges.iter().any(|e| e.from == part && e.to == to && e.label == label), "{src}: no {part} -> {to}");
                }
            }
        }
        let stopped = [(web, "aurora -> sqs", "aurora", "sqs"), (web, "alb -> sns", "alb", "sns"), (web, "sqs -> ecs", "sqs", "ecs"), (ec2, "sns -> ec2", "sns", "ec2")];
        for (base, line, from, to) in stopped {
            assert!(r.link(from, to, Main).is_none(), "links.toml accepts `{line}`");
            let src = format!("{base}  - {line}\n");
            let (m, d) = run(&src);
            assert!(m.is_none(), "{src}");
            assert_eq!(first(&d), ("UNSUPPORTED", Some("flows[1]"), Some(line)), "{src}: {:?}", d.errors);
            assert_eq!(d.errors[0].message, format!("`{line}` is not a supported connection"), "{src}");
        }
    }

    // Fails if ECS, EC2 or a function attached to the VPC cannot read a secret, if such a line leaves
    // no route to choose, if it is drawn without its label once the route is answered, if Secrets
    // Manager is drawn anywhere but in the Region outside the VPC, or if a function outside the VPC
    // is given a route to choose.
    #[test]
    fn secrets_are_read_through_a_route_to_choose_from_inside_the_vpc() {
        let r = Rules::builtin();
        for from in ["ecs", "ec2", "lambda"] {
            assert_eq!(r.link(from, "secretsmanager", Main).map(|l| l.label.as_str()), Some("get_secrets"), "{from}");
        }
        let (en, ja) = ("Get secrets", "シークレットの取得");
        assert_eq!((r.text("get_secrets", Lang::En).as_str(), r.text("get_secrets", Lang::Ja).as_str()), (en, ja));
        let web = "flows:\n  - user -> cloudfront -> alb -> ecs(fargate) -> aurora\n";
        let ec2 = "flows:\n  - user -> alb -> ec2 -> aurora\n";
        let mix = "flows:\n  - user -> apigateway(http) -> lambda -> aurora\n";
        for (base, from) in [(web, "ecs"), (ec2, "ec2"), (mix, "lambda")] {
            let hole = format!("route.{from}.secretsmanager");
            let src = format!("{base}  - {from} -> secretsmanager\n");
            let (_, d) = run(&src);
            assert!(d.errors.is_empty(), "{src}: {:?}", d.errors);
            assert_eq!(hole_ids(&d), [hole.as_str()], "{src}");
            assert_eq!(d.holes[0].choices, strings(&["endpoint", "nat"]), "{src}");
            assert_eq!(d.exit_code(), 2, "{src}");
            for answer in ["endpoint", "nat"] {
                let src = format!("{src}choose:\n  {hole}: {answer}\n");
                let (m, d) = passes(&src);
                assert!(d.holes.is_empty(), "{src}: {:?}", hole_ids(&d));
                assert_eq!(d.exit_code(), 0, "{src}");
                assert_eq!(node_of(&m, "secretsmanager"), (Area::Region, None), "{src}");
                for zone in ["1a", "1c"] {
                    let part = format!("{from}-{zone}");
                    assert_eq!(spot(&m, &part), (PRIVATE, Some(if zone == "1a" { 0 } else { 1 }), None), "{src}");
                    assert!(m.edges.iter().any(|e| e.from == part && e.to == "secretsmanager" && e.label == "get_secrets"), "{src}: no {part} -> secretsmanager");
                }
                let nat = m.nodes.iter().any(|n| n.added && n.id.starts_with("nat-"));
                assert_eq!(nat, answer == "nat", "{src}: {:?}", node_ids(&m));
                for (lang, text) in [("en", en), ("ja", ja)] {
                    let out = crate::compile(&format!("{src}set:\n  lang: {lang}\n"));
                    assert_eq!(out.diagnostics.exit_code(), 0, "{src} {lang}: {:?}", out.diagnostics.errors);
                    let drawio = out.drawio.unwrap_or_else(|| panic!("{src} {lang}: no diagram"));
                    assert!(drawio.contains(&format!("value=\"{text}")), "{src} {lang}: no label {text}");
                    assert!(drawio.contains("resIcon=mxgraph.aws4.secrets_manager"), "{src} {lang}: no Secrets Manager icon");
                }
            }
        }
        for src in [
            "flows:\n  - user -> apigateway(http) -> lambda -> dynamodb\n  - lambda -> secretsmanager\n",
            "flows:\n  - user -> apigateway(http) -> lambda -> dynamodb\n  - lambda -> secretsmanager\nset:\n  direction: right\n  lang: ja\n",
        ] {
            let (m, d) = passes(src);
            assert!(d.holes.is_empty(), "{src}: {:?}", hole_ids(&d));
            assert_eq!(d.exit_code(), 0, "{src}");
            assert_eq!(label(&m, "lambda", "secretsmanager"), "get_secrets", "{src}");
            assert_eq!(node_of(&m, "secretsmanager"), (Area::Region, None), "{src}");
            let out = crate::compile(src);
            assert_eq!(out.diagnostics.exit_code(), 0, "{src}: {:?}", out.diagnostics.errors);
        }
        // One Secrets Manager read by ECS and by a function in the VPC, with three zones.
        let src = "flows:\n  - user -> cloudfront -> alb -> ecs -> aurora\n  - eventbridge -> sqs -> lambda -> aurora\n  - ecs -> secretsmanager\n  - lambda -> secretsmanager\nset:\n  azs: 3\nchoose:\n  route.ecs.secretsmanager: endpoint\n  route.lambda.secretsmanager: nat\n";
        let (m, d) = passes(src);
        assert!(d.holes.is_empty(), "{:?}", hole_ids(&d));
        for from in ["ecs-1a", "ecs-1c", "ecs-1d", "lambda-1a", "lambda-1c", "lambda-1d"] {
            assert!(m.edges.iter().any(|e| e.from == from && e.to == "secretsmanager"), "no {from} -> secretsmanager");
        }
    }

    // Fails if Secrets Manager is accepted on a line left out on purpose: attached to a part, read by
    // the database or the load balancer, sending to a function, given a key, or on an auxiliary flow.
    #[test]
    fn secrets_manager_lines_outside_the_list_stop() {
        let r = Rules::builtin();
        let web = "flows:\n  - user -> cloudfront -> alb -> ecs -> aurora\n";
        let api = "flows:\n  - user -> apigateway(http) -> lambda -> dynamodb\n";
        let stopped = [
            (web, "secretsmanager -- ecs", "secretsmanager", "ecs", Rel::Assoc),
            (web, "ecs -- secretsmanager", "ecs", "secretsmanager", Rel::Assoc),
            (web, "aurora -> secretsmanager", "aurora", "secretsmanager", Main),
            (web, "alb -> secretsmanager", "alb", "secretsmanager", Main),
            (web, "secretsmanager -> ecs", "secretsmanager", "ecs", Main),
            (web, "ecs ~> secretsmanager", "ecs", "secretsmanager", Aux),
            (api, "secretsmanager -> lambda", "secretsmanager", "lambda", Main),
            (api, "kms -- secretsmanager", "kms", "secretsmanager", Rel::Assoc),
            (api, "apigateway -> secretsmanager", "apigateway", "secretsmanager", Main),
            (api, "user -> secretsmanager", "user", "secretsmanager", Main),
        ];
        for (base, line, from, to, rel) in stopped {
            assert!(r.link(from, to, rel).is_none(), "links.toml accepts `{line}`");
            let src = format!("{base}  - {line}\n");
            let (m, d) = run(&src);
            assert!(m.is_none(), "{src}");
            assert_eq!(first(&d), ("UNSUPPORTED", Some("flows[1]"), Some(line)), "{src}: {:?}", d.errors);
            assert_eq!(d.errors[0].message, format!("`{line}` is not a supported connection"), "{src}");
        }
    }

    // Fails if one of the pairs with EC2 stops, gets another label, or is drawn without its label
    // in English or Japanese. EC2 starts flows of its own; the load balancer reaches it from the user.
    #[test]
    fn every_ec2_pair_is_accepted_with_its_label() {
        let r = Rules::builtin();
        let (m, a) = (Rel::Main, Rel::Aux);
        let pairs = [
            ("alb", "ec2", m, "http", "flows:\n  - user -> alb -> ec2\n", "alb", "ec2-1a"),
            ("ec2", "aurora", m, "read_write", "flows:\n  - ec2 -> aurora\n", "ec2-1a", "aurora-1a"),
            ("ec2", "s3", m, "read_write", "flows:\n  - ec2 -> s3\nchoose:\n  route.ec2.s3: endpoint\n", "ec2-1c", "s3"),
            ("ec2", "dynamodb", m, "read_write", "flows:\n  - ec2 -> dynamodb\nchoose:\n  route.ec2.dynamodb: endpoint\n", "ec2-1c", "dynamodb"),
            ("ec2", "cloudwatch", m, "logs_metrics", "flows:\n  - ec2 -> cloudwatch\nchoose:\n  route.ec2.cloudwatch: endpoint\n", "ec2-1c", "cloudwatch"),
            ("ec2", "internet", m, "outbound", "flows:\n  - user -> alb -> ec2 -> internet\n", "ec2-1a", "nat-1a"),
            ("ec2", "s3", a, "logs", "flows:\n  - user -> alb -> ec2\n  - ec2 ~> s3\n", "ec2-1c", "s3"),
            ("ec2", "cloudwatch", a, "logs_metrics", "flows:\n  - user -> alb -> ec2\n  - ec2 ~> cloudwatch\n", "ec2-1c", "cloudwatch"),
            ("ec2", "ssm", m, "https", "flows:\n  - ec2 -> ssm\nchoose:\n  route.ec2.ssm: endpoint\n", "ec2-1c", "ssm"),
        ];
        assert_eq!(pairs.len(), 9);
        for (from, to, rel, key, flows, a_id, b_id) in pairs {
            assert_eq!(r.link(from, to, rel).map(|l| l.label.as_str()), Some(key), "{from} {rel:?} {to}");
            let (m, d) = run(flows);
            assert!(d.errors.is_empty(), "{from} -> {to}: {:?}", d.errors);
            let m = m.unwrap_or_else(|| panic!("{from} -> {to}: no model"));
            let edge = m.edges.iter().find(|e| e.from == a_id && e.to == b_id).unwrap_or_else(|| panic!("{from} -> {to}: no edge {a_id} -> {b_id}"));
            assert_eq!(edge.label, key, "{from} -> {to}");
            for (lang, text) in [("en", r.text(key, Lang::En)), ("ja", r.text(key, Lang::Ja))] {
                let src = match flows.find("choose:") {
                    Some(at) => format!("{}set:\n  lang: {lang}\n{}", &flows[..at], &flows[at..]),
                    None => format!("{flows}set:\n  lang: {lang}\n"),
                };
                let out = crate::compile(&src);
                assert_eq!(out.diagnostics.exit_code(), 0, "{from} -> {to} {lang}: {:?}", out.diagnostics.errors);
                let drawio = out.drawio.unwrap_or_else(|| panic!("{from} -> {to} {lang}: no diagram"));
                assert!(drawio.contains(&format!("value=\"{text}")), "{from} -> {to} {lang}: no label {text}");
            }
        }
    }

    // Fails if EC2 is not drawn once in the private subnet of each zone, or its parts and the VPC
    // lose their reasons: those of EC2 when it is the first VPC part, those of the load balancer
    // when that comes first.
    #[test]
    fn ec2_is_drawn_per_zone_in_private_subnets_with_its_reasons() {
        use crate::diag::DerivedKind;
        let (m, d) = run("flows:\n  - ec2 -> ssm\nchoose:\n  route.ec2.ssm: endpoint\n");
        assert!(d.errors.is_empty(), "{:?}", d.errors);
        let m = m.unwrap();
        let copies: Vec<_> = m.nodes.iter().filter(|n| n.part == "ec2").map(|n| (n.id.as_str(), n.area)).collect();
        assert_eq!(copies, [("ec2-1a", Area::Subnet(Tier::Private)), ("ec2-1c", Area::Subnet(Tier::Private))]);
        assert_eq!(rules_of(&d, "vpc"), ["ec2-instance-in-subnet"]);
        assert_eq!(rules_of(&d, "az"), ["subnet-in-one-az", "default-two-azs-for-instances"]);
        assert_eq!(rules_of(&d, "subnet"), ["private-subnet-per-az"]);
        assert_eq!(rules_of(&d, "ec2"), ["instances-in-private"]);
        let r = Rules::builtin();
        let rule = r.rule("ec2-instance-in-subnet");
        assert_eq!(rule.kind, DerivedKind::Constraint);
        assert_eq!(rule.source.as_deref(), Some("https://aws.amazon.com/vpc/faqs/"));
        assert_eq!(r.rule("instances-in-private").kind, DerivedKind::Default);
        assert_eq!(r.rule("default-two-azs-for-instances").kind, DerivedKind::Default);

        let (_, d) = run("flows:\n  - ec2 -> ssm\nset:\n  azs: 3\nchoose:\n  route.ec2.ssm: endpoint\n");
        assert_eq!(rules_of(&d, "az"), ["subnet-in-one-az"]);
        assert_eq!(r.rule("subnet-in-one-az").kind, DerivedKind::Constraint);

        let (m, d) = run("flows:\n  - user -> alb -> ec2 -> aurora\n");
        assert!(d.errors.is_empty(), "{:?}", d.errors);
        assert_eq!(m.unwrap().nodes.iter().filter(|n| n.part == "ec2").count(), 2);
        assert_eq!(rules_of(&d, "vpc"), ["load-balancer-in-vpc", "aurora-cluster-in-vpc", "ec2-instance-in-subnet"]);
        assert_eq!(rules_of(&d, "az"), ["alb-spans-two-azs", "aurora-subnet-group-two-azs", "subnet-in-one-az", "default-two-azs"]);
        assert_eq!(rules_of(&d, "ec2"), ["instances-in-private"]);
    }

    // Fails if a main flow from a private EC2 to a regional service leaves no route hole, or the
    // shapes of the problems EC2 is added for stop or leave a hole once answered.
    #[test]
    fn the_ec2_shapes_are_drawn() {
        for (src, holes) in [
            ("flows:\n  - ec2 -> ssm\n", vec!["route.ec2.ssm"]),
            ("flows:\n  - ec2 -> s3\n  - ec2 -> ssm\n  - ec2 ~> cloudwatch\n", vec!["route.ec2.s3", "route.ec2.ssm"]),
            ("flows:\n  - user -> alb -> ec2\n  - ec2 -> internet\n", vec![]),
        ] {
            let (m, d) = run(src);
            assert!(d.errors.is_empty(), "{src}: {:?}", d.errors);
            assert!(m.is_some(), "{src}");
            assert_eq!(d.holes.iter().map(|h| h.hole.as_str()).collect::<Vec<_>>(), holes, "{src}");
        }
        for src in [
            "flows:\n  - user -> alb -> ec2 -> aurora\n  - ec2 -> internet\nset:\n  lang: ja\n",
            "flows:\n  - ec2 -> s3\nset:\n  lang: ja\nchoose:\n  route.ec2.s3: endpoint\n",
            "flows:\n  - ec2 -> ssm\n  - ec2 ~> cloudwatch\nchoose:\n  route.ec2.ssm: endpoint\n",
            "flows:\n  - user -> cloudfront -> alb -> ec2\n  - waf -- cloudfront\nset:\n  azs: 3\n",
        ] {
            let out = crate::compile(src);
            assert_eq!(out.diagnostics.exit_code(), 0, "{src}: {:?}", out.diagnostics.errors);
            assert!(out.drawio.is_some(), "{src}");
        }
    }

    // Fails if a pair with EC2 left out of the list is accepted.
    #[test]
    fn ec2_pairs_outside_the_list_stop() {
        for line in ["user -> ec2", "cloudfront -> ec2", "ssm -> ec2", "ec2 -> user", "ec2 -> ecs", "ecs -> ec2", "ec2 ~> ssm", "ec2 -- alb", "apigateway -> ec2", "lambda -> ec2"] {
            let (m, d) = run(&format!("flows:\n  - user -> alb -> ec2\n  - {line}\n"));
            assert!(m.is_none(), "{line}");
            assert_eq!(first(&d), ("UNSUPPORTED", Some("flows[1]"), Some(line)), "{line}");
        }
    }

    // Fails if EKS does not accept exactly the pairs ECS accepts, with the same relation, label,
    // roles and placement fields, apart from CodeDeploy, which deploys to ECS and not to EKS.
    #[test]
    fn eks_accepts_the_pairs_of_ecs() {
        let r = Rules::builtin();
        let as_eks = |l: &crate::rules::LinkRule| format!("{l:?}").replace("\"ecs\"", "\"eks\"");
        let mut want: Vec<String> = r.links().iter().filter(|l| (l.from == "ecs" || l.to == "ecs") && l.from != "codedeploy").map(as_eks).collect();
        let mut got: Vec<String> = r.links().iter().filter(|l| l.from == "eks" || l.to == "eks").map(|l| format!("{l:?}")).collect();
        want.sort();
        got.sort();
        assert_eq!(got, want);
        assert!(got.len() > 10, "{got:?}");
        assert!(r.link("codedeploy", "ecs", Main).is_some());
        assert!(r.link("codedeploy", "eks", Main).is_none());
        assert_eq!(r.link("codepipeline", "eks", Main).map(|l| l.label.as_str()), Some("deploy"));
    }

    // Fails if EKS is not drawn once in the private subnet of each zone with the EKS icon and its
    // name, if a kind changes more than the name, or if its parts and the VPC lose their reasons.
    #[test]
    fn eks_is_drawn_per_zone_in_private_subnets_with_its_reasons() {
        use crate::diag::DerivedKind;
        for (written, name) in [("eks", "Amazon EKS"), ("eks(fargate)", "Amazon EKS (Fargate)")] {
            let src = format!("flows:\n  - user -> alb -> {written} -> aurora\n");
            let (m, d) = passes(&src);
            let copies: Vec<_> = m.nodes.iter().filter(|n| n.part == "eks").map(|n| (n.id.as_str(), n.area)).collect();
            assert_eq!(copies, [("eks-1a", PRIVATE), ("eks-1c", PRIVATE)], "{src}");
            assert_eq!(rules_of(&d, "eks"), ["eks-workload-in-private"], "{src}");
            assert_eq!(rules_of(&d, "vpc"), ["load-balancer-in-vpc", "aurora-cluster-in-vpc", "eks-cluster-in-vpc"], "{src}");
            assert_eq!(rules_of(&d, "az"), ["alb-spans-two-azs", "aurora-subnet-group-two-azs", "eks-subnets-two-azs", "default-two-azs"], "{src}");
            let x = crate::compile(&src).drawio.unwrap_or_else(|| panic!("{src}: no diagram"));
            assert!(x.contains("resIcon=mxgraph.aws4.eks\"") && !x.contains("resIcon=mxgraph.aws4.fargate"), "{src}");
            assert!(x.contains(&format!("label=\"{name}\"")), "{src}: no {name}");
        }
        let ja = crate::compile("flows:\n  - user -> alb -> eks(fargate)\nset:\n  lang: ja\n").drawio.unwrap();
        assert!(ja.contains("label=\"Amazon EKS（Fargate）\""));
        let (m, d) = passes("flows:\n  - codepipeline -> eks\n");
        assert_eq!(m.nodes.iter().filter(|n| n.part == "eks").count(), 2);
        assert_eq!(rules_of(&d, "vpc"), ["eks-cluster-in-vpc"]);
        assert_eq!(rules_of(&d, "az"), ["eks-subnets-two-azs", "default-two-azs-for-cluster"]);
        let (_, d) = passes("flows:\n  - codepipeline -> eks\nset:\n  azs: 3\n");
        assert_eq!(rules_of(&d, "az"), ["eks-subnets-two-azs"]);
        let r = Rules::builtin();
        let url = "https://docs.aws.amazon.com/eks/latest/userguide/network-reqs.html";
        for (id, kind) in [
            ("eks-cluster-in-vpc", DerivedKind::Constraint),
            ("eks-subnets-two-azs", DerivedKind::Constraint),
            ("eks-workload-in-private", DerivedKind::Default),
        ] {
            assert_eq!((&r.rule(id).kind, r.rule(id).source.as_deref()), (&kind, Some(url)), "{id}");
        }
        assert_eq!(r.rule("default-two-azs-for-cluster").kind, DerivedKind::Default);
    }

    // Fails if a pair EKS accepts stops, leaves another hole than the route out of the VPC, or
    // gives no diagram once the route is answered either way.
    #[test]
    fn every_eks_pair_is_drawn() {
        let r = Rules::builtin();
        let web = "flows:\n  - user -> alb -> eks\n";
        let mut n = 0;
        for l in r.links().iter().filter(|l| l.from == "eks" || l.to == "eks") {
            let op = match l.rel {
                Main => "->",
                Aux => "~>",
                Rel::Assoc => "--",
            };
            let line = format!("{} {op} {}", l.from, l.to);
            let regional = l.from == "eks" && l.rel == Main && r.service(&l.to).unwrap().scope == crate::rules::Scope::Regional;
            // A target that allows one route, such as a public OpenSearch domain, leaves no hole.
            let routes = if regional { r.service(&l.to).unwrap().routes(None).0 } else { vec![String::new()] };
            for answer in &routes {
                let mut src = format!("{web}  - {line}\n");
                if regional && routes.len() > 1 {
                    let (_, d) = passes(&src);
                    assert_eq!(hole_ids(&d), [format!("route.eks.{}", l.to).as_str()], "{src}");
                    src.push_str(&format!("choose:\n  route.eks.{}: {answer}\n", l.to));
                }
                let out = crate::compile(&src);
                assert_eq!(out.diagnostics.exit_code(), 0, "{src}: {:?} {:?}", out.diagnostics.errors, out.diagnostics.holes);
                assert!(out.drawio.is_some(), "{src}");
                n += 1;
            }
        }
        assert!(n > 15, "{n}");
    }

    // Fails if a pair with EKS left out of the list is accepted.
    #[test]
    fn eks_pairs_outside_the_list_stop() {
        for line in [
            "codedeploy -> eks", "user -> eks", "cloudfront -> eks", "apigateway -> eks", "lambda -> eks", "sqs -> eks", "aurora -> eks", "eks -> ecs",
            "ecs -> eks", "eks -> ec2", "eks -> lambda", "eks -- alb", "eks ~> ssm", "eks -> ssm", "ecr -> eks", "kms -- eks",
        ] {
            let (m, d) = run(&format!("flows:\n  - user -> alb -> eks\n  - {line}\n"));
            assert!(m.is_none(), "{line}");
            assert_eq!(first(&d), ("UNSUPPORTED", Some("flows[1]"), Some(line)), "{line}");
        }
    }

    /// Checks one accepted pair: its label key in links.toml, the line in the model, and the label
    /// drawn in English and Japanese.
    fn pair_is_drawn(r: &Rules, (from, to, rel, key, flows, a_id, b_id): (&str, &str, Rel, &str, &str, &str, &str)) {
        assert_eq!(r.link(from, to, rel).map(|l| l.label.as_str()), Some(key), "{from} {rel:?} {to}");
        let (m, d) = run(flows);
        assert!(d.errors.is_empty(), "{from} -> {to}: {:?}", d.errors);
        let m = m.unwrap_or_else(|| panic!("{from} -> {to}: no model"));
        let edge = m.edges.iter().find(|e| e.from == a_id && e.to == b_id).unwrap_or_else(|| panic!("{from} -> {to}: no edge {a_id} -> {b_id}"));
        assert_eq!(edge.label, key, "{from} -> {to}");
        for (lang, text) in [("en", r.text(key, Lang::En)), ("ja", r.text(key, Lang::Ja))] {
            let src = match flows.find("choose:") {
                Some(at) => format!("{}set:\n  lang: {lang}\n{}", &flows[..at], &flows[at..]),
                None => format!("{flows}set:\n  lang: {lang}\n"),
            };
            let out = crate::compile(&src);
            assert_eq!(out.diagnostics.exit_code(), 0, "{from} -> {to} {lang}: {:?} {:?}", out.diagnostics.errors, out.diagnostics.holes);
            let drawio = out.drawio.unwrap_or_else(|| panic!("{from} -> {to} {lang}: no diagram"));
            assert!(drawio.contains(&format!("value=\"{text}")), "{from} -> {to} {lang}: no label {text}");
        }
    }

    // Fails if one of the pairs with the Glue crawler or job stops, gets another label, or is drawn
    // without its label, if the two are drawn anywhere but in the Region outside the VPC, or with
    // other icons, or if the Data Catalog changes.
    #[test]
    fn every_glue_pair_is_accepted_with_its_label() {
        let r = Rules::builtin();
        let (m, a) = (Main, Rel::Assoc);
        let pairs = [
            ("lambda", "gluecrawler", m, "start_crawler", "flows:\n  - s3 -> lambda -> gluecrawler\n", "lambda", "gluecrawler"),
            ("gluecrawler", "s3", m, "crawl", "flows:\n  - eventbridge -> lambda -> gluecrawler -> s3\n", "gluecrawler", "s3"),
            ("lambda", "gluejob", m, "start_job_run", "flows:\n  - s3 -> lambda -> gluejob\n", "lambda", "gluejob"),
            ("gluejob", "s3", m, "read_write", "flows:\n  - eventbridge -> lambda -> gluejob -> s3\n", "gluejob", "s3"),
            ("stepfunctions", "gluejob", m, "start_job_run", "flows:\n  - eventbridge -> stepfunctions -> gluejob -> s3\n", "stepfunctions", "gluejob"),
            ("gluecrawler", "eventbridge", m, "state_changes", "flows:\n  - s3 -> lambda -> gluecrawler -> eventbridge\n", "gluecrawler", "eventbridge"),
            ("gluejob", "eventbridge", m, "state_changes", "flows:\n  - s3 -> lambda -> gluejob -> eventbridge\n", "gluejob", "eventbridge"),
            ("glue", "gluecrawler", a, "table_definitions", "flows:\n  - s3 -> lambda -> gluecrawler\n  - glue -- gluecrawler\n", "glue", "gluecrawler"),
            ("glue", "gluejob", a, "table_definitions", "flows:\n  - s3 -> lambda -> gluejob\n  - glue -- gluejob\n", "glue", "gluejob"),
        ];
        for p in pairs {
            pair_is_drawn(&r, p);
        }
        let text = |k: &str| (r.text(k, Lang::En), r.text(k, Lang::Ja));
        assert_eq!(text("start_crawler"), ("Start crawler".into(), "クローラの開始".into()));
        assert_eq!(text("start_job_run"), ("Start job run".into(), "ジョブの開始".into()));
        assert_eq!(text("crawl"), ("Crawl".into(), "クロール".into()));
        assert_eq!(text("state_changes"), ("State changes".into(), "状態の変化".into()));
        let (m, d) = passes("flows:\n  - s3 -> lambda -> gluecrawler -> eventbridge -> lambda.etl -> gluejob -> s3.out\n  - glue -- gluecrawler\n  - glue -- gluejob\n");
        for part in ["gluecrawler", "gluejob", "glue"] {
            assert_eq!(node_of(&m, part), (Area::Region, None), "{part}");
            assert_eq!(rules_of(&d, part), ["regional-service-outside-vpc"], "{part}");
        }
        let x = crate::compile("flows:\n  - s3 -> lambda -> gluecrawler -> eventbridge -> lambda.etl -> gluejob -> s3.out\n  - glue -- gluecrawler\n").drawio.unwrap();
        assert!(x.contains("shape=mxgraph.aws4.glue_crawlers\""), "no crawler icon");
        assert!(x.contains("label=\"AWS Glue crawler\"") && x.contains("label=\"AWS Glue ETL job\"") && x.contains("label=\"AWS Glue Data Catalog\""));
        assert_eq!(r.service("glue").unwrap().shape, "glue");
        assert_eq!((r.service("gluejob").unwrap().shape.as_str(), r.service("gluecrawler").unwrap().icon), ("glue", crate::rules::IconKind::Resource));
        // A function attached to the VPC leaves a route to choose to start a job.
        let src = "flows:\n  - user -> apigateway(http) -> lambda -> aurora\n  - lambda -> gluejob -> s3\n";
        let (_, d) = passes(src);
        assert_eq!(hole_ids(&d), ["route.lambda.gluejob"]);
    }

    // Fails if a pair with the Glue crawler or job left out of the list is accepted.
    #[test]
    fn glue_pairs_outside_the_list_stop() {
        let r = Rules::builtin();
        let base = "flows:\n  - s3 -> lambda -> gluejob\n";
        for (line, from, to, rel) in [
            ("eventbridge -> gluejob", "eventbridge", "gluejob", Main),
            ("eventbridge -> gluecrawler", "eventbridge", "gluecrawler", Main),
            ("gluejob -> rds", "gluejob", "rds", Main),
            ("gluejob -> aurora", "gluejob", "aurora", Main),
            ("gluecrawler -> glue", "gluecrawler", "glue", Main),
            ("glue -> gluejob", "glue", "gluejob", Main),
            ("gluejob -- glue", "gluejob", "glue", Rel::Assoc),
            ("gluejob -> gluecrawler", "gluejob", "gluecrawler", Main),
            ("s3 -> gluejob", "s3", "gluejob", Main),
            ("user -> gluejob", "user", "gluejob", Main),
            ("stepfunctions -> gluecrawler", "stepfunctions", "gluecrawler", Main),
            ("gluejob -> lambda", "gluejob", "lambda", Main),
            ("glue -- athena.x", "glue", "athena", Rel::Assoc),
            ("gluejob ~> cloudwatch", "gluejob", "cloudwatch", Aux),
            ("ecs -> gluejob", "ecs", "gluejob", Main),
        ] {
            if line != "glue -- athena.x" {
                assert!(r.link(from, to, rel).is_none(), "links.toml accepts `{line}`");
                let (m, d) = run(&format!("{base}  - {line}\n"));
                assert!(m.is_none(), "{line}");
                assert_eq!(first(&d), ("UNSUPPORTED", Some("flows[1]"), Some(line)), "{line}: {:?}", d.errors);
            }
        }
    }

    // Fails if one of the pairs with Data Firehose stops, gets another label, or is drawn without
    // its label, if a sender inside the VPC leaves no route to choose, or if Firehose is drawn
    // anywhere but in the Region outside the VPC.
    #[test]
    fn every_firehose_pair_is_accepted_with_its_label() {
        let r = Rules::builtin();
        let (m, x, a) = (Main, Aux, Rel::Assoc);
        let pairs = [
            ("ec2", "firehose", m, "put_records", "flows:\n  - ec2 -> firehose -> s3\nchoose:\n  route.ec2.firehose: endpoint\n", "ec2-1a", "firehose"),
            ("ecs", "firehose", m, "put_records", "flows:\n  - user -> alb -> ecs -> firehose\nchoose:\n  route.ecs.firehose: nat\n", "ecs-1a", "firehose"),
            ("eks", "firehose", m, "put_records", "flows:\n  - user -> alb -> eks -> firehose\nchoose:\n  route.eks.firehose: endpoint\n", "eks-1c", "firehose"),
            ("lambda", "firehose", m, "put_records", "flows:\n  - eventbridge -> lambda -> firehose\n", "lambda", "firehose"),
            ("cloudwatch", "firehose", m, "subscription_filter", "flows:\n  - cloudwatch -> firehose -> s3\n", "cloudwatch", "firehose"),
            ("firehose", "s3", m, "delivery", "flows:\n  - cloudwatch -> firehose -> s3\n", "firehose", "s3"),
            ("firehose", "lambda", m, "transform_records", "flows:\n  - cloudwatch -> firehose -> lambda\n", "firehose", "lambda"),
            ("firehose", "cloudwatch", x, "logs_metrics", "flows:\n  - eventbridge -> lambda -> firehose -> s3\n  - firehose ~> cloudwatch\n", "firehose", "cloudwatch"),
            ("glue", "firehose", a, "schema", "flows:\n  - cloudwatch -> firehose -> s3\n  - glue -- firehose\n", "glue", "firehose"),
        ];
        for p in pairs {
            pair_is_drawn(&r, p);
        }
        let text = |k: &str| (r.text(k, Lang::En), r.text(k, Lang::Ja));
        assert_eq!(text("put_records"), ("Put records".into(), "レコードの送信".into()));
        assert_eq!(text("subscription_filter"), ("Subscription filter".into(), "サブスクリプションフィルター".into()));
        assert_eq!(text("delivery"), ("Delivery".into(), "配信".into()));
        assert_eq!(text("transform_records"), ("Transform records".into(), "レコードの変換".into()));
        assert_eq!(text("schema"), ("Schema".into(), "スキーマ".into()));
        for (base, from) in [
            ("flows:\n  - ec2 -> firehose\n", "ec2"),
            ("flows:\n  - user -> alb -> ecs -> aurora\n  - ecs -> firehose\n", "ecs"),
            ("flows:\n  - user -> alb -> eks(fargate) -> aurora\n  - eks -> firehose\n", "eks"),
            ("flows:\n  - user -> apigateway(http) -> lambda -> aurora\n  - lambda -> firehose\n", "lambda"),
        ] {
            let (_, d) = passes(base);
            let hole = format!("route.{from}.firehose");
            assert_eq!(hole_ids(&d), [hole.as_str()], "{base}");
            assert_eq!(d.holes[0].choices, strings(&["endpoint", "nat"]), "{base}");
            for answer in ["endpoint", "nat"] {
                let src = format!("{base}choose:\n  {hole}: {answer}\n");
                let (m, d) = passes(&src);
                assert!(d.holes.is_empty(), "{src}");
                assert_eq!(node_of(&m, "firehose"), (Area::Region, None), "{src}");
                assert_eq!(rules_of(&d, "firehose"), ["regional-service-outside-vpc"], "{src}");
            }
        }
        let x = crate::compile("flows:\n  - cloudwatch -> firehose -> s3\n").drawio.unwrap();
        assert!(x.contains("resIcon=mxgraph.aws4.kinesis_data_firehose\"") && x.contains("label=\"Amazon Data Firehose\""));
    }

    // Fails if a pair with Data Firehose left out of the list is accepted.
    #[test]
    fn firehose_pairs_outside_the_list_stop() {
        let r = Rules::builtin();
        let base = "flows:\n  - cloudwatch -> firehose -> s3\n";
        for (line, from, to, rel) in [
            ("waf -> firehose", "waf", "firehose", Main),
            ("eventbridge -> firehose", "eventbridge", "firehose", Main),
            ("s3 -> firehose", "s3", "firehose", Main),
            ("user -> firehose", "user", "firehose", Main),
            ("alb -> firehose", "alb", "firehose", Main),
            ("aurora -> firehose", "aurora", "firehose", Main),
            ("apigateway -> firehose", "apigateway", "firehose", Main),
            ("firehose -> sqs", "firehose", "sqs", Main),
            ("firehose -> dynamodb", "firehose", "dynamodb", Main),
            ("firehose -> internet", "firehose", "internet", Main),
            ("firehose -> eventbridge", "firehose", "eventbridge", Main),
            ("firehose -> glue", "firehose", "glue", Main),
            ("firehose -- glue", "firehose", "glue", Rel::Assoc),
            ("firehose ~> s3.logs", "firehose", "s3", Aux),
            ("ec2 ~> firehose", "ec2", "firehose", Aux),
        ] {
            assert!(r.link(from, to, rel).is_none(), "links.toml accepts `{line}`");
            let (m, d) = run(&format!("{base}  - {line}\n"));
            assert!(m.is_none(), "{line}");
            assert_eq!(first(&d), ("UNSUPPORTED", Some("flows[1]"), Some(line)), "{line}: {:?}", d.errors);
        }
    }

    // Fails if one of the pairs with Bedrock, its agents, its knowledge bases or OpenSearch stops,
    // gets another label, or is drawn without its label, if a sender inside the VPC leaves no route
    // to choose, or if one of the four is drawn anywhere but in the Region outside the VPC, with
    // another icon or another name.
    #[test]
    fn every_bedrock_pair_is_accepted_with_its_label() {
        let r = Rules::builtin();
        let m = Main;
        let pairs = [
            ("lambda", "bedrock", m, "invoke_model", "flows:\n  - user -> apigateway(http) -> lambda -> bedrock\n", "lambda", "bedrock"),
            ("ecs", "bedrock", m, "invoke_model", "flows:\n  - user -> alb -> ecs -> bedrock\nchoose:\n  route.ecs.bedrock: endpoint\n", "ecs-1a", "bedrock"),
            ("ec2", "bedrock", m, "invoke_model", "flows:\n  - ec2 -> bedrock\nchoose:\n  route.ec2.bedrock: nat\n", "ec2-1a", "bedrock"),
            ("eks", "bedrock", m, "invoke_model", "flows:\n  - user -> alb -> eks -> bedrock\nchoose:\n  route.eks.bedrock: endpoint\n", "eks-1c", "bedrock"),
            ("lambda", "bedrockagent", m, "invoke_agent", "flows:\n  - user -> apigateway(http) -> lambda -> bedrockagent\n", "lambda", "bedrockagent"),
            ("bedrockagent", "bedrock", m, "invoke_model", "flows:\n  - user -> apigateway(http) -> lambda -> bedrockagent -> bedrock\n", "bedrockagent", "bedrock"),
            ("bedrockagent", "bedrockkb", m, "retrieve", "flows:\n  - user -> apigateway(http) -> lambda -> bedrockagent -> bedrockkb\n", "bedrockagent", "bedrockkb"),
            ("bedrockagent", "lambda", m, "action_group", "flows:\n  - user -> apigateway(http) -> lambda.api -> bedrockagent -> lambda.action -> dynamodb\n", "bedrockagent", "lambda.action"),
            ("s3", "bedrockkb", m, "ingest", "flows:\n  - s3 -> bedrockkb -> opensearch\n", "s3", "bedrockkb"),
            ("bedrockkb", "opensearch", m, "store_search_vectors", "flows:\n  - s3 -> bedrockkb -> opensearch\n", "bedrockkb", "opensearch"),
            ("bedrockkb", "bedrock", m, "embed_generate", "flows:\n  - s3 -> bedrockkb -> bedrock\n", "bedrockkb", "bedrock"),
            ("lambda", "bedrockkb", m, "retrieve", "flows:\n  - user -> apigateway(http) -> lambda -> bedrockkb\n", "lambda", "bedrockkb"),
            ("lambda", "opensearch", m, "read_write", "flows:\n  - user -> apigateway(http) -> lambda -> opensearch\n", "lambda", "opensearch"),
            ("ecs", "opensearch", m, "read_write", "flows:\n  - user -> alb -> ecs -> opensearch\nchoose:\n  route.ecs.opensearch: nat\n", "ecs-1a", "opensearch"),
            ("ec2", "opensearch", m, "read_write", "flows:\n  - ec2 -> opensearch(serverless)\nchoose:\n  route.ec2.opensearch: endpoint\n", "ec2-1a", "opensearch"),
            ("eks", "opensearch", m, "read_write", "flows:\n  - user -> alb -> eks -> opensearch\nchoose:\n  route.eks.opensearch: nat\n", "eks-1a", "opensearch"),
        ];
        for p in pairs {
            pair_is_drawn(&r, p);
        }
        let text = |k: &str| (r.text(k, Lang::En), r.text(k, Lang::Ja));
        assert_eq!(text("invoke_model"), ("Invoke model".into(), "モデルの呼び出し".into()));
        assert_eq!(text("invoke_agent"), ("Invoke agent".into(), "エージェントの呼び出し".into()));
        assert_eq!(text("retrieve"), ("Retrieve".into(), "情報の取得".into()));
        assert_eq!(text("action_group"), ("Action group".into(), "アクショングループ".into()));
        assert_eq!(text("ingest"), ("Ingest".into(), "取り込み".into()));
        assert_eq!(text("store_search_vectors"), ("Store and search vectors".into(), "ベクトルの保存と検索".into()));
        assert_eq!(text("embed_generate"), ("Embed and generate".into(), "埋め込みと生成".into()));
        // A public domain, `opensearch` written without a kind, has no interface VPC endpoint, so
        // its route is not a choice: it leaves through the NAT gateways, the domain says why, and
        // an answer of `endpoint` stops. An OpenSearch Serverless collection keeps both choices.
        const NO_ENDPOINT: &str = "opensearch-public-domain-no-vpc-endpoint";
        let both: &[&str] = &["endpoint", "nat"];
        let only_nat: &[&str] = &["nat"];
        for (base, from, to, choices) in [
            ("flows:\n  - ec2 -> bedrock\n", "ec2", "bedrock", both),
            ("flows:\n  - user -> alb -> ecs -> aurora\n  - ecs -> bedrock\n", "ecs", "bedrock", both),
            ("flows:\n  - user -> alb -> eks(fargate) -> aurora\n  - eks -> bedrock\n", "eks", "bedrock", both),
            ("flows:\n  - user -> apigateway(http) -> lambda -> aurora\n  - lambda -> bedrock\n", "lambda", "bedrock", both),
            ("flows:\n  - user -> apigateway(http) -> lambda -> aurora\n  - lambda -> bedrockagent\n", "lambda", "bedrockagent", both),
            ("flows:\n  - user -> apigateway(http) -> lambda -> aurora\n  - lambda -> bedrockkb\n", "lambda", "bedrockkb", both),
            ("flows:\n  - user -> apigateway(http) -> lambda -> aurora\n  - lambda -> opensearch\n", "lambda", "opensearch", only_nat),
            ("flows:\n  - user -> alb -> ecs -> aurora\n  - ecs -> opensearch\n", "ecs", "opensearch", only_nat),
            ("flows:\n  - ec2 -> opensearch\n", "ec2", "opensearch", only_nat),
            ("flows:\n  - ec2 -> aurora\n  - ec2 -> opensearch\n", "ec2", "opensearch", only_nat),
            ("flows:\n  - ec2 -> opensearch(serverless)\n", "ec2", "opensearch", both),
            ("flows:\n  - ec2 -> aurora\n  - ec2 -> opensearch(serverless)\n", "ec2", "opensearch", both),
            ("flows:\n  - user -> alb -> eks -> aurora\n  - eks -> opensearch\n", "eks", "opensearch", only_nat),
            ("flows:\n  - user -> alb -> eks -> aurora\n  - eks -> opensearch(serverless)\n", "eks", "opensearch", both),
        ] {
            let hole = format!("route.{from}.{to}");
            let public = choices == only_nat;
            let reasons: &[&str] = if public { &["regional-service-outside-vpc", NO_ENDPOINT] } else { &["regional-service-outside-vpc"] };
            let (m, d) = passes(base);
            if public {
                assert!(d.holes.is_empty(), "{base}: {:?}", d.holes);
                assert!(m.nodes.iter().any(|n| n.added && n.service == "nat"), "{base}: no NAT gateway");
                assert!(m.edges.iter().filter(|e| e.to == to).all(|e| !e.endpoint && e.hole.is_none()), "{base}");
                assert_eq!(rules_of(&d, to), reasons, "{base}");
            } else {
                assert_eq!(hole_ids(&d), [hole.as_str()], "{base}");
                assert_eq!(d.holes[0].choices, strings(choices), "{base}");
            }
            for answer in ["endpoint", "nat"] {
                let src = format!("{base}choose:\n  {hole}: {answer}\n");
                if !choices.contains(&answer) {
                    let (m, d) = run(&src);
                    assert!(m.is_none(), "{src}");
                    assert_eq!(d.errors.len(), 1, "{src}: {:?}", d.errors);
                    let e = &d.errors[0];
                    let at = format!("choose.{hole}");
                    assert_eq!(
                        (e.code.as_str(), e.at.as_deref(), e.got.as_deref(), e.allowed.clone(), e.rule.as_deref()),
                        ("BAD_CHOICE", Some(at.as_str()), Some(answer), strings(choices), Some(NO_ENDPOINT)),
                        "{src}"
                    );
                    assert!(e.message.starts_with(&format!("`{answer}` is not a choice for `{hole}`")), "{}", e.message);
                    assert!(e.message.contains("public domains are not supported"), "{}", e.message);
                    continue;
                }
                let (m, d) = passes(&src);
                assert!(d.holes.is_empty(), "{src}");
                assert_eq!(node_of(&m, to), (Area::Region, None), "{src}");
                assert_eq!(rules_of(&d, to), reasons, "{src}");
            }
        }
        let src = "flows:\n  - user -> apigateway(http) -> lambda.api -> bedrockagent -> lambda.action -> dynamodb\n  - bedrockagent -> bedrockkb -> opensearch\n  - bedrockagent -> bedrock\n  - s3 -> bedrockkb -> bedrock\n";
        let (m, d) = passes(src);
        for part in ["bedrock", "bedrockagent", "bedrockkb", "opensearch"] {
            assert_eq!(node_of(&m, part), (Area::Region, None), "{part}");
            assert_eq!(rules_of(&d, part), ["regional-service-outside-vpc"], "{part}");
        }
        assert!(d.holes.is_empty(), "{:?}", d.holes);
        let x = crate::compile(src).drawio.unwrap();
        for (shape, name) in [
            ("bedrock", "Amazon Bedrock"),
            ("bedrock", "Amazon Bedrock Agents Classic"),
            ("bedrock", "Amazon Bedrock Knowledge Bases"),
            ("elasticsearch_service", "Amazon OpenSearch Service"),
        ] {
            assert!(x.contains(&format!("resIcon=mxgraph.aws4.{shape}\"")), "no {shape} icon");
            assert!(x.contains(&format!("label=\"{name}\"")), "no {name}");
        }
        for (written, name) in [("opensearch", "Amazon OpenSearch Service"), ("opensearch(serverless)", "Amazon OpenSearch Serverless")] {
            let x = crate::compile(&format!("flows:\n  - s3 -> bedrockkb -> {written}\n")).drawio.unwrap();
            assert!(x.contains("resIcon=mxgraph.aws4.elasticsearch_service\"") && x.contains(&format!("label=\"{name}\"")), "{written}");
        }
        assert_eq!(r.service("opensearch").unwrap().options.keys().collect::<Vec<_>>(), ["serverless"]);
    }

    // Fails if a pair with Bedrock, its agents, its knowledge bases or OpenSearch left out of the
    // list is accepted, if the function that invokes an agent and the function the agent invokes
    // are allowed to be the same part, or if an unknown kind of OpenSearch is accepted.
    #[test]
    fn bedrock_pairs_outside_the_list_stop() {
        let r = Rules::builtin();
        let base = "flows:\n  - s3 -> bedrockkb -> opensearch\n";
        for (line, from, to, rel) in [
            ("bedrock -> lambda", "bedrock", "lambda", Main),
            ("opensearch -> bedrockkb", "opensearch", "bedrockkb", Main),
            ("bedrockkb -> s3", "bedrockkb", "s3", Main),
            ("bedrockkb -> bedrockagent", "bedrockkb", "bedrockagent", Main),
            ("bedrock -> bedrockagent", "bedrock", "bedrockagent", Main),
            ("bedrock -> bedrockkb", "bedrock", "bedrockkb", Main),
            ("user -> bedrock", "user", "bedrock", Main),
            ("user -> bedrockagent", "user", "bedrockagent", Main),
            ("apigateway -> bedrock", "apigateway", "bedrock", Main),
            ("apigateway -> bedrockagent", "apigateway", "bedrockagent", Main),
            ("cloudfront -> opensearch", "cloudfront", "opensearch", Main),
            ("ecs -> bedrockagent", "ecs", "bedrockagent", Main),
            ("ecs -> bedrockkb", "ecs", "bedrockkb", Main),
            ("firehose -> opensearch", "firehose", "opensearch", Main),
            ("stepfunctions -> bedrock", "stepfunctions", "bedrock", Main),
            ("aurora -> bedrockkb", "aurora", "bedrockkb", Main),
            ("opensearch -> s3", "opensearch", "s3", Main),
            ("bedrockagent -> opensearch", "bedrockagent", "opensearch", Main),
            ("bedrockagent -> dynamodb", "bedrockagent", "dynamodb", Main),
            ("bedrock ~> cloudwatch", "bedrock", "cloudwatch", Aux),
            ("kms -- opensearch", "kms", "opensearch", Rel::Assoc),
            ("bedrock -- opensearch", "bedrock", "opensearch", Rel::Assoc),
            ("lambda ~> bedrock", "lambda", "bedrock", Aux),
        ] {
            assert!(r.link(from, to, rel).is_none(), "links.toml accepts `{line}`");
            let (m, d) = run(&format!("{base}  - {line}\n"));
            assert!(m.is_none(), "{line}");
            assert_eq!(first(&d), ("UNSUPPORTED", Some("flows[1]"), Some(line)), "{line}: {:?}", d.errors);
        }
        // One function both invoking the agent and serving its action group closes a loop of main flows.
        let (m, d) = run("flows:\n  - user -> apigateway(http) -> lambda -> bedrockagent -> lambda\n");
        assert!(m.is_none());
        assert_eq!(first(&d).0, "UNSUPPORTED", "{:?}", d.errors);
        let (m, d) = run("flows:\n  - user -> apigateway(http) -> lambda -> bedrockagent\n  - bedrockagent -> lambda\n");
        assert!(m.is_none());
        assert_eq!(first(&d).0, "UNSUPPORTED", "{:?}", d.errors);
        // Written twice, the same pair is one line.
        let (m, _) = passes("flows:\n  - s3 -> bedrockkb -> opensearch\n  - s3 -> bedrockkb\n");
        assert_eq!(m.edges.iter().filter(|e| e.from == "s3" && e.to == "bedrockkb").count(), 1);
        let (_, d) = run("flows:\n  - s3 -> bedrockkb -> opensearch(domain)\n");
        assert_eq!(d.errors, [bad("UNKNOWN_OPTION", "flows[0][2]", "domain", &["serverless"], "`opensearch` has no kind `domain`")]);
    }

    #[test]
    fn an_alarm_reached_by_a_side_line_notifies() {
        let (m, d) = run("flows:\n  - user -> alb -> ecs\n  - ecs ~> cloudwatch\n  - cloudwatch -> sns\n");
        assert!(d.errors.is_empty(), "{:?}", d.errors);
        assert!(m.is_some());
        assert_eq!(label(&m.unwrap(), "cloudwatch", "sns"), "alarms");
    }

    #[test]
    fn side_lines_hang_on_the_main_flow() {
        let (m, d) = run("flows:\n  - user -> cloudfront -> s3\n  - cognito -- apigateway(http)\n  - apigateway ~> cloudwatch\n");
        assert!(m.is_none());
        let errors: Vec<_> = d.errors.iter().map(|e| (e.code.as_str(), e.at.as_deref())).collect();
        assert_eq!(errors, [("UNSUPPORTED", Some("flows[1]")), ("UNSUPPORTED", Some("flows[2]"))]);
    }

    #[test]
    fn two_web_acls_on_one_distribution_stop() {
        let (m, d) = run("flows:\n  - user -> cloudfront -> s3\n  - waf.front -- cloudfront\n  - waf.extra -- cloudfront\n");
        assert!(m.is_none());
        assert_eq!((d.errors[0].code.as_str(), d.errors[0].at.as_deref(), d.errors[0].rule.as_deref()), ("TOO_MANY_ATTACHED", Some("flows[2]"), Some("one-web-acl-per-resource")));
        assert_eq!(d.errors.len(), 1);
        let (m, d) = run("flows:\n  - user -> cloudfront.a -> s3.a\n  - user -> cloudfront.b -> s3.b\n  - waf -- cloudfront.a\n  - waf -- cloudfront.b\n");
        assert!(d.errors.is_empty(), "{:?}", d.errors);
        assert!(m.is_some());
        assert_eq!(d.exit_code(), 0);
    }

    /// The web stack in Japanese with these lines added.
    fn web_with(lines: &str) -> String {
        let web = include_str!("../../../../tests/cases/web-2az-ja/def.yaml");
        let src = web.replace("set:\n", &format!("{lines}set:\n"));
        assert_ne!(web, src);
        src
    }

    fn node_of<'m>(m: &'m Model, id: &str) -> (Area, Option<&'m str>) {
        let n = m.nodes.iter().find(|n| n.id == id).unwrap_or_else(|| panic!("no node {id}"));
        (n.area, n.region.as_deref())
    }

    // Fails if a load balancer's certificate is drawn in us-east-1 or outside the Region, or keeps
    // the reasons of a global part or of CloudFront's certificate.
    #[test]
    fn a_load_balancer_certificate_stays_in_the_region() {
        let (m, d) = run(&web_with("  - acm -- alb\n"));
        let m = m.unwrap_or_else(|| panic!("{:?}", d.errors));
        assert_eq!(d.exit_code(), 0, "{:?}", d.errors);
        assert_eq!(node_of(&m, "acm"), (Area::Region, None));
        assert_eq!(rules_of(&d, "acm"), ["alb-certificate-in-load-balancer-region"]);
        assert_eq!(label(&m, "acm", "alb"), "certificate");
    }

    // Fails if a load balancer's web ACL is drawn in the AWS Cloud frame or keeps the reason of a
    // global part.
    #[test]
    fn a_load_balancer_web_acl_stays_in_the_region() {
        let (m, d) = run(&web_with("  - waf -- alb\n"));
        let m = m.unwrap_or_else(|| panic!("{:?}", d.errors));
        assert_eq!(d.exit_code(), 0, "{:?}", d.errors);
        assert_eq!(node_of(&m, "waf"), (Area::Region, None));
        assert_eq!(rules_of(&d, "waf"), ["regional-web-acl-in-resource-region"]);
        assert_eq!(label(&m, "waf", "alb"), "web_acl");
    }

    // Fails if the override of one attached part leaks to another.
    #[test]
    fn four_attachments_keep_their_own_places() {
        let src = web_with("  - acm.cdn -- cloudfront\n  - acm.alb -- alb\n  - waf.cdn -- cloudfront\n  - waf.alb -- alb\n");
        let (m, d) = run(&src);
        let m = m.unwrap_or_else(|| panic!("{:?}", d.errors));
        assert_eq!(d.exit_code(), 0, "{:?}", d.errors);
        assert_eq!(node_of(&m, "acm.cdn"), (Area::Cloud, Some("us-east-1")));
        assert_eq!(node_of(&m, "acm.alb"), (Area::Region, None));
        assert_eq!(node_of(&m, "waf.cdn"), (Area::Cloud, None));
        assert_eq!(node_of(&m, "waf.alb"), (Area::Region, None));
        assert_eq!(rules_of(&d, "acm.cdn"), ["cloudfront-certificate-in-us-east-1"]);
        assert_eq!(rules_of(&d, "acm.alb"), ["alb-certificate-in-load-balancer-region"]);
        assert_eq!(rules_of(&d, "waf.cdn"), ["global-service-outside-region"]);
        assert_eq!(rules_of(&d, "waf.alb"), ["regional-web-acl-in-resource-region"]);
    }

    /// The error of a part attached to both CloudFront and a load balancer, at line `at`.
    fn stopped_on_both(src: &str, part: &str, at: &str, one: &str, other: &str) {
        let (m, d) = run(src);
        assert!(m.is_none(), "{src}");
        assert_eq!(d.errors.len(), 1, "{:?}", d.errors);
        assert_eq!(first(&d), ("UNSUPPORTED", Some(at), Some(part)), "{src}");
        let message = &d.errors[0].message;
        assert!(message.contains(&format!("`{part}` is attached to both `{one}` and `{other}`")), "{message}");
        assert!(message.contains(&format!("`{part}.cloudfront -- cloudfront`")) && message.contains(&format!("`{part}.alb -- alb`")), "{message}");
        // The definition written with the suggested names passes.
        let split = src.replacen(&format!("  - {part} -- {one}\n"), &format!("  - {part}.{one} -- {one}\n"), 1).replacen(&format!("  - {part} -- {other}\n"), &format!("  - {part}.{other} -- {other}\n"), 1);
        assert_ne!(split, src);
        let (m, d) = run(&split);
        assert!(m.is_some() && d.exit_code() == 0, "{split}: {:?}", d.errors);
    }

    // Fails if one certificate attached to CloudFront and to a load balancer is silently drawn as one.
    #[test]
    fn one_certificate_on_both_stops() {
        stopped_on_both(&web_with("  - acm -- cloudfront\n  - acm -- alb\n"), "acm", "flows[5]", "cloudfront", "alb");
    }

    // Fails if a web ACL attached to CloudFront and to a load balancer is accepted: CloudFront's
    // line has no Region of its own, so comparing the raw overrides misses it.
    #[test]
    fn one_web_acl_on_both_stops() {
        stopped_on_both(&web_with("  - waf -- cloudfront\n  - waf -- alb\n"), "waf", "flows[5]", "cloudfront", "alb");
    }

    // Fails if the clash is looked for only on CloudFront's line.
    #[test]
    fn the_stop_comes_at_the_second_line_whatever_the_order() {
        stopped_on_both(&web_with("  - acm -- alb\n  - acm -- cloudfront\n"), "acm", "flows[5]", "alb", "cloudfront");
        stopped_on_both(&web_with("  - waf -- alb\n  - waf -- cloudfront\n"), "waf", "flows[5]", "alb", "cloudfront");
    }

    // Fails if the two names the error suggests for parts attached to named parts are the same
    // name, or a definition written with them does not pass.
    #[test]
    fn the_names_suggested_for_a_split_differ_and_pass() {
        let base = "flows:\n  - user -> cloudfront.web -> alb.web -> ecs\n";
        for part in ["acm", "waf"] {
            let src = format!("{base}  - {part} -- cloudfront.web\n  - {part} -- alb.web\n");
            let (m, d) = run(&src);
            assert!(m.is_none(), "{src}");
            assert_eq!(first(&d), ("UNSUPPORTED", Some("flows[2]"), Some(part)), "{src}");
            let message = &d.errors[0].message;
            let (one, other) = (format!("{part}.cloudfront-web"), format!("{part}.alb-web"));
            assert!(message.contains(&format!("`{one} -- cloudfront.web`")) && message.contains(&format!("`{other} -- alb.web`")), "{message}");
            let split = format!("{base}  - {one} -- cloudfront.web\n  - {other} -- alb.web\n");
            let (m, d) = run(&split);
            assert!(m.is_some() && d.exit_code() == 0, "{split}: {:?}", d.errors);
        }
    }

    // Fails if a load balancer may have two web ACLs.
    #[test]
    fn one_web_acl_per_load_balancer() {
        let (m, d) = run(&web_with("  - waf.a -- alb\n  - waf.b -- alb\n"));
        assert!(m.is_none());
        assert_eq!(d.errors.len(), 1, "{:?}", d.errors);
        assert_eq!((first(&d), d.errors[0].rule.as_deref()), (("TOO_MANY_ATTACHED", Some("flows[5]"), Some("waf.b")), Some("one-web-acl-per-resource")));
    }

    // Fails if one web ACL on two load balancers in the Region is stopped, or is copied per load balancer.
    #[test]
    fn one_web_acl_on_two_load_balancers() {
        let src = format!("{}  - waf -- alb.web\n  - waf -- alb.admin\n", crate::test_inputs::TWO_WEBS);
        let (m, d) = run(&src);
        let m = m.unwrap_or_else(|| panic!("{:?}", d.errors));
        assert_eq!(d.exit_code(), 0, "{:?}", d.errors);
        assert_eq!(m.nodes.iter().filter(|n| n.service == "waf").count(), 1);
        assert_eq!(node_of(&m, "waf"), (Area::Region, None));
        let lines: Vec<(&str, &str)> = m.edges.iter().filter(|e| e.from == "waf").map(|e| (e.to.as_str(), e.label.as_str())).collect();
        assert_eq!(lines, [("alb.web", "web_acl"), ("alb.admin", "web_acl")]);
        assert!(m.edges.iter().filter(|e| e.from == "waf").all(|e| e.rel == Rel::Assoc));
        assert_eq!(rules_of(&d, "waf"), ["regional-web-acl-in-resource-region"]);
    }

    // Fails if an attachment written the other way round is accepted.
    #[test]
    fn reversed_attachments_stay_unsupported() {
        for line in ["alb -- acm", "alb -- waf"] {
            let (m, d) = run(&web_with(&format!("  - {line}\n")));
            assert!(m.is_none(), "{line}");
            assert_eq!(first(&d), ("UNSUPPORTED", Some("flows[4]"), Some(line)), "{line}");
            assert_eq!(d.errors[0].message, format!("`{line}` is not a supported connection"));
        }
    }

    // Fails if a definition without a VPC reads only its services' scopes and not a connection's.
    #[test]
    fn a_scope_override_reaches_a_definition_without_a_vpc() {
        let links = include_str!("../../../../rules/aws/links.toml");
        let region = "from_region = \"us-east-1\"\n";
        assert_eq!(links.matches(region).count(), 1);
        let rules = Rules::load(
            include_str!("../../../../rules/aws/services.toml"),
            include_str!("../../../../rules/aws/rules.toml"),
            include_str!("../../../../rules/aws/labels.toml"),
            &links.replacen(region, &format!("from_scope = \"regional\"\n{region}"), 1),
        )
        .unwrap_or_else(|e| panic!("{e:?}"));
        let src = "flows:\n  - user -> cloudfront -> s3\n  - acm -- cloudfront\n";
        let (m, d) = infer(&crate::def::parse(src).unwrap(), &rules);
        let m = m.unwrap_or_else(|| panic!("{:?}", d.errors));
        assert!(m.azs.is_empty());
        assert_eq!(node_of(&m, "acm"), (Area::Region, Some("us-east-1")));
        // The built-in data leaves it in the AWS Cloud frame.
        assert_eq!(node_of(&run(src).0.unwrap(), "acm"), (Area::Cloud, Some("us-east-1")));
    }

    #[test]
    fn an_api_without_a_kind_is_a_hole() {
        let src = "flows:\n  - user -> apigateway -> lambda\n  - cognito -- apigateway\n";
        let (m, d) = run(src);
        let m = m.unwrap();
        assert_eq!(d.exit_code(), 2);
        assert_eq!(d.holes.len(), 1);
        let h = &d.holes[0];
        assert_eq!((h.hole.as_str(), h.at.as_str(), h.need.as_str()), ("kind.apigateway", "flows[0][1]", "Kind of apigateway"));
        assert_eq!(h.choices, ["http", "rest"]);
        assert_eq!(label(&m, "cognito", "apigateway"), "verify_token");
        assert_eq!(rules_of(&d, "apigateway"), ["regional-service-outside-vpc"]);

        let (m, d) = run(&format!("{src}choose:\n  kind.apigateway: rest\n"));
        let m = m.unwrap();
        assert!(d.holes.is_empty() && d.errors.is_empty());
        assert_eq!(m.nodes.iter().find(|n| n.id == "apigateway").unwrap().option.as_deref(), Some("rest"));
        assert_eq!(label(&m, "cognito", "apigateway"), "cognito_authorizer");

        let (m, d) = run(&format!("{src}choose:\n  kind.apigateway: soap\n"));
        assert!(m.is_none());
        assert_eq!((d.errors[0].code.as_str(), d.errors[0].allowed.clone()), ("BAD_CHOICE", vec!["http".to_string(), "rest".to_string()]));

        let (m, d) = run(&format!("{B}choose:\n  kind.apigateway: http\n"));
        assert!(m.is_none());
        assert_eq!(d.errors[0].code, "UNKNOWN_HOLE");
    }

    #[test]
    fn only_the_part_without_a_kind_is_a_hole() {
        let src = "flows:\n  - user -> apigateway(http) -> lambda\n  - user -> apigateway.admin -> lambda.admin\n";
        let (_, d) = run(src);
        let holes: Vec<_> = d.holes.iter().map(|h| h.hole.as_str()).collect();
        assert_eq!(holes, ["kind.apigateway.admin"]);
        let (_, d) = run(&format!("{src}choose:\n  kind.apigateway.adm: http\n"));
        assert_eq!((d.errors[0].code.as_str(), d.errors[0].allowed.clone()), ("UNKNOWN_HOLE", vec!["kind.apigateway.admin".to_string()]));
    }

    // Fails if the order of the holes, or of the holes an unknown answer lists, depends on where
    // an association or an auxiliary line is written.
    #[test]
    fn holes_do_not_depend_on_where_the_other_lines_are_written() {
        let holes = |src: &str| {
            let (_, d) = run(src);
            let ids: Vec<_> = d.holes.iter().map(|h| h.hole.clone()).collect();
            let needs: Vec<_> = d.holes.iter().map(|h| (h.need.clone(), h.choices.clone())).collect();
            (ids, needs, d.errors.iter().map(|e| e.allowed.clone()).collect::<Vec<_>>())
        };
        let a = "  - user -> apigateway.a -> lambda.a\n  - user -> apigateway.b -> lambda.b\n";
        let at_end = holes(&format!("flows:\n{a}  - cognito -- apigateway.b\n"));
        let first = holes(&format!("flows:\n  - cognito -- apigateway.b\n{a}"));
        assert_eq!(at_end.0, ["kind.apigateway.a", "kind.apigateway.b"]);
        assert_eq!(at_end, first);
        let wrong = "choose:\n  kind.apigateway.c: http\n";
        assert_eq!(holes(&format!("flows:\n{a}  - cognito -- apigateway.b\n{wrong}")), holes(&format!("flows:\n  - cognito -- apigateway.b\n{a}{wrong}")));

        let main = ["user -> cloudfront -> alb -> ecs -> aurora", "ecs -> s3", "ecs -> sqs"];
        let aux = "cloudfront ~> cloudwatch";
        let build = |at: usize| {
            let mut lines: Vec<&str> = main.to_vec();
            lines.insert(at, aux);
            format!("flows:\n{}", lines.iter().map(|l| format!("  - {l}\n")).collect::<String>())
        };
        let base = holes(&build(3));
        for at in [0, 1, 2] {
            assert_eq!(holes(&build(at)), base, "line at {at}");
        }
    }

    #[test]
    fn named_parts_have_their_own_reasons() {
        let (m, d) = run("flows:\n  - user -> cloudfront -> s3.web\n  - user -> apigateway(http) -> lambda -> s3.uploads\n");
        let m = m.unwrap();
        let web = m.nodes.iter().find(|n| n.id == "s3.web").unwrap();
        assert_eq!((web.service.as_str(), web.part.as_str(), web.tag.as_deref()), ("s3", "s3.web", Some("web")));
        assert_eq!(rules_of(&d, "s3.web"), ["regional-service-outside-vpc"]);
        assert!(rules_of(&d, "s3").is_empty());
    }

    #[test]
    fn only_direction_lang_and_region_may_be_set() {
        for (k, v) in [("azs", "2"), ("nat", "2"), ("readers", "2"), ("colour", "2")] {
            let (m, d) = run(&format!("{B}set:\n  {k}: {v}\n"));
            assert!(m.is_none(), "{k}");
            assert_eq!(d.errors.len(), 1, "{k}: {:?}", d.errors);
            assert_eq!((d.errors[0].code.as_str(), d.errors[0].allowed.clone()), ("UNKNOWN_SETTING", vec!["direction".to_string(), "lang".to_string(), "region".to_string()]), "{k}");
            assert_eq!(d.exit_code(), 1);
        }
        let (_, d) = run(&format!("{B}set:\n  region: us-east-1\n"));
        assert_eq!(d.errors[0].code, "BAD_SETTING");
    }

    // Breaks when the layout without a VPC does not read `set.direction`, or takes an unknown value as a default.
    #[test]
    fn direction_is_read_in_both_layouts() {
        use crate::model::Axis;
        let (m, d) = run(B);
        assert!(d.errors.is_empty(), "{:?}", d.errors);
        assert_eq!(m.unwrap().direction, None);
        for (v, want) in [("right", Axis::Right), ("down", Axis::Down)] {
            let (m, d) = run(&format!("{B}set:\n  direction: {v}\n"));
            assert!(d.errors.is_empty(), "{v}: {:?}", d.errors);
            assert_eq!(m.unwrap().direction, Some(want), "{v}");
        }
        for v in ["left", "Right", "up"] {
            let (m, d) = run(&format!("{B}set:\n  direction: {v}\n"));
            assert!(m.is_none(), "{v}");
            assert_eq!(d.errors.len(), 1, "{v}: {:?}", d.errors);
            let e = &d.errors[0];
            assert_eq!((e.code.as_str(), e.at.as_deref(), e.got.as_deref()), ("BAD_SETTING", Some("set.direction"), Some(v)));
            assert_eq!(e.allowed, ["down", "right"]);
            assert_eq!(d.exit_code(), 1);
        }
        let (m, d) = run(&format!("{B}set:\n  colour: red\n"));
        assert!(m.is_none());
        assert_eq!(d.errors[0].code, "UNKNOWN_SETTING");
        assert_eq!(d.errors[0].allowed, ["direction", "lang", "region"]);
    }

    // Breaks when `direction` is checked out of its place among the other settings.
    #[test]
    fn a_bad_direction_is_reported_after_region_and_lang_and_before_unknown_keys() {
        let (_, d) = run(&format!("{B}set:\n  direction: up\n  lang: fr\n  region: us-east-1\n  azs: 2\n"));
        let at: Vec<_> = d.errors.iter().map(|e| e.at.as_deref().unwrap()).collect();
        assert_eq!(at, ["set.region", "set.lang", "set.direction", "set.azs"]);
    }

    #[test]
    fn a_certificate_on_cloudfront_lives_in_us_east_1() {
        let (m, d) = run("flows:\n  - user -> cloudfront -> s3\n  - acm -- cloudfront\n");
        let m = m.unwrap();
        assert_eq!(m.nodes.iter().find(|n| n.id == "acm").unwrap().region.as_deref(), Some("us-east-1"));
        assert_eq!(rules_of(&d, "acm"), ["cloudfront-certificate-in-us-east-1"]);
    }

    #[test]
    fn an_unknown_service_lists_the_new_services() {
        let (m, d) = run("flows:\n  - user -> apigatway -> lambda\n");
        assert!(m.is_none());
        assert_eq!(d.errors[0].code, "UNKNOWN_SERVICE");
        for s in ["apigateway", "cognito", "dynamodb", "lambda"] {
            assert!(d.errors[0].allowed.contains(&s.to_string()), "{s}");
        }
    }

    #[test]
    fn named_parts_in_the_model_never_share_a_node_or_line_id() {
        let src = "flows:\n  - user -> apigateway(http) -> lambda -> s3\n  - apigateway -> lambda.1a -> s3.lambda-to-s3\n  - apigateway -> lambda.a-to-b -> dynamodb\n  - apigateway -> lambda.a -> s3.to-dynamodb\n  - lambda.a -> dynamodb.b-to-s3\n  - lambda.a-to-b ~> cloudwatch\n  - lambda.1a ~> cloudwatch.to-x\n";
        let (m, d) = run(src);
        assert!(d.errors.is_empty(), "{:?}", d.errors);
        let m = m.unwrap();
        let nodes: Vec<String> = m.nodes.iter().map(|n| n.id.clone()).collect();
        assert!(nodes.contains(&"lambda.1a".to_string()) && nodes.contains(&"lambda".to_string()));
        assert!(nodes.contains(&"lambda.a-to-b".to_string()) && nodes.contains(&"s3.lambda-to-s3".to_string()));
        let mut unique = nodes.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), nodes.len());
        let lines: Vec<String> = m.edges.iter().map(|e| crate::ids::edge_id(&e.from, &e.to)).collect();
        assert_eq!(lines.len(), 12);
        let mut unique = lines.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), lines.len());
        assert!(lines.iter().all(|l| !nodes.contains(l)));
        // Each line id names exactly one ordered pair of nodes in the model: the pair it joins.
        for e in &m.edges {
            let id = crate::ids::edge_id(&e.from, &e.to);
            let pairs: Vec<_> = nodes.iter().flat_map(|a| nodes.iter().map(move |b| (a, b)))
                .filter(|(a, b)| a != b && crate::ids::edge_id(a, b) == id).collect();
            assert_eq!(pairs, [(&e.from, &e.to)], "{id}");
        }
    }

    /// The model of a definition with a VPC that passes the checks, built with these rules.
    fn vpc_with(src: &str, rules: &Rules) -> Model {
        let def = crate::def::parse(src).unwrap();
        let mut diag = Diagnostics::default();
        let checked = check(&def, rules, &mut diag).unwrap_or_else(|| panic!("{:?}", diag.errors));
        assert!(checked.vpc);
        build::vpc_model(&def, rules, &checked).unwrap_or_else(|e| panic!("{e:?}"))
    }
    fn vpc(src: &str) -> Model { vpc_with(src, &Rules::builtin()) }
    fn node_ids(m: &Model) -> Vec<&str> { m.nodes.iter().map(|n| n.id.as_str()).collect() }
    fn lines(m: &Model) -> Vec<(&str, &str, Rel, &str)> {
        m.edges.iter().map(|e| (e.from.as_str(), e.to.as_str(), e.rel, e.label.as_str())).collect()
    }
    /// Each node's id, the name after the dot, zone and area.
    fn places(m: &Model) -> Vec<(&str, Option<&str>, Option<usize>, Area)> {
        m.nodes.iter().map(|n| (n.id.as_str(), n.tag.as_deref(), n.az, n.area)).collect()
    }
    fn role<'m>(m: &'m Model, id: &str) -> Option<&'m str> {
        m.nodes.iter().find(|n| n.id == id).unwrap_or_else(|| panic!("{id}")).role.as_deref()
    }

    // Fails if copies are gathered by service rather than by part, replication joins the Writer of
    // one part to the Reader of another, the entry is looked up by the written name, or a line's
    // relation, a copy's zone or area, or the name after the dot changes.
    #[test]
    fn named_vpc_parts_build_by_part() {
        twin_apps_built(&vpc(crate::test_inputs::TWIN_APPS));
    }

    /// The parts, copies and lines of TWIN_APPS.
    fn twin_apps_built(m: &Model) {
        assert_eq!(node_ids(&m), [
            "user", "cloudfront", "igw", "alb", "ecs.web@1a", "ecs.web@1c", "aurora.web@1a", "aurora.web@1c",
            "ecs.admin@1a", "ecs.admin@1c", "aurora.admin@1a", "aurora.admin@1c",
        ]);
        let (pv, pb) = (Area::Subnet(Tier::Private), Area::Subnet(Tier::Public));
        assert_eq!(places(&m), [
            ("user", None, None, Area::Outside),
            ("cloudfront", None, None, Area::Cloud),
            ("igw", None, None, Area::VpcEdge),
            ("alb", None, None, pb),
            ("ecs.web@1a", Some("web"), Some(0), pv),
            ("ecs.web@1c", Some("web"), Some(1), pv),
            ("aurora.web@1a", Some("web"), Some(0), pv),
            ("aurora.web@1c", Some("web"), Some(1), pv),
            ("ecs.admin@1a", Some("admin"), Some(0), pv),
            ("ecs.admin@1c", Some("admin"), Some(1), pv),
            ("aurora.admin@1a", Some("admin"), Some(0), pv),
            ("aurora.admin@1c", Some("admin"), Some(1), pv),
        ]);
        for id in ["aurora.web@1a", "aurora.admin@1a"] {
            assert_eq!(role(&m, id), Some("writer"), "{id}");
        }
        for id in ["aurora.web@1c", "aurora.admin@1c"] {
            assert_eq!(role(&m, id), Some("reader"), "{id}");
        }
        assert_eq!(lines(&m), [
            ("user", "cloudfront", Main, "https"),
            ("cloudfront", "igw", Main, "https"),
            ("igw", "alb", Main, "https"),
            ("alb", "ecs.web@1a", Main, "http"),
            ("alb", "ecs.web@1c", Main, "http"),
            ("ecs.web@1a", "aurora.web@1a", Main, "read_write"),
            ("ecs.web@1a", "aurora.web@1c", Main, "read"),
            ("ecs.web@1c", "aurora.web@1a", Main, "read_write"),
            ("ecs.web@1c", "aurora.web@1c", Main, "read"),
            ("alb", "ecs.admin@1a", Main, "http"),
            ("alb", "ecs.admin@1c", Main, "http"),
            ("ecs.admin@1a", "aurora.admin@1a", Main, "read_write"),
            ("ecs.admin@1a", "aurora.admin@1c", Main, "read"),
            ("ecs.admin@1c", "aurora.admin@1a", Main, "read_write"),
            ("ecs.admin@1c", "aurora.admin@1c", Main, "read"),
            ("aurora.web@1a", "aurora.web@1c", Aux, "replication"),
            ("aurora.admin@1a", "aurora.admin@1c", Aux, "replication"),
        ]);
        assert!(!m.edges.iter().any(|e| e.from == "aurora.web@1a" && e.to == "aurora.admin@1c"));
    }

    // Fails if the two load balancers become one, the entry gateway is made twice, one of the web
    // stacks is dropped, copies are gathered by service, lines cross from one part to another, or a
    // line's relation, a part's zone or area, or the name after the dot changes.
    #[test]
    fn two_load_balancers_build_by_part() {
        two_webs_built(&vpc(crate::test_inputs::TWO_WEBS));
    }

    /// The parts, copies and lines of TWO_WEBS.
    fn two_webs_built(m: &Model) {
        assert_eq!(node_ids(&m), [
            "user", "cloudfront", "igw", "alb.web", "alb.admin", "ecs.web@1a", "ecs.web@1c", "aurora.web@1a",
            "aurora.web@1c", "ecs.admin@1a", "ecs.admin@1c", "aurora.admin@1a", "aurora.admin@1c",
        ]);
        let (pv, pb) = (Area::Subnet(Tier::Private), Area::Subnet(Tier::Public));
        assert_eq!(places(&m), [
            ("user", None, None, Area::Outside),
            ("cloudfront", None, None, Area::Cloud),
            ("igw", None, None, Area::VpcEdge),
            ("alb.web", Some("web"), None, pb),
            ("alb.admin", Some("admin"), None, pb),
            ("ecs.web@1a", Some("web"), Some(0), pv),
            ("ecs.web@1c", Some("web"), Some(1), pv),
            ("aurora.web@1a", Some("web"), Some(0), pv),
            ("aurora.web@1c", Some("web"), Some(1), pv),
            ("ecs.admin@1a", Some("admin"), Some(0), pv),
            ("ecs.admin@1c", Some("admin"), Some(1), pv),
            ("aurora.admin@1a", Some("admin"), Some(0), pv),
            ("aurora.admin@1c", Some("admin"), Some(1), pv),
        ]);
        for id in ["alb.web", "alb.admin"] {
            let n = m.nodes.iter().find(|n| n.id == id).unwrap();
            assert_eq!((n.area, n.az), (Area::Subnet(Tier::Public), None), "{id}");
        }
        assert_eq!(m.nodes.iter().filter(|n| n.area == Area::VpcEdge).count(), 1);
        assert_eq!(lines(&m), [
            ("user", "cloudfront", Main, "https"),
            ("cloudfront", "igw", Main, "https"),
            ("igw", "alb.web", Main, "https"),
            ("alb.web", "ecs.web@1a", Main, "http"),
            ("alb.web", "ecs.web@1c", Main, "http"),
            ("ecs.web@1a", "aurora.web@1a", Main, "read_write"),
            ("ecs.web@1a", "aurora.web@1c", Main, "read"),
            ("ecs.web@1c", "aurora.web@1a", Main, "read_write"),
            ("ecs.web@1c", "aurora.web@1c", Main, "read"),
            ("user", "igw", Main, "https"),
            ("igw", "alb.admin", Main, "https"),
            ("alb.admin", "ecs.admin@1a", Main, "http"),
            ("alb.admin", "ecs.admin@1c", Main, "http"),
            ("ecs.admin@1a", "aurora.admin@1a", Main, "read_write"),
            ("ecs.admin@1a", "aurora.admin@1c", Main, "read"),
            ("ecs.admin@1c", "aurora.admin@1a", Main, "read_write"),
            ("ecs.admin@1c", "aurora.admin@1c", Main, "read"),
            ("aurora.web@1a", "aurora.web@1c", Aux, "replication"),
            ("aurora.admin@1a", "aurora.admin@1c", Aux, "replication"),
        ]);
        let part = |id: &str| m.nodes.iter().find(|n| n.id == id).unwrap().part.clone();
        assert!(!m.edges.iter().any(|e| part(&e.from).starts_with("aurora.") && part(&e.to).starts_with("aurora.") && part(&e.from) != part(&e.to)));
        assert!(!m.edges.iter().any(|e| (part(&e.from), part(&e.to)) == ("alb.web".into(), "ecs.admin".into())));
        assert!(m.edges.iter().all(|e| e.hole.is_none()));
    }

    // Fails if the parts inference adds are looked up by a service name instead of their role in the rules data.
    #[test]
    fn the_entry_gateway_and_nat_gateways_are_found_by_their_role() {
        let src = crate::test_inputs::WEB_CASES.iter().find(|(n, _)| *n == "web-2az-ja").unwrap().1;
        let services = include_str!("../../../../rules/aws/services.toml");
        let renamed = services.replace("key = \"igw\"", "key = \"door\"").replace("key = \"nat\"", "key = \"exit\"");
        assert_eq!(renamed.matches("key = \"door\"").count() + renamed.matches("key = \"exit\"").count(), 2);
        let rules = Rules::load(
            &renamed,
            include_str!("../../../../rules/aws/rules.toml"),
            include_str!("../../../../rules/aws/labels.toml"),
            include_str!("../../../../rules/aws/links.toml"),
        )
        .unwrap();
        let (before, after) = (vpc(src), vpc_with(src, &rules));
        let added = |m: &Model| m.nodes.iter().filter(|n| n.added).map(|n| (n.id.clone(), n.service.clone())).collect::<Vec<_>>();
        assert_eq!(added(&before), [("igw", "igw"), ("nat-1a", "nat"), ("nat-1c", "nat")].map(|(a, b)| (a.to_string(), b.to_string())));
        assert_eq!(added(&after), [("door", "door"), ("exit-1a", "exit"), ("exit-1c", "exit")].map(|(a, b)| (a.to_string(), b.to_string())));
        assert_eq!((after.nodes.len(), after.edges.len()), (before.nodes.len(), before.edges.len()));
        // Their reasons are found by the same roles.
        let (m, d) = infer(&crate::def::parse(src).unwrap(), &rules);
        assert!(m.is_some(), "{:?}", d.errors);
        assert_eq!(rules_of(&d, "door"), ["internet-facing-alb-in-vpc-with-igw"]);
        assert_eq!(rules_of(&d, "exit-1a"), ["private-egress-through-nat", "nat-device-is-nat-gateway"]);
        assert_eq!(rules_of(&d, "exit-1c"), ["private-egress-through-nat", "nat-device-is-nat-gateway"]);
        assert_eq!(rules_of(&d, "exit"), ["nat-per-az"]);
        assert!(["igw", "nat-1a", "nat-1c", "nat"].iter().all(|t| rules_of(&d, t).is_empty()));
    }

    // Fails if a definition with only a public tier loses a part or a line.
    #[test]
    fn a_public_tier_alone_builds_its_gateway() {
        load_balancer_alone_built(&vpc(crate::test_inputs::LOAD_BALANCER_ALONE));
    }

    /// The parts and lines of LOAD_BALANCER_ALONE.
    fn load_balancer_alone_built(m: &Model) {
        assert_eq!(node_ids(m), ["user", "igw", "alb"]);
        assert_eq!(lines(m), [("user", "igw", Main, "https"), ("igw", "alb", Main, "https")]);
    }

    /// Each reason's target and rule, in order.
    fn reasons(d: &Diagnostics) -> Vec<(&str, &str)> {
        d.derived.iter().map(|x| (x.target.as_str(), x.rule.as_str())).collect()
    }

    // Fails if a definition whose only part in the VPC is ECS stops, or draws the VPC and its zones
    // without the reasons ECS gives them, in English and in Japanese (issue #68).
    #[test]
    fn ecs_alone_in_the_vpc_gives_the_vpc_and_its_zones_their_reasons() {
        let rules = Rules::builtin();
        for flows in ["  - codepipeline -> ecs\n", "  - codepipeline -> codedeploy -> ecs\n"] {
            for (lang, pick) in [("en", (|r| &r.reason_en) as fn(&crate::rules::Rule) -> &String), ("ja", |r| &r.reason_ja)] {
                let src = format!("flows:\n{flows}set:\n  lang: {lang}\n");
                let (m, d) = run(&src);
                assert!(d.errors.is_empty(), "{src}: {:?}", d.errors);
                assert!(m.is_some(), "{src}");
                assert_eq!(rules_of(&d, "vpc"), ["ecs-tasks-in-subnet"], "{src}");
                assert_eq!(rules_of(&d, "az"), ["subnet-in-one-az", "default-two-azs-for-tasks"], "{src}");
                for x in d.derived.iter().filter(|x| x.target == "vpc" || x.target == "az") {
                    assert!(x.added, "{src}: {x:?}");
                    assert_eq!(&x.reason, pick(rules.rule(&x.rule)), "{src}: {x:?}");
                }
            }
        }
        // With the number of zones given, the zones keep the constraint and lose the default.
        let (_, d) = run("flows:\n  - codepipeline -> ecs\nset:\n  azs: 3\n");
        assert!(d.errors.is_empty(), "{:?}", d.errors);
        assert_eq!(rules_of(&d, "az"), ["subnet-in-one-az"]);
    }

    // Fails if the reasons of the VPC and its zones are not taken from every part whose service
    // has `vpc_reasons` in the rules data, constraints before defaults, the services in the order
    // of their keys, with one default for the number of zones: that of the first such service
    // (issue #67).
    #[test]
    fn vpc_reasons_come_from_every_part_that_has_them() {
        let src = crate::test_inputs::WEB_CASES.iter().find(|(n, _)| *n == "web-2az-ja").unwrap().1;
        let (_, d) = run(src);
        assert_eq!(rules_of(&d, "vpc"), ["load-balancer-in-vpc", "aurora-cluster-in-vpc", "ecs-tasks-in-subnet"]);
        assert_eq!(rules_of(&d, "az"), ["alb-spans-two-azs", "aurora-subnet-group-two-azs", "subnet-in-one-az", "default-two-azs"]);
        // Other ids in the data: ECS, written after the load balancer, names defaults.
        let services = include_str!("../../../../rules/aws/services.toml");
        let ecs_line = "vpc_reasons = { vpc = \"ecs-tasks-in-subnet\", az = [\"subnet-in-one-az\"], default_azs = \"default-two-azs-for-tasks\" }\n";
        assert_eq!(services.matches(ecs_line).count(), 1);
        let ecs_defaults = services.replacen(
            ecs_line,
            "vpc_reasons = { vpc = \"compute-in-private\", az = [\"database-in-private\"], default_azs = \"nat-per-az\" }\n",
            1,
        );
        let load = |services: &str| {
            Rules::load(
                services,
                include_str!("../../../../rules/aws/rules.toml"),
                include_str!("../../../../rules/aws/labels.toml"),
                include_str!("../../../../rules/aws/links.toml"),
            )
            .unwrap()
        };
        let def = crate::def::parse(src).unwrap();
        // The defaults ECS names come after the constraints of the others.
        let (_, d) = infer(&def, &load(&ecs_defaults));
        assert_eq!(rules_of(&d, "vpc"), ["load-balancer-in-vpc", "aurora-cluster-in-vpc", "compute-in-private"]);
        assert_eq!(rules_of(&d, "az"), ["alb-spans-two-azs", "aurora-subnet-group-two-azs", "database-in-private", "default-two-azs"]);
        // Without the load balancer, the default number is Aurora's, whose key comes before ECS's.
        let (_, d) = run("flows:\n  - codepipeline -> ecs -> aurora\n");
        assert!(d.errors.is_empty(), "{:?}", d.errors);
        assert_eq!(rules_of(&d, "vpc"), ["aurora-cluster-in-vpc", "ecs-tasks-in-subnet"]);
        assert_eq!(rules_of(&d, "az"), ["aurora-subnet-group-two-azs", "subnet-in-one-az", "default-two-azs-for-database"]);
        // The same rule named by two services is listed once.
        let shared = services.replacen("az = [\"aurora-subnet-group-two-azs\"]", "az = [\"alb-spans-two-azs\"]", 1);
        assert!(shared != services);
        let (_, d) = infer(&def, &load(&shared));
        assert_eq!(rules_of(&d, "az"), ["alb-spans-two-azs", "subnet-in-one-az", "default-two-azs"]);
    }

    // Fails if the note that auxiliary flows are not routed is given for a line from outside the
    // VPC, or not given for one from inside it.
    #[test]
    fn the_aux_note_is_for_lines_from_inside_the_vpc() {
        let outside = "flows:\n  - user -> cloudfront -> alb -> ecs\n  - cloudfront ~> cloudwatch\n";
        let (m, d) = run(outside);
        assert!(m.is_some(), "{:?}", d.errors);
        assert!(d.notes.is_empty(), "{:?}", d.notes);
        let (m, d) = run(&format!("{outside}  - ecs ~> cloudwatch\n"));
        assert!(m.is_some(), "{:?}", d.errors);
        assert_eq!(d.notes, ["Auxiliary flows (~>) are drawn as lines only; their network route is not handled."]);
    }

    /// The reasons, holes and notes of LOAD_BALANCER_ALONE.
    fn load_balancer_alone_explained(d: &Diagnostics) {
        assert!(d.errors.is_empty(), "{:?}", d.errors);
        assert_eq!(d.exit_code(), 0);
        assert_eq!(rules_of(d, "subnet"), ["public-subnet-per-az"]);
        assert_eq!(rules_of(d, "igw"), ["internet-facing-alb-in-vpc-with-igw"]);
        assert!(d.holes.is_empty() && d.notes.is_empty());
    }

    // Fails if a definition with only a public tier is stopped, or its subnets or entry gateway get
    // the wrong reason.
    #[test]
    fn a_public_tier_alone_gets_its_subnet_reason() {
        let (m, d) = run(crate::test_inputs::LOAD_BALANCER_ALONE);
        load_balancer_alone_built(&m.unwrap());
        load_balancer_alone_explained(&d);
    }

    /// The reasons, holes and notes of TWO_WEBS.
    fn two_webs_explained(d: &Diagnostics) {
        assert!(d.errors.is_empty(), "{:?}", d.errors);
        assert_eq!(d.exit_code(), 0);
        assert_eq!(reasons(d), [
            ("aws-cloud", "resources-inside-aws-cloud-frame"),
            ("region", "resources-inside-region-frame"),
            ("region", "default-region"),
            ("vpc", "load-balancer-in-vpc"),
            ("vpc", "aurora-cluster-in-vpc"),
            ("vpc", "ecs-tasks-in-subnet"),
            ("az", "alb-spans-two-azs"),
            ("az", "aurora-subnet-group-two-azs"),
            ("az", "subnet-in-one-az"),
            ("az", "default-two-azs"),
            ("subnet", "public-and-private-subnet-per-az"),
            ("cloudfront", "global-service-outside-region"),
            ("ecs.web", "compute-in-private"),
            ("aurora.web", "database-in-private"),
            ("aurora.web", "aurora-writer-reader"),
            ("ecs.admin", "compute-in-private"),
            ("aurora.admin", "database-in-private"),
            ("aurora.admin", "aurora-writer-reader"),
            ("igw", "internet-facing-alb-in-vpc-with-igw"),
        ]);
        assert!(["alb.web", "alb.admin", "user"].iter().all(|t| rules_of(d, t).is_empty()));
        assert!(d.holes.is_empty() && d.notes.is_empty());
    }

    // Fails if the reasons of one of two named load balancers' parts are dropped, reasons are given
    // per copy, or the entry gateway gets the wrong reason.
    #[test]
    fn two_load_balancers_get_reasons_per_part() {
        let (m, d) = run(crate::test_inputs::TWO_WEBS);
        two_webs_built(&m.unwrap());
        two_webs_explained(&d);
    }

    /// The reasons of the named parts of TWIN_APPS.
    fn twin_apps_explained(d: &Diagnostics) {
        assert!(d.errors.is_empty(), "{:?}", d.errors);
        assert_eq!(d.exit_code(), 0);
        for part in ["ecs.web", "ecs.admin"] {
            assert_eq!(rules_of(d, part), ["compute-in-private"], "{part}");
        }
        for part in ["aurora.web", "aurora.admin"] {
            assert_eq!(rules_of(d, part), ["database-in-private", "aurora-writer-reader"], "{part}");
        }
        assert!(d.derived.iter().all(|x| !x.target.contains('@')), "{:?}", reasons(d));
        assert!(d.holes.is_empty() && d.notes.is_empty());
    }

    // Fails if reasons are given per copy, or a named part's reasons are dropped.
    #[test]
    fn named_parts_under_one_balancer_get_reasons_per_part() {
        let (m, d) = run(crate::test_inputs::TWIN_APPS);
        twin_apps_built(&m.unwrap());
        twin_apps_explained(&d);
    }

    /// The whole answer for a named bucket behind CloudFront next to a web stack.
    fn named_bucket_inferred(m: &Model, d: &Diagnostics) {
        assert_eq!(node_ids(m), ["user", "cloudfront", "igw", "alb", "ecs-1a", "ecs-1c", "s3.web"]);
        assert_eq!(lines(m), [
            ("user", "cloudfront", Main, "https"),
            ("cloudfront", "igw", Main, "https"),
            ("igw", "alb", Main, "https"),
            ("alb", "ecs-1a", Main, "http"),
            ("alb", "ecs-1c", Main, "http"),
            ("cloudfront", "s3.web", Main, "static_files"),
        ]);
        let web = m.nodes.iter().find(|n| n.id == "s3.web").unwrap();
        assert_eq!((web.service.as_str(), web.part.as_str(), web.tag.as_deref(), web.area), ("s3", "s3.web", Some("web"), Area::Region));
        assert!(d.errors.is_empty(), "{:?}", d.errors);
        assert_eq!(d.exit_code(), 0);
        assert_eq!(reasons(d), [
            ("aws-cloud", "resources-inside-aws-cloud-frame"),
            ("region", "resources-inside-region-frame"),
            ("region", "default-region"),
            ("vpc", "load-balancer-in-vpc"),
            ("vpc", "ecs-tasks-in-subnet"),
            ("az", "alb-spans-two-azs"),
            ("az", "subnet-in-one-az"),
            ("az", "default-two-azs"),
            ("subnet", "public-and-private-subnet-per-az"),
            ("cloudfront", "global-service-outside-region"),
            ("ecs", "compute-in-private"),
            ("s3.web", "regional-service-outside-vpc"),
            ("igw", "internet-facing-alb-in-vpc-with-igw"),
        ]);
        assert!(d.holes.is_empty() && d.notes.is_empty());
    }

    // Fails if a reason's kind, rule, text in either language or source is not the one the rules
    // data writes, or the reason given in a diagram is not made this way.
    #[test]
    fn a_reason_carries_its_rule_text_and_source() {
        use crate::diag::{Derived, DerivedKind};
        let rules = Rules::builtin();
        let igw = Derived {
            target: "igw".into(),
            added: true,
            kind: DerivedKind::Constraint,
            rule: "internet-facing-alb-in-vpc-with-igw".into(),
            reason: "With an internet-facing Application Load Balancer, only VPCs that have an Internet Gateway can be selected, so the VPC gets an Internet Gateway.".into(),
            source: Some("https://docs.aws.amazon.com/elasticloadbalancing/latest/application/create-application-load-balancer.html".into()),
        };
        assert_eq!(derived(&rules, Lang::En, "igw", "internet-facing-alb-in-vpc-with-igw", true), igw);
        let region = Derived {
            target: "region".into(),
            added: true,
            kind: DerivedKind::Default,
            rule: "default-region".into(),
            reason: "リージョンの指定が無いので、ap-northeast-1（東京）にする。".into(),
            source: None,
        };
        assert_eq!(derived(&rules, Lang::Ja, "region", "default-region", true), region);
        let (_, d) = run("flows:\n  - user -> alb -> ecs\n");
        assert!(d.derived.contains(&igw), "{:?}", d.derived);
        let (_, d) = run("flows:\n  - user -> alb -> ecs\nset:\n  lang: ja\n");
        assert!(d.derived.contains(&region), "{:?}", d.derived);
    }

    fn bad(code: &str, at: &str, got: &str, allowed: &[&str], message: &str) -> Problem {
        Problem { code: code.into(), at: Some(at.into()), got: Some(got.into()), allowed: strings(allowed), rule: None, message: message.into() }
    }

    // Fails if a setting's error changes its code, place, value, allowed values, text or order,
    // with a VPC or without one.
    #[test]
    fn every_bad_setting_is_reported_in_full() {
        let src = "flows:\n  - user -> alb -> ecs\nset:\n  azs: 4\n  colour: red\n  direction: up\n  lang: fr\n  nat: none\n  readers: 5\n  region: us-east-1\n";
        let (m, d) = run(src);
        assert!(m.is_none());
        assert_eq!(d.errors, [
            bad("BAD_SETTING", "set.azs", "4", &["2", "3"], "`4` is not a valid value for `azs`"),
            bad("BAD_SETTING", "set.region", "us-east-1", &["ap-northeast-1"], "`us-east-1` is not a valid value for `region`"),
            bad("BAD_SETTING", "set.lang", "fr", &["en", "ja"], "`fr` is not a valid value for `lang`"),
            bad("BAD_SETTING", "set.direction", "up", &["down", "right"], "`up` is not a valid value for `direction`"),
            bad("BAD_SETTING", "set.nat", "none", &["per-az", "single"], "`none` is not a valid value for `nat`"),
            bad("BAD_SETTING", "set.readers", "5", &["1"], "`5` is not a valid value for `readers`"),
            bad("UNKNOWN_SETTING", "set.colour", "colour", &["azs", "direction", "lang", "nat", "readers", "region"], "unknown setting `colour`"),
        ]);
        let (m, d) = run(&format!("{B}set:\n  azs: 3\n  nat: single\n"));
        assert!(m.is_none());
        let flow = ["direction", "lang", "region"];
        assert_eq!(d.errors, [
            bad("UNKNOWN_SETTING", "set.azs", "azs", &flow, "unknown setting `azs`"),
            bad("UNKNOWN_SETTING", "set.nat", "nat", &flow, "unknown setting `nat`"),
        ]);
    }

    // Fails if an unknown service or kind is reported with another place, value, list or text.
    #[test]
    fn unknown_names_are_reported_in_full() {
        let (_, d) = run("flows:\n  - user -> cloudfrnt -> alb -> ecs(lambda)\n");
        let services = [
            "acm", "alb", "apigateway", "athena", "aurora", "bedrock", "bedrockagent", "bedrockkb", "cloudfront", "cloudtrail", "cloudwatch", "codebuild", "codedeploy", "codepipeline",
            "cognito", "config", "dynamodb", "ec2", "ecr", "ecs", "eks", "eventbridge", "firehose", "glue", "gluecrawler", "gluejob", "guardduty", "inspector", "internet", "kms",
            "lambda", "opensearch", "rds", "route53", "s3", "secretsmanager", "securityhub", "securitylake",
            "sns", "sqs", "ssm", "stepfunctions", "user", "waf",
        ];
        assert_eq!(d.errors, [
            bad("UNKNOWN_SERVICE", "flows[0][1]", "cloudfrnt", &services, "unknown service `cloudfrnt`"),
            bad("UNKNOWN_OPTION", "flows[0][3]", "lambda", &["fargate"], "`ecs` has no kind `lambda`"),
        ]);
    }

    // Fails if a named part outside the VPC stops a definition with a VPC, or loses its reason or its line.
    #[test]
    fn a_named_bucket_next_to_a_web_stack_infers() {
        let (m, d) = run("flows:\n  - user -> cloudfront -> alb -> ecs\n  - cloudfront -> s3.web\n");
        named_bucket_inferred(&m.unwrap(), &d);
    }

    /// A web stack written with Aurora before the load balancer.
    const AURORA_BEFORE_ALB: &str = "flows:\n  - ecs -> aurora\n  - user -> alb -> ecs\n";
    /// The same lines the other way round: the load balancer comes first.
    const ALB_BEFORE_AURORA: &str = "flows:\n  - user -> alb -> ecs\n  - ecs -> aurora\n";

    /// The built-in rules data with one piece of text taken out of services.toml or links.toml.
    fn rules_cut(services_cut: &str, links_cut: &str) -> Rules {
        let services = include_str!("../../../../rules/aws/services.toml");
        let links = include_str!("../../../../rules/aws/links.toml");
        for (text, cut) in [(services, services_cut), (links, links_cut)] {
            assert!(cut.is_empty() || text.matches(cut).count() == 1, "{cut}");
        }
        Rules::load(
            &services.replacen(services_cut, "", 1),
            include_str!("../../../../rules/aws/rules.toml"),
            include_str!("../../../../rules/aws/labels.toml"),
            &links.replacen(links_cut, "", 1),
        )
        .unwrap_or_else(|e| panic!("{e:?}"))
    }

    // Fails if a line or a role the inference needs and the rules data lacks makes it panic instead
    // of returning an error, or the lack changes the answer for a definition that does not need it.
    #[test]
    fn a_line_or_role_the_data_lacks_is_an_error_not_a_panic() {
        let line = |from: &str, to: &str, rel: &str, label: &str| {
            format!("[[derived_link]]\nfrom = \"{from}\"\nto = \"{to}\"\nrel = \"{rel}\"\nlabel = \"{label}\"\n")
        };
        const WEB: &str = "flows:\n  - user -> alb -> ecs\n";
        const OUT: &str = "flows:\n  - user -> alb -> ecs\n  - ecs -> internet\n";
        const DB: &str = "flows:\n  - user -> alb -> ecs -> aurora\n";
        const API: &str = "flows:\n  - user -> apigateway(http) -> lambda -> dynamodb\n  - cognito -- apigateway\n";
        // What is cut, the code and `at` of the error, a definition that needs it, and ones that do not.
        let cases: [(Rules, &str, &str, &str, &[&str]); 5] = [
            (rules_cut("", &line("private", "egress_nat", "main", "outbound")), "DERIVED_LINK_MISSING", "derived_link private egress_nat", OUT, &[WEB, DB]),
            (rules_cut("", &line("egress_nat", "entry_gateway", "main", "outbound")), "DERIVED_LINK_MISSING", "derived_link egress_nat entry_gateway", OUT, &[WEB, DB]),
            (rules_cut("", &line("writer", "reader", "aux", "replication")), "DERIVED_LINK_MISSING", "derived_link writer reader", DB, &[WEB, OUT]),
            (rules_cut("derived_role = \"entry_gateway\"\n", ""), "DERIVED_ROLE_MISSING", "entry_gateway", WEB, &[]),
            (rules_cut("derived_role = \"egress_nat\"\n", ""), "DERIVED_ROLE_MISSING", "egress_nat", OUT, &[WEB, DB]),
        ];
        let built = |src: &str, rules: &Rules| {
            let def = crate::def::parse(src).unwrap();
            let mut diag = Diagnostics::default();
            let checked = check(&def, rules, &mut diag).unwrap_or_else(|| panic!("{:?}", diag.errors));
            build::vpc_model(&def, rules, &checked)
        };
        for (rules, code, at, needs, others) in &cases {
            let e = built(needs, rules).expect_err(code);
            let got: Vec<_> = e.iter().map(|p| (p.code.as_str(), p.at.as_deref())).collect();
            assert_eq!(got, [(*code, Some(*at))], "{at}");
            // The inference stops with the same errors and nothing else.
            let (m, d) = infer(&crate::def::parse(needs).unwrap(), rules);
            assert!(m.is_none(), "{at}");
            assert_eq!(d.errors, e, "{at}");
            assert!(d.derived.is_empty() && d.holes.is_empty() && d.notes.is_empty(), "{at}");
            assert_eq!(d.exit_code(), 1, "{at}");
            for src in *others {
                assert_eq!(built(src, rules).unwrap(), vpc(src), "{at}: {src}");
                let (m, d) = infer(&crate::def::parse(src).unwrap(), rules);
                assert_eq!((m, d.to_json()), (Some(vpc(src)), run(src).1.to_json()), "{at}: {src}");
            }
            // Without a VPC no gateway or added line is needed.
            let (m, d) = infer(&crate::def::parse(API).unwrap(), rules);
            let (want_m, want_d) = run(API);
            assert_eq!((m, d.to_json()), (want_m, want_d.to_json()), "{at}");
        }
    }

    /// The cells of a diagram without their geometry: what is drawn, where it hangs and how it is
    /// styled, but not the coordinates and the side of its line a label sits on, which move with
    /// the width of a name.
    fn without_geometry(drawio: &str) -> String {
        let mut out = String::new();
        let mut rest = drawio;
        while let Some(start) = rest.find("<mxGeometry") {
            out.push_str(&rest[..start]);
            let tail = &rest[start..];
            let open_end = tail.find('>').unwrap();
            rest = if tail[..open_end].ends_with('/') { &tail[open_end + 1..] } else { &tail[tail.find("</mxGeometry>").unwrap() + "</mxGeometry>".len()..] };
        }
        out.push_str(rest);
        ["align=left;spacingLeft=6;", "align=right;spacingRight=6;"].iter().fold(out, |out, side| out.replace(side, "align=SIDE;"))
    }

    // Fails if an Aurora engine changes anything but the name of the writer and the readers: the
    // diagram with `aurora(mysql)` or `aurora(postgresql)` must have the cells, shapes, lines,
    // labels and reasons of plain `aurora` with the name replaced, in both languages, with two and
    // three zones, from ECS, EC2 or a function, and the report, notes included, must be the same.
    // The coordinates, and the side of a line its label sits on, may move with the room the longer
    // name takes, as they do for a named part.
    #[test]
    fn an_aurora_engine_changes_only_the_name() {
        let bases = [
            "flows:\n  - user -> cloudfront -> alb -> ecs(fargate) -> AURORA\n  - cloudfront -> s3\n",
            "flows:\n  - user -> alb -> ec2 -> AURORA\nset:\n  azs: 3\n",
            "flows:\n  - user -> apigateway(http) -> lambda -> AURORA\n  - lambda -> dynamodb\nchoose:\n  route.lambda.dynamodb: nat\n",
            "flows:\n  - user -> cloudfront -> alb -> ecs -> AURORA\nset:\n  direction: right\n  azs: 3\n",
        ];
        for base in bases {
            for lang in ["en", "ja"] {
                let with_lang = |aurora: &str| {
                    let src = base.replace("AURORA", aurora);
                    let src = if src.contains("set:\n") { src.replace("set:\n", &format!("set:\n  lang: {lang}\n")) } else { format!("{src}set:\n  lang: {lang}\n") };
                    let out = crate::compile(&src);
                    assert_eq!(out.diagnostics.exit_code(), 0, "{src}: {:?}", out.diagnostics.errors);
                    (out.drawio.unwrap_or_else(|| panic!("{src}: no diagram")), out.diagnostics.to_json())
                };
                let (plain, plain_report) = with_lang("aurora");
                assert!(plain.contains("label=\"Amazon Aurora&#xa;Writer\""), "{base} {lang}");
                for (kind, name) in [("mysql", "Amazon Aurora MySQL"), ("postgresql", "Amazon Aurora PostgreSQL")] {
                    let (drawio, report) = with_lang(&format!("aurora({kind})"));
                    assert!(drawio.contains(&format!("label=\"{name}&#xa;Writer\"")), "{base} {lang} {kind}: no writer named {name}");
                    assert!(drawio.contains(&format!("label=\"{name}&#xa;Reader\"")), "{base} {lang} {kind}: no reader named {name}");
                    assert!(!drawio.contains("label=\"Amazon Aurora&#xa;"), "{base} {lang} {kind}: a plain Aurora name is left");
                    assert_eq!(without_geometry(&drawio.replace(name, "Amazon Aurora")), without_geometry(&plain), "{base} {lang} {kind}: more than the name changed");
                    assert_eq!(report, plain_report, "{base} {lang} {kind}");
                }
            }
        }
    }

    // Fails if Aurora accepts a kind it does not have, lists other kinds, or takes two engines for one part.
    #[test]
    fn an_aurora_engine_outside_the_list_or_twice_stops() {
        let (m, d) = run("flows:\n  - user -> alb -> ecs -> aurora(oracle)\n");
        assert!(m.is_none());
        assert_eq!(d.errors, [bad("UNKNOWN_OPTION", "flows[0][3]", "oracle", &["mysql", "postgresql"], "`aurora` has no kind `oracle`")]);
        let out = crate::compile("flows:\n  - user -> alb -> ecs -> aurora(mysql)\n  - lambda -> aurora(postgresql)\n");
        assert!(out.drawio.is_none());
        let e = &out.diagnostics.errors;
        assert_eq!((e[0].code.as_str(), e[0].at.as_deref(), e[0].allowed.clone()), ("CONFLICTING_OPTION", Some("flows[1][1]"), strings(&["mysql"])), "{e:?}");
        for line in ["user -> alb -> ecs -> aurora(mysql)\n  - lambda -> aurora", "user -> alb -> ecs -> aurora\n  - lambda -> aurora(mysql)"] {
            let src = format!("flows:\n  - {line}\n  - user -> apigateway(http) -> lambda\n");
            let out = crate::compile(&src);
            assert_eq!(out.diagnostics.exit_code(), 0, "{src}: {:?}", out.diagnostics.errors);
            let drawio = out.drawio.unwrap();
            assert!(drawio.contains("label=\"Amazon Aurora MySQL&#xa;Writer\"") && !drawio.contains("label=\"Amazon Aurora&#xa;"), "{src}");
        }
    }

    // Fails if the label a connection gives per kind of its target is dropped in a definition with a VPC.
    #[test]
    fn a_kind_gives_its_label_with_a_vpc_too() {
        let base = "flows:\n  - user -> alb -> ecs\n  - user -> apigateway(http) -> lambda\n  - cognito -- apigateway\n";
        for (src, want) in [(base.to_string(), "jwt_authorizer"), (base.replace("(http)", "(rest)"), "cognito_authorizer")] {
            let m = vpc(&src);
            let e = m.edges.iter().find(|e| e.from == "cognito" && e.to == "apigateway").unwrap();
            assert_eq!((e.rel, e.label.as_str()), (Rel::Assoc, want), "{src}");
        }
    }

    // Fails if the two lines through the entry gateway do not take the label a connection gives
    // for the kind of the part it goes to, or lose the connection's label without a kind.
    #[test]
    fn lines_through_the_entry_gateway_take_the_label_for_the_kind() {
        let services = include_str!("../../../../rules/aws/services.toml");
        let links = include_str!("../../../../rules/aws/links.toml");
        let alb = "default_azs = \"default-two-azs\" }\n";
        let user_to_alb = "from = \"user\"\nto = \"alb\"\nrel = \"main\"\nlabel = \"https\"\n";
        assert_eq!((services.matches(alb).count(), links.matches(user_to_alb).count()), (1, 1));
        let rules = Rules::load(
            &services.replace(alb, &format!("{alb}\n[service.options.variant]\nshape = \"elastic_load_balancing\"\nlabel = \"Application Load Balancer\"\n")),
            include_str!("../../../../rules/aws/rules.toml"),
            include_str!("../../../../rules/aws/labels.toml"),
            &links.replace(user_to_alb, &format!("{user_to_alb}to_kind.variant = {{ label = \"http\", rule = \"load-balancer-in-vpc\" }}\n")),
        )
        .unwrap_or_else(|e| panic!("{e:?}"));
        let entry = |src: &str| {
            let (m, d) = infer(&crate::def::parse(src).unwrap(), &rules);
            let m = m.unwrap_or_else(|| panic!("{:?}", d.errors));
            lines(&m).into_iter().filter(|(f, t, _, _)| *t == "igw" || *f == "igw").map(|(f, t, r, l)| (f.to_string(), t.to_string(), r, l.to_string())).collect::<Vec<_>>()
        };
        let want = |label: &str| vec![("user".to_string(), "igw".to_string(), Main, label.to_string()), ("igw".into(), "alb".into(), Main, label.to_string())];
        assert_eq!(entry("flows:\n  - user -> alb(variant) -> ecs\n"), want("http"));
        assert_eq!(entry("flows:\n  - user -> alb -> ecs\n"), want("https"));
    }

    // Fails if a route hole is named by service instead of by part, or an answer for one part's
    // route reaches the lines of another part.
    #[test]
    fn named_parts_have_their_own_routes() {
        const SRC: &str = "flows:\n  - user -> alb -> ecs.web\n  - alb -> ecs.admin\n  - ecs.web -> s3.web\n  - ecs.admin -> s3.admin\n";
        const WEB: &str = "route.[ecs.web].[s3.web]";
        const ADMIN: &str = "route.[ecs.admin].[s3.admin]";
        let front = [
            ("user", "igw", Main, "https"),
            ("igw", "alb", Main, "https"),
            ("alb", "ecs.web@1a", Main, "http"),
            ("alb", "ecs.web@1c", Main, "http"),
            ("alb", "ecs.admin@1a", Main, "http"),
            ("alb", "ecs.admin@1c", Main, "http"),
        ];
        let to_s3 = [
            ("ecs.web@1a", "s3.web", Main, "read_write"),
            ("ecs.web@1c", "s3.web", Main, "read_write"),
            ("ecs.admin@1a", "s3.admin", Main, "read_write"),
            ("ecs.admin@1c", "s3.admin", Main, "read_write"),
        ];
        let parts = ["user", "igw", "alb", "ecs.web@1a", "ecs.web@1c", "ecs.admin@1a", "ecs.admin@1c", "s3.web", "s3.admin"];
        // The hole and the endpoint mark of the lines to S3, in the order above.
        let marks = |m: &Model| m.edges.iter().filter(|e| e.to.starts_with("s3.")).map(|e| (e.hole.clone(), e.endpoint)).collect::<Vec<_>>();
        let (web, admin) = (Some(WEB.to_string()), Some(ADMIN.to_string()));

        let m = vpc(SRC);
        assert_eq!(node_ids(&m), parts);
        assert_eq!(lines(&m), [&front[..], &to_s3[..]].concat());
        assert_eq!(marks(&m), [(web.clone(), false), (web.clone(), false), (admin.clone(), false), (admin.clone(), false)]);

        let m = vpc(&format!("{SRC}choose:\n  {WEB}: endpoint\n"));
        assert_eq!(node_ids(&m), parts);
        assert_eq!(lines(&m), [&front[..], &to_s3[..]].concat());
        assert_eq!(marks(&m), [(None, true), (None, true), (admin.clone(), false), (admin.clone(), false)]);

        let m = vpc(&format!("{SRC}choose:\n  {ADMIN}: nat\n"));
        assert_eq!(node_ids(&m), ["user", "igw", "alb", "nat-1a", "nat-1c", "ecs.web@1a", "ecs.web@1c", "ecs.admin@1a", "ecs.admin@1c", "s3.web", "s3.admin"]);
        let out = [
            ("ecs.admin@1a", "nat-1a", Main, "outbound"),
            ("ecs.admin@1c", "nat-1c", Main, "outbound"),
            ("nat-1a", "igw", Main, "outbound"),
            ("nat-1c", "igw", Main, "outbound"),
        ];
        assert_eq!(lines(&m), [&front[..], &to_s3[..], &out[..]].concat());
        assert_eq!(marks(&m), [(web.clone(), false), (web.clone(), false), (None, false), (None, false)]);

        // The holes the diagnostics give: each at the line it is on, in the order written.
        let hole = |id: &str, at: &str, from: &str, to: &str| crate::diag::Hole {
            hole: id.into(),
            at: at.into(),
            need: format!("Route from {from} to {to}"),
            choices: strings(&["endpoint", "nat"]),
        };
        let web_hole = hole(WEB, "flows[2]", "ecs.web", "s3.web");
        let admin_hole = hole(ADMIN, "flows[3]", "ecs.admin", "s3.admin");
        let endpoint_note = Rules::builtin().text("note.endpoint_not_drawn", Lang::En);
        for (src, holes, notes) in [
            (SRC.to_string(), vec![web_hole.clone(), admin_hole.clone()], vec![]),
            (format!("{SRC}choose:\n  {WEB}: endpoint\n"), vec![admin_hole.clone()], vec![endpoint_note]),
            (format!("{SRC}choose:\n  {ADMIN}: nat\n"), vec![web_hole.clone()], vec![]),
        ] {
            let (m, d) = run(&src);
            assert_eq!(m, Some(vpc(&src)), "{src}");
            assert!(d.errors.is_empty(), "{src}: {:?}", d.errors);
            assert_eq!(d.holes, holes, "{src}");
            assert_eq!(d.notes, notes, "{src}");
            assert_eq!(d.exit_code(), 2, "{src}");
        }
    }

    /// A node of a model by its id.
    fn node<'m>(m: &'m Model, id: &str) -> &'m crate::model::Node {
        m.nodes.iter().find(|n| n.id == id).unwrap_or_else(|| panic!("no node {id}: {:?}", node_ids(m)))
    }
    /// A node's area, zone and role.
    fn spot<'m>(m: &'m Model, id: &str) -> (Area, Option<usize>, Option<&'m str>) {
        let n = node(m, id);
        (n.area, n.az, n.role.as_deref())
    }
    fn hole_ids(d: &Diagnostics) -> Vec<&str> { d.holes.iter().map(|h| h.hole.as_str()).collect() }
    /// A definition that passes the checks: its model and diagnostics.
    fn passes(src: &str) -> (Model, Diagnostics) {
        let (m, d) = run(src);
        assert!(d.errors.is_empty(), "{src}: {:?}", d.errors);
        (m.unwrap_or_else(|| panic!("{src}")), d)
    }
    const PRIVATE: Area = Area::Subnet(Tier::Private);
    const FUNCTION_IN_VPC: [&str; 2] = ["function-attaches-to-resource-vpc", "attached-function-per-az"];

    // Fails if the function's place is not taken from its connection to the database, or the
    // reasons of the function, the VPC, its zones or subnets are dropped.
    #[test]
    fn a_function_reaching_a_database_is_attached_to_the_vpc() {
        let (m, d) = passes(crate::test_inputs::MIX_SMALLEST);
        assert_eq!(spot(&m, "lambda-1a"), (PRIVATE, Some(0), None));
        assert_eq!(spot(&m, "lambda-1c"), (PRIVATE, Some(1), None));
        assert_eq!(spot(&m, "aurora-1a"), (PRIVATE, Some(0), Some("writer")));
        assert_eq!(spot(&m, "aurora-1c"), (PRIVATE, Some(1), Some("reader")));
        assert!(!node_ids(&m).contains(&"lambda"), "{:?}", node_ids(&m));
        // No public part, NAT gateway or entry gateway.
        assert!(m.nodes.iter().all(|n| !matches!(n.area, Area::Subnet(Tier::Public) | Area::VpcEdge)), "{:?}", node_ids(&m));
        assert!(m.nodes.iter().all(|n| !n.added), "{:?}", node_ids(&m));
        let holes: Vec<_> = d.holes.iter().map(|h| (h.hole.as_str(), h.at.as_str(), h.choices.clone())).collect();
        assert_eq!(holes, [("route.lambda.s3", "flows[1]", strings(&["endpoint", "nat"]))]);
        assert_eq!(rules_of(&d, "lambda"), FUNCTION_IN_VPC);
        assert_eq!(rules_of(&d, "vpc"), ["aurora-cluster-in-vpc"]);
        assert_eq!(rules_of(&d, "az"), ["aurora-subnet-group-two-azs", "default-two-azs-for-database"]);
        assert_eq!(rules_of(&d, "subnet"), ["private-subnet-per-az"]);
        assert_eq!(d.notes, [Rules::builtin().text("note.aux_not_routed", Lang::Ja)]);
        assert_eq!(d.exit_code(), 2);
    }

    // Fails if answering `nat` for an attached function does not add the NAT gateways, the entry
    // gateway, the lines out through them, or their reasons.
    #[test]
    fn answering_nat_adds_the_public_tier() {
        let (m, d) = passes(crate::test_inputs::MIX_NAT);
        let public = Area::Subnet(Tier::Public);
        assert_eq!(spot(&m, "nat-1a"), (public, Some(0), None));
        assert_eq!(spot(&m, "nat-1c"), (public, Some(1), None));
        assert_eq!(spot(&m, "igw"), (Area::VpcEdge, None, None));
        let out = lines(&m).into_iter().filter(|(_, to, _, _)| to.starts_with("nat") || *to == "igw").collect::<Vec<_>>();
        assert_eq!(
            out,
            [
                ("lambda-1a", "nat-1a", Main, "outbound"),
                ("lambda-1c", "nat-1c", Main, "outbound"),
                ("nat-1a", "igw", Main, "outbound"),
                ("nat-1c", "igw", Main, "outbound"),
            ]
        );
        assert_eq!(rules_of(&d, "lambda"), [FUNCTION_IN_VPC[0], FUNCTION_IN_VPC[1], "attached-function-internet-through-nat"]);
        assert_eq!(rules_of(&d, "igw"), ["private-egress-through-nat"]);
        assert_eq!(rules_of(&d, "subnet"), ["public-and-private-subnet-per-az"]);
        assert!(d.holes.is_empty(), "{:?}", d.holes);
        assert_eq!(d.exit_code(), 0);
    }

    // Fails if where a part belongs is decided line by line, so a line written before the one to
    // the database leaves the function outside the VPC or opens no route hole for it.
    #[test]
    fn the_line_order_does_not_move_a_function() {
        let answers: Vec<(Model, Diagnostics)> = crate::test_inputs::ONE_FUNCTION_THREE_WAYS.iter().map(|src| passes(src)).collect();
        let placed = |m: &Model| {
            let mut v: Vec<_> = m.nodes.iter().map(|n| (n.id.clone(), format!("{:?}", n.area), n.az, n.role.clone())).collect();
            v.sort();
            v
        };
        let sorted_holes = |d: &Diagnostics| {
            let mut v = hole_ids(d).into_iter().map(String::from).collect::<Vec<_>>();
            v.sort();
            v
        };
        let reasons = |d: &Diagnostics| {
            let mut v: Vec<_> = d.derived.iter().map(|x| (x.target.clone(), x.rule.clone())).collect();
            v.sort();
            v
        };
        let (first_m, first_d) = &answers[0];
        assert_eq!(spot(first_m, "lambda-1a"), (PRIVATE, Some(0), None));
        assert_eq!(spot(first_m, "lambda-1c"), (PRIVATE, Some(1), None));
        for (i, (m, d)) in answers.iter().enumerate() {
            assert_eq!(placed(m), placed(first_m), "order {i}");
            assert_eq!(sorted_holes(d), ["route.lambda.dynamodb", "route.lambda.s3"], "order {i}");
            assert_eq!(reasons(d), reasons(first_d), "order {i}");
            assert!(!rules_of(d, "lambda").contains(&"regional-service-outside-vpc".to_string()), "order {i}");
        }
        let at = |d: &Diagnostics, id: &str| d.holes.iter().find(|h| h.hole == id).unwrap().at.clone();
        let want = [("flows[1]", "flows[2]"), ("flows[2]", "flows[1]"), ("flows[1]", "flows[0]")];
        for ((_, d), (dynamodb, s3)) in answers.iter().zip(want) {
            assert_eq!((at(d, "route.lambda.dynamodb").as_str(), at(d, "route.lambda.s3").as_str()), (dynamodb, s3));
        }
    }

    // Fails if where a function belongs is decided by its service rather than by the part, so a
    // named function reaching the database and one reaching only a table share a place.
    #[test]
    fn functions_inside_and_outside_the_vpc() {
        let (m, d) = passes(crate::test_inputs::MIX_WEB);
        assert_eq!(spot(&m, "lambda.api@1a"), (PRIVATE, Some(0), None));
        assert_eq!(spot(&m, "lambda.api@1c"), (PRIVATE, Some(1), None));
        assert_eq!(spot(&m, "lambda.report"), (Area::Region, None, None));
        assert_eq!(hole_ids(&d), ["route.ecs.dynamodb"]);
        assert_eq!(rules_of(&d, "lambda.api"), FUNCTION_IN_VPC);
        assert_eq!(rules_of(&d, "lambda.report"), ["regional-service-outside-vpc"]);
    }

    // Fails if the zone copies of a named function take the id of a part named like them.
    #[test]
    fn a_named_function_and_a_part_named_like_its_copy_differ() {
        let (m, _) = passes(crate::test_inputs::ID_CLASH);
        assert_eq!(node(&m, "lambda.api@1a").part, "lambda.api");
        assert_eq!(node(&m, "lambda.api@1c").part, "lambda.api");
        assert_eq!(spot(&m, "lambda.api@1a"), (PRIVATE, Some(0), None));
        let clash = node(&m, "lambda.api-1a");
        assert_eq!((clash.part.as_str(), clash.area, clash.az), ("lambda.api-1a", Area::Region, None));
        let ids: Vec<&str> = node_ids(&m);
        let mut unique = ids.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), ids.len(), "{ids:?}");
        let edges: Vec<String> = m.edges.iter().map(|e| crate::ids::edge_id(&e.from, &e.to)).collect();
        let mut unique = edges.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), edges.len(), "{edges:?}");
        assert!(edges.iter().all(|e| !ids.contains(&e.as_str())));
    }

    // Fails if a main flow to the internet is accepted from a function outside the VPC, where
    // there is no NAT gateway to draw it through.
    #[test]
    fn a_function_outside_the_vpc_cannot_reach_the_internet() {
        let (m, d) = run("flows:\n  - user -> apigateway(http) -> lambda -> internet\n");
        assert!(m.is_none());
        assert_eq!(d.errors.len(), 1, "{:?}", d.errors);
        assert_eq!(first(&d), ("UNSUPPORTED", Some("flows[0]"), Some("lambda -> internet")));
        assert_eq!(d.errors[0].message, "`lambda -> internet` needs `lambda` in a VPC; connect it to a part in a private subnet");
    }

    // Fails if the VPC's reasons are not taken from every part written that has them (issue #67).
    #[test]
    fn every_part_with_vpc_reasons_gives_its_reasons() {
        let (_, d) = passes(crate::test_inputs::MIX_WEB);
        assert_eq!(rules_of(&d, "vpc"), ["load-balancer-in-vpc", "aurora-cluster-in-vpc", "ecs-tasks-in-subnet"]);
        assert_eq!(rules_of(&d, "az"), ["alb-spans-two-azs", "aurora-subnet-group-two-azs", "subnet-in-one-az", "default-two-azs"]);
        let (_, d) = passes(crate::test_inputs::MIX_SMALLEST);
        assert_eq!(rules_of(&d, "vpc"), ["aurora-cluster-in-vpc"]);
        assert_eq!(rules_of(&d, "az"), ["aurora-subnet-group-two-azs", "default-two-azs-for-database"]);
    }

    // Fails if a VPC part written after the first one that names reasons for the VPC loses its
    // reasons, so that EC2 written before Aurora hides the constraint that Aurora's subnets cover
    // two zones (issue #67), or if a definition with EC2 alone loses its reasons, or if a default
    // for the number of zones is given when the definition gives the number.
    #[test]
    fn the_zones_list_the_constraints_of_every_part() {
        let both = ["aurora-cluster-in-vpc", "ec2-instance-in-subnet"];
        for src in ["flows:\n  - ec2 -> aurora\n", "flows:\n  - ec2 -> aurora\n  - ec2 -> s3\nchoose:\n  route.ec2.s3: endpoint\n"] {
            let (_, d) = passes(src);
            assert_eq!(rules_of(&d, "vpc"), both, "{src}");
            assert_eq!(rules_of(&d, "az"), ["aurora-subnet-group-two-azs", "subnet-in-one-az", "default-two-azs-for-database"], "{src}");
        }
        for azs in ["2", "3"] {
            let (_, d) = passes(&format!("flows:\n  - ec2 -> aurora\nset:\n  azs: {azs}\n"));
            assert_eq!(rules_of(&d, "vpc"), both);
            assert_eq!(rules_of(&d, "az"), ["aurora-subnet-group-two-azs", "subnet-in-one-az"]);
        }
        let (_, d) = passes("flows:\n  - ec2 -> rds\n");
        assert_eq!(rules_of(&d, "vpc"), ["ec2-instance-in-subnet", "db-instance-in-vpc"]);
        assert_eq!(rules_of(&d, "az"), ["subnet-in-one-az", "db-subnet-group-two-azs", "default-two-azs-for-instances"]);
        // EC2 alone.
        let (_, d) = passes("flows:\n  - ec2 -> internet\n");
        assert_eq!(rules_of(&d, "vpc"), ["ec2-instance-in-subnet"]);
        assert_eq!(rules_of(&d, "az"), ["subnet-in-one-az", "default-two-azs-for-instances"]);
        let (_, d) = passes("flows:\n  - ec2 -> internet\nset:\n  azs: 3\n");
        assert_eq!(rules_of(&d, "az"), ["subnet-in-one-az"]);
        // A load balancer, EC2, Aurora and RDS together.
        let (_, d) = passes("flows:\n  - user -> alb -> ec2 -> rds\n  - alb -> ecs -> aurora\n");
        assert_eq!(
            rules_of(&d, "vpc"),
            ["load-balancer-in-vpc", "aurora-cluster-in-vpc", "ec2-instance-in-subnet", "ecs-tasks-in-subnet", "db-instance-in-vpc"]
        );
        assert_eq!(
            rules_of(&d, "az"),
            ["alb-spans-two-azs", "aurora-subnet-group-two-azs", "subnet-in-one-az", "db-subnet-group-two-azs", "default-two-azs"]
        );
    }

    /// The reasons of every target archwire added, such as the frames and the gateways, by target.
    fn added_reasons(d: &Diagnostics) -> std::collections::BTreeMap<String, Vec<String>> {
        let mut out: std::collections::BTreeMap<String, Vec<String>> = std::collections::BTreeMap::new();
        for x in d.derived.iter().filter(|x| x.added) {
            out.entry(x.target.clone()).or_default().push(x.rule.clone());
        }
        out
    }

    /// Every order of the lines, in a fixed order: all of them for up to five lines, else the
    /// first 120 the same walk gives.
    fn orders(lines: &[&str]) -> Vec<Vec<String>> {
        fn walk(rest: &mut Vec<String>, done: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
            if out.len() >= 120 {
                return;
            }
            if rest.is_empty() {
                out.push(done.clone());
                return;
            }
            for i in 0..rest.len() {
                let l = rest.remove(i);
                done.push(l.clone());
                walk(rest, done, out);
                done.pop();
                rest.insert(i, l);
            }
        }
        let mut out = Vec::new();
        walk(&mut lines.iter().map(|l| l.to_string()).collect(), &mut Vec::new(), &mut out);
        out
    }

    // Fails if writing the flow lines of a definition in another order changes the reasons of a
    // frame or a part archwire added (issue #67): with EC2, ECS, Aurora, RDS, a function attached
    // to the VPC and a load balancer in several orders, with and without the number of zones.
    #[test]
    fn the_reasons_of_added_parts_do_not_depend_on_the_order_of_the_lines() {
        let defs: [&[&str]; 7] = [
            &["ec2 -> aurora", "ec2 -> s3"],
            &["user -> alb -> ec2 -> aurora", "ec2 -> internet"],
            &["user -> cloudfront -> alb -> ecs.web -> aurora.web", "alb -> ec2.admin -> rds.admin", "cloudfront -> s3"],
            &["user -> apigateway(http) -> lambda -> rds(mysql)", "user -> alb -> ecs -> aurora", "lambda -> s3", "ecs -> internet"],
            &["ec2 -> rds", "user -> apigateway(http) -> lambda -> aurora", "lambda ~> cloudwatch", "ec2 -> internet"],
            &[
                "user -> cloudfront -> alb -> ecs(fargate) -> aurora",
                "cloudfront -> s3",
                "ecs -> dynamodb",
                "user -> apigateway(http) -> lambda.api -> aurora",
                "ecs ~> cloudwatch",
            ],
            &["user -> alb -> ec2 -> rds", "alb -> ecs -> aurora", "ecs -> internet"],
        ];
        let (mut compared, mut differ) = (0usize, Vec::new());
        for lines in defs {
            for set in ["", "set:\n  azs: 3\n", "set:\n  lang: ja\n  nat: single\n"] {
                let src = |ls: &[String]| format!("flows:\n{}{set}", ls.iter().map(|l| format!("  - {l}\n")).collect::<String>());
                let first: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
                let (m, want) = run(&src(&first));
                assert!(m.is_some() && want.errors.is_empty(), "{}: {:?}", src(&first), want.errors);
                let want = added_reasons(&want);
                assert!(want.contains_key("az") && want.contains_key("vpc"), "{}", src(&first));
                for order in orders(lines) {
                    let (m, d) = run(&src(&order));
                    assert!(m.is_some() && d.errors.is_empty(), "{}: {:?}", src(&order), d.errors);
                    compared += 1;
                    if added_reasons(&d) != want {
                        differ.push(format!("{}\n{:?}\n{:?}", src(&order), added_reasons(&d), want));
                    }
                }
            }
        }
        assert!(compared > 300, "{compared}");
        assert!(differ.is_empty(), "{} orders differ:\n{}", differ.len(), differ.join("\n"));
    }

    // Fails if the route hole of a named attached function cannot be answered by its bracketed id.
    #[test]
    fn a_bracketed_hole_is_answered() {
        let base = crate::test_inputs::MIX_WEB.replace("set:\n", "  - lambda.api -> s3\nset:\n");
        let (m, d) = passes(&format!("{base}choose:\n  route.[lambda.api].s3: endpoint\n"));
        assert_eq!(hole_ids(&d), ["route.ecs.dynamodb"]);
        let to_s3: Vec<_> = m.edges.iter().filter(|e| e.from.starts_with("lambda.api@") && e.to == "s3").map(|e| (e.hole.clone(), e.endpoint)).collect();
        assert_eq!(to_s3, [(None, true), (None, true)]);
        let (m, d) = run(&format!("{base}choose:\n  route.lambda.api.s3: endpoint\n"));
        assert!(m.is_none());
        assert_eq!(d.errors.len(), 1, "{:?}", d.errors);
        assert_eq!(first(&d), ("UNKNOWN_HOLE", Some("choose.route.lambda.api.s3"), Some("route.lambda.api.s3")));
        assert_eq!(d.errors[0].allowed, ["route.ecs.dynamodb", "route.[lambda.api].s3"]);
    }

    // Fails if the VPC's reasons change with whether Aurora or the load balancer is written first
    // (issue #67), or if the order of the lines changes the parts and lines.
    #[test]
    fn aurora_written_first_gives_the_vpc_the_same_reasons() {
        let vpc_az = |d: &Diagnostics| d.derived.iter().filter(|x| x.target == "vpc" || x.target == "az").map(|x| x.rule.clone()).collect::<Vec<_>>();
        let both = [
            "load-balancer-in-vpc",
            "aurora-cluster-in-vpc",
            "ecs-tasks-in-subnet",
            "alb-spans-two-azs",
            "aurora-subnet-group-two-azs",
            "subnet-in-one-az",
            "default-two-azs",
        ];
        let (first, d) = passes(AURORA_BEFORE_ALB);
        assert_eq!(vpc_az(&d), both);
        let (second, d) = passes(ALB_BEFORE_AURORA);
        assert_eq!(vpc_az(&d), both);
        // Each node and line by its id: where it is, its role and its label.
        let nodes = |m: &Model| {
            let mut v: Vec<_> = m.nodes.iter().map(|n| (n.id.clone(), format!("{:?}", n.area), n.az, n.role.clone(), n.added)).collect();
            v.sort();
            v
        };
        let edges = |m: &Model| {
            let mut v: Vec<_> = m.edges.iter().map(|e| (crate::ids::edge_id(&e.from, &e.to), format!("{:?}", e.rel), e.label.clone(), e.hole.clone())).collect();
            v.sort();
            v
        };
        assert_eq!(nodes(&first), nodes(&second));
        assert_eq!(edges(&first), edges(&second));
        assert!(!first.nodes.is_empty() && !first.edges.is_empty());
    }

    // Fails if the parts or lines of a model of the mixed shape come in another order: the
    // arrangement gives columns in this order.
    #[test]
    fn a_mixed_model_keeps_its_order() {
        use crate::def::Rel::Aux;
        let (m, _) = passes(crate::test_inputs::MIX_SMALLEST);
        let parts = ["user", "lambda-1a", "lambda-1c", "aurora-1a", "aurora-1c", "apigateway", "s3", "cloudwatch"];
        let written = [
            ("user", "apigateway", Main, "https"),
            ("apigateway", "lambda-1a", Main, "invoke"),
            ("apigateway", "lambda-1c", Main, "invoke"),
            ("lambda-1a", "aurora-1a", Main, "read_write"),
            ("lambda-1a", "aurora-1c", Main, "read"),
            ("lambda-1c", "aurora-1a", Main, "read_write"),
            ("lambda-1c", "aurora-1c", Main, "read"),
            ("lambda-1a", "s3", Main, "read_write"),
            ("lambda-1c", "s3", Main, "read_write"),
            ("lambda-1a", "cloudwatch", Aux, "logs_metrics"),
            ("lambda-1c", "cloudwatch", Aux, "logs_metrics"),
            ("aurora-1a", "aurora-1c", Aux, "replication"),
        ];
        assert_eq!(node_ids(&m), parts);
        assert_eq!(lines(&m), written);

        let (m, _) = passes(crate::test_inputs::MIX_NAT);
        let parts = ["user", "igw", "nat-1a", "nat-1c", "lambda-1a", "lambda-1c", "aurora-1a", "aurora-1c", "apigateway", "s3", "cloudwatch"];
        let out = [
            ("lambda-1a", "nat-1a", Main, "outbound"),
            ("lambda-1c", "nat-1c", Main, "outbound"),
            ("nat-1a", "igw", Main, "outbound"),
            ("nat-1c", "igw", Main, "outbound"),
        ];
        assert_eq!(node_ids(&m), parts);
        assert_eq!(lines(&m), [&written[..], &out[..]].concat());
    }

    /// A function attached to the VPC through its database, with traffic out to the internet.
    const ATTACHED_TO_INTERNET: &str = "flows:\n  - user -> apigateway(http) -> lambda -> aurora\n  - lambda -> internet\n";

    // Fails if a function in the VPC cannot send traffic to the internet through NAT gateways, or
    // the gateways, the lines out or the reasons are not added.
    #[test]
    fn an_attached_function_reaches_the_internet_through_nat() {
        let (m, d) = passes(ATTACHED_TO_INTERNET);
        assert!(d.holes.is_empty(), "{:?}", d.holes);
        assert_eq!(d.exit_code(), 0);
        assert_eq!(node_ids(&m), ["user", "igw", "nat-1a", "nat-1c", "lambda-1a", "lambda-1c", "aurora-1a", "aurora-1c", "apigateway"]);
        let out: Vec<_> = lines(&m).into_iter().filter(|(_, _, _, label)| *label == "outbound").collect();
        assert_eq!(
            out,
            [
                ("lambda-1a", "nat-1a", Main, "outbound"),
                ("lambda-1c", "nat-1c", Main, "outbound"),
                ("nat-1a", "igw", Main, "outbound"),
                ("nat-1c", "igw", Main, "outbound"),
            ]
        );
        assert!(m.nodes.iter().all(|n| n.service != "internet"));
        assert_eq!(rules_of(&d, "lambda"), [FUNCTION_IN_VPC[0], FUNCTION_IN_VPC[1], "attached-function-internet-through-nat"]);
        assert_eq!(rules_of(&d, "igw"), ["private-egress-through-nat"]);
        assert_eq!(rules_of(&d, "nat"), ["nat-per-az"]);

        let (m, d) = passes(&format!("{ATTACHED_TO_INTERNET}set:\n  azs: 3\n  nat: single\n"));
        assert!(d.holes.is_empty(), "{:?}", d.holes);
        assert_eq!(d.exit_code(), 0);
        assert_eq!(
            node_ids(&m),
            ["user", "igw", "nat-1a", "lambda-1a", "lambda-1c", "lambda-1d", "aurora-1a", "aurora-1c", "aurora-1d", "apigateway"]
        );
        assert_eq!(spot(&m, "nat-1a"), (Area::Subnet(Tier::Public), Some(0), None));
        let out: Vec<_> = lines(&m).into_iter().filter(|(_, _, _, label)| *label == "outbound").collect();
        assert_eq!(
            out,
            [
                ("lambda-1a", "nat-1a", Main, "outbound"),
                ("lambda-1c", "nat-1a", Main, "outbound"),
                ("lambda-1d", "nat-1a", Main, "outbound"),
                ("nat-1a", "igw", Main, "outbound"),
            ]
        );
        assert!(m.nodes.iter().all(|n| n.service != "internet"));
        assert_eq!(rules_of(&d, "lambda"), [FUNCTION_IN_VPC[0], FUNCTION_IN_VPC[1], "attached-function-internet-through-nat"]);
        assert_eq!(rules_of(&d, "igw"), ["private-egress-through-nat"]);
        assert!(rules_of(&d, "nat").is_empty());
    }

    /// The tests of the inference with a VPC, run on this one.
    mod with_a_vpc {
        use crate::diag::{DerivedKind, Diagnostics};
        use crate::ids::copy_id;
        use crate::model::Model;
        use crate::rules::{Lang, Rules};

        fn run(src: &str) -> (Option<Model>, Diagnostics) { crate::inference::infer(&crate::def::parse(src).unwrap(), &Rules::builtin()) }
        fn ids(m: &Model) -> Vec<&str> { m.nodes.iter().map(|n| n.id.as_str()).collect() }
        fn has(m: &Model, a: &str, b: &str) -> bool { m.edges.iter().any(|e| e.from == a && e.to == b) }

        #[test]
        fn two_az_web_gets_igw_and_per_az_parts() {
            let (m, d) = run("flows:\n  - user -> cloudfront -> alb -> ecs(fargate) -> aurora\n");
            let m = m.unwrap();
            assert_eq!(m.azs, ["ap-northeast-1a", "ap-northeast-1c"]);
            assert_eq!(ids(&m), ["user","cloudfront","igw","alb","ecs-1a","ecs-1c","aurora-1a","aurora-1c"]);
            assert!(has(&m,"cloudfront","igw") && has(&m,"igw","alb") && !has(&m,"cloudfront","alb"));
            assert!(has(&m,"ecs-1c","aurora-1a") && has(&m,"aurora-1a","aurora-1c"));
            let igw = d.derived.iter().find(|x| x.target == "igw").unwrap();
            assert_eq!((igw.kind.clone(), igw.rule.as_str()), (DerivedKind::Constraint, "internet-facing-alb-in-vpc-with-igw"));
            assert!(igw.source.is_some());
            assert!(d.derived.iter().any(|x| x.rule == "default-two-azs" && x.kind == DerivedKind::Default));
            assert_eq!(d.exit_code(), 0);
        }

        #[test]
        fn three_azs_have_one_writer_and_two_readers() {
            let (m, _) = run("flows:\n  - user -> alb -> ecs -> aurora\nset:\n  azs: 3\n");
            let m = m.unwrap();
            assert_eq!(m.azs.len(), 3);
            let roles: Vec<_> = m.nodes.iter().filter(|n| n.service == "aurora").map(|n| n.role.clone().unwrap()).collect();
            assert_eq!(roles, ["writer", "reader", "reader"]);
            let n = |f: &str, t: &str| m.edges.iter().filter(|e| e.from.starts_with(f) && e.to.starts_with(t)).count();
            assert_eq!(n("ecs-", "aurora-"), 9);
            assert_eq!(n("aurora-", "aurora-"), 2);
        }

        #[test]
        fn private_to_regional_main_flow_is_a_hole_until_chosen() {
            let src = "flows:\n  - user -> alb -> ecs\n  - ecs -> s3\n";
            let (m, d) = run(src);
            assert_eq!(d.holes[0].hole, "route.ecs.s3");
            assert_eq!(d.holes[0].choices, ["endpoint", "nat"]);
            assert_eq!(d.exit_code(), 2);
            assert!(m.unwrap().edges.iter().any(|e| e.to == "s3" && e.hole.as_deref() == Some("route.ecs.s3")));
            let (m, d) = run(&format!("{src}choose:\n  route.ecs.s3: nat\n"));
            assert!(d.holes.is_empty());
            assert!(ids(&m.unwrap()).contains(&"nat-1a"));
        }

        #[test]
        fn hole_id_does_not_shift_when_lines_are_added() {
            let (_, d) = run("flows:\n  - user -> alb -> ecs\n  - cloudfront -> s3\n  - user -> cloudfront\n  - ecs -> s3\n");
            assert_eq!(d.holes[0].hole, "route.ecs.s3");
        }

        #[test]
        fn outbound_adds_nat_per_az_or_single() {
            let (m, d) = run("flows:\n  - user -> alb -> ecs\n  - ecs -> internet\n");
            let m = m.unwrap();
            assert!(has(&m,"ecs-1c","nat-1c") && has(&m,"nat-1c","igw"));
            assert!(d.derived.iter().any(|x| x.rule == "nat-per-az"));
            let (m, _) = run("flows:\n  - user -> alb -> ecs\n  - ecs -> internet\nset:\n  nat: single\n");
            let m = m.unwrap();
            assert!(has(&m,"ecs-1c","nat-1a") && !ids(&m).contains(&"nat-1c"));
        }

        #[test]
        fn aux_flows_are_not_holes_and_leave_a_note() {
            let (_, d) = run("flows:\n  - user -> alb -> ecs\n  - ecs ~> cloudwatch\n");
            assert!(d.holes.is_empty());
            assert_eq!(d.notes.len(), 1);
        }

        // Fails if a shape without a VPC is stopped as one with a VPC, or a pair outside the list is
        // accepted or reported at another line.
        #[test]
        fn shapes_outside_the_pairs_stop_with_unsupported() {
            let (m, d) = run("flows:\n  - user -> cloudfront -> s3\n");
            assert!(m.is_some(), "{:?}", d.errors);
            assert_eq!(d.exit_code(), 0);
            for (src, at, got) in [("flows:\n  - user -> dynamodb\n", "flows[0]", "user -> dynamodb"), ("flows:\n  - user -> alb -> aurora\n", "flows[0]", "alb -> aurora")] {
                let (m, d) = run(src);
                assert!(m.is_none(), "{src}");
                assert_eq!((d.errors[0].code.as_str(), d.errors[0].at.as_deref(), d.errors[0].got.as_deref()), ("UNSUPPORTED", Some(at), Some(got)), "{src}");
                assert_eq!(d.errors[0].message, format!("`{got}` is not a supported connection"), "{src}");
            }
        }

        #[test]
        fn unknown_names_and_bad_settings_list_allowed_values() {
            let (_, d) = run("flows:\n  - user -> cloudfrnt -> alb -> ecs\n");
            assert_eq!((d.errors[0].code.as_str(), d.errors[0].at.as_deref(), d.errors[0].got.as_deref()), ("UNKNOWN_SERVICE", Some("flows[0][1]"), Some("cloudfrnt")));
            assert!(d.errors[0].allowed.contains(&"cloudfront".to_string()) && !d.errors[0].allowed.contains(&"igw".to_string()));
            for (k, v) in [("azs","4"), ("azs","two"), ("lang","fr"), ("region","us-east-1"), ("nat","none")] {
                let (_, d) = run(&format!("flows:\n  - user -> alb -> ecs\nset:\n  {k}: {v}\n"));
                assert_eq!((d.errors[0].code.as_str(), d.errors[0].at.as_deref()), ("BAD_SETTING", Some(&*format!("set.{k}"))));
                assert!(!d.errors[0].allowed.is_empty());
            }
            let (_, d) = run("flows:\n  - user -> alb -> ecs\nset:\n  colour: red\n");
            assert_eq!(d.errors[0].code, "UNKNOWN_SETTING");
            let (_, d) = run("flows:\n  - user -> alb -> ecs\n  - ecs -> s3\nchoose:\n  route.ecs.s3: tunnel\n");
            assert_eq!((d.errors[0].code.as_str(), d.errors[0].allowed.clone()), ("BAD_CHOICE", vec!["endpoint".to_string(), "nat".to_string()]));
            let (_, d) = run("flows:\n  - user -> alb -> ecs\nchoose:\n  route.ecs.rds: nat\n");
            assert_eq!(d.errors[0].code, "UNKNOWN_HOLE");
            let (_, d) = run("flows:\n  - user -> alb -> ecs(lambda)\n");
            assert_eq!(d.errors[0].code, "UNKNOWN_OPTION");
        }
        fn label(m: &Model, a: &str, b: &str) -> String { m.edges.iter().find(|e| e.from == a && e.to == b).unwrap().label.clone() }

        #[test]
        fn edge_labels_follow_the_pair() {
            let src = "flows:\n  - user -> cloudfront -> alb -> ecs -> aurora\n  - cloudfront -> s3\n  - ecs -> internet\n  - ecs ~> cloudwatch\n  - waf -- cloudfront\n  - acm -- cloudfront\n";
            let m = run(src).0.unwrap();
            assert_eq!(label(&m, "user", "cloudfront"), "https");
            assert_eq!(label(&m, "cloudfront", "igw"), "https");
            assert_eq!(label(&m, "alb", "ecs-1a"), "http");
            assert_eq!(label(&m, "ecs-1a", "aurora-1a"), "read_write");
            assert_eq!(label(&m, "ecs-1a", "aurora-1c"), "read");
            assert_eq!(label(&m, "aurora-1a", "aurora-1c"), "replication");
            assert_eq!(label(&m, "cloudfront", "s3"), "static_files");
            assert_eq!(label(&m, "ecs-1a", "nat-1a"), "outbound");
            assert_eq!(label(&m, "nat-1a", "igw"), "outbound");
            assert_eq!(label(&m, "ecs-1c", "cloudwatch"), "logs_metrics");
            assert_eq!(label(&m, "waf", "cloudfront"), "web_acl");
            assert_eq!(label(&m, "acm", "cloudfront"), "certificate");
            assert!(!ids(&m).contains(&"internet"));
            assert_eq!(ids(&m), ["user","cloudfront","waf","acm","igw","alb","nat-1a","nat-1c","ecs-1a","ecs-1c","aurora-1a","aurora-1c","s3","cloudwatch"]);
        }

        #[test]
        fn an_auxiliary_flow_to_s3_is_labelled_logs_and_one_to_cloudwatch_logs_and_metrics() {
            let m = run("flows:\n  - user -> cloudfront -> alb -> ecs\n  - alb ~> s3\n  - cloudfront ~> s3\n  - ecs ~> cloudwatch\n").0.unwrap();
            assert_eq!(label(&m, "alb", "s3"), "logs");
            assert_eq!(label(&m, "cloudfront", "s3"), "logs");
            assert_eq!(label(&m, "ecs-1a", "cloudwatch"), "logs_metrics");
        }

        #[test]
        fn explicit_settings_suppress_their_defaults() {
            let (m, d) = run("flows:\n  - user -> alb -> ecs -> aurora\n  - ecs -> internet\nset:\n  azs: 3\n  region: ap-northeast-1\n  nat: per-az\n  readers: 1\n  lang: ja\n");
            let m = m.unwrap();
            for rule in ["default-two-azs", "default-region", "nat-per-az"] {
                assert!(!d.derived.iter().any(|x| x.rule == rule), "{rule}");
            }
            assert_eq!(ids(&m).iter().filter(|i| i.starts_with("aurora")).count(), 2);
            assert_eq!(m.lang, Lang::Ja);
            let igw = d.derived.iter().find(|x| x.target == "igw").unwrap();
            assert_eq!(igw.reason, Rules::builtin().rule("internet-facing-alb-in-vpc-with-igw").reason_ja);
            assert_eq!(d.versions.rules, Rules::builtin().version);
            assert!(!d.versions.archwire.is_empty());
        }

        // Breaks when the Region frame of a VPC definition loses its reason, gets it twice, or moves it away from just after the AWS Cloud frame's.
        #[test]
        fn vpc_region_frames_have_their_reasons_once() {
            let web = include_str!("../../../../tests/cases/web-2az-ja/def.yaml");
            let written = web.replace("set:\n", "set:\n  region: ap-northeast-1\n");
            assert_ne!(web, written);
            for (src, want) in [(web.to_string(), vec!["resources-inside-region-frame", "default-region"]), (written, vec!["resources-inside-region-frame"])] {
                let (_, d) = run(&src);
                let region: Vec<&str> = d.derived.iter().filter(|x| x.target == "region").map(|x| x.rule.as_str()).collect();
                assert_eq!(region, want, "{src}");
                assert!(d.derived.iter().filter(|x| x.target == "region").all(|x| x.added), "{src}");
                let cloud = d.derived.iter().position(|x| x.target == "aws-cloud").unwrap();
                assert_eq!(d.derived[cloud + 1].target, "region", "{src}");
                assert_eq!(d.derived[cloud + 1].rule, "resources-inside-region-frame", "{src}");
            }
        }

        // Fails if an added part loses a reason or gets one too many.
        #[test]
        fn every_added_part_has_its_reasons() {
            let (m, d) = run("flows:\n  - user -> alb -> ecs\n  - ecs -> internet\n");
            let m = m.unwrap();
            let added: Vec<&str> = m.nodes.iter().filter(|n| n.added).map(|n| n.id.as_str()).collect();
            assert_eq!(added, ["igw", "nat-1a", "nat-1c"]);
            assert_eq!(super::rules_of(&d, "igw"), ["internet-facing-alb-in-vpc-with-igw"]);
            for id in ["nat-1a", "nat-1c"] {
                assert_eq!(super::rules_of(&d, id), ["private-egress-through-nat", "nat-device-is-nat-gateway"], "{id}");
            }
        }

        // Fails if a NAT gateway is drawn without the reason that archwire chose that kind of NAT device.
        #[test]
        fn every_nat_gateway_says_why_it_is_a_nat_gateway() {
            let web = crate::test_inputs::WEB_CASES.iter().find(|(n, _)| *n == "web-2az-ja").unwrap().1;
            let src = web.replace("set:\n", "set:\n  nat: single\n");
            assert_ne!(web, src);
            let (m, d) = run(&src);
            let rules = Rules::builtin();
            let egress = |s: &str| rules.service(s).and_then(|s| s.derived_role) == Some(crate::rules::DerivedRole::EgressNat);
            let nats: Vec<String> = m.unwrap().nodes.iter().filter(|n| n.added && egress(&n.service)).map(|n| n.id.clone()).collect();
            assert_eq!(nats, ["nat-1a"]);
            let choice: Vec<_> = d.derived.iter().filter(|x| x.rule == "nat-device-is-nat-gateway").collect();
            assert_eq!(choice.len(), 1, "{:?}", d.derived);
            assert_eq!((choice[0].target.as_str(), choice[0].kind.clone()), ("nat-1a", crate::diag::DerivedKind::Default));
        }

        #[test]
        fn endpoint_choice_adds_no_part_and_leaves_a_note() {
            let (m, d) = run("flows:\n  - user -> alb -> ecs\n  - ecs -> s3\nchoose:\n  route.ecs.s3: endpoint\n");
            let m = m.unwrap();
            assert!(d.holes.is_empty() && d.notes.len() == 1);
            assert!(!ids(&m).iter().any(|i| i.starts_with("nat")));
            assert!(m.edges.iter().all(|e| e.hole.is_none()));
        }

        #[test]
        fn readers_and_internet_misuse_and_several_errors_at_once() {
            let (_, d) = run("flows:\n  - user -> alb -> ecs\nset:\n  readers: 2\n");
            assert_eq!((d.errors[0].code.as_str(), d.errors[0].allowed.clone()), ("BAD_SETTING", vec!["1".to_string()]));
            let (m, d) = run("flows:\n  - user -> alb -> ecs\n  - internet -> alb\n");
            assert!(m.is_none());
            assert_eq!((d.errors[0].code.as_str(), d.errors[0].at.as_deref(), d.errors[0].got.as_deref()), ("UNSUPPORTED", Some("flows[1]"), Some("internet -> alb")));
            assert_eq!(d.errors[0].message, "`internet -> alb` is not a supported connection");
            let (_, d) = run("flows:\n  - user -> alb -> ecs -> nat\nset:\n  azs: 5\n  lang: fr\n");
            let codes: Vec<_> = d.errors.iter().map(|e| e.code.as_str()).collect();
            assert_eq!(codes, ["UNKNOWN_SERVICE", "BAD_SETTING", "BAD_SETTING"]);
        }
        #[test]
        fn links_outside_the_allowlist_stop_with_unsupported() {
            let base = "flows:\n  - user -> alb -> ecs -> aurora\n";
            for line in [
                "cloudfront -> ecs", "user -> aurora", "user ~> cloudfront", "ecs -> user", "ecs -> cloudfront", "alb -> s3", "user -> dynamodb",
                "aurora -> ecs", "aurora -> ec2", "aurora ~> s3", "aurora -> cloudwatch",
            ] {
                let (m, d) = run(&format!("{base}  - {line}\n"));
                assert!(m.is_none(), "{line}");
                assert_eq!((d.errors[0].code.as_str(), d.errors[0].at.as_deref(), d.errors[0].got.as_deref()), ("UNSUPPORTED", Some("flows[1]"), Some(line)), "{line}");
                assert_eq!(d.errors[0].message, format!("`{line}` is not a supported connection"), "{line}");
            }
            for line in ["ecs -> aurora", "aurora -> s3", "aurora ~> cloudwatch"] {
                assert!(run(&format!("{base}  - {line}\n")).0.is_some(), "{line}");
            }
        }

        #[test]
        fn attachments_carry_no_flows_and_attach_only_as_listed() {
            let base = "flows:\n  - user -> cloudfront -> alb -> ecs\n";
            for line in [
                "waf -- acm", "acm -- waf", "cloudfront -- waf", "cloudfront -- acm", "alb -- acm",
                "user -- alb", "alb -- cloudfront", "waf -> alb", "acm -> s3", "waf ~> cloudwatch", "user -> waf", "cloudfront -> acm",
            ] {
                let (m, d) = run(&format!("{base}  - {line}\n"));
                assert!(m.is_none(), "{line}");
                assert_eq!((d.errors[0].code.as_str(), d.errors[0].at.as_deref(), d.errors[0].got.as_deref()), ("UNSUPPORTED", Some("flows[1]"), Some(line)), "{line}");
                assert_eq!(d.errors[0].message, format!("`{line}` is not a supported connection"), "{line}");
            }
        }

        #[test]
        fn waf_and_acm_on_cloudfront_compile_and_the_certificate_is_in_us_east_1() {
            let (m, d) = run("flows:\n  - user -> cloudfront -> alb -> ecs\n  - waf -- cloudfront\n  - acm -- cloudfront\n");
            let m = m.unwrap();
            assert_eq!(d.exit_code(), 0);
            let acm = m.nodes.iter().find(|n| n.id == "acm").unwrap();
            assert_eq!(acm.region.as_deref(), Some("us-east-1"));
            let why: Vec<_> = d.derived.iter().filter(|x| x.target == "acm").map(|x| x.rule.as_str()).collect();
            assert_eq!(why, ["cloudfront-certificate-in-us-east-1"]);
            let rule = Rules::builtin().rule("cloudfront-certificate-in-us-east-1").clone();
            assert_eq!(rule.kind, DerivedKind::Constraint);
            let why: Vec<_> = d.derived.iter().filter(|x| x.target == "waf").map(|x| x.rule.as_str()).collect();
            assert_eq!(why, ["global-service-outside-region"]);
            assert_eq!(m.nodes.iter().find(|n| n.id == "waf").unwrap().region, None);
        }

        #[test]
        fn an_auxiliary_flow_from_outside_into_the_load_balancer_is_unsupported() {
            let (m, d) = run("flows:\n  - user -> cloudfront -> alb -> ecs\n  - user ~> alb\n");
            assert!(m.is_none());
            assert_eq!((d.errors[0].code.as_str(), d.errors[0].at.as_deref(), d.errors[0].got.as_deref()), ("UNSUPPORTED", Some("flows[1]"), Some("user ~> alb")));
            assert_eq!(d.errors[0].message, "`user ~> alb` is not a supported connection");
        }

        #[test]
        fn every_allowed_combination_compiles() {
            let src = "flows:\n  - user -> cloudfront -> alb -> ecs -> aurora\n  - user -> alb\n  - cloudfront -> s3\n  - cloudfront ~> cloudwatch\n  - ecs -> s3\n  - ecs ~> cloudwatch\n  - alb ~> cloudwatch\n  - ecs -> internet\n  - waf -- cloudfront\n  - acm -- cloudfront\nchoose:\n  route.ecs.s3: endpoint\n";
            let (m, d) = run(src);
            assert!(d.errors.is_empty(), "{:?}", d.errors);
            assert!(m.is_some());
            assert_eq!(d.exit_code(), 0);
        }

        // Fails if a named part outside the VPC stops a definition with a VPC, or loses its reason.
        #[test]
        fn a_named_part_outside_the_vpc_infers() {
            let (m, d) = run("flows:\n  - user -> cloudfront -> alb -> ecs\n  - cloudfront -> s3.web\n");
            assert!(d.errors.is_empty(), "{:?}", d.errors);
            assert!(ids(&m.unwrap()).contains(&"s3.web"));
            let why: Vec<_> = d.derived.iter().filter(|x| x.target == "s3.web").map(|x| x.rule.as_str()).collect();
            assert_eq!(why, ["regional-service-outside-vpc"]);
        }

        #[test]
        fn every_node_knows_the_part_it_stands_for() {
            let m = run("flows:\n  - user -> alb -> ecs\n  - ecs -> internet\n").0.unwrap();
            let part = |id: &str| m.nodes.iter().find(|n| n.id == id).unwrap().part.clone();
            assert_eq!([part("ecs-1a"), part("nat-1c"), part("alb"), part("igw")], ["ecs", "nat", "alb", "igw"]);
            assert!(m.nodes.iter().all(|n| n.tag.is_none()));
        }

        // Breaks when a node's area is not taken from its service, or a per-AZ copy is mixed up with a part spanning the AZs.
        #[test]
        fn every_node_has_the_area_its_service_gives() {
            use crate::model::{Area, Tier};
            let src = "flows:\n  - user -> cloudfront -> alb -> ecs(fargate) -> aurora\n  - cloudfront -> s3\n  - ecs -> internet\n  - ecs ~> cloudwatch\nset:\n  lang: ja\n";
            let m = run(src).0.unwrap();
            let at = |id: &str| {
                let n = m.nodes.iter().find(|n| n.id == id).unwrap_or_else(|| panic!("{id}"));
                (n.area, n.az)
            };
            assert_eq!(at("user"), (Area::Outside, None));
            assert_eq!(at("cloudfront"), (Area::Cloud, None));
            assert_eq!(at("igw"), (Area::VpcEdge, None));
            assert_eq!(at("alb"), (Area::Subnet(Tier::Public), None));
            assert_eq!(at("nat-1a"), (Area::Subnet(Tier::Public), Some(0)));
            assert_eq!(at("ecs-1c"), (Area::Subnet(Tier::Private), Some(1)));
            assert_eq!(at("aurora-1a"), (Area::Subnet(Tier::Private), Some(0)));
            assert_eq!(at("s3"), (Area::Region, None));
            assert_eq!(at("cloudwatch"), (Area::Region, None));
        }

        // Breaks when the VPC layout does not read `set.direction`, or takes an unknown value as a default.
        #[test]
        fn direction_is_read_in_both_layouts() {
            use crate::model::Axis;
            const B: &str = "flows:\n  - user -> alb -> ecs\n";
            let (m, d) = run(B);
            assert!(d.errors.is_empty(), "{:?}", d.errors);
            assert_eq!(m.unwrap().direction, None);
            for (v, want) in [("right", Axis::Right), ("down", Axis::Down)] {
                let (m, d) = run(&format!("{B}set:\n  direction: {v}\n"));
                assert!(d.errors.is_empty(), "{v}: {:?}", d.errors);
                assert_eq!(m.unwrap().direction, Some(want), "{v}");
            }
            for v in ["left", "Right", "up"] {
                let (m, d) = run(&format!("{B}set:\n  direction: {v}\n"));
                assert!(m.is_none(), "{v}");
                assert_eq!(d.errors.len(), 1, "{v}: {:?}", d.errors);
                let e = &d.errors[0];
                assert_eq!((e.code.as_str(), e.at.as_deref(), e.got.as_deref()), ("BAD_SETTING", Some("set.direction"), Some(v)));
                assert_eq!(e.allowed, ["down", "right"]);
                assert_eq!(d.exit_code(), 1);
            }
            let (m, d) = run(&format!("{B}set:\n  colour: red\n"));
            assert!(m.is_none());
            assert_eq!(d.errors[0].code, "UNKNOWN_SETTING");
            assert_eq!(d.errors[0].allowed, ["azs", "direction", "lang", "nat", "readers", "region"]);
        }

        // Breaks when `direction` is checked out of its place among the other settings.
        #[test]
        fn a_bad_direction_is_reported_after_lang_and_before_nat() {
            let (_, d) = run("flows:\n  - user -> alb -> ecs\n  - ecs -> internet\nset:\n  nat: none\n  direction: up\n  lang: fr\n");
            let at: Vec<_> = d.errors.iter().map(|e| e.at.as_deref().unwrap()).collect();
            assert_eq!(at, ["set.lang", "set.direction", "set.nat"]);
        }

        #[test]
        fn named_parts_never_share_an_id_with_a_copy_or_make_two_lines_alike() {
            let src = "flows:\n  - user -> lambda.1a -> lambda\n  - lambda.a-to-b -> s3\n  - lambda.a -> b\n  - lambda.a -> b.to-s3\n  - s3.x-to-y -> lambda.a-to-b\n  - lambda.a-to-s3 -> s3.x\n";
            let d = crate::def::parse(src).unwrap();
            let links: Vec<_> = d.links.iter().map(|l| (l.from.name.as_str(), l.to.name.as_str())).collect();
            assert_eq!(links, [
                ("user", "lambda.1a"), ("lambda.1a", "lambda"), ("lambda.a-to-b", "s3"), ("lambda.a", "b"),
                ("lambda.a", "b.to-s3"), ("s3.x-to-y", "lambda.a-to-b"), ("lambda.a-to-s3", "s3.x"),
            ]);
            // Every written part, and a copy per Availability Zone of every part, named or not.
            let mut ids: Vec<String> = Vec::new();
            for r in d.links.iter().flat_map(|l| [&l.from, &l.to]) {
                if !ids.contains(&r.name) {
                    ids.push(r.name.clone());
                }
                for suffix in ["1a", "1c", "1d"] {
                    let copy = copy_id(&r.name, suffix);
                    if !ids.contains(&copy) {
                        ids.push(copy);
                    }
                }
            }
            assert!(ids.contains(&"lambda.1a".to_string()) && ids.contains(&"lambda-1a".to_string()));
            assert!(ids.contains(&"lambda.1a@1a".to_string()) && ids.contains(&"lambda.a-to-b@1d".to_string()));
            let written = ids.iter().filter(|i| d.links.iter().any(|l| &l.from.name == *i || &l.to.name == *i)).count();
            let copies = ids.len() - written;
            assert_eq!((written, copies), (11, 33));
            // A line id names exactly one ordered pair of nodes, so it points at the parts it joins.
            for (from, to) in &links {
                let id = crate::ids::edge_id(from, to);
                let pairs: Vec<_> = ids.iter().flat_map(|a| ids.iter().map(move |b| (a, b)))
                    .filter(|(a, b)| a != b && crate::ids::edge_id(a, b) == id).collect();
                assert_eq!(pairs.len(), 1, "{id}");
                assert_eq!((pairs[0].0.as_str(), pairs[0].1.as_str()), (*from, *to), "{id}");
            }
            let mut lines: Vec<String> = ids.iter().flat_map(|a| ids.iter().filter(move |b| *b != a).map(move |b| crate::ids::edge_id(a, b))).collect();
            let n = lines.len();
            lines.sort();
            lines.dedup();
            assert_eq!(lines.len(), n);
        }

        #[test]
        fn notes_and_needs_follow_lang() {
            let (_, d) = run("flows:\n  - user -> alb -> ecs\n  - ecs -> s3\n  - ecs ~> cloudwatch\nset:\n  lang: ja\n");
            assert_eq!(d.holes[0].need, "ecs から s3 への経路");
            assert_eq!(d.notes, ["補助の流れ（~>）は経路を扱わず、線だけを描く。"]);
            let (_, d) = run("flows:\n  - user -> alb -> ecs\n  - ecs -> s3\nchoose:\n  route.ecs.s3: endpoint\nset:\n  lang: ja\n");
            assert_eq!(d.notes, ["VPC エンドポイントのアイコンは描かない。"]);
            let (_, d) = run("flows:\n  - user -> alb -> ecs\n  - ecs -> s3\n");
            assert_eq!(d.holes[0].need, "Route from ecs to s3");
        }
    }

    mod rds {
        use crate::def::Rel;
        use crate::diag::{DerivedKind, Diagnostics};
        use crate::model::{Area, Model, Tier};
        use crate::rules::Rules;

        fn run(src: &str) -> (Option<Model>, Diagnostics) { crate::inference::infer(&crate::def::parse(src).unwrap(), &Rules::builtin()) }
        fn passes(src: &str) -> (Model, Diagnostics) {
            let (m, d) = run(src);
            assert!(d.errors.is_empty(), "{src}: {:?}", d.errors);
            (m.unwrap_or_else(|| panic!("{src}")), d)
        }
        fn rules_of(d: &Diagnostics, t: &str) -> Vec<String> { d.derived.iter().filter(|x| x.target == t).map(|x| x.rule.clone()).collect() }
        fn spot<'m>(m: &'m Model, id: &str) -> (Area, Option<usize>, Option<&'m str>) {
            let n = m.nodes.iter().find(|n| n.id == id).unwrap_or_else(|| panic!("no node {id}"));
            (n.area, n.az, n.role.as_deref())
        }
        /// The lines into or out of the copies of one part, as (from, to, relation, label).
        fn lines_of<'m>(m: &'m Model, part: &str) -> Vec<(&'m str, &'m str, &'static str, &'m str)> {
            let of = |id: &str| m.nodes.iter().any(|n| n.id == id && n.part == part);
            let rel = |r: Rel| match r {
                Rel::Main => "main",
                Rel::Aux => "aux",
                Rel::Assoc => "assoc",
            };
            m.edges.iter().filter(|e| of(&e.from) || of(&e.to)).map(|e| (e.from.as_str(), e.to.as_str(), rel(e.rel), e.label.as_str())).collect()
        }
        const PRIVATE: Area = Area::Subnet(Tier::Private);
        const PLACE: [&str; 3] = ["db-instance-in-private", "multi-az-db-instance-by-default", "multi-az-standby-serves-no-reads"];

        // Fails if the primary and the standby are not in the first and the second zone, a third
        // zone gets a copy, or the VPC, its zones and the part lose their reasons.
        #[test]
        fn the_primary_is_in_the_first_zone_and_the_standby_in_the_second() {
            for azs in [2, 3] {
                let src = format!("flows:\n  - user -> alb -> ecs -> rds\nset:\n  azs: {azs}\n");
                let (m, d) = passes(&src);
                assert_eq!(spot(&m, "rds-1a"), (PRIVATE, Some(0), Some("primary")), "{src}");
                assert_eq!(spot(&m, "rds-1c"), (PRIVATE, Some(1), Some("standby")), "{src}");
                let copies: Vec<_> = m.nodes.iter().filter(|n| n.part == "rds").map(|n| n.id.as_str()).collect();
                assert_eq!(copies, ["rds-1a", "rds-1c"], "{src}");
                assert!(m.nodes.iter().filter(|n| n.part == "rds").all(|n| !n.added));
                assert_eq!(rules_of(&d, "rds"), PLACE, "{src}");
                assert_eq!(rules_of(&d, "subnet"), ["public-and-private-subnet-per-az"], "{src}");
                assert_eq!(d.exit_code(), 0, "{src}");
            }
            let (_, d) = passes("flows:\n  - user -> apigateway(http) -> lambda -> rds\n");
            assert_eq!(rules_of(&d, "vpc"), ["db-instance-in-vpc"]);
            assert_eq!(rules_of(&d, "az"), ["db-subnet-group-two-azs", "default-two-azs-for-database"]);
            let rules = Rules::builtin();
            for (id, kind) in [
                ("db-instance-in-vpc", DerivedKind::Constraint),
                ("db-subnet-group-two-azs", DerivedKind::Constraint),
                ("db-instance-in-private", DerivedKind::Default),
                ("multi-az-db-instance-by-default", DerivedKind::Default),
                ("multi-az-standby-serves-no-reads", DerivedKind::Constraint),
            ] {
                let r = rules.rule(id);
                assert_eq!(r.kind, kind, "{id}");
                assert!(kind == DerivedKind::Default || r.source.is_some(), "{id}");
            }
        }

        // Fails if a line from another part reaches the standby, the standby sends a line, or the
        // primary loses its replication line to the standby.
        #[test]
        fn lines_go_to_the_primary_only() {
            let src = "flows:\n  - user -> alb -> ecs -> rds\n  - alb -> ec2 -> rds\n  - rds ~> cloudwatch\nset:\n  azs: 3\n";
            let (m, _) = passes(src);
            let mut got = lines_of(&m, "rds");
            got.sort();
            let mut want = vec![
                ("ec2-1a", "rds-1a", "main", "read_write"),
                ("ec2-1c", "rds-1a", "main", "read_write"),
                ("ec2-1d", "rds-1a", "main", "read_write"),
                ("ecs-1a", "rds-1a", "main", "read_write"),
                ("ecs-1c", "rds-1a", "main", "read_write"),
                ("ecs-1d", "rds-1a", "main", "read_write"),
                ("rds-1a", "cloudwatch", "aux", "logs_metrics"),
                ("rds-1a", "rds-1c", "aux", "sync_replication"),
            ];
            want.sort();
            assert_eq!(got, want);
        }

        // Fails if the side line from the primary alone, to a part right of the VPC that only
        // parts inside the VPC reach, is not drawn: the copy that stands for a part's side lines
        // is the one nearest the right side among the copies that send the line, not among all.
        #[test]
        fn a_side_line_from_the_primary_alone_is_drawn() {
            for set in ["", "  azs: 3\n", "  direction: right\n", "  azs: 3\n  direction: right\n"] {
                for flows in ["  - user -> alb -> ecs -> rds\n  - rds ~> cloudwatch\n", "  - user -> alb -> ecs -> rds\n  - ecs ~> cloudwatch\n  - rds ~> cloudwatch\n"] {
                    let src = format!("flows:\n{flows}set:\n{set}  lang: ja\n");
                    let out = crate::compile(&src);
                    assert_eq!(out.diagnostics.exit_code(), 0, "{src}: {:?}", out.diagnostics.errors);
                    let drawio = out.drawio.unwrap();
                    assert!(drawio.contains("edge-rds-1a-to-cloudwatch"), "{src}");
                }
            }
        }

        // Fails if a function reaching RDS is not attached to the VPC in each zone, as for Aurora.
        #[test]
        fn a_function_reaching_rds_is_attached_to_the_vpc() {
            let (m, d) = passes("flows:\n  - user -> apigateway(http) -> lambda -> rds\n");
            assert_eq!(spot(&m, "lambda-1a"), (PRIVATE, Some(0), None));
            assert_eq!(spot(&m, "lambda-1c"), (PRIVATE, Some(1), None));
            assert_eq!(rules_of(&d, "lambda"), ["function-attaches-to-resource-vpc", "attached-function-per-az"]);
            let mut got = lines_of(&m, "rds");
            got.sort();
            assert_eq!(got, [
                ("lambda-1a", "rds-1a", "main", "read_write"),
                ("lambda-1c", "rds-1a", "main", "read_write"),
                ("rds-1a", "rds-1c", "aux", "sync_replication"),
            ]);
        }

        // Fails if an engine changes anything but the name, or the roles lose their words.
        #[test]
        fn an_engine_changes_only_the_name() {
            let base = "flows:\n  - user -> alb -> ecs -> RDS\nset:\n  lang: LANG\n";
            for (lang, primary, standby) in [("en", "Primary", "Standby"), ("ja", "プライマリ", "スタンバイ")] {
                let compile = |rds: &str| {
                    let out = crate::compile(&base.replace("RDS", rds).replace("LANG", lang));
                    assert_eq!(out.diagnostics.exit_code(), 0, "{rds}: {:?}", out.diagnostics.errors);
                    out.drawio.unwrap()
                };
                let plain = compile("rds");
                assert!(plain.contains(&format!("label=\"Amazon RDS&#xa;{primary}\"")), "{lang}");
                assert!(plain.contains(&format!("label=\"Amazon RDS&#xa;{standby}\"")), "{lang}");
                assert!(plain.contains("resIcon=mxgraph.aws4.rds\""), "{lang}");
                for (kind, name) in [
                    ("mysql", "Amazon RDS for MySQL"),
                    ("postgresql", "Amazon RDS for PostgreSQL"),
                    ("mariadb", "Amazon RDS for MariaDB"),
                    ("oracle", "Amazon RDS for Oracle"),
                    ("sqlserver", "Amazon RDS for SQL Server"),
                ] {
                    let drawio = compile(&format!("rds({kind})"));
                    assert!(drawio.contains(&format!("label=\"{name}&#xa;{primary}\"")), "{lang} {kind}");
                    assert!(drawio.contains(&format!("label=\"{name}&#xa;{standby}\"")), "{lang} {kind}");
                    assert!(drawio.contains("resIcon=mxgraph.aws4.rds\""), "{lang} {kind}");
                }
            }
            let (m, d) = run("flows:\n  - user -> alb -> ecs -> rds(db2)\n");
            assert!(m.is_none());
            assert_eq!(d.errors[0].code, "UNKNOWN_OPTION");
            assert_eq!(d.errors[0].allowed, ["mariadb", "mysql", "oracle", "postgresql", "sqlserver"]);
        }

        // Fails if the connections taken away from Aurora, or the ones not drawn for RDS, are accepted.
        #[test]
        fn connections_not_drawn_for_rds_stop() {
            for line in [
                "rds -> ecs",
                "rds -> ec2",
                "rds ~> s3",
                "rds -> s3",
                "rds -> cloudwatch",
                "rds -> internet",
                "rds -> secretsmanager",
                "kms -- rds",
                "rds -> aurora",
                "alb -> rds",
                "user -> rds",
            ] {
                let src = format!("flows:\n  - user -> alb -> ecs -> rds\n  - {line}\n");
                let (m, d) = run(&src);
                assert!(m.is_none(), "{src}");
                assert_eq!((d.errors[0].code.as_str(), d.errors[0].at.as_deref()), ("UNSUPPORTED", Some("flows[1]")), "{src}");
            }
        }

        // Fails if a definition with both Aurora and RDS loses the writer and readers of the one
        // or the primary and standby of the other, or the VPC reasons do not come from all three.
        #[test]
        fn aurora_and_rds_in_one_definition() {
            let (m, d) = passes("flows:\n  - user -> alb -> ecs -> aurora\n  - ecs -> rds\nset:\n  azs: 3\n");
            let roles: Vec<_> = m.nodes.iter().filter(|n| n.role.is_some()).map(|n| (n.id.as_str(), n.role.as_deref().unwrap())).collect();
            assert_eq!(roles, [("aurora-1a", "writer"), ("aurora-1c", "reader"), ("aurora-1d", "reader"), ("rds-1a", "primary"), ("rds-1c", "standby")]);
            assert_eq!(rules_of(&d, "vpc"), ["load-balancer-in-vpc", "aurora-cluster-in-vpc", "ecs-tasks-in-subnet", "db-instance-in-vpc"]);
            assert_eq!(rules_of(&d, "az"), ["alb-spans-two-azs", "aurora-subnet-group-two-azs", "subnet-in-one-az", "db-subnet-group-two-azs"]);
            assert_eq!(rules_of(&d, "aurora"), ["database-in-private", "aurora-writer-reader"]);
            assert_eq!(rules_of(&d, "rds"), PLACE);
            assert!(m.edges.iter().any(|e| e.from == "aurora-1a" && e.to == "aurora-1d" && e.label == "replication"));
            assert!(!m.edges.iter().any(|e| e.to == "rds-1c" && e.from != "rds-1a"));
        }
    }
}
