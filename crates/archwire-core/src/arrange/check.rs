//! The must-hold conditions on a finished placement.

use super::azgrid::{ROOM, VPC_FRAME};
use super::layered::{rows_too_close, CLOUD_FRAME, REGION_FRAME};
use super::{Lane, Placement};
use crate::def::Rel;
use crate::ids::edge_id;
use crate::route::{port_point, Bend, Keep, Port, Side, Track, LABEL_FIRST, LABEL_LINE};
use crate::diag::Problem;
use crate::layout::{FrameKind, Icon, Layout, Rect};
use crate::measure::{frame_name_box, name_area};
use crate::model::{Area, Axis, Model, Tier};
use crate::rules::Rules;

/// The must-hold conditions on a finished placement; empty when all hold.
pub(crate) fn check(model: &Model, rules: &Rules, placement: &Placement) -> Vec<Problem> {
    let layout = &placement.layout;
    let groups = super::group_parts(model, rules);
    let group_of = |i: usize| groups.iter().find(|g| g.members.contains(&i));
    let mut out = Vec::new();
    let ids: Vec<&str> = layout.frames.iter().map(|f| f.id.as_str()).chain(layout.icons.iter().map(|i| i.id.as_str())).collect();
    for (k, id) in ids.iter().enumerate() {
        if ids[..k].iter().filter(|x| *x == id).count() == 1 {
            out.push(failed(id, id.to_string(), "duplicate ids"));
        }
    }
    for n in &model.nodes {
        if !layout.icons.iter().any(|i| i.id == n.id) {
            out.push(failed(&n.id, n.id.clone(), "a place"));
        }
    }
    let icons = &layout.icons;
    let labels: Vec<Rect> = icons.iter().map(name_area).collect();
    for a in 0..icons.len() {
        for b in a + 1..icons.len() {
            let (ia, ib, la, lb) = (icons[a].rect, icons[b].rect, labels[a], labels[b]);
            if overlaps(ia, ib) || overlaps(la, lb) || overlaps(la, ib) || overlaps(ia, lb) {
                out.push(failed(&icons[a].id, format!("{} and {}", icons[a].id, icons[b].id), "overlapping"));
            }
        }
    }
    let frame = |id: &str| layout.frames.iter().find(|f| f.id == id).map(|f| f.rect);
    for (i, label) in icons.iter().zip(&labels) {
        let Some(parent) = &i.parent else { continue };
        if !frame(parent).is_some_and(|f| inside(f, i.rect) && inside(f, *label)) {
            out.push(failed(&i.id, i.id.clone(), "leaving its frame"));
        }
    }
    for f in &layout.frames {
        let Some(parent) = &f.parent else { continue };
        if !frame(parent).is_some_and(|p| inside(p, f.rect)) {
            out.push(failed(&f.id, f.id.clone(), "leaving its frame"));
        }
    }
    // The frame a part sits in is the one the model gives it: inside the VPC, the subnet of its
    // tier in its zone, and the VPC itself for the entry gateway and for parts spanning the zones.
    for (k, n) in model.nodes.iter().enumerate() {
        let want = match (n.area, n.az) {
            (Area::Outside, _) => None,
            (Area::Cloud, _) => Some(CLOUD_FRAME.to_string()),
            (Area::Region, _) if group_of(k).is_some() => group_of(k).map(|g| g.frame.clone()),
            (Area::Region, _) => Some(REGION_FRAME.to_string()),
            (Area::VpcEdge, _) | (Area::Subnet(_), None) => Some(VPC_FRAME.to_string()),
            (Area::Subnet(tier), Some(k)) => Some(subnet_id(model, tier, k)),
        };
        if let Some(i) = icons.iter().find(|i| i.id == n.id) {
            if i.parent != want {
                out.push(failed(&i.id, i.id.clone(), "leaving its frame"));
            }
        }
    }
    // A part outside the VPC keeps its icon and name out of the VPC's frame: the router cannot
    // lead lines round a part standing over the VPC's own parts and lines.
    if let Some(vpc) = frame(VPC_FRAME) {
        for n in model.nodes.iter().filter(|n| !matches!(n.area, Area::VpcEdge | Area::Subnet(_))) {
            if let Some((i, label)) = icons.iter().zip(&labels).find(|(i, _)| i.id == n.id) {
                if overlaps(i.rect, vpc) || overlaps(*label, vpc) {
                    out.push(failed(&i.id, i.id.clone(), "staying out of the VPC's frame"));
                }
            }
        }
    }
    // A group frame keeps out of the VPC's frame, and a part outside the group keeps its icon and
    // name out of the group's frame, so the frame holds the group's parts alone.
    for g in &groups {
        let Some(rect) = frame(&g.frame) else {
            out.push(failed(&g.frame, g.frame.clone(), "a frame for the parts of its group"));
            continue;
        };
        if frame(VPC_FRAME).is_some_and(|vpc| overlaps(rect, vpc)) {
            out.push(failed(&g.frame, g.frame.clone(), "staying out of the VPC's frame"));
        }
        for (_, n) in model.nodes.iter().enumerate().filter(|(k, _)| !g.members.contains(k)) {
            if let Some((i, label)) = icons.iter().zip(&labels).find(|(i, _)| i.id == n.id) {
                if overlaps(i.rect, rect) || overlaps(*label, rect) {
                    out.push(failed(&i.id, format!("{} and {}", i.id, g.frame), "staying out of the group's frame"));
                }
            }
        }
    }
    // Parts in one column, in one frame, stay at least a row apart.
    for a in 0..icons.len() {
        for b in a + 1..icons.len() {
            let (ia, ib) = (&icons[a], &icons[b]);
            if rows_too_close(ia, ib) {
                out.push(failed(&ia.id, format!("{} and {}", ia.id, ib.id), "keeping rows apart"));
            }
        }
    }
    // No part or name lies over a frame's name, a zone's and a subnet's too.
    for f in &layout.frames {
        let name = frame_name_box(f);
        for (i, label) in icons.iter().zip(&labels) {
            if overlaps(i.rect, name) || overlaps(*label, name) {
                out.push(failed(&i.id, format!("{} and {}", i.id, f.id), "overlapping"));
            }
        }
    }
    out.extend(zones_kept(model, layout));
    out.extend(lanes_kept(model, placement));
    out.extend(gates_kept(model, placement));
    out.extend(along_the_axis(model, placement, &groups));
    out
}

/// The id of the subnet frame of a tier in zone `k`: `pub-1a`, `pri-1c`.
fn subnet_id(model: &Model, tier: Tier, k: usize) -> String {
    let zone = &model.azs[k];
    let prefix = match tier {
        Tier::Public => "pub",
        Tier::Private => "pri",
    };
    format!("{prefix}-{}", &zone[zone.len() - 2..])
}

fn zone_id(model: &Model, k: usize) -> String {
    let zone = &model.azs[k];
    format!("az-{}", &zone[zone.len() - 2..])
}

/// Inside a VPC: a part's copies at one height and one place in their zones, the zones of one
/// size, and a subnet tier drawn in every zone when it has parts, in none when it has none.
fn zones_kept(model: &Model, layout: &Layout) -> Vec<Problem> {
    let mut out = Vec::new();
    let frame = |id: &str| layout.frames.iter().find(|f| f.id == id).map(|f| f.rect);
    let icon = |id: &str| layout.icons.iter().find(|i| i.id == id);
    let mut parts: Vec<&str> = Vec::new();
    for n in model.nodes.iter().filter(|n| n.az.is_some()) {
        if !parts.contains(&n.part.as_str()) {
            parts.push(&n.part);
        }
    }
    for part in parts {
        let mut first: Option<(&str, (i32, i32))> = None;
        for n in model.nodes.iter().filter(|n| n.part == part) {
            let (Some(k), Some(i)) = (n.az, icon(&n.id)) else { continue };
            let Some(z) = frame(&zone_id(model, k)) else { continue };
            let at = (i.rect.y, i.rect.x - z.x);
            match first {
                None => first = Some((&n.id, at)),
                Some((one, there)) if there != at => out.push(failed(&n.id, format!("{one} and {}", n.id), "keeping its copies level")),
                Some(_) => {}
            }
        }
    }
    let zones: Vec<&crate::layout::Frame> = layout.frames.iter().filter(|f| f.kind == FrameKind::Az).collect();
    if let Some(one) = zones.first() {
        for z in zones.iter().filter(|z| (z.rect.w, z.rect.h) != (one.rect.w, one.rect.h)) {
            out.push(failed(&z.id, format!("{} and {}", one.id, z.id), "zones of one size"));
        }
    }
    if !zones.is_empty() {
        for (tier, kind) in [(Tier::Public, FrameKind::PublicSubnet), (Tier::Private, FrameKind::PrivateSubnet)] {
            let has_parts = model.nodes.iter().any(|n| n.area == Area::Subnet(tier));
            for k in 0..model.azs.len() {
                let id = subnet_id(model, tier, k);
                if has_parts && frame(&id).is_none() {
                    out.push(failed(&id, id.clone(), "a frame for the parts in its tier"));
                }
            }
            if !has_parts {
                for f in layout.frames.iter().filter(|f| f.kind == kind) {
                    out.push(failed(&f.id, f.id.clone(), "parts in its tier"));
                }
            }
        }
    }
    out
}

/// Each drawn line's track in a band lies in the band and keeps room from the others.
fn lanes_kept(model: &Model, placement: &Placement) -> Vec<Problem> {
    let mut out = Vec::new();
    let line = |e: usize| edge_id(&model.edges[e].from, &model.edges[e].to);
    for lane in &placement.lanes {
        for (k, &(e, at)) in lane.tracks.iter().enumerate() {
            if at < lane.lo || lane.hi < at {
                out.push(failed(&line(e), line(e), "its track inside its band"));
            }
            for &(o, other) in &lane.tracks[k + 1..] {
                if (at - other).abs() < ROOM {
                    out.push(failed(&line(e), format!("{} and {}", line(e), line(o)), "room in its band"));
                }
            }
        }
    }
    out
}

/// Where a line meets the side of its icon, below the name on the bottom side, as the router puts it.
fn port_of(i: &Icon, side: Side, pos: u8) -> (i32, i32) {
    let offset = if side == Side::Bottom { LABEL_FIRST + LABEL_LINE * (i.lines as i32 - 1) } else { 0 };
    port_point(i.rect, Port { side, pos, offset })
}

/// A crossing line's gate lies on a side of its frame, and the line crosses the side there at a
/// right angle: the stretch of its inner part next to the gate runs straight away from the side.
fn gates_kept(model: &Model, placement: &Placement) -> Vec<Problem> {
    let layout = &placement.layout;
    let mut out = Vec::new();
    for c in &placement.crossings {
        let e = &model.edges[c.edge];
        let line = edge_id(&e.from, &e.to);
        let Some(f) = layout.frames.iter().find(|f| f.id == c.frame).map(|f| f.rect) else {
            out.push(failed(&line, line.clone(), "its gate on the side of a frame"));
            continue;
        };
        let (gx, gy) = c.through.gate;
        let on_x = (gx == f.x || gx == f.x + f.w) && f.y < gy && gy < f.y + f.h;
        let on_y = (gy == f.y || gy == f.y + f.h) && f.x < gx && gx < f.x + f.w;
        if on_x == on_y {
            out.push(failed(&line, line.clone(), &format!("its gate on the side of {}", c.frame)));
            continue;
        }
        let t = &c.through;
        let end = if t.inner_is_start { &e.from } else { &e.to };
        let next = if t.inner_is_start { t.inner.last() } else { t.inner.first() };
        let next = match (next, layout.icons.iter().find(|i| i.id == *end)) {
            (Some(&p), _) => p,
            (None, Some(i)) => port_of(i, c.inner_side, c.inner_pos),
            (None, None) => continue,
        };
        // Straight away from the side, and into the frame.
        let square = if on_x { next.1 == gy && next.0 != gx } else { next.0 == gx && next.1 != gy };
        let inward = match (on_x, gx == f.x, gy == f.y) {
            (true, true, _) => next.0 > gx,
            (true, false, _) => next.0 < gx,
            (false, _, true) => next.1 > gy,
            (false, _, false) => next.1 < gy,
        };
        let square = square && inward;
        if !square {
            out.push(failed(&line, line.clone(), &format!("crossing the side at its gate on {}", c.frame)));
        }
    }
    out
}

/// A main line runs along its axis: from left to right when lines run right, from top to bottom
/// when they run down. The VPC stands as one part among the parts outside it, so an end inside
/// it is taken where the VPC's frame starts. Lines with both ends inside are laid out by the
/// VPC's own arrangement and left out. A part joined to the VPC's parts alone sits right of the
/// VPC, level with a row inside it, so it starts past the VPC's frame along either axis and its
/// lines need no exception.
///
/// A main line between a part in a group and a part outside it does not rank them, so it may run
/// back along the axis and is left out. Such a line into or out of the VPC must instead reach
/// round to the group: the group's frame lies past the VPC across the main axis (right of it when
/// lines run down, below it when they run right), and the line crosses the VPC's side at a gate
/// on its right side, the side the router leads it from toward the frame. A line to a part
/// outside the VPC needs no more: no part outside the group lies in its frame.
fn along_the_axis(model: &Model, placement: &Placement, groups: &[super::GroupParts]) -> Vec<Problem> {
    let layout = &placement.layout;
    let index = |id: &str| model.nodes.iter().position(|n| n.id == id);
    let inside = |i: usize| matches!(model.nodes[i].area, Area::VpcEdge | Area::Subnet(_));
    let vpc = layout.frames.iter().find(|f| f.id == VPC_FRAME).map(|f| f.rect);
    let group_of = |i: usize| groups.iter().find(|g| g.members.contains(&i));
    let mut out = Vec::new();
    for pl in &placement.lines {
        let e = &model.edges[pl.edge];
        let (Some(f), Some(t)) = (index(&e.from), index(&e.to)) else { continue };
        if e.rel != Rel::Main || (inside(f) && inside(t)) {
            continue;
        }
        if group_of(f).map(|g| &g.frame) != group_of(t).map(|g| &g.frame) {
            let g = group_of(f).or(group_of(t)).expect("one end is in a group");
            if inside(f) || inside(t) {
                let line = edge_id(&e.from, &e.to);
                let frame = layout.frames.iter().find(|x| x.id == g.frame).map(|x| x.rect);
                let past = match (vpc, frame, pl.axis) {
                    (Some(v), Some(r), Axis::Down) => r.x >= v.x + v.w,
                    (Some(v), Some(r), Axis::Right) => r.y >= v.y + v.h,
                    _ => false,
                };
                let gate = placement.crossings.iter().find(|c| c.edge == pl.edge).map(|c| c.through.gate);
                let right_side = matches!((vpc, gate), (Some(v), Some((gx, _))) if gx == v.x + v.w);
                if !past || !right_side {
                    out.push(failed(&line, line.clone(), "running round the VPC to its group"));
                }
            }
            continue;
        }
        let place = |i: usize| if inside(i) { vpc } else { layout.icons.iter().find(|ic| ic.id == model.nodes[i].id).map(|ic| ic.rect) };
        let (Some(a), Some(b)) = (place(f), place(t)) else { continue };
        let ahead = match pl.axis {
            Axis::Right => a.x < b.x,
            Axis::Down => a.y < b.y,
        };
        if !ahead {
            let line = edge_id(&e.from, &e.to);
            out.push(failed(&line, line.clone(), "running along the axis"));
        }
    }
    out
}

/// The ends a drawn line's draft fixes keep a spot of their own: no two of them sit at one
/// position on one side of one part. Only the drafts of the lines drawn (`drawn`, the
/// representatives of the gathered lines) count; the router never draws the others.
pub(crate) fn fixed_ends_apart(model: &Model, placement: &Placement, drawn: &[usize]) -> Vec<Problem> {
    let mut spots: Vec<((String, Side, u8), Vec<String>)> = Vec::new();
    for pl in placement.lines.iter().filter(|pl| drawn.contains(&pl.edge)) {
        let (exit, entry) = pl.fixed();
        let ends = [exit.map(|p| (pl.from.clone(), pl.exit, p)), entry.map(|p| (pl.to.clone(), pl.entry, p))];
        let e = &model.edges[pl.edge];
        for spot in ends.into_iter().flatten() {
            match spots.iter_mut().find(|(s, _)| *s == spot) {
                Some((_, lines)) => lines.push(edge_id(&e.from, &e.to)),
                None => spots.push((spot, vec![edge_id(&e.from, &e.to)])),
            }
        }
    }
    spots
        .into_iter()
        .filter(|(_, lines)| lines.len() > 1)
        .map(|((part, _, _), lines)| failed(&lines[0], lines.join(" and "), &format!("a spot of their own on a side of {part}")))
        .collect()
}

/// A drawn line whose draft runs along a band keeps a track there: the stretch is in its
/// `tracks` and its band holds it. `bands` are the bands as laid out, before the tracks of the
/// lines not drawn are taken off. A line drawn that was not expected to be shows up here.
/// `needs` are the lines the layout decided run along a band, apart from the tracks it gave
/// out: each of them that is drawn has a track in its draft and in a band, so a band left out
/// altogether shows up too.
pub(crate) fn bands_kept(model: &Model, placement: &Placement, bands: &[Lane], drawn: &[usize], needs: &[usize]) -> Vec<Problem> {
    let mut out = Vec::new();
    for &e in needs.iter().filter(|e| drawn.contains(e)) {
        let pl = placement.lines.iter().find(|pl| pl.edge == e);
        let kept = pl.is_some_and(|pl| !pl.tracks.is_empty() && pl.tracks.iter().all(|t| placement.lanes.iter().any(|l| l.tracks.contains(&(e, t.at)))));
        if !kept {
            let line = edge_id(&model.edges[e].from, &model.edges[e].to);
            out.push(failed(&line, line.clone(), "a band to run along"));
        }
    }
    for pl in placement.lines.iter().filter(|pl| drawn.contains(&pl.edge)) {
        let points: Vec<(i32, i32)> = match &pl.keep {
            Keep::Whole => match &pl.bend {
                Bend::Points(v) => v.clone(),
                _ => Vec::new(),
            },
            Keep::Inner(t) if t.inner_is_start => t.inner.iter().copied().chain([t.gate]).collect(),
            Keep::Inner(t) => [t.gate].into_iter().chain(t.inner.iter().copied()).collect(),
            Keep::Free => Vec::new(),
        };
        for s in points.windows(2).filter(|s| s[0].1 == s[1].1 && s[0].0 != s[1].0) {
            let (from, to, at) = (s[0].0.min(s[1].0), s[0].0.max(s[1].0), s[0].1);
            if !bands.iter().any(|b| b.horizontal && b.lo <= at && at <= b.hi && from < b.to && b.from < to) {
                continue;
            }
            let in_plan = pl.tracks.contains(&Track { horizontal: true, from, to, at });
            let in_band = placement.lanes.iter().any(|l| l.tracks.contains(&(pl.edge, at)));
            if !(in_plan && in_band) {
                let e = &model.edges[pl.edge];
                let line = edge_id(&e.from, &e.to);
                out.push(failed(&line, line.clone(), "a track in its band"));
            }
        }
    }
    out
}

pub(super) fn failed(at: &str, got: String, what: &str) -> Problem {
    let message = format!("archwire could not lay out {got} without {what}; this is a bug in archwire, please report the definition");
    Problem { code: "LAYOUT_FAILED".into(), at: Some(at.into()), got: Some(got), allowed: Vec::new(), rule: None, message }
}

pub(super) fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

fn inside(outer: Rect, inner: Rect) -> bool {
    inner.x >= outer.x && inner.y >= outer.y && inner.x + inner.w <= outer.x + outer.w && inner.y + inner.h <= outer.y + outer.h
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::layered::tests::{placed, TARGET};
    use crate::layout::{Icon, Layout};
    use crate::model::Axis;

    /// The target layout, with `change` applied to it by hand.
    fn broken(change: impl Fn(&mut Layout)) -> Vec<Problem> {
        let (m, p) = placed(TARGET);
        let mut l = p.layout.clone();
        change(&mut l);
        check(&m, &Rules::builtin(), &Placement { layout: l, ..p })
    }
    fn icon_mut<'a>(l: &'a mut Layout, id: &str) -> &'a mut Icon {
        l.icons.iter_mut().find(|i| i.id == id).unwrap()
    }
    fn check_layout(m: &Model, p: &Placement, l: Layout) -> Vec<Problem> {
        check(m, &Rules::builtin(), &Placement { layout: l, ..p.clone() })
    }

    /// A layout with a VPC: the web example running down, and its representative lines.
    fn with_a_vpc() -> (Model, Placement, Vec<usize>) {
        let (m, p) = web_along(Axis::Down);
        let reps = crate::lines::gather(&m, &p.layout, &crate::rules::Rules::builtin()).0.iter().map(|l| l.rep).collect();
        (m, p, reps)
    }
    /// The lines the inside of the web example's VPC, running down, needs a band for.
    fn needs_of(m: &Model) -> Vec<usize> {
        let inside: Vec<usize> = (0..m.nodes.len()).filter(|&i| matches!(m.nodes[i].area, Area::VpcEdge | Area::Subnet(_))).collect();
        super::super::azgrid::lay_vpc(m, &crate::rules::Rules::builtin(), &inside, Axis::Down).unwrap_or_else(|e| panic!("{e:?}")).needs
    }

    // Fails if a band the layout never made goes unnoticed: a drawn line needing one is passed
    // over when neither its draft nor the bands hold its track.
    #[test]
    fn check_finds_a_band_left_out() {
        let (m, p, reps) = with_a_vpc();
        let needs = needs_of(&m);
        assert!(!needs.is_empty());
        assert_eq!(bands_kept(&m, &p, &p.lanes, &reps, &needs), Vec::new());
        // Drop one band whole, as if it had never been made, and the tracks its lines had in it.
        let gone = p.lanes[0].clone();
        let mut left = p.clone();
        left.lanes.retain(|l| *l != gone);
        for pl in left.lines.iter_mut().filter(|pl| gone.tracks.iter().any(|t| t.0 == pl.edge)) {
            pl.tracks.clear();
        }
        let got = bands_kept(&m, &left, &left.lanes, &reps, &needs);
        let (e, _) = gone.tracks[0];
        let id = edge_id(&m.edges[e].from, &m.edges[e].to);
        assert!(got.iter().any(|x| x.at.as_deref() == Some(id.as_str()) && x.message.contains("a band to run along")), "{got:?}");
    }
    // Fails if the check lets two drawn lines keep their fixed ends at one spot of one side of a
    // part, or names the wrong lines.
    #[test]
    fn fixed_ends_on_one_spot_fail_the_check() {
        let (m, p, reps) = with_a_vpc();
        assert_eq!(fixed_ends_apart(&m, &p, &reps), Vec::new());
        let k = |from: &str, to: &str| m.edges.iter().position(|e| e.from == from && e.to == to).unwrap();
        let (gate, other) = (k("igw", "alb"), k("alb", "ecs-1a"));
        assert!(reps.contains(&gate) && reps.contains(&other));
        let at = p.lines.iter().find(|l| l.edge == gate).unwrap().clone();
        assert_eq!(at.fixed().0, Some(50));
        let mut moved = p.clone();
        let pl = moved.lines.iter_mut().find(|l| l.edge == other).unwrap();
        assert_eq!(pl.keep, Keep::Whole);
        (pl.from, pl.exit, pl.exit_pos) = (at.from.clone(), at.exit, at.exit_pos);
        let got = fixed_ends_apart(&m, &moved, &reps);
        assert_eq!(got.len(), 1, "{got:?}");
        let message = &got[0].message;
        assert!(message.contains("edge-igw-to-alb and edge-alb-to-ecs-1a") || message.contains("edge-alb-to-ecs-1a and edge-igw-to-alb"), "{message}");
        assert!(message.contains("a side of igw"), "{message}");
    }

    /// The web example with two zones, laid out along `axis`.
    fn web_along(axis: Axis) -> (Model, Placement) {
        let r = crate::rules::Rules::builtin();
        let src = include_str!("../../../../tests/cases/web-2az-ja/def.yaml");
        let m = crate::inference::infer(&crate::def::parse(src).unwrap(), &r).0.unwrap();
        let p = super::super::arrange(&m, &r, axis).unwrap();
        (m, p)
    }
    /// The smallest model mixing Lambda in the VPC with parts outside it: no public tier.
    fn mix() -> (Model, Placement) {
        let m = super::super::azgrid::tests::smallest_mix("lambda");
        let p = super::super::arrange(&m, &crate::rules::Rules::builtin(), Axis::Down).unwrap();
        (m, p)
    }
    fn frame_rect(p: &Placement, id: &str) -> Rect {
        p.layout.frames.iter().find(|f| f.id == id).unwrap_or_else(|| panic!("no frame {id}")).rect
    }
    /// The web example running down, with `change` applied to its placement by hand.
    fn web_broken(change: impl Fn(&mut Placement)) -> Vec<Problem> {
        let (m, mut p) = web_along(Axis::Down);
        assert_eq!(check(&m, &Rules::builtin(), &p), Vec::new());
        change(&mut p);
        check(&m, &Rules::builtin(), &p)
    }
    fn says(got: &[Problem], at: &str, what: &str) -> bool {
        got.iter().any(|e| e.code == "LAYOUT_FAILED" && e.at.as_deref() == Some(at) && e.message.contains(what))
    }

    // Fails if the check does not see one copy of a part at another height than the others.
    #[test]
    fn check_finds_a_copy_out_of_its_zone_row() {
        let got = web_broken(|p| icon_mut(&mut p.layout, "ecs-1c").rect.y += 10);
        assert!(got.iter().any(|e| e.code == "LAYOUT_FAILED" && e.got.as_deref().is_some_and(|g| g.contains("ecs-1a") && g.contains("ecs-1c"))), "{got:?}");
        assert!(got.iter().any(|e| e.message.contains("its copies level")), "{got:?}");
    }

    // Fails if the check does not see zones of different sizes.
    #[test]
    fn check_finds_zones_of_different_sizes() {
        let got = web_broken(|p| p.layout.frames.iter_mut().find(|f| f.id == "az-1c").unwrap().rect.w -= 10);
        assert!(says(&got, "az-1c", "zones of one size"), "{got:?}");
    }

    // Fails if the check does not see a subnet frame with nothing in its tier.
    #[test]
    fn check_finds_an_empty_subnet_frame() {
        let (m, mut p) = mix();
        assert_eq!(check(&m, &Rules::builtin(), &p), Vec::new());
        let (az, pri) = (frame_rect(&p, "az-1a"), frame_rect(&p, "pri-1a"));
        // Below the private subnet, inside the zone: clear of every icon and name.
        let rect = Rect { x: pri.x, y: pri.y + pri.h + 2, w: pri.w, h: az.y + az.h - (pri.y + pri.h) - 4 };
        p.layout.frames.push(crate::layout::Frame { id: "pub-1a".into(), kind: crate::layout::FrameKind::PublicSubnet, label: "Public".into(), rect, parent: Some("az-1a".into()) });
        let got = check(&m, &Rules::builtin(), &p);
        assert!(says(&got, "pub-1a", "parts in its tier"), "{got:?}");
    }

    // Fails if the check does not compare the subnet a part sits in with its tier and zone inside the VPC.
    #[test]
    fn check_finds_a_part_in_the_wrong_subnet() {
        let got = web_broken(|p| {
            let sub = frame_rect(p, "pub-1a");
            let i = icon_mut(&mut p.layout, "ecs-1a");
            i.parent = Some("pub-1a".into());
            i.rect.x = sub.x + 80;
            i.rect.y = sub.y + 40;
            assert!(inside(sub, i.rect) && inside(sub, name_area(i)), "{sub:?} {i:?}");
        });
        assert!(says(&got, "ecs-1a", "leaving its frame"), "{got:?}");
    }

    // Fails if the check does not see a part over the name of a zone's frame.
    #[test]
    fn check_finds_a_name_over_a_zone_name() {
        let got = web_broken(|p| {
            let az = frame_rect(p, "az-1a");
            let i = icon_mut(&mut p.layout, "ecs-1a");
            i.rect.x = az.x + 2;
            i.rect.y = az.y + 2;
        });
        assert!(got.iter().any(|e| e.code == "LAYOUT_FAILED" && e.got.as_deref().is_some_and(|g| g.contains("az-1a"))), "{got:?}");
    }

    // Fails if the check does not see a part outside the VPC whose icon comes into the VPC's frame.
    #[test]
    fn check_finds_a_part_outside_the_vpc_over_its_frame() {
        let got = web_broken(|p| {
            let vpc = frame_rect(p, VPC_FRAME);
            let i = icon_mut(&mut p.layout, "s3");
            assert!(i.rect.x >= vpc.x + vpc.w, "{i:?} {vpc:?}");
            i.rect.x = vpc.x + vpc.w - 30;
        });
        assert!(says(&got, "s3", "staying out of the VPC's frame"), "{got:?}");
    }

    // Fails if the check does not see two lines on one height in a band.
    #[test]
    fn check_finds_two_tracks_too_close() {
        let got = web_broken(|p| {
            let lane = p.lanes.iter_mut().find(|l| l.tracks.len() >= 2).expect("a band with two tracks");
            lane.tracks[1].1 = lane.tracks[0].1;
        });
        assert!(got.iter().any(|e| e.code == "LAYOUT_FAILED" && e.message.contains("room in its band")), "{got:?}");
    }

    // Fails if the check does not see a gate off the side of its frame.
    #[test]
    fn check_finds_a_gate_off_its_side() {
        let got = web_broken(|p| {
            let v = frame_rect(p, "vpc");
            let gate = &mut p.crossings[0].through.gate;
            if gate.0 == v.x || gate.0 == v.x + v.w {
                gate.0 += if gate.0 == v.x { 10 } else { -10 };
            } else {
                gate.1 += if gate.1 == v.y { 10 } else { -10 };
            }
        });
        assert!(got.iter().any(|e| e.code == "LAYOUT_FAILED" && e.message.contains("its gate on the side")), "{got:?}");
    }

    // Fails if the check does not see a line running along the side of its frame at its gate.
    #[test]
    fn check_finds_a_line_running_along_the_side_at_its_gate() {
        let got = web_broken(|p| {
            let v = frame_rect(p, "vpc");
            let t = &mut p.crossings[0].through;
            let (gx, gy) = t.gate;
            let along = if gx == v.x || gx == v.x + v.w { (gx, gy + 20) } else { (gx + 20, gy) };
            if t.inner_is_start {
                t.inner.push(along);
            } else {
                t.inner.insert(0, along);
            }
        });
        assert!(got.iter().any(|e| e.code == "LAYOUT_FAILED" && e.message.contains("crossing the side at its gate")), "{got:?}");
    }

    // Fails if the check does not see a main line outside the VPC running against the axis.
    #[test]
    fn check_finds_a_main_line_against_the_axis() {
        let (m, mut p) = web_along(Axis::Right);
        assert_eq!(check(&m, &Rules::builtin(), &p), Vec::new());
        let (u, c) = (p.layout.rect("user").x, p.layout.rect("cloudfront").x);
        icon_mut(&mut p.layout, "user").rect.x = c;
        icon_mut(&mut p.layout, "cloudfront").rect.x = u;
        let got = check(&m, &Rules::builtin(), &p);
        assert!(says(&got, "edge-user-to-cloudfront", "running along the axis"), "{got:?}");
    }

    // Fails if a main line crossing into the VPC is passed over when its outside end comes after
    // the VPC along the axis: the VPC stands as one part there.
    #[test]
    fn check_finds_a_line_into_the_vpc_against_the_axis() {
        let m = super::super::azgrid::tests::smallest_mix("lambda");
        let mut p = super::super::arrange(&m, &crate::rules::Rules::builtin(), Axis::Right).unwrap();
        assert_eq!(check(&m, &Rules::builtin(), &p), Vec::new());
        // API Gateway moved past the VPC's far side, so the VPC comes first along the axis.
        let v = frame_rect(&p, "vpc");
        icon_mut(&mut p.layout, "apigateway").rect.x = v.x + v.w + 10;
        let got = check(&m, &Rules::builtin(), &p);
        assert!(says(&got, "edge-apigateway-to-lambda-1a", "running along the axis"), "{got:?}");
    }

    // Fails if a band the layout needs goes unnoticed when the drawn line's draft is gone too.
    #[test]
    fn check_finds_a_band_left_out_with_its_draft() {
        let (m, p, reps) = with_a_vpc();
        let needs = needs_of(&m);
        let gone = p.lanes[0].clone();
        let (e, _) = gone.tracks[0];
        let mut left = p.clone();
        left.lanes.retain(|l| *l != gone);
        left.lines.retain(|pl| pl.edge != e);
        let got = bands_kept(&m, &left, &left.lanes, &reps, &needs);
        let id = edge_id(&m.edges[e].from, &m.edges[e].to);
        assert!(got.iter().any(|x| x.at.as_deref() == Some(id.as_str()) && x.message.contains("a band to run along")), "{got:?}");
    }

    // Fails if a gate is taken as crossed at a right angle when the point next to it lies
    // outside the frame, on the line through the gate.
    #[test]
    fn check_finds_a_line_coming_back_through_its_gate() {
        let got = web_broken(|p| {
            let v = frame_rect(p, "vpc");
            let t = &mut p.crossings[0].through;
            let (gx, gy) = t.gate;
            // Straight out from the side the gate is on, 20 beyond the frame.
            let outward = if gx == v.x {
                (gx - 20, gy)
            } else if gx == v.x + v.w {
                (gx + 20, gy)
            } else if gy == v.y {
                (gx, gy - 20)
            } else {
                (gx, gy + 20)
            };
            if t.inner_is_start {
                t.inner.push(outward);
            } else {
                t.inner.insert(0, outward);
            }
        });
        assert!(got.iter().any(|e| e.code == "LAYOUT_FAILED" && e.message.contains("crossing the side at its gate")), "{got:?}");
    }

    // Fails if a drawn line that runs along a band is not found when its draft or its band has lost its track.
    #[test]
    fn check_finds_a_drawn_line_without_its_track() {
        let (m, p, reps) = with_a_vpc();
        assert_eq!(bands_kept(&m, &p, &p.lanes, &reps, &[]), Vec::new());
        let k = p.lines.iter().position(|l| !l.tracks.is_empty() && reps.contains(&l.edge)).expect("a drawn line on a track");
        let e = &m.edges[p.lines[k].edge];
        let id = edge_id(&e.from, &e.to);
        let mut draft = p.clone();
        draft.lines[k].tracks.clear();
        let got = bands_kept(&m, &draft, &p.lanes, &reps, &[]);
        assert!(got.iter().any(|x| x.at.as_deref() == Some(id.as_str()) && x.message.contains("a track in its band")), "{got:?}");
        let mut band = p.clone();
        band.lanes.iter_mut().for_each(|l| l.tracks.retain(|t| t.0 != p.lines[k].edge));
        let got = bands_kept(&m, &band, &p.lanes, &reps, &[]);
        assert!(got.iter().any(|x| x.at.as_deref() == Some(id.as_str())), "{got:?}");
    }

    #[test]
    fn check_finds_overlapping_icons() {
        let got = broken(|l| {
            let to = l.rect("apigateway");
            icon_mut(l, "lambda").rect = to;
        });
        assert!(got.iter().all(|e| e.code == "LAYOUT_FAILED"), "{got:?}");
        assert!(got.iter().any(|e| e.got.as_deref() == Some("apigateway and lambda")), "{got:?}");
    }

    #[test]
    fn check_finds_a_name_over_another() {
        let got = broken(|l| {
            let gw = l.rect("apigateway");
            icon_mut(l, "lambda").rect.x = gw.x + 70;
            icon_mut(l, "lambda").rect.y = gw.y;
        });
        assert!(!got.is_empty() && got.iter().all(|e| e.code == "LAYOUT_FAILED"), "{got:?}");
        assert!(got.iter().any(|e| e.message.contains("without overlapping")), "{got:?}");
    }

    #[test]
    fn check_finds_a_part_outside_its_frame() {
        let got = broken(|l| {
            let f = l.rect("region");
            icon_mut(l, "dynamodb").rect.x = f.x + f.w + 10;
        });
        assert!(got.iter().any(|e| e.code == "LAYOUT_FAILED" && e.message.contains("leaving its frame") && e.at.as_deref() == Some("dynamodb")), "{got:?}");
    }

    #[test]
    fn check_finds_a_missing_part() {
        let got = broken(|l| l.icons.retain(|i| i.id != "cloudwatch"));
        assert_eq!(got.len(), 1, "{got:?}");
        let e = &got[0];
        assert_eq!((e.code.as_str(), e.at.as_deref(), e.got.as_deref()), ("LAYOUT_FAILED", Some("cloudwatch"), Some("cloudwatch")));
        assert_eq!(e.message, "archwire could not lay out cloudwatch without a place; this is a bug in archwire, please report the definition");
    }

    #[test]
    fn check_finds_parts_too_close_in_a_column() {
        let (m, p) = placed("flows:\n  - user -> apigateway(http) -> lambda.a\n  - apigateway -> lambda.b\n");
        let mut l = p.layout.clone();
        let a = l.rect("lambda.a");
        icon_mut(&mut l, "lambda.b").rect.y = a.y + 110;
        let got = check_layout(&m, &p, l);
        assert!(got.iter().any(|e| e.got.as_deref() == Some("lambda.a and lambda.b") && e.message.contains("without keeping rows apart")), "{got:?}");
    }

    #[test]
    fn check_finds_a_part_over_a_frame_name() {
        let (m, p) = placed("flows:\n  - user -> apigateway(http)\n");
        let mut l = p.layout.clone();
        let f = l.rect("region");
        icon_mut(&mut l, "apigateway").rect = Rect { x: f.x + 5, y: f.y + 2, w: 60, h: 60 };
        let got = check_layout(&m, &p, l);
        assert!(got.iter().any(|e| e.got.as_deref() == Some("apigateway and region") && e.message.contains("without overlapping")), "{got:?}");
    }

    #[test]
    fn check_finds_a_part_in_a_frame_the_model_does_not_give_it() {
        let got = broken(|l| icon_mut(l, "dynamodb").parent = Some("aws-cloud".into()));
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!((got[0].at.as_deref(), got[0].message.contains("leaving its frame")), (Some("dynamodb"), true));
    }

    #[test]
    fn check_finds_duplicate_ids() {
        let got = broken(|l| {
            let mut copy = l.icons[0].clone();
            copy.rect.y += 1000;
            copy.id = "region".into();
            l.icons.push(copy);
        });
        assert!(got.iter().any(|e| e.message.contains("without duplicate ids") && e.got.as_deref() == Some("region")), "{got:?}");
    }
}
