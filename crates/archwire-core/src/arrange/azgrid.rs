//! The inside of a VPC: the Availability Zones side by side, the subnet tiers from top to bottom
//! in each, and the drafts of the lines inside the VPC and of the inner part of the lines that
//! cross its sides.
//!
//! The inside is laid out the same whichever way the outside runs; only the side the entry
//! gateway sits on follows the outside axis. Every distance comes from the parts' icons and names,
//! the frames' names and how many lines share a band, with the named values below as the least.
//! Four steps: the places of the parts across (columns), the lines and where they meet their
//! parts' sides, the places down (rows and bands, sized by the lines that run in them), and the
//! points of every line. Ties go to model order.

use std::collections::{BTreeMap, VecDeque};

use super::layered::ROW_STEP;
use super::check::failed;
use super::{Crossing, Lane};
use crate::diag::Problem;
use crate::ids::edge_id;
use crate::def::Rel;
use crate::layout::{icon, Frame, FrameKind, Icon, Layout, Rect};
use crate::lines::{gather, label_parts, Line};
use crate::measure::{frame_name_box, name_area, wire_label_area};
use crate::model::{Area, Axis, Model, Tier};
use crate::path::{grow, hits};
use crate::route::{port_point, Bend, Keep, LinePlan, Port, Side, Through, Track, LABEL_FIRST, LABEL_LINE};
use crate::rules::Rules;

type Pt = (i32, i32);

const ICON: i32 = 60;
pub(super) const VPC_FRAME: &str = "vpc";
const VPC_NAME: &str = "VPC";
/// From the VPC frame's sides to the zones, and from the zones to its bottom.
const VPC_SIDE: i32 = 30;
const VPC_TAIL: i32 = 20;
/// The least gap between two zones.
pub(super) const AZ_GAP: i32 = 20;
/// From a zone's top to its first subnet or band, past the zone's name, and from its last subnet to its bottom.
const AZ_HEAD: i32 = 30;
const AZ_TAIL: i32 = 15;
/// A subnet sits this far inside its zone on the left and right.
const SUB_INSET: i32 = 20;
/// From a subnet's top to its first icons, past the subnet's name and the lines coming in; from
/// its last names or band to its bottom; the least gap between two subnets; a subnet with nothing in it.
const SUB_HEAD: i32 = 50;
const SUB_TAIL: i32 = 20;
const SUB_GAP: i32 = 20;
const EMPTY_SUB: i32 = 60;
/// Names stay this far inside their subnet's sides.
pub(super) const PAD: i32 = 20;
/// A line keeps this far from icons, names and frame names, and from the lines beside it.
pub(super) const ROOM: i32 = 8;
/// The distance between two tracks in a band: a line's label and some room.
pub(super) const TRACK_STEP: i32 = 25;
/// The distance between two tracks, and from a track to the band's sides, in a band where the
/// layout keeps no room for a label: room, and the line's own width. The router may still put a
/// label on such a track; its last check reports a label it cannot keep clear.
pub(super) const TRACK_EDGE: i32 = ROOM + 2;
/// The least distance between the tops of two rows in a subnet, and from a band's last track to the row below.
const ROW_MIN: i32 = 210;
const ENTRY_ROOM: i32 = 50;
/// From the names of a row above the zones to what comes next.
const ROW_GAP: i32 = 40;
/// The least distance between the centres of two columns in a zone.
const COL_MIN: i32 = 200;
const NAME_ROOM: i32 = 20;
/// The least distance a public part (a NAT gateway) sits right of a zone's first column.
pub(super) const NAT_SHIFT: i32 = 120;
/// Lines running right: from the entry gateway's column to the zones.
const IGW_GAP: i32 = 40;
const FRAME_ROOM: i32 = 20;
/// How many times the widths are widened to keep lines clear before the layout is taken as it is.
const TRIES: usize = 1000;

/// The inside of one VPC, in the VPC frame's own coordinates.
pub(crate) struct Placed {
    pub w: i32,
    pub h: i32,
    pub icons: Vec<Icon>,
    /// The VPC frame first, then each zone's frame and its subnet frames.
    pub frames: Vec<Frame>,
    /// One draft per semantic edge with both ends inside, kept whole and running down.
    pub inside: Vec<LinePlan>,
    /// One per semantic edge that crosses the VPC frame's side.
    pub crossing: Vec<Crossing>,
    pub lanes: Vec<Lane>,
    /// The semantic edges whose drawn line runs along a band, decided apart from the tracks
    /// given out: a line that bends once or runs straight is not among them.
    pub needs: Vec<usize>,
}

/// What a part inside the VPC is to the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// On the side traffic from outside comes in by: the Internet Gateway.
    Entry,
    /// In a subnet tier, spanning the zones: a load balancer.
    Span,
    /// One copy per zone in the public tier: a NAT gateway.
    Public,
    /// One copy per zone in the private tier.
    Private,
}

/// A part of the definition inside the VPC: its copies, one per zone, or its one node.
struct Group {
    part: String,
    place: Place,
    /// Indexes into `Model.nodes`, in model order.
    nodes: Vec<usize>,
    /// The row in the private tier, and the column in its row or tier.
    row: usize,
    col: usize,
    /// Half the width its icon and name take, and how far below the icon's top its name ends.
    half: i32,
    name: i32,
}

/// How a line runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Straight between two sides facing each other; both ends at one position.
    Direct,
    /// Out of one side, along a track, into the facing side of the other end: down or up.
    Track,
    /// Between two parts of one row: down from one, along a track below the row, up into the other.
    Below,
    /// From a part to the NAT gateway of its zone: two forms to choose from.
    NatIn,
    /// From a NAT gateway to the entry gateway.
    NatOut,
    /// Out of the top or bottom, one corner, into a side.
    Elbow,
    /// From outside, through a gate straight onto the end.
    InGate,
    /// From outside, through a gate on the left side (or, running down, on the top above a gap
    /// between the zones and down that gap) and along a track of the band above the tier.
    InTrack,
    /// To outside, out of the right side straight to a gate on the VPC's right side.
    Out,
    /// To outside, down to a track below the row, then right to a gate on the VPC's right side.
    OutTrack,
    /// To outside from a part spanning the zones whose row holds public copies right of it: down
    /// to a track of the band above the private tier, then right to a gate on the VPC's right side.
    OutFan,
    /// From a part to a public copy in another zone: out of the side facing that zone, to the gap
    /// between the zones, up to a track of the band above the private tier, along it, and up
    /// into the copy.
    NatAcross,
    /// From the entry gateway to a part spanning the zones beside the first one, which the entry
    /// gateway's straight line goes to: out of the entry gateway's side facing the way the lines
    /// run, beside the straight line, along a track of a band, into the middle of the part's top.
    /// Running down the band lies between the two rows; running right the line rises to the band
    /// above them.
    Beside,
}

/// A band kept for lines: above the zones for the NAT gateways' lines and the entry gateway's
/// lines to the parts spanning the zones beside the first when lines run right; between the entry
/// gateway's row and the row of the parts spanning the zones for those lines when lines run down;
/// above the private tier, and below each private row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Band {
    Nat,
    Split,
    Fan,
    Below(usize),
}

/// One semantic edge with an end inside the VPC.
#[derive(Debug, Clone)]
struct Run {
    edge: usize,
    from: usize,
    to: usize,
    kind: Kind,
    exit: Side,
    entry: Side,
    /// Drawn after lines are gathered: the representative of its line.
    drawn: bool,
    /// The position both ends of a straight line keep.
    pin: Option<u8>,
    exit_pos: u8,
    entry_pos: u8,
    band: Option<Band>,
    /// The track's number in its band, from the top.
    track: Option<usize>,
    /// Laid out from its end inside to its end outside, the other way from the semantic edge: the
    /// line of a part attached to a part spanning the zones, run as a side line out of that part.
    flipped: bool,
}

/// A set of spots on the sides of parts: a shared gap (1, zone, column, row) or one side (0, node, side, 0).
type Slot = (usize, usize, usize, u8);
/// One line's end at a side: its order along the side, its edge, its index in the runs, whether it is the exit.
type End = (i64, usize, usize, bool);

/// The places across: in VPC coordinates, the zones' left sides follow from `left`, `w` and `gap`;
/// the columns are from a zone's left side.
#[derive(Debug, Clone)]
struct Across {
    left: i32,
    w: i32,
    gap: i32,
    cols: Vec<i32>,
    pubs: Vec<i32>,
    spans: Vec<i32>,
    entry: i32,
    vpc_w: i32,
    /// What the zones were widened by and the columns moved right by.
    extra: i32,
    shift: i32,
}

impl Across {
    fn az_x(&self, k: usize) -> i32 {
        self.left + k as i32 * (self.w + self.gap)
    }
}

/// The places down, in VPC coordinates.
#[derive(Debug, Clone, Default)]
struct Down {
    nat_top: i32,
    /// Where the band between the entry gateway's row and the row of the parts spanning the zones starts.
    split_top: i32,
    entry_y: i32,
    span_y: i32,
    az_top: i32,
    public: Option<(i32, i32)>,
    pub_row: i32,
    fan: (i32, i32),
    private: Option<(i32, i32)>,
    rows: Vec<i32>,
    below: Vec<i32>,
    az_bottom: i32,
    h: i32,
}

/// Something that does not keep clear across: a line (its id) or a part, what it comes too near
/// (a part's or a frame's id), how much further from it it has to be, and what for.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Clash {
    what: String,
    against: String,
    short: i32,
    room: &'static str,
}

/// What has to change for the lines to keep clear: wider zones, a wider gap between them, or the
/// columns moved right in their zones.
enum Fix {
    Wider,
    Gap,
    Shift,
}

struct Grid<'a> {
    model: &'a Model,
    rules: &'a Rules,
    axis: Axis,
    boundary: bool,
    groups: Vec<Group>,
    /// The group of each model node inside the VPC.
    group_of: Vec<Option<usize>>,
    public: bool,
    private: bool,
    rows: usize,
    /// Half the width of each private column.
    col_half: Vec<i32>,
    names_right: i32,
    /// Whether the columns keep clear of the zone's and the subnets' names: a line comes down into
    /// the first private column from above, past the names (from the public tier, a part spanning
    /// the zones, or outside). Else the columns sit in the middle of their zone, widened for the
    /// labels of the lines between private parts.
    clear_names: bool,
    entry_half: i32,
    reps: Vec<usize>,
    /// The model nodes in a group frame.
    grouped: Vec<usize>,
}

/// The inside of the VPC, or LAYOUT_FAILED naming a line that no widening keeps clear of a part
/// or a frame's name it passes.
pub(crate) fn lay_vpc(model: &Model, rules: &Rules, parts: &[usize], axis: Axis) -> Result<Placed, Vec<Problem>> {
    let g = Grid::new(model, rules, parts, axis);
    // Across: widen until the lines that pass a part or a frame's name keep clear of it. A widening
    // that leaves the same line exactly as close to the same thing does not move them apart, so
    // widening cannot clear it; nor can it when the tries run out.
    let (mut extra, mut gap, mut shift) = (0, AZ_GAP, 0);
    let mut across = g.across(extra, gap, shift);
    let mut runs = g.runs(&across);
    let mut last: Option<Clash> = None;
    let mut tries = 0;
    while let Some((fix, clash)) = g.conflict(&across, &runs) {
        let stuck = last.as_ref().is_some_and(|l| l.what == clash.what && l.against == clash.against && clash.short == l.short);
        if stuck || tries == TRIES {
            return Err(vec![failed(&clash.what, format!("{} and {}", clash.what, clash.against), clash.room)]);
        }
        match fix {
            Fix::Wider => extra += 2,
            Fix::Gap => gap += 2,
            Fix::Shift => shift += 2,
        }
        last = Some(clash);
        tries += 1;
        #[cfg(test)]
        WIDENED.fetch_max(tries, std::sync::atomic::Ordering::Relaxed);
        across = g.across(extra, gap, shift);
        runs = g.runs(&across);
    }
    let down = g.down(&runs);
    Ok(g.finish(&across, &down, runs))
}

/// The most widenings any layout took, for the tests to see how far from the limit they stay.
#[cfg(test)]
pub(super) static WIDENED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl<'a> Grid<'a> {
    fn new(model: &'a Model, rules: &'a Rules, parts: &[usize], axis: Axis) -> Grid<'a> {
        let mut groups: Vec<Group> = Vec::new();
        let mut group_of = vec![None; model.nodes.len()];
        for &i in parts {
            let n = &model.nodes[i];
            let place = match (n.area, n.az) {
                (Area::VpcEdge, _) => Place::Entry,
                (Area::Subnet(_), None) => Place::Span,
                (Area::Subnet(Tier::Public), Some(_)) => Place::Public,
                (Area::Subnet(Tier::Private), Some(_)) => Place::Private,
                _ => continue,
            };
            let key = if n.az.is_some() { n.part.clone() } else { n.id.clone() };
            let probe = probe(model, rules, i);
            let (half, name) = ((name_area(&probe).w + 1) / 2, bottom(name_area(&probe)));
            let at = match groups.iter().position(|g| g.part == key && g.place == place && n.az.is_some()) {
                Some(at) => at,
                None => {
                    groups.push(Group { part: key, place, nodes: Vec::new(), row: 0, col: 0, half: ICON / 2, name: ICON });
                    groups.len() - 1
                }
            };
            let g = &mut groups[at];
            g.nodes.push(i);
            g.half = g.half.max(half);
            g.name = g.name.max(name);
            group_of[i] = Some(at);
        }
        let public = groups.iter().any(|g| g.nodes.iter().any(|&i| model.nodes[i].area == Area::Subnet(Tier::Public)));
        let private = groups.iter().any(|g| g.nodes.iter().any(|&i| model.nodes[i].area == Area::Subnet(Tier::Private)));

        // Rows of the private tier: the longest path of main lines between private parts. A part
        // a main line comes into from elsewhere takes the first row; a line back to a part reached
        // earlier from the users does not count.
        let order = reach_order(model);
        let first = |g: &Group| g.nodes.iter().map(|&i| order[i]).min().unwrap_or(usize::MAX);
        let index = |id: &str| model.nodes.iter().position(|n| n.id == id);
        let private_of = |i: usize| group_of[i].filter(|&k| groups[k].place == Place::Private);
        let mut entries = vec![false; groups.len()];
        let mut links: Vec<(usize, usize)> = Vec::new();
        for e in model.edges.iter().filter(|e| e.rel == Rel::Main) {
            let (Some(a), Some(b)) = (index(&e.from), index(&e.to)) else { continue };
            match (private_of(a), private_of(b)) {
                (None, Some(gb)) => entries[gb] = true,
                (Some(ga), Some(gb)) if ga != gb => links.push((ga, gb)),
                _ => {}
            }
        }
        links.retain(|&(a, b)| !entries[b] && first(&groups[b]) > first(&groups[a]));
        let mut row = vec![0usize; groups.len()];
        for _ in 0..groups.len() {
            for &(a, b) in &links {
                row[b] = row[b].max(row[a] + 1);
            }
        }
        let rows = groups.iter().enumerate().filter(|(_, g)| g.place == Place::Private).map(|(k, _)| row[k] + 1).max().unwrap_or(0);
        let mut col_half: Vec<i32> = Vec::new();
        for r in 0..rows {
            let in_row = groups.iter_mut().enumerate().filter(|(k, g)| g.place == Place::Private && row[*k] == r);
            for (c, (_, g)) in in_row.enumerate() {
                g.row = r;
                g.col = c;
                if col_half.len() <= c {
                    col_half.push(ICON / 2);
                }
                col_half[c] = col_half[c].max(g.half);
            }
        }
        for place in [Place::Public, Place::Span] {
            for (c, g) in groups.iter_mut().filter(|g| g.place == place).enumerate() {
                g.col = c;
            }
        }

        // The widest name a line coming down into the first column passes.
        let frame_w = |kind: FrameKind, label: String| frame_name_box(&Frame { id: String::new(), kind, label, rect: Rect { x: 0, y: 0, w: 0, h: 0 }, parent: None }).w;
        let mut names_right = model.azs.iter().map(|a| frame_w(FrameKind::Az, a.clone())).max().unwrap_or(0);
        if public {
            names_right = names_right.max(SUB_INSET + frame_w(FrameKind::PublicSubnet, rules.text("public_subnet", model.lang)));
        }
        if private {
            names_right = names_right.max(SUB_INSET + frame_w(FrameKind::PrivateSubnet, rules.text("private_subnet", model.lang)));
        }
        let entry_half = groups.iter().filter(|g| g.place == Place::Entry).map(|g| g.half).max().unwrap_or(ICON / 2);
        let place_of = |id: &str| index(id).and_then(|i| group_of[i]).map(|k| groups[k].place);
        let clear_names = public
            || groups.iter().any(|g| matches!(g.place, Place::Entry | Place::Span))
            || model.edges.iter().any(|e| place_of(&e.from).is_none() && place_of(&e.to) == Some(Place::Private));
        // With two zones, one part spanning them sits on the boundary between the zones; two or
        // more take the row above the zones, as with three zones.
        let boundary = model.azs.len() == 2 && groups.iter().filter(|g| g.place == Place::Span).count() == 1;
        let grouped: Vec<usize> = super::group_parts(model, rules).into_iter().flat_map(|g| g.members).collect();
        let mut g = Grid { model, rules, axis, boundary, groups, group_of, public, private, rows, col_half, names_right, clear_names, entry_half, reps: Vec::new(), grouped };
        let lines = g.drawn_inside();
        g.reps = lines.iter().map(|l| l.rep).collect();
        if !g.clear_names {
            g.widen_for_labels_beside(&lines);
        }
        g
    }

    /// Widens each private column, on both sides alike, by the room the labels of the lines
    /// between private parts take: a line between parts of two rows, or one leaving a part down
    /// into the band below its row, carries its label beside it, on the right or the left; a line
    /// straight across to the next zone, above it. Only for columns that keep no room clear of
    /// the names, where that room no longer holds them.
    fn widen_for_labels_beside(&mut self, lines: &[Line]) {
        let mut wide: Vec<(usize, i32)> = Vec::new();
        for l in lines {
            let e = &self.model.edges[l.rep];
            let (f, t) = (self.index(&e.from), self.index(&e.to));
            if self.place(f) != Some(Place::Private) || self.place(t) != Some(Place::Private) {
                continue;
            }
            let (gf, gt) = (self.group(f), self.group(t));
            let text = label_parts(l, self.model, self.rules).join(" ");
            if text.is_empty() {
                continue;
            }
            // Straight across to the same column of the next zone, the label sits above the line,
            // between the two parts: it keeps clear of the frame sides beside the part it reaches
            // when the room left of that part holds it.
            let reach = if gf.row == gt.row && self.az(f).abs_diff(self.az(t)) == 1 && gf.col == gt.col && !self.between(f, t) {
                ICON / 2 + wire_label_area(&text, (0, 0), true, false).w
            } else {
                let (right, left) = (wire_label_area(&text, (0, 0), false, false), wire_label_area(&text, (0, 0), false, true));
                ICON / 2 + (right.x + right.w).max(-left.x)
            };
            wide.push((gf.col, reach));
            wide.push((gt.col, reach));
        }
        for (c, reach) in wide {
            self.col_half[c] = self.col_half[c].max(reach);
        }
    }

    fn zones(&self) -> usize {
        self.model.azs.len().max(1)
    }
    fn place(&self, i: usize) -> Option<Place> {
        self.group_of[i].map(|k| self.groups[k].place)
    }
    fn group(&self, i: usize) -> &Group {
        &self.groups[self.group_of[i].expect("a part inside the VPC")]
    }
    fn az(&self, i: usize) -> usize {
        self.model.nodes[i].az.unwrap_or(0)
    }
    fn spans(&self) -> impl Iterator<Item = &Group> {
        self.groups.iter().filter(|g| g.place == Place::Span)
    }
    /// Whether the parts spanning the zones stand over one zone's columns and move with them: with
    /// an odd number of zones over the middle one, and with two or more of them over the zone right
    /// of the middle; else the one part sits on the boundary between the zones.
    fn over_a_zone(&self) -> bool {
        self.zones() % 2 == 1 || self.spans().count() > 1
    }
    /// Whether the parts spanning the zones get a row of their own above them.
    fn above(&self) -> bool {
        self.spans().next().is_some() && !self.boundary
    }
    fn index(&self, id: &str) -> usize {
        self.model.nodes.iter().position(|n| n.id == id).expect("edge ends are nodes")
    }

    /// The lines drawn once the edges are gathered, each drawn as one of its edges. Which copy
    /// stands for a merged line inside the VPC follows from the zones alone, so a rough layout of
    /// the inside is enough to tell.
    fn drawn_inside(&self) -> Vec<Line> {
        let mut icons = Vec::new();
        for (k, g) in self.groups.iter().enumerate() {
            for &i in &g.nodes {
                let (x, y) = (self.az(i) as i32 * 1000 + g.col as i32 * 200, k as i32 * 300);
                icons.push(probe_at(self.model, self.rules, i, Rect { x, y, w: ICON, h: ICON }));
            }
        }
        let layout = Layout { frames: Vec::new(), icons };
        gather(self.model, &layout, self.rules).0
    }

    fn across(&self, extra: i32, gap: i32, shift: i32) -> Across {
        let n = self.zones() as i32;
        let pubs_g: Vec<&Group> = self.groups.iter().filter(|g| g.place == Place::Public).collect();
        let span_g: Vec<&Group> = self.spans().collect();
        // How far right of the first one each part spanning the zones sits.
        let mut span_off = Vec::new();
        for (k, s) in span_g.iter().enumerate() {
            span_off.push(if k == 0 { 0 } else { span_off[k - 1] + COL_MIN.max(span_g[k - 1].half + s.half + NAME_ROOM) });
        }
        // A public part keeps as far right of every part spanning the zones as of the zone's first
        // column, those parts taken as standing from that column on: its line up to the entry
        // gateway passes them.
        let clear_of_spans = span_g.iter().zip(&span_off).map(|(g, off)| off + NAT_SHIFT.max(g.half + ROOM + 1)).max().unwrap_or(0);
        let c0_half = self.col_half.first().copied().unwrap_or(ICON / 2);
        let clear_of_names = if self.clear_names { self.names_right + ROOM + 1 } else { 0 };
        let col0 = (SUB_INSET + PAD + c0_half).max(clear_of_names) + shift;
        let mut pubs: Vec<i32> = Vec::new();
        for (k, p) in pubs_g.iter().enumerate() {
            let at = match k {
                0 => col0 + NAT_SHIFT.max(p.half + ROOM + 1).max(clear_of_spans),
                _ => pubs[k - 1] + COL_MIN.max(pubs_g[k - 1].half + p.half + NAME_ROOM),
            };
            pubs.push(at);
        }
        let mut cols = vec![col0];
        for j in 1..self.col_half.len() {
            let mut at = cols[j - 1] + COL_MIN.max(self.col_half[j - 1] + self.col_half[j] + NAME_ROOM);
            if j == 1 {
                if let (Some(&last), Some(p)) = (pubs.last(), pubs_g.last()) {
                    at = at.max(last + p.half.max(self.col_half[1]) + ROOM + 1);
                }
            }
            cols.push(at);
        }
        let mut right = cols
            .iter()
            .zip(self.col_half.iter().chain(std::iter::repeat(&(ICON / 2))))
            .map(|(c, h)| c + h)
            .chain(pubs.iter().zip(&pubs_g).map(|(c, p)| c + p.half))
            .max()
            .unwrap_or(col0 + ICON / 2);
        // A zone the names make wider than its columns, its columns not keeping clear of them,
        // holds its columns in the middle: half of what the names add on each side.
        if !self.clear_names {
            let spare = (self.names_right + PAD) - (right + PAD + SUB_INSET);
            if spare > 1 {
                for c in cols.iter_mut() {
                    *c += spare / 2;
                }
                right += spare / 2;
            }
        }
        // Two or more parts spanning the zones stand in a row over the zone they start over,
        // which holds them all.
        let span_room = match (span_g.last(), span_off.last()) {
            (Some(g), Some(off)) if span_g.len() > 1 => col0 + off + g.half + PAD + SUB_INSET,
            _ => 0,
        };
        let w = (right + PAD + SUB_INSET).max(self.names_right + PAD).max(span_room) + extra;
        let has_entry = self.groups.iter().any(|g| g.place == Place::Entry);
        let left = if self.axis == Axis::Right && has_entry { FRAME_ROOM + 2 * self.entry_half + IGW_GAP } else { VPC_SIDE };
        let mut a = Across { left, w, gap, cols, pubs, spans: Vec::new(), entry: 0, vpc_w: 0, extra, shift };
        let zones_end = a.az_x(n as usize - 1) + w;
        let base = if self.over_a_zone() { a.az_x(n as usize / 2) + a.cols[0] } else { a.az_x(n as usize / 2) - gap / 2 };
        a.spans = span_off.iter().map(|off| base + off).collect();
        a.entry = match (self.axis, a.spans.first()) {
            (Axis::Right, _) => FRAME_ROOM + self.entry_half,
            (Axis::Down, Some(&s)) => s,
            (Axis::Down, None) => (left + zones_end) / 2,
        };
        let vpc_name = frame_name_box(&Frame { id: String::new(), kind: FrameKind::Vpc, label: VPC_NAME.into(), rect: Rect { x: 0, y: 0, w: 0, h: 0 }, parent: None }).w;
        a.vpc_w = (zones_end + VPC_SIDE)
            .max(span_g.iter().zip(&a.spans).map(|(g, x)| x + g.half + PAD).max().unwrap_or(0))
            .max(vpc_name + FRAME_ROOM);
        a
    }

    /// The centre of a part across, in VPC coordinates.
    fn cx(&self, a: &Across, i: usize) -> i32 {
        let g = self.group(i);
        match g.place {
            Place::Entry => a.entry,
            Place::Span => a.spans[g.col],
            Place::Public => a.az_x(self.az(i)) + a.pubs[g.col],
            Place::Private => a.az_x(self.az(i)) + a.cols[g.col],
        }
    }

    /// Top to bottom: the entry gateway's row when lines run down, the row above the zones, the
    /// public tier, the private rows.
    fn level(&self, i: usize) -> usize {
        let g = self.group(i);
        match g.place {
            Place::Entry if self.axis == Axis::Down => 0,
            Place::Entry => 1,
            Place::Span if self.boundary => 2,
            Place::Span => 1,
            Place::Public => 3,
            Place::Private => 4 + g.row,
        }
    }

    /// Whether a straight line out of the right side of `i`, along its row, would pass another part.
    fn blocked(&self, i: usize) -> bool {
        let g = self.group(i);
        let (k, at) = (self.az(i), (self.az(i), g.col));
        self.groups.iter().filter(|o| o.place == g.place && o.row == g.row).flat_map(|o| o.nodes.iter().map(move |&j| (j, o.col))).any(|(j, c)| {
            let z = self.az(j);
            j != i && (z > k || (z == k && c > at.1))
        })
    }

    /// Every semantic edge with an end inside, with the way it runs and its sides; the positions
    /// on the sides are shared out among the drawn lines.
    fn runs(&self, a: &Across) -> Vec<Run> {
        let m = self.model;
        let mut out = Vec::new();
        for (edge, e) in m.edges.iter().enumerate() {
            let (mut f, mut t) = (self.index(&e.from), self.index(&e.to));
            let (mut pf, mut pt) = (self.place(f), self.place(t));
            if pf.is_none() && pt.is_none() {
                continue;
            }
            // A part outside attached to a part spanning the zones: its line is laid out from that part
            // out, as a side line out of it would be. So is a main line from a part in a group frame
            // into a private part: the frame stands past the VPC's right side, so the line comes in
            // there, as a line out to it would leave.
            let from_group = e.rel == Rel::Main && pf.is_none() && pt == Some(Place::Private) && self.grouped.contains(&f);
            let flipped = (e.rel == Rel::Assoc && pf.is_none() && pt == Some(Place::Span)) || from_group;
            if flipped {
                (f, t, pf, pt) = (t, f, pt, pf);
            }
            let mut r = Run { edge, from: f, to: t, kind: Kind::Elbow, exit: Side::Bottom, entry: Side::Top, drawn: true, pin: None, exit_pos: 50, entry_pos: 50, band: None, track: None, flipped };
            let side_to = |from: usize, to: usize| if self.cx(a, to) >= self.cx(a, from) { (Side::Right, Side::Left) } else { (Side::Left, Side::Right) };
            match (pf, pt) {
                (Some(x), Some(y)) => {
                    r.drawn = self.reps.contains(&edge);
                    let same_col = self.az(f) == self.az(t) && self.group(f).col == self.group(t).col;
                    match (x, y) {
                        // The entry gateway stands in line with the first part spanning the zones, in
                        // the order the definition first names them; the others sit right of it.
                        (Place::Entry, Place::Span) if self.group(t).col == 0 => {
                            (r.exit, r.entry) = if self.axis == Axis::Down { (Side::Bottom, Side::Top) } else { (Side::Right, Side::Left) };
                            r.kind = Kind::Direct;
                            r.pin = Some(50);
                        }
                        (Place::Entry, Place::Span) => {
                            r.kind = Kind::Beside;
                            (r.exit, r.entry, r.band) = match self.axis {
                                Axis::Down => (Side::Bottom, Side::Top, Some(Band::Split)),
                                Axis::Right => (Side::Right, Side::Top, Some(Band::Nat)),
                            };
                        }
                        (Place::Span, Place::Private) if self.cx(a, f) == self.cx(a, t) => {
                            r.kind = Kind::Direct;
                            r.pin = Some(50);
                        }
                        (Place::Span, Place::Private) => {
                            r.kind = Kind::Track;
                            r.band = Some(Band::Fan);
                        }
                        // A part of the same row standing between the part and its zone's NAT
                        // gateway would be under the line along the row: the line rises to a
                        // track of the band above the private tier instead, as from another zone.
                        (Place::Private, Place::Public) if self.az(f) == self.az(t) && self.row_part_under(a, f, t) => {
                            (r.kind, r.exit, r.entry, r.band) = (Kind::Track, Side::Top, Side::Bottom, Some(Band::Fan));
                        }
                        (Place::Private, Place::Public) if self.az(f) == self.az(t) => {
                            (r.kind, r.exit, r.entry) = (Kind::NatIn, side_to(f, t).0, Side::Bottom);
                        }
                        (Place::Private, Place::Public) if !self.beside_toward(f, t) => {
                            (r.kind, r.exit, r.entry, r.band) = (Kind::NatAcross, side_to(f, t).0, Side::Bottom, Some(Band::Fan));
                        }
                        (Place::Private, Place::Public) => {
                            (r.kind, r.exit, r.entry, r.band) = (Kind::Track, Side::Top, Side::Bottom, Some(Band::Fan));
                        }
                        (Place::Public, Place::Entry) => {
                            r.kind = Kind::NatOut;
                            r.exit = Side::Top;
                            if self.axis == Axis::Down {
                                r.entry = if self.cx(a, f) < a.entry { Side::Left } else { Side::Right };
                            } else {
                                r.entry = Side::Top;
                                r.band = Some(Band::Nat);
                            }
                        }
                        (Place::Private, Place::Private) => {
                            let (rf, rt) = (self.group(f).row, self.group(t).row);
                            if rf != rt {
                                let down = rf < rt;
                                (r.exit, r.entry) = if down { (Side::Bottom, Side::Top) } else { (Side::Top, Side::Bottom) };
                                if same_col && !self.in_column_between(f, t) {
                                    r.kind = Kind::Direct;
                                } else {
                                    r.kind = Kind::Track;
                                    r.band = Some(Band::Below(rf.min(rt)));
                                }
                            } else if self.az(f).abs_diff(self.az(t)) == 1 && self.group(f).col == self.group(t).col && !self.between(f, t) {
                                r.kind = Kind::Direct;
                                r.pin = Some(50);
                                (r.exit, r.entry) = side_to(f, t);
                            } else {
                                (r.kind, r.exit, r.entry, r.band) = (Kind::Below, Side::Bottom, Side::Bottom, Some(Band::Below(rf)));
                            }
                        }
                        _ => {
                            let (lf, lt) = (self.level(f), self.level(t));
                            r.exit = if lf <= lt { Side::Bottom } else { Side::Top };
                            r.entry = side_to(f, t).1;
                        }
                    }
                }
                (None, Some(y)) => {
                    r.kind = Kind::InGate;
                    r.entry = if self.axis == Axis::Down { Side::Top } else { Side::Left };
                    if y == Place::Private {
                        r.entry = Side::Top;
                        // Running right, the line comes in by the left side along the band above
                        // the private tier; running down, it comes straight down onto the copy,
                        // unless a part above the zones stands in the way and moves with the copy
                        // as the zones widen, and then down the gap beside the copy's zone and
                        // along the same band.
                        if self.axis == Axis::Right || self.in_the_way_however_wide(a, t) {
                            (r.kind, r.band) = (Kind::InTrack, Some(Band::Fan));
                        }
                    }
                }
                (Some(x), None) => {
                    r.kind = Kind::Out;
                    r.exit = Side::Right;
                    if m.nodes[f].az.is_some() && super::layered::only_inside(m, t) {
                        // A part joined to the VPC alone sits right of it, so of the copies of a
                        // part that send this line, the one nearest the right side stands for them.
                        let sends = |j: usize| m.edges.iter().any(|o| o.from == m.nodes[j].id && o.to == e.to && o.rel == e.rel);
                        r.drawn = self.group(f).nodes.iter().all(|&j| self.az(j) <= self.az(f) || !sends(j));
                    }
                    if x == Place::Private && r.drawn && self.blocked(f) {
                        (r.kind, r.exit, r.band) = (Kind::OutTrack, Side::Bottom, Some(Band::Below(self.group(f).row)));
                    }
                    let span_right = self.private && self.spans().any(|g| a.spans[g.col] > self.cx(a, f));
                    if x == Place::Span && (span_right || self.shares_row() && self.public_right_of(a, f)) {
                        (r.kind, r.exit, r.band) = (Kind::OutFan, Side::Bottom, Some(Band::Fan));
                    }
                }
                (None, None) => unreachable!("skipped above"),
            }
            out.push(r);
        }
        self.pin_straight(a, &mut out);
        self.share_out(a, &mut out);
        self.spread_beside(a, &mut out);
        self.number_tracks(a, &mut out);
        out
    }

    /// The lines to the parts spanning the zones beside the first leave the entry gateway on the
    /// side of its straight line they turn toward (right of it running down, above it running
    /// right), the line to the part furthest away furthest out, at even steps between the middle
    /// and the side's end.
    fn spread_beside(&self, a: &Across, runs: &mut [Run]) {
        let mut beside: Vec<(i32, usize)> = runs.iter().enumerate().filter(|(_, r)| r.kind == Kind::Beside).map(|(k, r)| ((self.cx(a, r.to) - self.cx(a, r.from)).abs(), k)).collect();
        beside.sort();
        let n = beside.len() as i32;
        let toward = if self.axis == Axis::Down { 1 } else { -1 };
        for (rank, &(_, k)) in beside.iter().enumerate() {
            runs[k].exit_pos = (50 + toward * 50 * (rank as i32 + 1) / (n + 1)) as u8;
        }
    }

    /// Whether the parts spanning the zones sit in the public tier's row of copies: on the
    /// boundary between the zones, unless the entry gateway's line comes into them from the side,
    /// where it would run along that row.
    fn shares_row(&self) -> bool {
        // The entry gateway's line into a spanning part comes in from the side when lines run right.
        let into_span = self.model.edges.iter().any(|e| self.place(self.index(&e.from)) == Some(Place::Entry) && self.place(self.index(&e.to)) == Some(Place::Span));
        let from_side = self.axis == Axis::Right && into_span;
        self.spans().next().is_some() && !self.above() && self.groups.iter().any(|g| g.place == Place::Public) && !from_side
    }

    /// The parts a line coming down from the VPC's top passes before the zones, when lines run
    /// down: the parts spanning the zones and the entry gateway, each as its centre across, half
    /// its width and its id.
    fn items_above(&self, a: &Across) -> Vec<(i32, i32, String)> {
        let id = |i: usize| self.model.nodes[i].id.clone();
        let mut items: Vec<(i32, i32, String)> = self.spans().zip(&a.spans).map(|(g, &x)| (x, g.half, id(g.nodes[0]))).collect();
        if self.axis == Axis::Down {
            if let Some(g) = self.groups.iter().find(|g| g.place == Place::Entry) {
                items.push((a.entry, self.entry_half, id(g.nodes[0])));
            }
        }
        items
    }

    /// The first part above the zones a line coming straight down at `x` would pass, with how
    /// much further from it the line has to be.
    fn above_the_zones(&self, a: &Across, x: i32) -> Option<(String, i32)> {
        self.items_above(a).into_iter().map(|(c, h, it)| (it, h + ROOM - (x - c).abs())).find(|&(_, short)| short > 0)
    }

    /// Whether a line coming straight down onto `t` passes a part above the zones exactly as
    /// close with the zones widened: no widening then keeps it clear.
    fn in_the_way_however_wide(&self, a: &Across, t: usize) -> bool {
        let wider = self.across(a.extra + 2, a.gap, a.shift);
        match (self.above_the_zones(a, self.cx(a, t)), self.above_the_zones(&wider, self.cx(&wider, t))) {
            (Some(now), Some(then)) => now == then,
            _ => false,
        }
    }

    /// Where a line from outside along the band above the private tier comes in across: the VPC's
    /// left side when lines run right; when they run down, the middle of the gap left of the
    /// zone of the copy it comes into.
    fn gate_x(&self, a: &Across, r: &Run) -> i32 {
        match self.axis {
            Axis::Right => 0,
            Axis::Down => a.az_x(self.az(r.to)) - a.gap / 2,
        }
    }

    /// The side a part's line to its zone's NAT gateway leaves by, when a line from a part on the
    /// other side of the NAT gateway comes into its bottom too.
    fn nat_beside(&self, runs: &[Run], i: usize) -> Option<Side> {
        let mine = runs.iter().find(|r| r.drawn && r.kind == Kind::NatIn && r.from == i)?;
        runs.iter().any(|o| o.drawn && o.kind == Kind::NatIn && o.to == mine.to && o.exit != mine.exit).then_some(mine.exit)
    }

    /// Whether a part sits in the column of two copies of one zone, in a row between theirs.
    fn in_column_between(&self, f: usize, t: usize) -> bool {
        let (gf, gt) = (self.group(f), self.group(t));
        let (lo, hi) = (gf.row.min(gt.row), gf.row.max(gt.row));
        self.groups.iter().any(|o| o.place == Place::Private && o.col == gf.col && lo < o.row && o.row < hi)
    }

    /// Whether a part of the same row sits between two copies in neighbouring zones.
    fn between(&self, f: usize, t: usize) -> bool {
        let (g, lo, hi) = (self.group(f), self.az(f).min(self.az(t)), self.az(f).max(self.az(t)));
        self.groups.iter().filter(|o| o.place == Place::Private && o.row == g.row).flat_map(|o| o.nodes.iter().map(move |&j| (j, o.col))).any(|(j, c)| {
            let z = self.az(j);
            (z == lo && c > g.col) || (z == hi && c < g.col)
        })
    }

    /// Whether a part of the row of `f`, in its zone, stands across between the middle of `f`
    /// and the middle of `t`: a line along the row from `f` to below `t` would pass over it. A
    /// part that has a line to `t` itself does not count: its line rises into the bottom of `t`
    /// right there, and a line coming down beside it would leave no room for their labels.
    fn row_part_under(&self, a: &Across, f: usize, t: usize) -> bool {
        let (g, z) = (self.group(f), self.az(f));
        let (lo, hi) = (self.cx(a, f).min(self.cx(a, t)), self.cx(a, f).max(self.cx(a, t)));
        self.groups.iter().filter(|o| o.place == Place::Private && o.row == g.row).any(|o| {
            o.nodes.iter().any(|&j| j != f && self.az(j) == z && self.cx(a, j) + o.half > lo && self.cx(a, j) - o.half < hi && !self.model.edges.iter().any(|e| e.from == self.model.nodes[j].id && e.to == self.model.nodes[t].id))
        })
    }

    /// Whether a part of the same row sits beside `f` in its zone on the side facing the zone of `t`.
    fn beside_toward(&self, f: usize, t: usize) -> bool {
        let (g, z) = (self.group(f), self.az(f));
        let left = self.az(t) < z;
        self.groups.iter().filter(|o| o.place == Place::Private && o.row == g.row).flat_map(|o| o.nodes.iter().map(move |&j| (j, o.col))).any(|(j, c)| {
            self.az(j) == z && if left { c < g.col } else { c > g.col }
        })
    }

    /// The middle of the gap between the zone of `f` and its neighbour toward the zone of `t`.
    fn gap_beside(&self, a: &Across, f: usize, t: usize) -> i32 {
        let z = self.az(f);
        if self.az(t) < z { a.az_x(z) - a.gap / 2 } else { a.az_x(z) + a.w + a.gap / 2 }
    }

    /// Whether a public copy sits right of `f` across.
    fn public_right_of(&self, a: &Across, f: usize) -> bool {
        let x = self.cx(a, f);
        self.groups.iter().filter(|g| g.place == Place::Public).flat_map(|g| g.nodes.iter()).any(|&i| self.cx(a, i) > x)
    }

    /// Straight lines between copies one above the other keep one position at both ends: toward
    /// the outer quarter, away from where the other lines at those sides come from.
    fn pin_straight(&self, a: &Across, runs: &mut [Run]) {
        // Where a line at a side goes; a line to or from outside the VPC counts as straight.
        let far = |r: &Run, end_of: usize, own: i32| {
            let other = if r.from == end_of { r.to } else { r.from };
            if self.place(other).is_some() { self.cx(a, other) } else { own }
        };
        for k in 0..runs.len() {
            let r = &runs[k];
            if r.kind != Kind::Direct || r.pin.is_some() {
                continue;
            }
            let reverse = runs.iter().any(|o| o.kind == Kind::Direct && o.from == r.to && o.to == r.from);
            let pin = if reverse {
                if r.exit == Side::Bottom { 25 } else { 75 }
            } else {
                let own = self.cx(a, r.from);
                let mut score = 0;
                for o in runs.iter().filter(|o| o.drawn && o.edge != r.edge) {
                    let at = |id: usize, side: Side| (o.from == id && o.exit == side) || (o.to == id && o.entry == side);
                    let (upper, s_up, lower, s_low) = if r.exit == Side::Bottom { (r.from, Side::Bottom, r.to, Side::Top) } else { (r.to, Side::Bottom, r.from, Side::Top) };
                    for (id, side) in [(upper, s_up), (lower, s_low)] {
                        if at(id, side) {
                            score += (far(o, id, own) - own).signum();
                        }
                    }
                }
                match score.signum() {
                    1 => 25,
                    -1 => 75,
                    _ => 50,
                }
            };
            runs[k].pin = Some(pin);
        }
    }

    /// For a line from part `i` to part `t` joined to the VPC's parts alone, when `i` also sends
    /// to a part of a later rank that stands level with the line's end inside the VPC and takes
    /// main lines from `i`'s part alone (as `lay_region` keeps its row free): its key in
    /// the order of `i`'s lines out, past the key of the last line to such a part (its index), by
    /// one more for each part joined to the VPC alone that `i` sends to and that comes after `t`,
    /// so these lines follow that line in the reverse order of their parts. Another line of `i`
    /// whose index equals such a key takes its place among them by the index. None when a group
    /// frame sends into the VPC, as the column's parts then keep their places (see `lay_region`).
    fn after_onward(&self, i: usize, t: usize) -> Option<i64> {
        let m = self.model;
        let target = |e: &crate::model::Edge| m.nodes.iter().position(|n| n.id == e.to);
        let from_i = || m.edges.iter().enumerate().filter(move |(_, e)| e.rel == Rel::Main && e.from == m.nodes[i].id);
        if super::layered::group_sends_in(m, self.rules) {
            return None;
        }
        let last = from_i().filter(|(_, e)| target(e).is_some_and(|u| super::layered::fed_from_inside(m, u) && super::layered::only_from(m, u, &m.nodes[i].id))).map(|(k, _)| k).max()?;
        let later = from_i().filter(|(_, e)| target(e).is_some_and(|u| u > t && super::layered::only_inside(m, u))).count();
        Some((last + 1 + later) as i64)
    }

    /// The order of a line's end along a side: by where the line goes next.
    fn key(&self, a: &Across, r: &Run, at_exit: bool) -> i64 {
        let (me, other, side) = if at_exit { (r.from, r.to, r.exit) } else { (r.to, r.from, r.entry) };
        let known = self.place(other).is_some();
        let other_x = || if known { self.cx(a, other) as i64 } else { 0 };
        match (r.kind, side) {
            (Kind::InTrack, _) => -1_000_000,
            (Kind::OutTrack | Kind::OutFan, _) => 1_000_000,
            (Kind::NatIn, _) if at_exit => -1_000_000,
            (Kind::NatOut, _) if !at_exit => -((self.cx(a, r.from) - self.cx(a, r.to)).abs() as i64),
            // Running right, the parts joined to the VPC alone stand in the column right of it in
            // the order of the model's parts, each lower than the one before, and a lower one is
            // reached past the column's right side. When the sender also sends to a part of a
            // later rank that stands level with it, that line runs along the sender's row and
            // the sender's column parts stand below it: the lines to them leave just after that
            // line, in the reverse order of their parts, the line to the lowest part first, so
            // each turns down outside the ones below it and none crosses another.
            (Kind::Out, _) if self.axis == Axis::Right && super::layered::only_inside(self.model, r.to) && self.after_onward(r.from, r.to).is_some() => {
                self.after_onward(r.from, r.to).expect("checked")
            }
            (Kind::Out, _) => r.edge as i64,
            (Kind::InGate, _) => self.cx(a, me) as i64,
            (_, Side::Top | Side::Bottom) => other_x(),
            _ => (if known { self.level(other) as i64 } else { 0 }) * 1000 + r.edge as i64,
        }
    }

    /// Shares each side's positions out among the drawn lines' ends at it, as the router does:
    /// pinned ends first, then the rest in order.
    fn share_out(&self, a: &Across, runs: &mut [Run]) {
        // The bottom of a private copy and the top of the one below it in its column share one
        // set of spots: the lines leaving the one and entering the other run down the same gap.
        let slot = |i: usize, side: Side| -> Slot {
            let g = self.group(i);
            match (g.place, side) {
                (Place::Private, Side::Bottom) => (1, self.az(i), g.col, g.row as u8),
                (Place::Private, Side::Top) if g.row > 0 => (1, self.az(i), g.col, g.row as u8 - 1),
                _ => (0, i, side as usize, 0),
            }
        };
        let mut sides: BTreeMap<Slot, Vec<End>> = BTreeMap::new();
        for (k, r) in runs.iter().enumerate() {
            let inner = |id: usize| self.place(id).is_some();
            if r.drawn && inner(r.from) {
                sides.entry(slot(r.from, r.exit)).or_default().push((self.key(a, r, true), r.edge, k, true));
            }
            // A straight line down a gap takes one spot there.
            let once = inner(r.from) && r.kind == Kind::Direct && slot(r.from, r.exit) == slot(r.to, r.entry);
            if r.drawn && inner(r.to) && !once {
                sides.entry(slot(r.to, r.entry)).or_default().push((self.key(a, r, false), r.edge, k, false));
            }
        }
        for r in runs.iter_mut() {
            let p = r.pin.unwrap_or(50);
            (r.exit_pos, r.entry_pos) = (p, p);
        }
        for ((shared, node, side, _), mut ends) in sides {
            ends.sort();
            let pinned = ends.iter().filter(|e| runs[e.2].pin.is_some()).count();
            // A line from outside alone on a part's top keeps away from the side the part's line
            // to its NAT gateway rises on when that NAT gateway takes a line from its other side
            // too: the rising line then runs off the NAT gateway's middle, toward this part, and
            // its label needs the room between them.
            let away = match (shared, ends.as_slice()) {
                (0, [(_, _, k, false)]) if side == Side::Top as usize && matches!(runs[*k].kind, Kind::InGate | Kind::InTrack) => self.nat_beside(runs, node),
                _ => None,
            };
            // A line coming down into a part beside one straight line takes the middle, away
            // from where the straight line comes down, unless the straight line takes the middle.
            let into_top = shared == 0 && side == Side::Top as usize && pinned == 1 && ends.len() == 2 && ends.iter().all(|e| runs[e.2].pin != Some(50));
            let mut free = spots(ends.len());
            for (order, &(_, _, k, _)) in ends.iter().enumerate() {
                if let Some(p) = runs[k].pin {
                    // A straight line keeping the middle of a part's side between two spots gives up
                    // the one on its side in the order of the ends, so the line beside it leaves on
                    // its own side instead of across it.
                    let tie = shared == 0 && pinned == 1 && free.len() == 2 && free[1] as i32 - p as i32 == p as i32 - free[0] as i32;
                    let at = free.remove(if tie { order.min(1) } else { nearest(&free, p) });
                    // In a shared gap a straight line takes the spot itself, so the spots stay evenly apart.
                    if shared == 1 {
                        (runs[k].exit_pos, runs[k].entry_pos) = (at, at);
                    }
                }
            }
            if into_top {
                free = vec![50];
            }
            match away {
                Some(Side::Left) => free = vec![75],
                Some(Side::Right) => free = vec![25],
                _ => {}
            }
            let mut next = free.into_iter();
            for &(_, _, k, is_exit) in &ends {
                if runs[k].pin.is_some() {
                    continue;
                }
                let p = next.next().expect("a spot for every end");
                if is_exit { runs[k].exit_pos = p } else { runs[k].entry_pos = p }
            }
        }
    }

    /// Numbers the tracks of each band: the line running furthest along it takes the top one, so
    /// lines turning into one band do not cross on the way in. A line from outside that comes down
    /// off the band where a line from a part above leaves down into it takes a track below all
    /// the others, so the two do not run down one stretch together.
    fn number_tracks(&self, a: &Across, runs: &mut [Run]) {
        let mut bands: BTreeMap<Band, Vec<(bool, i32, usize, usize)>> = BTreeMap::new();
        let mut straight = Vec::new();
        for (k, r) in runs.iter().enumerate() {
            let Some(b) = r.band else { continue };
            if !r.drawn {
                continue;
            }
            let (x0, x1) = self.track_ends(a, r);
            if x0 == x1 {
                straight.push(k);
                continue;
            }
            bands.entry(b).or_default().push((false, -(x1 - x0).abs(), r.edge, k));
        }
        // A line running straight on needs no track.
        for k in straight {
            runs[k].band = None;
        }
        for (_, mut users) in bands {
            let from_above: Vec<i32> = users
                .iter()
                .map(|u| &runs[u.3])
                .filter(|f| f.exit == Side::Bottom && self.place(f.from).is_some_and(|p| p != Place::Private))
                .map(|f| self.track_ends(a, f).0)
                .collect();
            for u in users.iter_mut() {
                let r = &runs[u.3];
                let down = self.track_ends(a, r).1;
                u.0 = r.kind == Kind::InTrack && from_above.iter().any(|&x| (x - down).abs() < ROOM);
            }
            users.sort();
            for (n, &(_, _, _, k)) in users.iter().enumerate() {
                runs[k].track = Some(n);
            }
        }
    }

    /// Where a line's stretch along its track starts and ends across.
    fn track_ends(&self, a: &Across, r: &Run) -> (i32, i32) {
        let at = |id: usize, side: Side, pos: u8| {
            let left = self.cx(a, id) - ICON / 2;
            match side {
                Side::Left => left,
                Side::Right => left + ICON,
                Side::Top | Side::Bottom => left + ICON * pos as i32 / 100,
            }
        };
        let (from, to) = (|| at(r.from, r.exit, r.exit_pos), || at(r.to, r.entry, r.entry_pos));
        match r.kind {
            Kind::InTrack => (self.gate_x(a, r), to()),
            Kind::OutTrack | Kind::OutFan => (from(), a.vpc_w),
            Kind::NatAcross => (self.gap_beside(a, r.from, r.to), to()),
            Kind::NatOut => (self.cx(a, r.from), to()),
            _ => (from(), to()),
        }
    }

    /// The first thing that keeps a line from passing clear across: a line passing a part above
    /// the zones (widen the zones), or a line coming down from a part spanning the zones that runs
    /// by a frame's name or side or a public part (widen the gap the line comes down in, or move
    /// the columns right).
    fn conflict(&self, a: &Across, runs: &[Run]) -> Option<(Fix, Clash)> {
        let n = self.zones();
        let id = |i: usize| self.model.nodes[i].id.clone();
        let items = self.items_above(a);
        // How much further a line at x has to be from a part centred at c, half as wide as h.
        let short = |x: i32, c: i32, h: i32| h + ROOM - (x - c).abs();
        let line = |r: &Run| edge_id(&self.model.edges[r.edge].from, &self.model.edges[r.edge].to);
        let clash = |r: &Run, against: String, by: i32| Clash { what: line(r), against, short: by, room: "the line passing over it" };
        // Parts spanning the zones and public copies sharing their row keep their names apart.
        if self.shares_row() {
            let spans: Vec<(i32, i32, String)> = self.spans().zip(&a.spans).map(|(g, &x)| (x, g.half, id(g.nodes[0]))).collect();
            let copies = self.groups.iter().filter(|g| g.place == Place::Public).flat_map(|g| g.nodes.iter().map(move |&i| (a.az_x(self.az(i)) + a.pubs[g.col], g.half, i)));
            for (x, h, i) in copies {
                if let Some((c, sh, s)) = spans.iter().find(|&&(c, sh, _)| (x - c).abs() < h + sh + NAME_ROOM) {
                    let by = h + sh + NAME_ROOM - (x - c).abs();
                    return Some((Fix::Wider, Clash { what: s.clone(), against: id(i), short: by, room: "its name apart from the part beside it" }));
                }
            }
        }
        for r in runs.iter().filter(|r| r.drawn) {
            let pass = match (r.kind, self.place(r.to)) {
                (Kind::NatOut, _) => Some(self.cx(a, r.from)),
                (Kind::InGate, Some(Place::Private)) if self.axis == Axis::Down => Some(self.cx(a, r.to)),
                (Kind::InTrack, _) if self.axis == Axis::Down => Some(self.gate_x(a, r)),
                _ => None,
            };
            let Some(x) = pass else { continue };
            if let Some((c, h, it)) = items.iter().find(|&&(c, h, _)| short(x, c, h) > 0) {
                return Some((Fix::Wider, clash(r, it.clone(), short(x, *c, *h))));
            }
        }
        let fix = || if self.over_a_zone() { Fix::Shift } else { Fix::Gap };
        let pubs: Vec<(i32, i32, String)> = self
            .groups
            .iter()
            .filter(|g| g.place == Place::Public)
            .flat_map(|g| g.nodes.iter().map(move |&i| (a.az_x(self.az(i)) + a.pubs[g.col], g.half, i)))
            .map(|(x, h, i)| (x, h, id(i)))
            .collect();
        let frame_w = |kind: FrameKind, label: String| frame_name_box(&Frame { id: String::new(), kind, label, rect: Rect { x: 0, y: 0, w: 0, h: 0 }, parent: None }).w;
        let sfx = |k: usize| self.model.azs[k][self.model.azs[k].len() - 2..].to_string();
        // A line from a part spanning the zones coming down beside the middle of a private copy
        // keeps clear of the private subnet's name: the columns move right.
        if self.private {
            let w = frame_w(FrameKind::PrivateSubnet, self.rules.text("private_subnet", self.model.lang));
            for r in runs.iter().filter(|r| r.drawn && r.kind == Kind::Track && self.place(r.from) == Some(Place::Span) && self.place(r.to) == Some(Place::Private)) {
                let x = self.cx(a, r.to) - ICON / 2 + ICON * r.entry_pos as i32 / 100;
                let right = a.az_x(self.az(r.to)) + SUB_INSET + w + ROOM;
                if x < right {
                    return Some((Fix::Shift, clash(r, format!("pri-{}", sfx(self.az(r.to))), right - x)));
                }
            }
        }
        for r in runs.iter().filter(|r| r.drawn) {
            let spanning = self.place(r.from) == Some(Place::Span) && self.place(r.to) == Some(Place::Private);
            let into_span = self.axis == Axis::Down && self.boundary && self.place(r.from) == Some(Place::Entry) && self.place(r.to) == Some(Place::Span);
            if !spanning && !into_span {
                continue;
            }
            let x = if into_span { a.entry } else { self.cx(a, r.from) - ICON / 2 + ICON * r.exit_pos as i32 / 100 };
            if let Some((c, h, it)) = pubs.iter().find(|&&(c, h, _)| short(x, c, h) > 0) {
                return Some((fix(), clash(r, it.clone(), short(x, *c, *h))));
            }
            for k in 0..n {
                let z = a.az_x(k);
                let mut borders = vec![(z, format!("az-{}", sfx(k))), (z + a.w, format!("az-{}", sfx(k)))];
                if self.public {
                    borders.extend([(z + SUB_INSET, format!("pub-{}", sfx(k))), (z + a.w - SUB_INSET, format!("pub-{}", sfx(k)))]);
                }
                if let Some((b, f)) = borders.iter().find(|&&(b, _)| (x - b).abs() < ROOM) {
                    return Some((fix(), clash(r, f.clone(), ROOM - (x - b).abs())));
                }
                if self.above() || into_span {
                    let mut names = vec![(z, z + frame_w(FrameKind::Az, self.model.azs[k].clone()), format!("az-{}", sfx(k)))];
                    if self.public {
                        let w = frame_w(FrameKind::PublicSubnet, self.rules.text("public_subnet", self.model.lang));
                        names.push((z + SUB_INSET, z + SUB_INSET + w, format!("pub-{}", sfx(k))));
                    }
                    if let Some((l, rt, f)) = names.iter().find(|&&(l, rt, _)| x > l - ROOM && x < rt + ROOM) {
                        return Some((fix(), clash(r, f.clone(), (x - (l - ROOM)).min(rt + ROOM - x))));
                    }
                }
            }
        }
        None
    }

    /// The places down, from the top: the band for the NAT gateways' lines when lines run right,
    /// the entry gateway's row when they run down, the row above the zones, then in every zone the
    /// public tier, the band above the private tier and the private rows, each with its band below.
    fn down(&self, runs: &[Run]) -> Down {
        let count = |b: Band| tracks_in(runs, b);
        let names = |p: Place| self.groups.iter().filter(|g| g.place == p).map(|g| g.name).max().unwrap_or(ICON);
        let mut d = Down::default();
        let mut y = self.head();
        let nats = count(Band::Nat);
        if nats > 0 {
            d.nat_top = y;
            y += (nats - 1) * TRACK_STEP + ROW_GAP;
        }
        let entry = self.groups.iter().any(|g| g.place == Place::Entry);
        if self.axis == Axis::Down && entry {
            d.entry_y = y;
            y += names(Place::Entry) + ROW_GAP;
            let splits = count(Band::Split);
            if splits > 0 {
                d.split_top = d.entry_y + names(Place::Entry);
                y = y.max(d.split_top + (splits + 1) * TRACK_STEP);
            }
        }
        let spans = self.spans().next().is_some();
        if self.above() {
            d.span_y = if self.axis == Axis::Down && entry { y.max(d.entry_y + ROW_STEP) } else { y };
            y = d.span_y + names(Place::Span) + ROW_GAP;
        }
        d.az_top = y;
        let mut cur = y + AZ_HEAD;
        let pub_parts = self.groups.iter().any(|g| g.place == Place::Public);
        if self.public {
            let top = cur;
            let mut last = top;
            if spans && !self.above() {
                d.span_y = top + SUB_HEAD;
                if self.axis == Axis::Down && entry {
                    d.span_y = d.span_y.max(d.entry_y + ROW_STEP);
                }
                last = d.span_y + names(Place::Span);
            }
            if pub_parts {
                d.pub_row = if self.shares_row() {
                    d.span_y
                } else if last == top {
                    top + SUB_HEAD
                } else {
                    last + ROW_GAP
                };
                last = last.max(d.pub_row + names(Place::Public));
            }
            let bottom = if last == top { top + EMPTY_SUB } else { last + SUB_TAIL };
            d.public = Some((top, bottom));
            cur = bottom;
        }
        if self.private {
            let fans = count(Band::Fan);
            let pitch = self.fan_pitch(runs);
            d.fan = (cur, cur + SUB_GAP.max(2 * pitch + (fans - 1).max(0) * pitch));
            let top = d.fan.1;
            let mut y = top + SUB_HEAD;
            let mut end = y;
            for r in 0..self.rows {
                let below_names = self.groups.iter().filter(|g| g.place == Place::Private && g.row == r).map(|g| g.name).max().unwrap_or(ICON);
                d.rows.push(y);
                d.below.push(y + below_names);
                let n = count(Band::Below(r));
                let band_end = y + below_names + if n > 0 { (n + 1) * TRACK_STEP } else { 0 };
                end = band_end;
                y = (y + ROW_MIN).max(band_end + ENTRY_ROOM);
            }
            let bottom = end + SUB_TAIL;
            d.private = Some((top, bottom));
            cur = bottom;
        }
        d.az_bottom = cur + AZ_TAIL;
        d.h = d.az_bottom + VPC_TAIL;
        if self.axis == Axis::Right {
            d.entry_y = if spans {
                d.span_y
            } else if pub_parts {
                d.pub_row
            } else if let Some(&r) = d.rows.first() {
                r
            } else {
                (d.az_top + d.az_bottom) / 2 - ICON / 2
            };
        }
        d
    }

    fn track_y(&self, d: &Down, runs: &[Run], r: &Run) -> Option<i32> {
        let k = r.track? as i32;
        Some(match r.band? {
            Band::Nat => d.nat_top + k * TRACK_STEP,
            Band::Split => d.split_top + (k + 1) * TRACK_STEP,
            Band::Fan => {
                let pitch = self.fan_pitch(runs);
                d.fan.0 + (d.fan.1 - d.fan.0 - (tracks_in(runs, Band::Fan) - 1) * pitch) / 2 + k * pitch
            }
            Band::Below(row) => d.below[row] + (k + 1) * TRACK_STEP,
        })
    }

    fn finish(&self, a: &Across, d: &Down, runs: Vec<Run>) -> Placed {
        let m = self.model;
        let lang = m.lang;
        let sfx = |k: usize| m.azs[k][m.azs[k].len() - 2..].to_string();
        // Icons, in model order.
        let mut icons: Vec<Icon> = Vec::new();
        for (i, g) in self.group_of.iter().enumerate() {
            let Some(k) = *g else { continue };
            let g = &self.groups[k];
            let (y, parent) = match g.place {
                Place::Entry => (d.entry_y, VPC_FRAME.to_string()),
                Place::Span => (d.span_y, VPC_FRAME.to_string()),
                Place::Public => (d.pub_row, format!("pub-{}", sfx(self.az(i)))),
                Place::Private => (d.rows[g.row], format!("pri-{}", sfx(self.az(i)))),
            };
            icons.push(probe_at(m, self.rules, i, Rect { x: self.cx(a, i) - ICON / 2, y, w: ICON, h: ICON }).with_parent(parent));
        }
        let frame = |id: String, kind: FrameKind, label: String, rect: Rect, parent: String| Frame { id, kind, label, rect, parent: Some(parent) };
        let mut frames = vec![Frame { id: VPC_FRAME.into(), kind: FrameKind::Vpc, label: VPC_NAME.into(), rect: Rect { x: 0, y: 0, w: a.vpc_w, h: d.h }, parent: Some(super::layered::REGION_FRAME.into()) }];
        for (k, zone) in m.azs.iter().enumerate() {
            let x = a.az_x(k);
            let az = format!("az-{}", sfx(k));
            frames.push(frame(az.clone(), FrameKind::Az, zone.clone(), Rect { x, y: d.az_top, w: a.w, h: d.az_bottom - d.az_top }, VPC_FRAME.into()));
            let sub = |top: i32, bottom: i32| Rect { x: x + SUB_INSET, y: top, w: a.w - 2 * SUB_INSET, h: bottom - top };
            if let Some((t, b)) = d.public {
                frames.push(frame(format!("pub-{}", sfx(k)), FrameKind::PublicSubnet, self.rules.text("public_subnet", lang), sub(t, b), az.clone()));
            }
            if let Some((t, b)) = d.private {
                frames.push(frame(format!("pri-{}", sfx(k)), FrameKind::PrivateSubnet, self.rules.text("private_subnet", lang), sub(t, b), az.clone()));
            }
        }

        let find = |i: usize| icons.iter().find(|ic| ic.id == m.nodes[i].id).expect("every part inside has an icon");
        let port = |i: usize, side: Side, pos: u8| {
            let ic = find(i);
            let offset = if side == Side::Bottom { LABEL_FIRST + LABEL_LINE * (ic.lines as i32 - 1) } else { 0 };
            port_point(ic.rect, Port { side, pos, offset })
        };
        // Every line's points, between its exit and its entry (inside) or between its inner end and
        // its gate (crossing), with its track. The forms of the lines into the NAT gateways are
        // chosen afterwards, the same for every zone where one form fits them all.
        struct Drawn {
            exit: Side,
            entry: Side,
            exit_pos: u8,
            entry_pos: u8,
            points: Vec<Pt>,
            gate: Option<Pt>,
            track: Option<i32>,
        }
        let mut drawn: Vec<Vec<Drawn>> = Vec::new();
        for r in &runs {
            let ty = self.track_y(d, &runs, r);
            let base = |points: Vec<Pt>, gate: Option<Pt>| Drawn { exit: r.exit, entry: r.entry, exit_pos: r.exit_pos, entry_pos: r.entry_pos, points, gate, track: ty };
            let inner_end = |i: usize| self.place(i).is_some();
            let (e, n) = (inner_end(r.from).then(|| port(r.from, r.exit, r.exit_pos)), inner_end(r.to).then(|| port(r.to, r.entry, r.entry_pos)));
            let forms = match r.kind {
                Kind::Direct => vec![base(Vec::new(), None)],
                Kind::Track | Kind::Below => {
                    let (e, n) = (e.expect("inside"), n.expect("inside"));
                    if e.0 == n.0 && r.kind == Kind::Track {
                        vec![base(Vec::new(), None)]
                    } else {
                        let y = ty.unwrap_or_else(|| self.middle_of(d, r));
                        vec![base(vec![(e.0, y), (n.0, y)], None)]
                    }
                }
                Kind::NatIn => {
                    let (e, n) = (e.expect("inside"), n.expect("inside"));
                    let x = a.az_x(self.az(r.from)) + if r.exit == Side::Right { a.w - SUB_INSET / 2 } else { SUB_INSET / 2 };
                    let nat = find(r.to).rect;
                    let side = r.exit;
                    let up = Drawn { exit: r.exit, entry: crate::path::opposite(side), exit_pos: r.exit_pos, entry_pos: 50, points: vec![(x, e.1), (x, nat.y + ICON / 2)], gate: None, track: None };
                    vec![base(vec![(n.0, e.1)], None), up]
                }
                Kind::NatOut => {
                    let (e, n) = (e.expect("inside"), n.expect("inside"));
                    match ty {
                        Some(y) => vec![base(vec![(e.0, y), (n.0, y)], None)],
                        None => vec![base(vec![(e.0, n.1)], None)],
                    }
                }
                Kind::Elbow => {
                    let (e, n) = (e.expect("inside"), n.expect("inside"));
                    vec![base(vec![(e.0, n.1)], None)]
                }
                Kind::InGate => {
                    let n = n.expect("inside");
                    let gate = if r.entry == Side::Top { (n.0, 0) } else { (0, n.1) };
                    vec![base(Vec::new(), Some(gate))]
                }
                Kind::InTrack => {
                    let n = n.expect("inside");
                    let y = ty.unwrap_or(n.1 - SUB_HEAD);
                    match self.axis {
                        Axis::Right => vec![base(vec![(n.0, y)], Some((0, y)))],
                        Axis::Down => {
                            let x = self.gate_x(a, r);
                            vec![base(vec![(x, y), (n.0, y)], Some((x, 0)))]
                        }
                    }
                }
                Kind::Out => {
                    let e = e.expect("inside");
                    vec![base(Vec::new(), Some((a.vpc_w, e.1)))]
                }
                Kind::OutTrack | Kind::OutFan => {
                    let e = e.expect("inside");
                    let y = ty.unwrap_or_else(|| self.middle_of(d, r));
                    vec![base(vec![(e.0, y)], Some((a.vpc_w, y)))]
                }
                Kind::Beside => {
                    let (e, n) = (e.expect("inside"), n.expect("inside"));
                    let y = ty.unwrap_or_else(|| self.middle_of(d, r));
                    match self.axis {
                        Axis::Down => vec![base(vec![(e.0, y), (n.0, y)], None)],
                        // Out of the entry gateway's right side, a step right, up to the band: the
                        // line going furthest rises first, so the lines do not cross.
                        Axis::Right => {
                            let reach = |q: &Run| (self.cx(a, q.to) - self.cx(a, q.from)).abs();
                            let further = runs.iter().filter(|q| q.kind == Kind::Beside && reach(q) > reach(r)).count() as i32;
                            let x = e.0 + (further + 1) * TRACK_STEP;
                            vec![base(vec![(x, e.1), (x, y), (n.0, y)], None)]
                        }
                    }
                }
                Kind::NatAcross => {
                    let (e, n) = (e.expect("inside"), n.expect("inside"));
                    let x = self.gap_beside(a, r.from, r.to);
                    let y = ty.unwrap_or_else(|| self.middle_of(d, r));
                    vec![base(vec![(x, e.1), (x, y), (n.0, y)], None)]
                }
            };
            drawn.push(forms);
        }

        // Choose the forms: every drawn line with one form is taken first; then each set of lines
        // between the copies of two parts takes the first form that keeps clear in every zone.
        let path_of = |r: &Run, f: &Drawn| -> Vec<Pt> {
            let inner = |i: usize| self.place(i).is_some();
            let mut v = Vec::new();
            match f.gate {
                None => {
                    v.push(port(r.from, f.exit, f.exit_pos));
                    v.extend(f.points.iter().copied());
                    v.push(port(r.to, f.entry, f.entry_pos));
                }
                Some(gate) if inner(r.from) => {
                    v.push(port(r.from, f.exit, f.exit_pos));
                    v.extend(f.points.iter().copied());
                    v.push(gate);
                }
                Some(gate) => {
                    v.push(gate);
                    v.extend(f.points.iter().copied());
                    v.push(port(r.to, f.entry, f.entry_pos));
                }
            }
            v
        };
        let mut chosen: Vec<usize> = vec![0; runs.len()];
        let mut taken: Vec<Vec<Pt>> = Vec::new();
        for (k, r) in runs.iter().enumerate() {
            if r.drawn && drawn[k].len() == 1 {
                taken.push(path_of(r, &drawn[k][0]));
            }
        }
        let mut sets: Vec<(usize, usize, Vec<usize>)> = Vec::new();
        for (k, r) in runs.iter().enumerate().filter(|(k, r)| r.drawn && drawn[*k].len() > 1) {
            let key = (self.group_of[r.from].unwrap_or(usize::MAX), self.group_of[r.to].unwrap_or(usize::MAX));
            match sets.iter_mut().find(|s| (s.0, s.1) == key) {
                Some(s) => s.2.push(k),
                None => sets.push((key.0, key.1, vec![k])),
            }
        }
        for (_, _, members) in sets {
            let forms = members.iter().map(|&k| drawn[k].len()).min().unwrap_or(0);
            let fits = |k: usize, f: usize, taken: &[Vec<Pt>]| self.clear(&icons, &frames, &runs[k], &path_of(&runs[k], &drawn[k][f]), taken);
            let common = (0..forms).find(|&f| members.iter().all(|&k| fits(k, f, &taken)));
            for &k in &members {
                let f = common.or_else(|| (0..drawn[k].len()).find(|&f| fits(k, f, &taken))).unwrap_or(0);
                chosen[k] = f;
                taken.push(path_of(&runs[k], &drawn[k][f]));
            }
        }

        // The drafts, the gates and the bands.
        let mut inside = Vec::new();
        let mut crossing = Vec::new();
        let mut lanes: BTreeMap<Band, Vec<(usize, i32)>> = BTreeMap::new();
        for (k, r) in runs.iter().enumerate() {
            let f = &drawn[k][chosen[k]];
            let track = match (f.track, r.drawn) {
                (Some(y), true) => {
                    let pts = path_of(r, f);
                    let s = pts.windows(2).find(|s| s[0].1 == y && s[1].1 == y && s[0].0 != s[1].0);
                    s.map(|s| Track { horizontal: true, from: s[0].0.min(s[1].0), to: s[0].0.max(s[1].0), at: y })
                }
                _ => None,
            };
            if let (Some(t), Some(b)) = (track, r.band) {
                lanes.entry(b).or_default().push((r.edge, t.at));
            }
            let (from, to) = (m.nodes[r.from].id.clone(), m.nodes[r.to].id.clone());
            match f.gate {
                None => inside.push(LinePlan {
                    edge: r.edge,
                    from,
                    to,
                    exit: f.exit,
                    entry: f.entry,
                    bend: if f.points.is_empty() { Bend::Straight } else { Bend::Points(f.points.clone()) },
                    exit_pos: Some(f.exit_pos),
                    entry_pos: Some(f.entry_pos),
                    keep: Keep::Whole,
                    tracks: track.into_iter().collect(),
                    axis: Axis::Down,
                }),
                Some(gate) if r.flipped => {
                    let inner: Vec<Pt> = f.points.iter().rev().copied().collect();
                    crossing.push(Crossing { edge: r.edge, frame: VPC_FRAME.into(), through: Through { gate, inner, inner_is_start: false }, inner_side: f.exit, inner_pos: f.exit_pos });
                }
                Some(gate) => {
                    let leaving = self.place(r.from).is_some();
                    let (inner_side, inner_pos) = if leaving { (f.exit, f.exit_pos) } else { (f.entry, f.entry_pos) };
                    crossing.push(Crossing { edge: r.edge, frame: VPC_FRAME.into(), through: Through { gate, inner: f.points.clone(), inner_is_start: leaving }, inner_side, inner_pos });
                }
            }
        }
        let lanes = lanes
            .into_iter()
            .map(|(b, tracks)| {
                let (lo, hi) = match b {
                    Band::Nat => (d.nat_top, d.nat_top + (tracks_in(&runs, b) - 1) * TRACK_STEP),
                    Band::Split => (d.split_top, d.split_top + (tracks_in(&runs, b) + 1) * TRACK_STEP),
                    Band::Fan => d.fan,
                    Band::Below(row) => (d.below[row], d.below[row] + (tracks_in(&runs, b) + 1) * TRACK_STEP),
                };
                Lane { frame: VPC_FRAME.into(), horizontal: true, from: 0, to: a.vpc_w, lo, hi, tracks }
            })
            .collect();
        let needs = runs.iter().filter(|r| r.drawn && r.band.is_some()).map(|r| r.edge).collect();
        Placed { w: a.vpc_w, h: d.h, icons, frames, inside, crossing, lanes, needs }
    }

    /// From the VPC frame's top to the first thing in it: past the frame's name, with room.
    fn head(&self) -> i32 {
        let name = frame_name_box(&Frame { id: String::new(), kind: FrameKind::Vpc, label: VPC_NAME.into(), rect: Rect { x: 0, y: 0, w: 0, h: 0 }, parent: None });
        name.h + ROOM
    }

    /// How far apart the tracks of the band above the private tier are, and how far they keep
    /// from its sides (the subnet frames and the private subnet's name): a label's height when a
    /// line from outside comes in along the band, whichever way the lines run, the line the layout
    /// keeps room for a label for; else room and the line's own width, with no room kept for a label.
    fn fan_pitch(&self, runs: &[Run]) -> i32 {
        let labelled = runs.iter().any(|r| r.band == Some(Band::Fan) && r.track.is_some() && r.kind == Kind::InTrack);
        if labelled { TRACK_STEP } else { TRACK_EDGE }
    }

    /// The middle of the band a line not drawn would use.
    fn middle_of(&self, d: &Down, r: &Run) -> i32 {
        match r.band {
            Some(Band::Fan) => (d.fan.0 + d.fan.1) / 2,
            Some(Band::Below(row)) => d.below[row] + TRACK_STEP / 2,
            _ => d.az_top,
        }
    }

    /// Whether a path keeps clear of every icon but its ends', every name but its ends', every
    /// frame's name, and of the paths already taken, which it may cross but not run along.
    fn clear(&self, icons: &[Icon], frames: &[Frame], r: &Run, path: &[Pt], taken: &[Vec<Pt>]) -> bool {
        let ends = [self.model.nodes[r.from].id.as_str(), self.model.nodes[r.to].id.as_str()];
        path.windows(2).all(|s| {
            let (a, b) = (s[0], s[1]);
            let things = icons.iter().filter(|i| !ends.contains(&i.id.as_str())).all(|i| !hits(a, b, grow(i.rect, ROOM)) && !hits(a, b, grow(name_area(i), ROOM)));
            let names = frames.iter().all(|f| !hits(a, b, grow(frame_name_box(f), ROOM)));
            let apart = taken.iter().flat_map(|p| p.windows(2)).all(|t| !along(a, b, t[0], t[1]));
            things && names && apart
        })
    }
}

/// Whether two segments run along each other, closer than `ROOM` and side by side for some length.
fn along(a: Pt, b: Pt, c: Pt, d: Pt) -> bool {
    let common = |p: i32, q: i32, r: i32, s: i32| p.max(q).min(r.max(s)) - p.min(q).max(r.min(s));
    if a.0 == b.0 && c.0 == d.0 {
        (a.0 - c.0).abs() < ROOM && common(a.1, b.1, c.1, d.1) > 0
    } else if a.1 == b.1 && c.1 == d.1 {
        (a.1 - c.1).abs() < ROOM && common(a.0, b.0, c.0, d.0) > 0
    } else {
        false
    }
}

/// The order the parts are first reached in from the users, along main lines, breadth first;
/// parts no main line from the users reaches come after, in model order.
fn reach_order(model: &Model) -> Vec<usize> {
    let n = model.nodes.len();
    let index = |id: &str| model.nodes.iter().position(|x| x.id == id);
    let mut order = vec![usize::MAX; n];
    let mut next = 0;
    let roots = (0..n).filter(|&i| model.nodes[i].area == Area::Outside).chain(0..n);
    for root in roots {
        if order[root] != usize::MAX {
            continue;
        }
        order[root] = next;
        next += 1;
        let mut queue = VecDeque::from([root]);
        while let Some(a) = queue.pop_front() {
            for e in model.edges.iter().filter(|e| e.rel == Rel::Main && e.from == model.nodes[a].id) {
                if let Some(b) = index(&e.to).filter(|&b| order[b] == usize::MAX) {
                    order[b] = next;
                    next += 1;
                    queue.push_back(b);
                }
            }
        }
    }
    order
}

/// How many tracks the drawn lines of a band take.
fn tracks_in(runs: &[Run], band: Band) -> i32 {
    runs.iter().filter(|r| r.band == Some(band)).filter_map(|r| r.track).map(|t| t as i32 + 1).max().unwrap_or(0)
}

/// Positions along one side for `n` lines, as the router spreads them.
fn spots(n: usize) -> Vec<u8> {
    match n {
        1 => vec![50],
        2 => vec![25, 75],
        3 => vec![25, 50, 75],
        _ => (1..=n).map(|k| (k * 100 / (n + 1)) as u8).collect(),
    }
}

/// The spot nearest `to`, the smaller on a tie.
fn nearest(spots: &[u8], to: u8) -> usize {
    (0..spots.len()).min_by_key(|&k| ((spots[k] as i32 - to as i32).abs(), spots[k])).expect("a spot is left")
}

fn bottom(r: Rect) -> i32 {
    r.y + r.h
}

fn probe(model: &Model, rules: &Rules, i: usize) -> Icon {
    probe_at(model, rules, i, Rect { x: 0, y: 0, w: ICON, h: ICON })
}

fn probe_at(model: &Model, rules: &Rules, i: usize, rect: Rect) -> Icon {
    let n = &model.nodes[i];
    let s = rules.service(&n.service).unwrap_or_else(|| panic!("model has unknown service `{}`", n.service));
    icon(n, s, rules, model.lang, rect, None)
}

trait WithParent {
    fn with_parent(self, parent: String) -> Self;
}
impl WithParent for Icon {
    fn with_parent(mut self, parent: String) -> Icon {
        self.parent = Some(parent);
        self
    }
}

#[cfg(test)]
pub(in crate::arrange) mod tests {
    use super::super::{arrange, Placement};
    use super::*;
    use crate::def::Rel;
    use crate::diag::Diagnostics;
    use crate::layout::Rect;
    use crate::measure::name_area;
    use crate::model::{Area, Edge, Node, Tier};
    use crate::path::hits;
    use crate::route::{port_point, Bend, Keep, Port, Side, LABEL_FIRST, LABEL_LINE};
    use crate::rules::Lang;
    use crate::test_inputs::{FEWER_READERS, WEB_CASES};
    use std::sync::OnceLock;

    /// Inferred with the test rules, which accept `FEWER_READERS` and the loops inside the subnets.
    pub(in crate::arrange) fn grid(src: &str) -> (Model, Diagnostics) {
        let (m, d) = crate::inference::infer(&crate::def::parse(src).unwrap(), &crate::test_inputs::rules_with_test_links());
        (m.unwrap_or_else(|| panic!("{:?}\n{src}", d.errors)), d)
    }

    fn node(id: &str, service: &str, part: &str, area: Area, az: Option<usize>, role: Option<&str>) -> Node {
        Node {
            id: id.into(),
            service: service.into(),
            option: None,
            az,
            role: role.map(String::from),
            added: false,
            region: None,
            part: part.into(),
            tag: part.split_once('.').map(|(_, t)| t.to_string()),
            area,
            undecided: false,
        }
    }
    fn edge(from: &str, to: &str, rel: Rel, label: &str, hole: Option<&str>) -> Edge {
        Edge { from: from.into(), to: to.into(), rel, label: label.into(), hole: hole.map(String::from), endpoint: false }
    }
    fn http_api() -> Node {
        Node { option: Some("http".into()), ..node("apigateway", "apigateway", "apigateway", Area::Region, None, None) }
    }

    /// No load balancer: Lambda copies and the Aurora Writer and Reader in the private tier, S3
    /// and CloudWatch outside the VPC.
    pub(in crate::arrange) fn smallest_mix(lambda: &str) -> Model {
        let pri = Area::Subnet(Tier::Private);
        let (l1, l2) = (crate::ids::copy_id(lambda, "1a"), crate::ids::copy_id(lambda, "1c"));
        let nodes = vec![
            node("user", "user", "user", Area::Outside, None, None),
            http_api(),
            node(&l1, "lambda", lambda, pri, Some(0), None),
            node(&l2, "lambda", lambda, pri, Some(1), None),
            node("aurora-1a", "aurora", "aurora", pri, Some(0), Some("writer")),
            node("aurora-1c", "aurora", "aurora", pri, Some(1), Some("reader")),
            node("s3", "s3", "s3", Area::Region, None, None),
            node("cloudwatch", "cloudwatch", "cloudwatch", Area::Region, None, None),
        ];
        let mut edges = vec![edge("user", "apigateway", Rel::Main, "https", None)];
        for l in [&l1, &l2] {
            edges.push(edge("apigateway", l, Rel::Main, "invoke", None));
        }
        for l in [&l1, &l2] {
            edges.push(edge(l, "aurora-1a", Rel::Main, "read_write", None));
        }
        for l in [&l1, &l2] {
            edges.push(edge(l, "aurora-1c", Rel::Main, "read", None));
        }
        edges.push(edge("aurora-1a", "aurora-1c", Rel::Aux, "replication", None));
        for l in [&l1, &l2] {
            edges.push(edge(l, "s3", Rel::Main, "read_write", Some("route.lambda.s3")));
        }
        for l in [&l1, &l2] {
            edges.push(edge(l, "cloudwatch", Rel::Aux, "logs_metrics", None));
        }
        Model { region: "ap-northeast-1".into(), azs: vec!["ap-northeast-1a".into(), "ap-northeast-1c".into()], lang: Lang::Ja, nodes, edges, direction: None }
    }

    /// The web example with API Gateway and Lambda copies in ECS's row, both reaching Aurora.
    pub(in crate::arrange) fn same_row() -> (Model, Diagnostics) {
        let (mut m, d) = grid(WEB_CASES[0].1);
        let pri = Area::Subnet(Tier::Private);
        m.nodes.push(http_api());
        m.nodes.push(node("lambda.api@1a", "lambda", "lambda.api", pri, Some(0), None));
        m.nodes.push(node("lambda.api@1c", "lambda", "lambda.api", pri, Some(1), None));
        m.edges.push(edge("user", "apigateway", Rel::Main, "https", None));
        for l in ["lambda.api@1a", "lambda.api@1c"] {
            m.edges.push(edge("apigateway", l, Rel::Main, "invoke", None));
        }
        for l in ["lambda.api@1a", "lambda.api@1c"] {
            m.edges.push(edge(l, "aurora-1a", Rel::Main, "read_write", None));
            m.edges.push(edge(l, "aurora-1c", Rel::Main, "read", None));
        }
        (m, d)
    }

    /// The same, with a Lambda function outside the VPC sending to the same S3 and CloudWatch.
    pub(in crate::arrange) fn shared_targets() -> (Model, Diagnostics) {
        let (mut m, d) = same_row();
        m.nodes.push(node("lambda.report", "lambda", "lambda.report", Area::Region, None, None));
        m.edges.push(edge("apigateway", "lambda.report", Rel::Main, "invoke", None));
        m.edges.push(edge("lambda.report", "s3", Rel::Main, "read_write", None));
        for l in ["lambda.api@1a", "lambda.api@1c", "lambda.report"] {
            m.edges.push(edge(l, "cloudwatch", Rel::Aux, "logs_metrics", None));
        }
        (m, d)
    }

    /// Three zones with a load balancer, and Lambda copies written before ECS in its row, so a
    /// Lambda copy takes the middle zone's first column, right below the load balancer.
    fn lambda_under_the_balancer() -> Model {
        let (mut m, _) = grid(WEB_CASES[2].1);
        let pri = Area::Subnet(Tier::Private);
        let at = m.nodes.iter().position(|n| n.part == "ecs").unwrap();
        for (k, zone) in ["1a", "1c", "1d"].iter().enumerate() {
            m.nodes.insert(at + k, node(&crate::ids::copy_id("lambda.api", zone), "lambda", "lambda.api", pri, Some(k), None));
        }
        m.nodes.push(http_api());
        m.edges.push(edge("user", "apigateway", Rel::Main, "https", None));
        for zone in ["1a", "1c", "1d"] {
            m.edges.push(edge("apigateway", &crate::ids::copy_id("lambda.api", zone), Rel::Main, "invoke", None));
        }
        m
    }

    /// The web example with WAF and ACM, which has no NAT gateway beside the load balancer, with
    /// a second load balancer beside the first, both reached from the entry gateway, in `azs` zones.
    fn two_balancers(azs: usize) -> Model {
        let (mut m, _) = grid(&format!("{}set:\n  azs: {azs}\n", WEB_CASES[9].1));
        assert_eq!(m.azs.len(), azs);
        let alb = m.nodes.iter().find(|n| n.id == "alb").unwrap().clone();
        let at = m.nodes.iter().position(|n| n.id == "alb").unwrap();
        m.nodes.insert(at + 1, Node { id: "alb.b".into(), part: "alb.b".into(), tag: Some("b".into()), ..alb });
        m.edges.push(edge("igw", "alb.b", Rel::Main, "https", None));
        m
    }

    /// The web example with two zones: the load balancer sits on the zones' boundary.
    fn on_the_boundary(axis: Axis) -> Placement {
        arrange(&grid(WEB_CASES[0].1).0, &Rules::builtin(), axis).unwrap()
    }

    // Fails if the load balancer on the boundary takes a row of its own when the entry gateway's
    // line comes into it from above, or shares the NAT gateways' row when that line runs along it.
    #[test]
    fn the_boundary_row_holds_the_public_copies_when_entered_from_above() {
        let down = on_the_boundary(Axis::Down);
        let y = |p: &Placement, id: &str| icon(p, id).rect.y;
        assert_eq!((y(&down, "alb"), y(&down, "nat-1c")), (y(&down, "nat-1a"), y(&down, "nat-1a")));
        let right = on_the_boundary(Axis::Right);
        assert!(y(&right, "alb") < y(&right, "nat-1a"), "{} {}", y(&right, "alb"), y(&right, "nat-1a"));
        assert_eq!(y(&right, "igw"), y(&right, "alb"));
    }

    // Fails if, with three zones, the one load balancer leaves the row above the zones or stops
    // standing over the middle zone, along either axis.
    #[test]
    fn three_zones_put_the_one_load_balancer_above_the_middle_zone() {
        let (m, d) = grid(WEB_CASES[2].1);
        assert_eq!(m.azs.len(), 3);
        for axis in [Axis::Down, Axis::Right] {
            let p = lays_out_cleanly("three zones", &m, &d, axis);
            assert_eq!(p.layout.icons.iter().filter(|i| i.id == "alb").count(), 1, "{axis:?}");
            let alb = icon(&p, "alb").rect;
            let middle = alb.x + alb.w / 2;
            let mid = frame(&p, "az-1c");
            assert!(mid.x < middle && middle < mid.x + mid.w, "{axis:?}: the centre {middle} is outside {mid:?}");
            for zone in ["az-1a", "az-1c", "az-1d"] {
                let z = frame(&p, zone);
                assert!(alb.y + alb.h < z.y, "{axis:?}: {alb:?} is not above {zone} {z:?}");
            }
        }
    }

    // Fails if the band above the private tier keeps a label's height when no line in it is one
    // the layout keeps room for a label for.
    #[test]
    fn a_band_keeping_no_label_room_is_as_tall_as_its_tracks() {
        let p = on_the_boundary(Axis::Down);
        let (pubf, pri) = (frame(&p, "pub-1a"), frame(&p, "pri-1a"));
        let fan = p.lanes.iter().find(|l| l.lo == pubf.y + pubf.h).expect("the band above the private tier");
        // Two fan lines, one track each: 10 (room 8 and the line's width 2) above, between and below.
        assert_eq!(fan.tracks.len(), 2, "{fan:?}");
        assert_eq!((fan.hi - fan.lo, pri.y - fan.lo), (30, 30));
        let mut at: Vec<i32> = fan.tracks.iter().map(|t| t.1).collect();
        at.sort();
        assert_eq!(at, [fan.lo + 10, fan.lo + 20]);
    }

    // Fails if the first thing in the VPC is not set just past the frame's name, or if the VPC
    // keeps the Region's margin for parts instead of the inset of a frame in a frame.
    #[test]
    fn the_vpc_sits_close_in_its_frames() {
        let p = on_the_boundary(Axis::Down);
        let (region, vpc, igw) = (frame(&p, "region"), frame(&p, "vpc"), icon(&p, "igw").rect);
        // The name box is 25 high; 8 of room below it.
        assert_eq!(igw.y - vpc.y, 33);
        // Across: the inset of a frame in a frame. Down: the rank also holds S3, so the Region's 60.
        assert_eq!((vpc.x - region.x, vpc.y - region.y), (30, 60));
    }

    // Fails if a gap down the page keeps its width across the page instead of the labels' height.
    #[test]
    fn gaps_down_the_page_hold_their_labels() {
        let p = on_the_boundary(Axis::Down);
        let (user, cloud, cf, region) = (icon(&p, "user"), frame(&p, "aws-cloud"), icon(&p, "cloudfront"), frame(&p, "region"));
        // The users start 40 from the top. The lines out of the users and out of CloudFront carry
        // one-line labels, 13 high, and 40 more of room.
        assert_eq!(user.rect.y, 40);
        let below = |i: &Icon| {
            let n = name_area(i);
            n.y + n.h
        };
        assert_eq!((cloud.y - below(user), region.y - below(cf)), (53, 53));
        // The global rank starts past the AWS Cloud frame's name (25) and 20 of room.
        assert_eq!(cf.rect.y - cloud.y, 45);
    }

    // Fails if a line from outside into the copy right below the load balancer comes straight
    // down through it, or runs along the load balancer's line down to its own track, instead of
    // along a track of the band above the private tier below the load balancer's tracks.
    #[test]
    fn lines_from_outside_into_copies_take_the_band() {
        let m = lambda_under_the_balancer();
        let into = |zone: &str| m.edges.iter().position(|e| e.from == "apigateway" && e.to == crate::ids::copy_id("lambda.api", zone)).unwrap();
        let fan_of_alb: Vec<usize> = (0..m.edges.len()).filter(|&k| m.edges[k].from == "alb").collect();
        assert_eq!(fan_of_alb.len(), 3);
        for axis in [Axis::Right, Axis::Down] {
            let p = lays_out_cleanly("a function below the load balancer", &m, &Diagnostics::default(), axis);
            let alb = icon(&p, "alb").rect;
            let below = icon(&p, "lambda.api@1c").rect;
            assert_eq!(alb.x, below.x, "{axis:?}: the copy sits right below the load balancer");
            let pri = frame(&p, "pri-1c");
            let fan = p.lanes.iter().find(|l| l.hi == pri.y).unwrap_or_else(|| panic!("{axis:?}: no band above the private tier"));
            let at = |edge: usize| fan.tracks.iter().find(|t| t.0 == edge).map(|t| t.1);
            let alb_tracks: Vec<i32> = fan_of_alb.iter().filter_map(|&k| at(k)).collect();
            assert_eq!(alb_tracks.len(), 3, "{axis:?} {fan:?}");
            let mine = at(into("1c")).unwrap_or_else(|| panic!("{axis:?}: the line into the copy below takes no track {fan:?}"));
            assert!(alb_tracks.iter().all(|&y| y < mine), "{axis:?}: {mine} not below {alb_tracks:?}");
            for zone in ["1a", "1d"] {
                if let Some(y) = at(into(zone)) {
                    assert!(!alb_tracks.contains(&y), "{axis:?} {zone}: {y} on a track of the load balancer");
                }
            }
        }
    }

    /// The three-zone web example with the entry gateway's name widened past the NAT gateway of
    /// the middle zone, whose line rises to it: the gateway and that NAT gateway move together
    /// whatever the widths, so no widening keeps the line clear of the name.
    fn an_entry_name_over_a_nat_line() -> Model {
        let (mut m, _) = grid(WEB_CASES[2].1);
        let igw = m.nodes.iter_mut().find(|n| n.area == Area::VpcEdge).unwrap();
        igw.tag = Some("an-internet-gateway-with-a-very-long-name".into());
        m
    }

    // Fails if a line the widening cannot clear is left through a part and the layout returned anyway.
    #[test]
    fn a_line_widening_cannot_clear_fails_the_layout() {
        let r = Rules::builtin();
        let m = an_entry_name_over_a_nat_line();
        let e = arrange(&m, &r, Axis::Down).unwrap_err();
        assert!(e.iter().any(|p| p.code == "LAYOUT_FAILED" && p.message.contains("edge-nat-1c-to-igw") && p.message.contains(" and igw")), "{e:?}");
    }

    /// Draws a mixed definition along both axes and fails naming every drawing that stops, breaks
    /// a line or loses one.
    fn draws_cleanly(name: &str, src: &str) {
        for axis in [Axis::Right, Axis::Down] {
            match super::super::generated::draw_counted(src, axis) {
                super::super::generated::Drawn::Drawn { notes, lines_broken, .. } => {
                    let broken: Vec<&String> = notes.iter().filter(|n| n.contains("edge-")).collect();
                    assert!(broken.is_empty() && lines_broken.is_empty(), "{name} {axis:?}: {broken:?} {lines_broken:?}");
                }
                other => panic!("{name} {axis:?}: {other:?}"),
            }
        }
    }
    fn representative(name: &str) -> String {
        super::super::generated::mixed_representatives().into_iter().find(|(n, _)| *n == name).unwrap_or_else(|| panic!("no input {name}")).1
    }

    // Fails if three zones with a function behind API Gateway written before the web stack, whose
    // copy then sits right below the load balancer, stop or break along either axis.
    #[test]
    fn a_function_written_before_the_web_stack_draws_cleanly() {
        draws_cleanly("function-before-web-3az", &representative("function-before-web-3az"));
    }

    // Fails if the same definition with the web stack written first stops or breaks, so the
    // order the lines are written in decides whether it draws.
    #[test]
    fn a_function_written_after_the_web_stack_draws_cleanly() {
        let first = representative("function-before-web-3az");
        let mut lines: Vec<&str> = first.lines().collect();
        lines.swap(1, 2);
        let src = lines.join("\n") + "\n";
        assert!(src.starts_with("flows:\n  - user -> cloudfront"), "{src}");
        draws_cleanly("function-after-web-3az", &src);
    }

    // Fails if a line from outside onto a copy below the entry gateway is sent round along the
    // band although widening the zones moves the copy clear: three zones, no load balancer, the
    // entry gateway above the middle of the zones.
    #[test]
    fn a_line_widening_clears_comes_straight_down() {
        let src = "flows:\n  - user -> apigateway(http) -> lambda -> aurora\n  - lambda -> s3\nset:\n  azs: 3\n  nat: per-az\n  lang: en\nchoose:\n  route.lambda.s3: nat\n";
        let r = Rules::builtin();
        let (m, d) = crate::inference::infer(&crate::def::parse(src).unwrap(), &r);
        let m = m.unwrap_or_else(|| panic!("{:?}", d.errors));
        assert_eq!(m.azs.len(), 3);
        assert!(m.nodes.iter().any(|n| n.area == Area::VpcEdge) && !m.nodes.iter().any(|n| matches!(n.area, Area::Subnet(_)) && n.az.is_none()));
        let p = lays_out_cleanly("three zones without a load balancer", &m, &d, Axis::Down);
        let into: Vec<usize> = (0..m.edges.len()).filter(|&k| m.edges[k].from == "apigateway" && m.nodes.iter().any(|n| n.id == m.edges[k].to && n.az.is_some())).collect();
        assert_eq!(into.len(), 3);
        for k in into {
            let pl = p.lines.iter().find(|l| l.edge == k).unwrap_or_else(|| panic!("no draft for {}", m.edges[k].to));
            let Keep::Inner(t) = &pl.keep else { panic!("{pl:?}") };
            let top = port_of(icon(&p, &pl.to), pl.entry, pl.entry_pos.unwrap());
            assert_eq!(t.gate.0, top.0, "{}: {t:?}", pl.to);
            assert!(t.inner.iter().all(|q| q.0 == top.0), "{}: {t:?}", pl.to);
        }
    }

    // Fails if a function and ECS in one zone both sending to the NAT gateway between them leave
    // the function's line no room for its label beside the line coming down onto the function.
    #[test]
    fn two_parts_sending_to_one_nat_gateway_draw_cleanly() {
        draws_cleanly("both-to-the-internet", &representative("both-to-the-internet"));
    }

    /// The draft of the line between two parts.
    fn draft<'a>(p: &'a Placement, m: &Model, from: &str, to: &str) -> &'a LinePlan {
        let k = m.edges.iter().position(|e| e.from == from && e.to == to).unwrap_or_else(|| panic!("no edge {from} -> {to}"));
        p.lines.iter().find(|l| l.edge == k).unwrap_or_else(|| panic!("no draft for {from} -> {to}"))
    }

    // Fails if a second load balancer gets a straight line from the same spot of the entry
    // gateway as the first, or sits on the zones' boundary among the NAT gateways' row, or leaves
    // the row above the zones, or the entry gateway stops standing over the first one running down.
    #[test]
    fn two_balancers_sit_side_by_side() {
        let r = Rules::builtin();
        for azs in [2, 3] {
            let m = two_balancers(azs);
            for axis in [Axis::Down, Axis::Right] {
                let p = arrange(&m, &r, axis).unwrap_or_else(|e| panic!("{azs} {axis:?}: {e:?}"));
                let (a, b, igw) = (icon(&p, "alb").rect, icon(&p, "alb.b").rect, icon(&p, "igw").rect);
                assert_eq!(a.y, b.y, "{azs} {axis:?}");
                assert!(a.x + a.w < b.x, "{azs} {axis:?}: {a:?} {b:?}");
                for k in 0..azs {
                    let z = frame(&p, &format!("az-{}", suffix(&m, k)));
                    assert!(a.y + a.h < z.y, "{azs} {axis:?}: {a:?} is not above {z:?}");
                }
                match axis {
                    Axis::Down => assert_eq!(centre(igw).0, centre(a).0, "{azs} {axis:?}"),
                    Axis::Right => {
                        let first = frame(&p, &format!("az-{}", suffix(&m, 0)));
                        assert!(igw.x + igw.w < first.x && igw.y == a.y, "{azs} {axis:?}: {igw:?} {first:?}");
                    }
                }
                let (straight, other) = (draft(&p, &m, "igw", "alb"), draft(&p, &m, "igw", "alb.b"));
                assert_eq!((&straight.bend, straight.exit_pos, straight.entry_pos), (&Bend::Straight, Some(50), Some(50)), "{azs} {axis:?}");
                assert_ne!(other.bend, Bend::Straight, "{azs} {axis:?}");
                // Both leave by the entry gateway's side facing the way the lines run, at spots of their own.
                let ahead = if axis == Axis::Down { Side::Bottom } else { Side::Right };
                assert_eq!((straight.exit, other.exit), (ahead, ahead), "{azs} {axis:?}");
                assert_ne!(other.exit_pos, straight.exit_pos, "{azs} {axis:?}");
                assert_eq!((other.entry, other.entry_pos), (Side::Top, Some(50)), "{azs} {axis:?}");
            }
        }
    }

    // Fails if the line from the entry gateway to the second load balancer runs over the first
    // one's icon or name.
    #[test]
    fn a_second_balancer_line_does_not_run_through_the_first() {
        let r = Rules::builtin();
        for azs in [2, 3] {
            let m = two_balancers(azs);
            for axis in [Axis::Right, Axis::Down] {
                let p = arrange(&m, &r, axis).unwrap_or_else(|e| panic!("{azs} {axis:?}: {e:?}"));
                let first = icon(&p, "alb");
                let pts = kept_points(&p, draft(&p, &m, "igw", "alb.b"));
                for s in pts.windows(2) {
                    for r in [first.rect, name_area(first)] {
                        assert!(!hits(s[0], s[1], grow(r, ROOM)), "{azs} {axis:?}: {s:?} runs over {r:?}");
                    }
                }
            }
        }
    }

    // Fails if the entry gateway's lines to the load balancers beside the first cross each other
    // or the straight line to the first: the line to the one further away has to keep further out
    // on the entry gateway's side, on the side of the straight line they turn toward.
    #[test]
    fn lines_to_balancers_beside_the_first_do_not_cross() {
        let r = Rules::builtin();
        for azs in [2, 3] {
            let src = format!("flows:\n  - user -> cloudfront -> alb.a -> ecs.a\n  - user -> alb.b -> ecs.b\n  - user -> alb.c -> ecs.c\nset:\n  azs: {azs}\n");
            let (m, _) = grid(&src);
            for axis in [Axis::Down, Axis::Right] {
                let p = arrange(&m, &r, axis).unwrap_or_else(|e| panic!("{azs} {axis:?}: {e:?}"));
                let (b, c) = (kept_points(&p, draft(&p, &m, "igw", "alb.b")), kept_points(&p, draft(&p, &m, "igw", "alb.c")));
                let a = kept_points(&p, draft(&p, &m, "igw", "alb.a"));
                assert!(!cross(&b, &c), "{azs} {axis:?}: {b:?} crosses {c:?}");
                assert!(!cross(&a, &b) && !cross(&a, &c), "{azs} {axis:?}: {b:?} or {c:?} crosses {a:?}");
            }
        }
    }

    /// Whether two drafts cross: a horizontal stretch of one meets a vertical stretch of the
    /// other strictly inside both.
    fn cross(a: &[Pt], b: &[Pt]) -> bool {
        let meet = |h: &[Pt], v: &[Pt]| {
            let (x0, x1) = (h[0].0.min(h[1].0), h[0].0.max(h[1].0));
            let (y0, y1) = (v[0].1.min(v[1].1), v[0].1.max(v[1].1));
            h[0].1 == h[1].1 && v[0].0 == v[1].0 && x0 < v[0].0 && v[0].0 < x1 && y0 < h[0].1 && h[0].1 < y1
        };
        a.windows(2).any(|s| b.windows(2).any(|t| meet(s, t) || meet(t, s)))
    }

    // Fails if a load balancer standing over one copy of the part behind it, whose straight line
    // to that copy takes the middle of its bottom, sends its line to another copy out of the
    // spot on the far side, across the straight line.
    #[test]
    fn a_balancer_over_a_copy_sends_its_other_line_out_on_that_side() {
        let r = Rules::builtin();
        let src = format!("{}set:\n  lang: ja\n", crate::test_inputs::TWO_WEBS);
        let (m, _) = grid(&src);
        for axis in [Axis::Down, Axis::Right] {
            let p = arrange(&m, &r, axis).unwrap_or_else(|e| panic!("{axis:?}: {e:?}"));
            for name in ["web", "admin"] {
                let (alb, near, far) = (format!("alb.{name}"), format!("ecs.{name}@1c"), format!("ecs.{name}@1a"));
                let straight = draft(&p, &m, &alb, &near);
                assert_eq!((&straight.bend, straight.exit_pos), (&Bend::Straight, Some(50)), "{axis:?} {alb}");
                let (s, o) = (kept_points(&p, straight), kept_points(&p, draft(&p, &m, &alb, &far)));
                assert!(!cross(&s, &o), "{axis:?}: {o:?} crosses {s:?}");
            }
        }
    }

    // Fails if one load balancer with two zones leaves the NAT gateways' row on the boundary
    // between the zones when the entry gateway's line comes into it from above.
    #[test]
    fn one_balancer_keeps_the_boundary_row() {
        let p = on_the_boundary(Axis::Down);
        let y = |id: &str| icon(&p, id).rect.y;
        assert_eq!((y("alb"), y("nat-1c")), (y("nat-1a"), y("nat-1a")));
    }

    /// The parts in each private subnet of a placement, as the room left of them and right of them.
    fn subnet_margins(p: &Placement) -> Vec<(String, i32, i32)> {
        let mut out = Vec::new();
        for f in p.layout.frames.iter().filter(|f| f.kind == FrameKind::PrivateSubnet) {
            let parts: Vec<Rect> = p.layout.icons.iter().filter(|i| i.parent.as_deref() == Some(f.id.as_str())).map(|i| i.rect).collect();
            let (Some(l), Some(r)) = (parts.iter().map(|r| r.x).min(), parts.iter().map(|r| r.x + r.w).max()) else { continue };
            out.push((f.id.clone(), l - f.rect.x, f.rect.x + f.rect.w - r));
        }
        out
    }

    // Fails if, in a VPC no line comes down into from above (no public tier, nothing spanning the
    // zones, no line from outside into a private part) and with one private row, the parts of a
    // private subnet sit further from one side of it than from the other.
    #[test]
    fn a_subnet_no_line_comes_down_into_keeps_even_room_on_both_sides() {
        let defs = [
            "flows:\n  - ec2 -> ssm\n  - ec2 ~> cloudwatch\nchoose:\n  route.ec2.ssm: endpoint\n",
            "flows:\n  - ec2 -> s3\nchoose:\n  route.ec2.s3: endpoint\n",
            "flows:\n  - ec2 -> s3\n  - ec2 -> ssm\nset:\n  azs: 3\nchoose:\n  route.ec2.s3: endpoint\n  route.ec2.ssm: endpoint\n",
        ];
        for def in defs {
            for lang in ["en", "ja"] {
                let src = if def.contains("set:\n") { def.replace("set:\n", &format!("set:\n  lang: {lang}\n")) } else { format!("{def}set:\n  lang: {lang}\n") };
                let (m, d) = grid(&src);
                for axis in [Axis::Down, Axis::Right] {
                    let p = lays_out_cleanly(&src, &m, &d, axis);
                    let margins = subnet_margins(&p);
                    assert!(!margins.is_empty(), "{src}");
                    for (id, left, right) in margins {
                        assert!((left - right).abs() <= 2, "{src}{axis:?} {id}: left {left}, right {right}");
                    }
                }
            }
        }
    }

    // Fails if, in a VPC no line comes down into from above but with lines running down between
    // private rows (EC2 over Aurora), the parts of a private subnet sit further from one side of it
    // than from the other, or the label of a line between two of them runs over a frame side or
    // lies outside every private subnet.
    #[test]
    fn rows_no_line_comes_down_into_keep_even_room_and_their_labels_inside() {
        let defs = [
            "flows:\n  - ec2 -> aurora\n  - ec2 -> s3\nchoose:\n  route.ec2.s3: endpoint\n",
            "flows:\n  - ec2 -> aurora\n  - ec2 -> s3\nset:\n  azs: 3\nchoose:\n  route.ec2.s3: endpoint\n",
            "flows:\n  - ec2 -> aurora\n  - aurora -> ec2\n  - ec2 -> ssm\nset:\n  azs: 3\n",
            "flows:\n  - ec2 -> aurora\n",
        ];
        let r = Rules::builtin();
        for def in defs {
            for lang in ["en", "ja"] {
                let src = if def.contains("set:\n") { def.replace("set:\n", &format!("set:\n  lang: {lang}\n")) } else { format!("{def}set:\n  lang: {lang}\n") };
                let (m, d) = grid(&src);
                for axis in [Axis::Down, Axis::Right] {
                    let p = lays_out_cleanly(&src, &m, &d, axis);
                    let margins = subnet_margins(&p);
                    assert!(!margins.is_empty(), "{src}");
                    for (id, left, right) in margins {
                        assert!((left - right).abs() <= 2, "{src}{axis:?} {id}: left {left}, right {right}");
                    }
                    let (w, _) = crate::route::route_planned(&m, &p.layout, &r, &p.lines);
                    let in_subnet = |id: &str| m.nodes.iter().any(|n| n.id == id && matches!(n.area, Area::Subnet(_)));
                    let mut labels = 0;
                    for x in w.iter().filter(|x| !x.label.is_empty() && in_subnet(&x.from) && in_subnet(&x.to)) {
                        labels += 1;
                        let b = crate::route::tests::label_area_of(x, &p.layout);
                        let mut held = false;
                        for f in &p.layout.frames {
                            let o = f.rect;
                            let meets = b.x < o.x + o.w && o.x < b.x + b.w && b.y < o.y + o.h && o.y < b.y + b.h;
                            let within = b.x >= o.x && b.x + b.w <= o.x + o.w && b.y >= o.y && b.y + b.h <= o.y + o.h;
                            assert!(!meets || within, "{src}{axis:?} the label of {} runs over the side of {}", x.id, f.id);
                            held |= within && f.id.starts_with("pri-");
                        }
                        // Clear of every frame side is not enough: a label pushed out of the subnets
                        // into the zone or the VPC would meet no side of a subnet either.
                        assert!(held, "{src}{axis:?} the label of {} lies outside every private subnet", x.id);
                    }
                    assert!(labels > 0, "{src}{axis:?} no labelled line between private parts was checked");
                }
            }
        }
    }

    // Fails if a VPC with a line coming down into its first column stops keeping that column
    // clear of the zone's and the subnet's names: the web example keeps its parts where they were.
    #[test]
    fn a_subnet_a_line_comes_down_into_keeps_its_parts_clear_of_the_names() {
        let p = on_the_boundary(Axis::Down);
        let (ecs, pri) = (icon(&p, "ecs-1a").rect, frame(&p, "pri-1a"));
        assert_eq!(ecs.x - pri.x, 141);
    }




    pub(in crate::arrange) const LONG: &str = "lambda.resize-images-for-the-we";

    /// Every model the inside of a VPC is laid out for, by name.
    pub(in crate::arrange) fn inputs() -> Vec<(String, Model, Diagnostics)> {
        let mut out: Vec<(String, Model, Diagnostics)> = WEB_CASES.iter().map(|(n, s)| {
            let (m, d) = grid(s);
            (n.to_string(), m, d)
        }).collect();
        let single = WEB_CASES[2].1.replace("  azs: 3\n", "  azs: 3\n  nat: single\n");
        let (m, d) = grid(&single);
        out.push(("web-3az-ja-single".into(), m, d));
        let (m, d) = grid(FEWER_READERS);
        out.push(("fewer-readers".into(), m, d));
        out.push(("mix-min".into(), smallest_mix("lambda"), Diagnostics::default()));
        let (m, d) = same_row();
        out.push(("mix-same-row".into(), m, d));
        let (m, d) = shared_targets();
        out.push(("mix-shared".into(), m, d));
        out.push(("mix-long".into(), smallest_mix(LONG), Diagnostics::default()));
        for azs in [2, 3] {
            let src = format!("{}  - ecs.web -> internet\nset:\n  azs: {azs}\n  lang: ja\n", crate::test_inputs::TWO_WEBS);
            let (m, d) = grid(&src);
            out.push((format!("two-balancers-{azs}az"), m, d));
            let src = format!("flows:\n  - user -> alb.a -> ecs\n  - user -> alb.b -> ecs\n  - user -> alb.c -> ecs\nset:\n  azs: {azs}\n");
            let (m, d) = grid(&src);
            out.push((format!("three-balancers-one-service-{azs}az"), m, d));
        }
        out
    }

    fn axis_name(a: Axis) -> &'static str {
        match a {
            Axis::Right => "right",
            Axis::Down => "down",
        }
    }
    /// One input laid out: (name, model, axis, the layout or its problems).
    type Laid = (String, Model, Axis, Result<Placement, Vec<Problem>>);

    /// Every input laid out along both axes, once for all the tests.
    fn laid_out() -> &'static [Laid] {
        static ALL: OnceLock<Vec<Laid>> = OnceLock::new();
        ALL.get_or_init(|| {
            let r = Rules::builtin();
            let mut out = Vec::new();
            for (name, m, _) in inputs() {
                for axis in [Axis::Right, Axis::Down] {
                    let label = format!("{name} {}", axis_name(axis));
                    let p = arrange(&m, &r, axis);
                    out.push((label, m.clone(), axis, p));
                }
            }
            out
        })
    }

    /// Every input laid out: (name, model, axis, placement).
    fn placements() -> impl Iterator<Item = (&'static String, &'static Model, Axis, &'static Placement)> {
        laid_out().iter().map(|(label, m, axis, p)| (label, m, *axis, p.as_ref().unwrap_or_else(|e| panic!("{label}: {e:?}"))))
    }

    fn frame(p: &Placement, id: &str) -> Rect {
        p.layout.frames.iter().find(|f| f.id == id).unwrap_or_else(|| panic!("no frame {id}")).rect
    }
    fn icon<'a>(p: &'a Placement, id: &str) -> &'a Icon {
        p.layout.icons.iter().find(|i| i.id == id).unwrap_or_else(|| panic!("no icon {id}"))
    }
    fn suffix(m: &Model, az: usize) -> String {
        let n = &m.azs[az];
        n[n.len() - 2..].to_string()
    }
    fn inside(n: &Node) -> bool {
        matches!(n.area, Area::VpcEdge | Area::Subnet(_))
    }
    fn centre(r: Rect) -> (i32, i32) {
        (r.x + r.w / 2, r.y + r.h / 2)
    }
    /// Where a line meets an icon's side, below the name on the bottom side, as the router puts it.
    fn port_of(i: &Icon, side: Side, pos: u8) -> (i32, i32) {
        let offset = if side == Side::Bottom { LABEL_FIRST + LABEL_LINE * (i.lines as i32 - 1) } else { 0 };
        port_point(i.rect, Port { side, pos, offset })
    }
    /// The points of a kept draft: the whole line, or the gate and the inner part for a crossing line.
    fn kept_points(p: &Placement, pl: &LinePlan) -> Vec<(i32, i32)> {
        match &pl.keep {
            Keep::Whole => {
                let mut v = vec![port_of(icon(p, &pl.from), pl.exit, pl.exit_pos.unwrap())];
                if let Bend::Points(ps) = &pl.bend {
                    v.extend(ps.iter().copied());
                }
                v.push(port_of(icon(p, &pl.to), pl.entry, pl.entry_pos.unwrap()));
                v
            }
            Keep::Inner(t) if t.inner_is_start => {
                let mut v = vec![port_of(icon(p, &pl.from), pl.exit, pl.exit_pos.unwrap())];
                v.extend(t.inner.iter().copied());
                v.push(t.gate);
                v
            }
            Keep::Inner(t) => {
                let mut v = vec![t.gate];
                v.extend(t.inner.iter().copied());
                v.push(port_of(icon(p, &pl.to), pl.entry, pl.entry_pos.unwrap()));
                v
            }
            Keep::Free => Vec::new(),
        }
    }

    // Fails if parts overlap or leave their frames inside the VPC, or if a layout is only found
    // by widening up to the limit.
    #[test]
    fn vpc_layouts_pass_their_check() {
        let failed: Vec<String> = laid_out().iter().filter_map(|(label, _, _, p)| p.as_ref().err().map(|e| format!("{label}: {e:?}"))).collect();
        assert!(failed.is_empty(), "{}", failed.join("\n"));
        // A layout that ran out of widenings would have failed above; none comes near the limit.
        let most = WIDENED.load(std::sync::atomic::Ordering::Relaxed);
        assert!(most < TRIES / 10, "{most}");
    }

    // Fails if a part's copies sit at different heights, or at different places in their zones.
    #[test]
    fn copies_of_one_part_share_a_height() {
        for (label, m, _, p) in placements() {
            let mut parts: Vec<&str> = m.nodes.iter().filter(|n| n.az.is_some()).map(|n| n.part.as_str()).collect();
            parts.dedup();
            for part in parts {
                let copies: Vec<&Node> = m.nodes.iter().filter(|n| n.part == part && n.az.is_some()).collect();
                let at: Vec<(i32, i32)> = copies
                    .iter()
                    .map(|n| {
                        let r = icon(p, &n.id).rect;
                        (r.y, r.x - frame(p, &format!("az-{}", suffix(m, n.az.unwrap()))).x)
                    })
                    .collect();
                assert!(at.windows(2).all(|w| w[0] == w[1]), "{label}: {part} {at:?}");
            }
        }
    }

    // Fails if a zone's frame is sized by its own contents.
    #[test]
    fn zones_have_one_size() {
        for (label, _, _, p) in placements() {
            let zones: Vec<(i32, i32)> = p.layout.frames.iter().filter(|f| f.id.starts_with("az-")).map(|f| (f.rect.w, f.rect.h)).collect();
            assert!(zones.len() >= 2, "{label}");
            assert!(zones.windows(2).all(|w| w[0] == w[1]), "{label}: {zones:?}");
        }
    }

    // Fails if a subnet tier with nothing to place in it is drawn.
    #[test]
    fn a_tier_without_parts_has_no_frame() {
        for (label, m, _, p) in placements() {
            let count = |prefix: &str| p.layout.frames.iter().filter(|f| f.id.starts_with(prefix)).count();
            if label.starts_with("mix-min ") || label.starts_with("mix-long ") {
                assert_eq!((count("pub-"), count("pri-")), (0, 2), "{label}");
            } else if !label.starts_with("mix-") {
                assert_eq!((count("pub-"), count("pri-")), (m.azs.len(), m.azs.len()), "{label}");
            }
        }
    }

    // Fails if the entry gateway is not moved to the side the outside comes in from.
    #[test]
    fn the_internet_gateway_sits_on_the_entry_side() {
        for (label, m, axis, p) in placements() {
            for n in m.nodes.iter().filter(|n| n.area == Area::VpcEdge) {
                let g = icon(p, &n.id);
                let name = name_area(g);
                assert_eq!(g.parent.as_deref(), Some("vpc"), "{label}");
                for z in p.layout.frames.iter().filter(|f| f.id.starts_with("az-")) {
                    match axis {
                        Axis::Right => assert!(g.rect.x + g.rect.w < z.rect.x && name.x + name.w < z.rect.x, "{label}: {:?} {:?}", g.rect, z.rect),
                        Axis::Down => assert!(name.y + name.h < z.rect.y, "{label}: {:?} {:?}", g.rect, z.rect),
                    }
                }
            }
        }
    }

    // Fails if the part sending into the entry gateway is set to the middle of its targets instead.
    #[test]
    fn the_entry_runs_straight() {
        let mut seen = 0;
        for (label, m, axis, p) in placements() {
            if label.starts_with("mix-") || !m.nodes.iter().any(|n| n.id == "cloudfront") {
                continue;
            }
            seen += 1;
            let across = |id: &str| {
                let c = centre(icon(p, id).rect);
                if axis == Axis::Right { c.1 } else { c.0 }
            };
            // The first part spanning the zones in model order: the one the entry gateway lines up with.
            let first = m.nodes.iter().find(|n| matches!(n.area, Area::Subnet(_)) && n.az.is_none()).expect("a part spanning the zones");
            assert_eq!(across("cloudfront"), across("igw"), "{label}");
            assert_eq!(across(&first.id), across("igw"), "{label}");
        }
        assert!(seen > 0);
    }

    // Fails if the outside is laid out without reading the axis.
    #[test]
    fn the_outside_runs_along_the_axis() {
        for (label, _, axis, p) in placements() {
            let (u, cloud) = (icon(p, "user").rect, frame(p, "aws-cloud"));
            match axis {
                Axis::Right => assert!(u.x + u.w < cloud.x, "{label}"),
                Axis::Down => assert!(u.y + u.h < cloud.y, "{label}"),
            }
        }
    }

    // Fails if a line inside the VPC is left to the search or kept along the outside axis, or a
    // crossing line or an outside line is kept otherwise.
    #[test]
    fn drafts_keep_what_they_should() {
        for (label, m, axis, p) in placements() {
            for pl in &p.lines {
                let e = &m.edges[pl.edge];
                let at = |id: &str| inside(m.nodes.iter().find(|n| n.id == id).unwrap());
                match (at(&e.from), at(&e.to)) {
                    (true, true) => assert!(pl.keep == Keep::Whole && pl.axis == Axis::Down, "{label}: {pl:?}"),
                    (false, false) => assert!(pl.keep == Keep::Free && pl.axis == axis, "{label}: {pl:?}"),
                    _ => assert!(matches!(pl.keep, Keep::Inner(_)) && pl.axis == axis, "{label}: {pl:?}"),
                }
            }
        }
    }

    // Fails if a gate and the line through it disagree, if a gate is off the VPC frame's side, or
    // if a draft runs along the frame's side at its gate instead of crossing it at a right angle.
    #[test]
    fn crossings_match_their_drafts() {
        for (label, m, _, p) in placements() {
            let crossing = m.edges.iter().filter(|e| {
                let at = |id: &str| inside(m.nodes.iter().find(|n| n.id == id).unwrap());
                at(&e.from) != at(&e.to)
            });
            assert_eq!(crossing.count(), p.crossings.len(), "{label}");
            let v = frame(p, "vpc");
            for c in &p.crossings {
                assert_eq!(c.frame, "vpc", "{label}");
                let pl = p.lines.iter().find(|l| l.edge == c.edge).unwrap();
                assert_eq!(pl.keep, Keep::Inner(c.through.clone()), "{label}");
                let t = &c.through;
                let (side, pos) = if t.inner_is_start { (pl.exit, pl.exit_pos) } else { (pl.entry, pl.entry_pos) };
                assert_eq!((side, pos), (c.inner_side, Some(c.inner_pos)), "{label}");
                let (gx, gy) = t.gate;
                let on_x = (gx == v.x || gx == v.x + v.w) && v.y < gy && gy < v.y + v.h;
                let on_y = (gy == v.y || gy == v.y + v.h) && v.x < gx && gx < v.x + v.w;
                assert!(on_x != on_y, "{label}: gate {:?} off {v:?}", t.gate);
                // The stretch of the inner part next to the gate, in the line's direction.
                let pts = kept_points(p, pl);
                let (a, b) = if t.inner_is_start { (pts[pts.len() - 2], pts[pts.len() - 1]) } else { (pts[0], pts[1]) };
                let inward = |q: (i32, i32)| v.x < q.0 && q.0 < v.x + v.w && v.y < q.1 && q.1 < v.y + v.h;
                if on_x {
                    assert!(a.1 == b.1 && a.0 != b.0, "{label}: {pts:?}");
                } else {
                    assert!(a.0 == b.0 && a.1 != b.1, "{label}: {pts:?}");
                }
                let inner_end = if t.inner_is_start { a } else { b };
                assert!(inward(inner_end), "{label}: {pts:?}");
            }
        }
    }

    // Fails if two drawn lines take one height in a band, a track leaves its band, or a band keeps
    // a track for a line that is not drawn.
    #[test]
    fn tracks_in_a_band_keep_apart() {
        let r = Rules::builtin();
        for (label, m, _, p) in placements() {
            let reps: Vec<usize> = crate::lines::gather(m, &p.layout, &r).0.iter().map(|l| l.rep).collect();
            for lane in &p.lanes {
                assert!(lane.from < lane.to && lane.lo <= lane.hi, "{label}: {lane:?}");
                for (k, &(e, at)) in lane.tracks.iter().enumerate() {
                    assert!(lane.lo <= at && at <= lane.hi, "{label}: {lane:?}");
                    assert!(reps.contains(&e), "{label}: {e} in {lane:?}");
                    for &(_, other) in &lane.tracks[k + 1..] {
                        assert!((at - other).abs() >= 8, "{label}: {lane:?}");
                    }
                }
            }
        }
    }

    // Fails if a track is given to a line whose points are not rebuilt to run along it.
    #[test]
    fn tracked_drafts_lie_on_their_tracks() {
        let mut seen = 0;
        for (label, _, _, p) in placements() {
            for pl in p.lines.iter().filter(|l| !l.tracks.is_empty()) {
                let pts = kept_points(p, pl);
                for t in &pl.tracks {
                    seen += 1;
                    assert!(t.horizontal && t.from < t.to, "{label}: {t:?}");
                    let on = pts.windows(2).any(|s| s[0].1 == t.at && s[1].1 == t.at && s[0].0.min(s[1].0) == t.from && s[0].0.max(s[1].0) == t.to);
                    assert!(on, "{label}: {t:?} {pts:?}");
                    let lane = p.lanes.iter().find(|l| l.tracks.contains(&(pl.edge, t.at)));
                    assert!(lane.is_some(), "{label}: {t:?} in no band");
                }
            }
        }
        assert!(seen > 0);
    }

    // Fails if a line running straight is given a track of no length, or a band keeps it.
    #[test]
    fn a_straight_line_takes_no_track() {
        let (m, _) = grid(WEB_CASES[2].1);
        let r = Rules::builtin();
        for axis in [Axis::Right, Axis::Down] {
            let p = arrange(&m, &r, axis).unwrap();
            let straight = m.edges.iter().position(|e| e.from == "alb" && e.to == "ecs-1c").unwrap();
            let pl = p.lines.iter().find(|l| l.edge == straight).unwrap();
            assert_eq!(pl.bend, Bend::Straight, "{pl:?}");
            assert!(pl.tracks.is_empty(), "{pl:?}");
            assert!(p.lanes.iter().all(|l| l.tracks.iter().all(|t| t.0 != straight)), "{:?}", p.lanes);
            let bending = m.edges.iter().position(|e| e.from == "alb" && e.to == "ecs-1a").unwrap();
            assert_eq!(p.lines.iter().find(|l| l.edge == bending).unwrap().tracks.len(), 1);
        }
    }

    // Fails if a merged line's representative has no draft, or an edge has two.
    #[test]
    fn drafts_cover_every_edge() {
        for (label, m, _, p) in placements() {
            let edges: Vec<usize> = p.lines.iter().map(|l| l.edge).collect();
            assert_eq!(edges, (0..m.edges.len()).collect::<Vec<_>>(), "{label}");
        }
    }

    // Fails if the VPC does not come first in its rank, or if where it goes follows the order
    // lines are written in.
    #[test]
    fn the_vpc_comes_first_in_its_rank() {
        let r = Rules::builtin();
        let src = WEB_CASES[0].1;
        let moved = src.replace("  - cloudfront -> s3\n", "").replace("flows:\n", "flows:\n  - cloudfront -> s3\n");
        assert_ne!(src, moved);
        for axis in [Axis::Right, Axis::Down] {
            for s in [src, moved.as_str()] {
                let p = arrange(&grid(s).0, &r, axis).unwrap();
                let (s3, v) = (icon(&p, "s3").rect, frame(&p, "vpc"));
                // S3 shares the VPC's rank: past the VPC across the main axis, below it when lines
                // run right and right of it when they run down.
                match axis {
                    Axis::Right => assert!(s3.y > v.y + v.h, "{s3:?} {v:?}"),
                    Axis::Down => assert!(s3.x > v.x + v.w, "{s3:?} {v:?}"),
                }
            }
        }
    }

    // Fails if the layout takes a load balancer for granted.
    #[test]
    fn the_vpc_does_not_lean_on_a_load_balancer() {
        let r = Rules::builtin();
        let m = smallest_mix("lambda");
        for axis in [Axis::Right, Axis::Down] {
            let p = arrange(&m, &r, axis).unwrap();
            assert_eq!(icon(&p, "lambda-1a").parent.as_deref(), Some("pri-1a"));
            assert_eq!(icon(&p, "lambda-1c").parent.as_deref(), Some("pri-1c"));
        }
    }

    /// The y of every horizontal stretch of the drafts of the given edges.
    fn level_ys(p: &Placement, m: &Model, pick: impl Fn(&Edge) -> bool) -> Vec<i32> {
        let mut out = Vec::new();
        for pl in p.lines.iter().filter(|l| pick(&m.edges[l.edge])) {
            let pts = kept_points(p, pl);
            out.extend(pts.windows(2).filter(|s| s[0].1 == s[1].1 && s[0].0 != s[1].0).map(|s| s[0].1));
        }
        out
    }

    // Fails if two sets of lines from one row to the zones' Aurora copies share their tracks.
    #[test]
    fn two_sets_of_mesh_lines_take_their_own_lanes() {
        let r = Rules::builtin();
        let (m, _) = same_row();
        for axis in [Axis::Right, Axis::Down] {
            let p = arrange(&m, &r, axis).unwrap();
            assert_eq!(icon(&p, "ecs-1a").rect.y, icon(&p, "lambda.api@1a").rect.y);
            let across = |part: &str| {
                level_ys(&p, &m, |e| {
                    let f = m.nodes.iter().find(|n| n.id == e.from).unwrap();
                    let t = m.nodes.iter().find(|n| n.id == e.to).unwrap();
                    f.part == part && t.part == "aurora" && f.az != t.az
                })
            };
            let (ecs, lambda) = (across("ecs"), across("lambda.api"));
            assert!(!ecs.is_empty() && !lambda.is_empty());
            assert!(ecs.iter().all(|y| !lambda.contains(y)), "{ecs:?} {lambda:?}");
        }
    }

    // Fails if senders in different places or of different services are merged, a line is dropped,
    // or the shared targets make the layout overlap.
    #[test]
    fn shared_targets_inside_and_outside_stay_apart() {
        use crate::lines::Source;
        let r = Rules::builtin();
        let (m, _) = shared_targets();
        for axis in [Axis::Right, Axis::Down] {
            let p = arrange(&m, &r, axis).unwrap();
            let lines = crate::lines::gather(&m, &p.layout, &r).0;
            let into: Vec<Vec<Source>> = lines.iter().filter(|l| l.to == "cloudwatch").map(|l| l.sources.clone()).collect();
            let want = vec![
                vec![Source { part: "ecs".into(), azs: vec![0, 1] }],
                vec![Source { part: "lambda.api".into(), azs: vec![0, 1] }],
                vec![Source { part: "lambda.report".into(), azs: vec![] }],
            ];
            assert_eq!(into, want);
        }
    }

    // Fails if the room around the lines is not worked out from the names' sizes.
    #[test]
    fn long_names_widen_the_lanes() {
        let r = Rules::builtin();
        let m = smallest_mix(LONG);
        for axis in [Axis::Right, Axis::Down] {
            let p = arrange(&m, &r, axis).unwrap();
            for zone in ["1a", "1c"] {
                let name = name_area(icon(&p, &crate::ids::copy_id(LONG, zone)));
                for pl in &p.lines {
                    let pts = kept_points(&p, pl);
                    for s in pts.windows(2) {
                        assert!(!hits(s[0], s[1], name), "{zone} {pl:?} {pts:?} {name:?}");
                    }
                }
            }
        }
    }

    /// Lays `m` out along `axis` and draws its lines from the drafts: the layout must hold, no
    /// line may come out broken, and every semantic edge must be in exactly one drawn line.
    fn lays_out_cleanly(name: &str, m: &Model, d: &Diagnostics, axis: Axis) -> Placement {
        let r = Rules::builtin();
        let p = arrange(m, &r, axis).unwrap_or_else(|e| panic!("{name} {axis:?}: {e:?}"));
        let (_, notes) = crate::arranged_drawio(m, d, &r, axis).unwrap();
        let broken: Vec<&String> = notes.iter().filter(|n| n.contains("edge-")).collect();
        assert!(broken.is_empty(), "{name} {axis:?}: {broken:?}");
        let mut edges: Vec<usize> = crate::lines::gather(m, &p.layout, &r).0.iter().flat_map(|l| l.edges.clone()).collect();
        edges.sort_unstable();
        assert_eq!(edges, (0..m.edges.len()).collect::<Vec<_>>(), "{name} {axis:?}");
        p
    }

    // Fails if three zones with Aurora copies in only two of them overlap, break, leave a draft or drop a line.
    #[test]
    fn three_zones_with_one_reader_lay_out_cleanly() {
        let (m, d) = grid(FEWER_READERS);
        for axis in [Axis::Right, Axis::Down] {
            lays_out_cleanly("fewer readers", &m, &d, axis);
        }
    }

    // Fails if three zones with one NAT gateway overlap, break, leave a draft or drop a line.
    #[test]
    fn three_zones_with_one_nat_lay_out_cleanly() {
        let (m, d) = grid(&WEB_CASES[2].1.replace("  azs: 3\n", "  azs: 3\n  nat: single\n"));
        assert_eq!(m.nodes.iter().filter(|n| n.part == "nat").count(), 1);
        for axis in [Axis::Right, Axis::Down] {
            lays_out_cleanly("one NAT gateway", &m, &d, axis);
        }
    }

    // Fails if the web example with WAF and ACM overlaps, breaks, leaves a draft or drops a line.
    #[test]
    fn web_with_waf_and_acm_lays_out_cleanly() {
        let (m, d) = grid(WEB_CASES[9].1);
        for axis in [Axis::Right, Axis::Down] {
            lays_out_cleanly("web-attach-en", &m, &d, axis);
        }
    }

    // Fails if four Lambda functions with long names and two CloudWatch parts, running down,
    // overlap, break, leave a draft or drop a line.
    #[test]
    fn many_long_named_functions_lay_out_cleanly_down() {
        let src = "flows:\n  - user -> apigateway(http) -> lambda.resize-images-fast -> dynamodb.images\n  - apigateway -> lambda.thumbnails-generator -> dynamodb.images\n  - apigateway -> lambda.metadata-extractor -> dynamodb.meta\n  - apigateway -> lambda.notification-sender -> dynamodb.meta\n  - lambda.resize-images-fast ~> cloudwatch.app\n  - lambda.thumbnails-generator ~> cloudwatch.app\n  - lambda.metadata-extractor ~> cloudwatch.app\n  - lambda.metadata-extractor ~> cloudwatch.audit\n  - lambda.notification-sender ~> cloudwatch.audit\nset:\n  direction: down\n";
        let r = Rules::builtin();
        let (m, d) = crate::inference::infer(&crate::def::parse(src).unwrap(), &r);
        let m = m.unwrap_or_else(|| panic!("{:?}", d.errors));
        assert_eq!(m.nodes.iter().filter(|n| n.service == "lambda").count(), 4);
        lays_out_cleanly("long names", &m, &d, Axis::Down);
    }

    // Fails if, with two zones and one NAT gateway, the line from the other zone's copy into it
    // overlaps, breaks or leaves its draft, or shares a track with the lines fanning out below.
    #[test]
    fn two_zones_with_one_nat_lay_out_cleanly() {
        let (m, d) = grid(&WEB_CASES[0].1.replace("set:\n", "set:\n  nat: single\n"));
        assert_eq!(m.nodes.iter().filter(|n| n.part == "nat").count(), 1);
        let across = m.edges.iter().position(|e| e.from == "ecs-1c" && e.to == "nat-1a").expect("a line to the other zone's NAT gateway");
        for axis in [Axis::Right, Axis::Down] {
            let p = lays_out_cleanly("two zones, one NAT gateway", &m, &d, axis);
            let pl = p.lines.iter().find(|l| l.edge == across).unwrap();
            // Out of the side facing the NAT gateway's zone, up the gap between the zones.
            let (left, right) = (frame(&p, "az-1a"), frame(&p, "az-1c"));
            let Bend::Points(pts) = &pl.bend else { panic!("{pl:?}") };
            assert_eq!(pl.exit, Side::Left, "{axis:?}");
            assert!(pts[0].0 > left.x + left.w && pts[0].0 < right.x, "{axis:?} {pts:?}");
            let t = pl.tracks.first().expect("a track");
            let fan = p.lanes.iter().find(|l| l.tracks.contains(&(across, t.at))).expect("its band");
            assert_eq!(fan.tracks.iter().filter(|x| x.1 == t.at).count(), 1, "{axis:?} {fan:?}");
        }
    }

    // Fails if the line to the other zone's NAT gateway is drawn along its row through a part
    // beside it there, instead of up from its top.
    #[test]
    fn a_part_beside_sends_the_line_to_the_other_zones_nat_gateway_up() {
        let (mut m, d) = grid(&WEB_CASES[0].1.replace("set:\n", "set:\n  nat: single\n"));
        let pri = Area::Subnet(Tier::Private);
        let at = m.nodes.iter().position(|n| n.part == "ecs").unwrap();
        for (k, zone) in ["1a", "1c"].iter().enumerate() {
            m.nodes.insert(at + k, node(&crate::ids::copy_id("lambda.api", zone), "lambda", "lambda.api", pri, Some(k), None));
            m.edges.push(edge("alb", &crate::ids::copy_id("lambda.api", zone), Rel::Main, "http", None));
        }
        let across = m.edges.iter().position(|e| e.from == "ecs-1c" && e.to == "nat-1a").unwrap();
        for axis in [Axis::Right, Axis::Down] {
            let p = lays_out_cleanly("a part beside", &m, &d, axis);
            assert!(icon(&p, "lambda.api@1c").rect.x < icon(&p, "ecs-1c").rect.x);
            assert_eq!(p.lines.iter().find(|l| l.edge == across).unwrap().exit, Side::Top, "{axis:?}");
        }
    }

    // Fails if, with two zones, a NAT gateway per zone and a side line out of the load balancer
    // in their row, that line overlaps or breaks, or the load balancer leaves the NAT gateways' row.
    #[test]
    fn a_side_line_out_of_the_balancer_beside_the_nat_gateways_lays_out_cleanly() {
        let (m, d) = grid(&WEB_CASES[0].1.replace("  - ecs ~> cloudwatch\n", "  - alb ~> cloudwatch\n"));
        let side = m.edges.iter().position(|e| e.from == "alb" && e.to == "cloudwatch").unwrap();
        let p = lays_out_cleanly("side line out of the load balancer", &m, &d, Axis::Down);
        assert_eq!(icon(&p, "alb").rect.y, icon(&p, "nat-1c").rect.y);
        let c = p.crossings.iter().find(|c| c.edge == side).expect("a crossing");
        // Down out of the load balancer, along a track below the public subnets, out by the right side.
        assert_eq!(c.inner_side, Side::Bottom);
        assert!(c.through.inner.iter().all(|q| q.1 > frame(&p, "pub-1c").y + frame(&p, "pub-1c").h), "{c:?}");
        lays_out_cleanly("side line out of the load balancer", &m, &d, Axis::Right);
    }

    // Fails if a line from outside the Region into a part below or beside the VPC is drafted
    // through the VPC, or breaks.
    #[test]
    fn a_line_into_the_region_goes_around_the_vpc() {
        let src = "flows:\n  - user -> cloudfront -> alb -> ecs -> aurora\n  - cloudfront -> s3\n  - ecs -> s3\n  - ecs -> internet\n  - ecs ~> cloudwatch\nset:\n  nat: single\n";
        let (m, d) = grid(src);
        let line = m.edges.iter().position(|e| e.from == "cloudfront" && e.to == "s3").unwrap();
        for axis in [Axis::Right, Axis::Down] {
            let p = lays_out_cleanly("line around the VPC", &m, &d, axis);
            let pl = p.lines.iter().find(|l| l.edge == line).unwrap();
            let Bend::Points(pts) = &pl.bend else { panic!("{axis:?} {pl:?}") };
            let vpc = frame(&p, "vpc");
            assert!(pts.windows(2).all(|s| !hits(s[0], s[1], vpc)), "{axis:?} {pts:?}");
        }
    }

    // Fails if writing a side line before the main lines moves a part on the main lines.
    #[test]
    fn side_line_order_moves_no_main_part() {
        let src = WEB_CASES[0].1;
        let moved = src.replace("  - ecs ~> cloudwatch\n", "").replace("flows:\n", "flows:\n  - ecs ~> cloudwatch\n");
        assert_ne!(src, moved);
        let ((a, da), (b, db)) = (grid(src), grid(&moved));
        for axis in [Axis::Right, Axis::Down] {
            let (pa, pb) = (lays_out_cleanly("web-2az-ja", &a, &da, axis), lays_out_cleanly("side line first", &b, &db, axis));
            let main: Vec<&str> = a.edges.iter().filter(|e| e.rel == Rel::Main).flat_map(|e| [e.from.as_str(), e.to.as_str()]).collect();
            assert!(main.contains(&"alb") && main.contains(&"ecs-1a"));
            for id in main {
                assert_eq!(icon(&pa, id).rect, icon(&pb, id).rect, "{axis:?} {id}");
            }
        }
    }

    // Fails if a line the router draws from the new layout's drafts comes out broken: through a
    // part, a name or another line, or off its draft or its track.
    #[test]
    fn lines_drawn_from_the_vpc_drafts_keep_clear() {
        let r = Rules::builtin();
        let mut broken = Vec::new();
        for (label, m, _, p) in placements() {
            let (_, notes) = crate::route::route_planned(m, &p.layout, &r, &p.lines);
            let named: Vec<&String> = notes.iter().filter(|n| n.contains("edge-")).collect();
            if !named.is_empty() {
                broken.push(format!("{label}: {named:?}"));
            }
        }
        assert!(broken.is_empty(), "{}", broken.join("\n"));
    }

    /// With `ARCHWIRE_SAMPLE_OUT=<dir>`, writes every input laid out along both axes as
    /// `<dir>/<input>-<axis>.drawio`, for the diagram checker. Without it, does nothing.
    #[test]
    fn vpc_samples() {
        let Some(dir) = std::env::var_os("ARCHWIRE_SAMPLE_OUT") else { return };
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let r = Rules::builtin();
        let mut report = String::new();
        for (name, m, d) in inputs() {
            for axis in [Axis::Right, Axis::Down] {
                let file = format!("{name}-{}", axis_name(axis));
                let (x, notes) = crate::arranged_drawio(&m, &d, &r, axis).unwrap_or_else(|e| panic!("{file}: {e:?}"));
                let broken: Vec<&String> = notes.iter().filter(|n| n.contains("edge-")).collect();
                report.push_str(&format!("{file}\t{}\t{broken:?}\n", broken.len()));
                std::fs::write(dir.join(format!("{file}.drawio")), x).unwrap();
            }
        }
        std::fs::write(dir.join("notes.tsv"), report).unwrap();
    }

    // Fails if the grid tells the gateways from other parts by their service names.
    #[test]
    fn the_grid_finds_gateways_whatever_their_key() {
        let names = [("igw", "gate"), ("nat", "exit")];
        let mut services = include_str!("../../../../rules/aws/services.toml").to_string();
        for (from, to) in names {
            let key = format!("key = \"{from}\"");
            assert!(services.contains(&key), "no service {from}");
            services = services.replacen(&key, &format!("key = \"{to}\""), 1);
        }
        let renamed = Rules::load(
            &services,
            include_str!("../../../../rules/aws/rules.toml"),
            include_str!("../../../../rules/aws/labels.toml"),
            include_str!("../../../../rules/aws/links.toml"),
        )
        .unwrap_or_else(|e| panic!("{e:?}"));
        let r = Rules::builtin();
        let mut seen = [0; 2];
        for (name, m, _) in inputs() {
            let mut m2 = m.clone();
            for n in &mut m2.nodes {
                if let Some(k) = names.iter().position(|(from, _)| n.service == *from) {
                    n.service = names[k].1.to_string();
                    seen[k] += 1;
                }
            }
            for axis in [Axis::Right, Axis::Down] {
                let at = |m: &Model, r: &Rules| -> Vec<(String, Rect)> {
                    let p = arrange(m, r, axis).unwrap_or_else(|e| panic!("{name} {}: {e:?}", axis_name(axis)));
                    p.layout.icons.iter().map(|i| (i.id.clone(), i.rect)).collect()
                };
                assert_eq!(at(&m2, &renamed), at(&m, &r), "{name} {}", axis_name(axis));
            }
        }
        assert!(seen.iter().all(|&n| n > 0), "{seen:?}");
    }

    /// `src` (a definition without `set`) with `azs` zones in Japanese, and for each load balancer
    /// in `albs` a certificate and a web ACL in the Region attached to it; with `one_waf`, one web
    /// ACL attached to every load balancer.
    pub(in crate::arrange) fn with_attachments(src: &str, azs: usize, albs: &[&str], one_waf: bool) -> Model {
        let (mut m, _) = grid(&format!("{src}set:\n  azs: {azs}\n  lang: ja\n"));
        let named = |service: &str, alb: &str| alb.split_once('.').map_or(service.to_string(), |(_, t)| format!("{service}.{t}"));
        for alb in albs {
            let acm = named("acm", alb);
            m.nodes.push(node(&acm, "acm", &acm, Area::Region, None, None));
            m.edges.push(edge(&acm, alb, Rel::Assoc, "certificate", None));
        }
        if one_waf {
            m.nodes.push(node("waf", "waf", "waf", Area::Region, None, None));
            for alb in albs {
                m.edges.push(edge("waf", alb, Rel::Assoc, "web_acl", None));
            }
        } else {
            for alb in albs {
                let waf = named("waf", alb);
                m.nodes.push(node(&waf, "waf", &waf, Area::Region, None, None));
                m.edges.push(edge(&waf, alb, Rel::Assoc, "web_acl", None));
            }
        }
        m
    }

    const WEB_JA: &str = "flows:\n  - user -> cloudfront -> alb -> ecs(fargate) -> aurora\n  - cloudfront -> s3\n  - ecs -> internet\n  - ecs ~> cloudwatch\n";
    const CDN_ATTACHED: &str = "  - waf.cdn -- cloudfront\n  - acm.cdn -- cloudfront\n";

    /// The shapes the attachments of a load balancer are tried on, by name: one load balancer with
    /// two and three zones, with and without CloudFront's own attachments; two load balancers each
    /// with its own, and two sharing one web ACL.
    pub(in crate::arrange) fn attachment_shapes() -> Vec<(String, Model)> {
        let two = crate::test_inputs::TWO_WEBS;
        let mut out = vec![
            ("web-2az".to_string(), with_attachments(WEB_JA, 2, &["alb"], false)),
            ("web-2az-cdn".to_string(), with_attachments(&format!("{WEB_JA}{CDN_ATTACHED}"), 2, &["alb"], false)),
            ("web-3az-cdn".to_string(), with_attachments(&format!("{WEB_JA}{CDN_ATTACHED}"), 3, &["alb"], false)),
        ];
        for azs in [2, 3] {
            out.push((format!("two-albs-{azs}az-cdn"), with_attachments(&format!("{two}{CDN_ATTACHED}"), azs, &["alb.web", "alb.admin"], false)));
            out.push((format!("two-albs-{azs}az-one-waf"), with_attachments(two, azs, &["alb.web", "alb.admin"], true)));
        }
        out
    }

    /// Turns along a path: points where it changes between across and along.
    fn turns_of(p: &[Pt]) -> usize {
        p.windows(3).filter(|w| (w[0].1 == w[1].1) != (w[1].1 == w[2].1)).count()
    }

    /// Whether two segments, one across and one along, cross inside both, not at an end.
    fn seg_cross(a: (Pt, Pt), b: (Pt, Pt)) -> bool {
        let (h, v) = if a.0 .1 == a.1 .1 && b.0 .0 == b.1 .0 { (a, b) } else if b.0 .1 == b.1 .1 && a.0 .0 == a.1 .0 { (b, a) } else { return false };
        let (x1, x2) = (h.0 .0.min(h.1 .0), h.0 .0.max(h.1 .0));
        let (y1, y2) = (v.0 .1.min(v.1 .1), v.0 .1.max(v.1 .1));
        x1 < v.0 .0 && v.0 .0 < x2 && y1 < h.0 .1 && h.0 .1 < y2
    }

    /// What the layout gives on a model along an axis, counted from the routed lines.
    pub(in crate::arrange) struct Measures {
        /// The layout's own check: None if it passes, else its errors.
        pub(in crate::arrange) failed: Option<String>,
        /// Notes naming a line, and the faults the router's tests count.
        pub(in crate::arrange) named: Vec<String>,
        pub(in crate::arrange) faults: Vec<(String, String)>,
        /// Crossings of any two lines, of an attachment's line with any, and with a main line.
        pub(in crate::arrange) crossings: usize,
        pub(in crate::arrange) attach_crossings: usize,
        pub(in crate::arrange) attach_main_crossings: usize,
        /// Turns of every line, and of each attachment's line in model order.
        pub(in crate::arrange) turns: usize,
        pub(in crate::arrange) attach_turns: Vec<usize>,
        /// How far each attached part's middle lies from the middle of the part it attaches to,
        /// across plus along.
        pub(in crate::arrange) reach: Vec<i32>,
        /// The diagram, when laid out.
        pub(in crate::arrange) drawio: Option<String>,
    }

    pub(in crate::arrange) fn attachment_measures(m: &Model, axis: Axis) -> Measures {
        let r = Rules::builtin();
        let p = match arrange(m, &r, axis) {
            Err(e) => {
                let failed = Some(e.iter().map(|x| format!("{} {}", x.code, x.message)).collect::<Vec<_>>().join("; "));
                return Measures { failed, named: Vec::new(), faults: Vec::new(), crossings: 0, attach_crossings: 0, attach_main_crossings: 0, turns: 0, attach_turns: Vec::new(), reach: Vec::new(), drawio: None };
            }
            Ok(p) => p,
        };
        let (w, notes) = crate::route::route_planned(m, &p.layout, &r, &p.lines);
        let (faults, named) = crate::route::tests::wire_faults(&p.layout, &w, &notes);
        let inside = |id: &str| m.nodes.iter().any(|n| n.id == id && matches!(n.area, Area::VpcEdge | Area::Subnet(_)));
        let attached = |x: &crate::route::Wire| x.style == crate::route::WireStyle::Assoc && inside(&x.to);
        let paths: Vec<(bool, bool, Vec<Pt>)> = w.iter().map(|x| (attached(x), x.style == crate::route::WireStyle::Main, crate::route::tests::full_path(x, &p.layout))).collect();
        let (mut crossings, mut attach_crossings, mut attach_main_crossings) = (0, 0, 0);
        for (i, a) in paths.iter().enumerate() {
            for b in &paths[i + 1..] {
                let n = a.2.windows(2).flat_map(|s| b.2.windows(2).map(move |t| ((s[0], s[1]), (t[0], t[1])))).filter(|&(s, t)| seg_cross(s, t)).count();
                crossings += n;
                if a.0 || b.0 {
                    attach_crossings += n;
                }
                if (a.0 && b.1) || (b.0 && a.1) {
                    attach_main_crossings += n;
                }
            }
        }
        let centre = |id: &str| {
            let i = icon(&p, id);
            (i.rect.x + ICON / 2, i.rect.y + ICON / 2)
        };
        let reach = m.edges.iter().filter(|e| e.rel == Rel::Assoc && inside(&e.to)).map(|e| (centre(&e.from).0 - centre(&e.to).0).abs() + (centre(&e.from).1 - centre(&e.to).1).abs()).collect();
        let drawio = crate::drawio::write(m, &p.layout, &w, &Diagnostics { notes: notes.clone(), ..Diagnostics::default() }, &r);
        Measures {
            failed: None,
            named,
            faults,
            crossings,
            attach_crossings,
            attach_main_crossings,
            turns: paths.iter().map(|x| turns_of(&x.2)).sum(),
            attach_turns: paths.iter().filter(|x| x.0).map(|x| turns_of(&x.2)).collect(),
            reach,
            drawio: Some(drawio),
        }
    }

    // Fails if a load balancer's certificate or web ACL, laid out right of the VPC with its line
    // run as a side line out of the load balancer, stops the layout or comes out with a line
    // crossing an icon, a name or another line, or a note naming a line, with one or two load
    // balancers, with two or three zones, in either direction.
    #[test]
    fn attachments_of_a_balancer_lay_out_cleanly() {
        let mut bad = Vec::new();
        for (name, m) in attachment_shapes() {
            for axis in [Axis::Down, Axis::Right] {
                let x = attachment_measures(&m, axis);
                if x.failed.is_some() || !x.named.is_empty() || !x.faults.is_empty() {
                    bad.push(format!("{name} {}: {:?} {:?} {:?}", axis_name(axis), x.failed, x.named, x.faults));
                }
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    /// Where an attached part sits against the VPC and the part it attaches to: whether it is right
    /// of the VPC and inside the Region, and the side of the part its line leaves by.
    fn attached_place(p: &Placement, w: &[crate::route::Wire], part: &str, to: &str) -> (bool, bool, Side) {
        let (vpc, region) = (p.layout.rect(VPC_FRAME), p.layout.rect(super::super::layered::REGION_FRAME));
        let r = icon(p, part).rect;
        let right = r.x >= vpc.x + vpc.w;
        let inside = r.x >= region.x && r.x + r.w <= region.x + region.w && r.y >= region.y && r.y + r.h <= region.y + region.h;
        let x = w.iter().find(|x| x.from == part && x.to == to).unwrap_or_else(|| panic!("no line {part} to {to}"));
        (right, inside, x.entry.side)
    }

    // Fails if a load balancer's attached parts leave the Region or stop sitting right of the VPC,
    // if their lines stop leaving the load balancer by its right side (or by its bottom when a part
    // of its row stands right of it), if they come out of the column right
    // of the VPC in another order than their lines' gates, or if with two load balancers the parts
    // of one are joined to the other.
    #[test]
    fn attachments_of_a_balancer_sit_where_chosen() {
        let r = Rules::builtin();
        for (name, m) in attachment_shapes() {
            for axis in [Axis::Down, Axis::Right] {
                let p = arrange(&m, &r, axis).unwrap_or_else(|e| panic!("{name} {}: {e:?}", axis_name(axis)));
                let (w, _) = crate::route::route_planned(&m, &p.layout, &r, &p.lines);
                let attached: Vec<&Edge> = m.edges.iter().filter(|e| e.rel == Rel::Assoc && (e.to == "alb" || e.to.starts_with("alb."))).collect();
                assert!(attached.len() >= 2, "{name}");
                for e in &attached {
                    // Each attached part keeps its own load balancer.
                    let tag = |id: &str| id.split_once('.').map(|(_, t)| t.to_string());
                    if let (Some(a), Some(b)) = (tag(&e.from), tag(&e.to)) {
                        assert_eq!(a, b, "{name}: {} is attached to {}", e.from, e.to);
                    }
                    // Its right side, unless a part of its row inside the VPC stands right of it.
                    let alb = icon(&p, &e.to).rect;
                    let vpc = p.layout.rect(VPC_FRAME);
                    let blocked = p.layout.icons.iter().any(|o| o.rect.y == alb.y && o.rect.x > alb.x && o.rect.x < vpc.x + vpc.w);
                    let side = if blocked { Side::Bottom } else { Side::Right };
                    assert_eq!(attached_place(&p, &w, &e.from, &e.to), (true, true, side), "{name} {} {} to {}", axis_name(axis), e.from, e.to);
                }
                // One column, in the order of the gates the lines leave the VPC by, top to bottom.
                let mut parts: Vec<&str> = attached.iter().map(|e| e.from.as_str()).collect();
                parts.dedup();
                let x0 = icon(&p, parts[0]).rect.x;
                assert!(parts.iter().all(|id| icon(&p, id).rect.x == x0), "{name} {}", axis_name(axis));
                let vpc = p.layout.rect(VPC_FRAME);
                let gate = |id: &str| {
                    w.iter().filter(|x| x.from == id).map(|x| crate::route::tests::full_path(x, &p.layout).into_iter().find(|q| q.0 == vpc.x + vpc.w).expect("through the VPC's right side").1).min().expect("a line")
                };
                let mut by_gate = parts.clone();
                by_gate.sort_by_key(|id| gate(id));
                let mut by_place = parts.clone();
                by_place.sort_by_key(|id| icon(&p, id).rect.y);
                assert_eq!(by_place, by_gate, "{name} {}", axis_name(axis));
            }
        }
    }

    // Fails if a shape cannot be written out. With ARCHWIRE_ATTACH_OUT set, writes every shape in
    // both directions as diagrams and notes, and a table of what each gives.
    #[test]
    #[ignore]
    fn attachment_candidates_for_the_checker() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let dir = std::env::var_os("ARCHWIRE_ATTACH_OUT").map(|d| root.join(d));
        let mut table = String::from("shape\tdirection\tattach\tlayout\tnamed\tfaults\tcrossings\tattach_crossings\tattach_main_crossings\tturns\tattach_turns\treach\n");
        for (name, m) in attachment_shapes() {
            for axis in [Axis::Down, Axis::Right] {
                {
                    let x = attachment_measures(&m, axis);
                    let way = "side";
                    table.push_str(&format!(
                        "{name}\t{}\t{way}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:?}\t{:?}\n",
                        axis_name(axis),
                        x.failed.clone().unwrap_or_else(|| "ok".into()),
                        x.named.len(),
                        x.faults.len(),
                        x.crossings,
                        x.attach_crossings,
                        x.attach_main_crossings,
                        x.turns,
                        x.attach_turns,
                        x.reach
                    ));
                    if let (Some(d), Some(drawio)) = (&dir, &x.drawio) {
                        std::fs::create_dir_all(d).unwrap();
                        let stem = format!("{name}-{}", axis_name(axis));
                        std::fs::write(d.join(format!("{stem}.drawio")), drawio).unwrap();
                        let faults: Vec<String> = x.faults.iter().map(|(id, what)| format!("{id} {what}")).collect();
                        std::fs::write(d.join(format!("{stem}.notes.txt")), format!("{}\n{}\n", x.named.join("\n"), faults.join("\n"))).unwrap();
                    }
                }
            }
        }
        // The same shapes without the load balancer's attachments, and the accepted case with
        // CloudFront's, for comparison.
        let mut bases: Vec<(String, Model)> = vec![
            ("web-2az-base".into(), grid(&format!("{WEB_JA}set:\n  azs: 2\n  lang: ja\n")).0),
            ("web-3az-base".into(), grid(&format!("{WEB_JA}set:\n  azs: 3\n  lang: ja\n")).0),
            ("web-attach-en".into(), grid("flows:\n  - user -> cloudfront -> alb -> ecs\n  - waf -- cloudfront\n  - acm -- cloudfront\n").0),
        ];
        for azs in [2, 3] {
            bases.push((format!("two-albs-{azs}az-base"), grid(&format!("{}set:\n  azs: {azs}\n  lang: ja\n", crate::test_inputs::TWO_WEBS)).0));
        }
        for (name, m) in bases {
            for axis in [Axis::Down, Axis::Right] {
                let x = attachment_measures(&m, axis);
                table.push_str(&format!("{name}\t{}\tnone\t{}\t{}\t{}\t{}\t-\t-\t{}\t-\t-\n", axis_name(axis), x.failed.clone().unwrap_or_else(|| "ok".into()), x.named.len(), x.faults.len(), x.crossings, x.turns));
            }
        }
        if let Some(d) = &dir {
            std::fs::write(d.join("measures.tsv"), &table).unwrap();
        }
        print!("{table}");
    }
}
