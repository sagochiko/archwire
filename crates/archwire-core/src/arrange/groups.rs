//! Tests of the frame round a group of parts: a CI/CD pipeline beside the VPC.

use crate::layout::{Layout, Rect};
use crate::model::Axis;
use crate::rules::Rules;

/// The web definition with a pipeline that builds an image, deploys it to ECS through CodeDeploy
/// and from a source bucket, and the image pulled back by ECS.
const WEB_PIPELINE: &str = "flows:\n  - user -> cloudfront -> alb -> ecs(fargate) -> aurora\n  - s3.source -> codepipeline -> codebuild -> ecr\n  - codepipeline -> codedeploy -> ecs\n  - ecs -> ecr\nchoose:\n  route.ecs.ecr: nat\n";

/// The same web definition with a bucket in place of the pipeline, reached the same way, so the
/// VPC holds the same parts and lines.
const WEB: &str = "flows:\n  - user -> cloudfront -> alb -> ecs(fargate) -> aurora\n  - ecs -> s3.data\nchoose:\n  route.ecs.[s3.data]: nat\n";

/// The pipeline's parts and the bucket only feeding it.
const MEMBERS: [&str; 5] = ["s3.source", "codepipeline", "codebuild", "codedeploy", "ecr"];

fn laid(src: &str, axis: Axis) -> Layout {
    let r = Rules::builtin();
    let (m, d) = crate::inference::infer(&crate::def::parse(src).unwrap(), &r);
    let m = m.unwrap_or_else(|| panic!("{src}{:?}", d.errors));
    super::arrange(&m, &r, axis).unwrap_or_else(|e| panic!("{axis:?}: {e:?}\n{src}")).layout
}

fn frame(l: &Layout, id: &str) -> Option<Rect> {
    l.frames.iter().find(|f| f.id == id).map(|f| f.rect)
}

/// What a part's icon and name take together.
fn boxed(l: &Layout, id: &str) -> Rect {
    let i = l.icons.iter().find(|i| i.id == id).unwrap_or_else(|| panic!("no icon {id}"));
    let n = crate::measure::name_area(i);
    let (x0, y0) = (i.rect.x.min(n.x), i.rect.y);
    Rect { x: x0, y: y0, w: (i.rect.x + i.rect.w).max(n.x + n.w) - x0, h: (n.y + n.h).max(i.rect.y + i.rect.h) - y0 }
}

// Fails if the pipeline's parts and its source bucket are not held by one frame named for the
// pipeline inside the Region, or anything else is in it, along either axis.
#[test]
fn the_pipeline_and_its_source_bucket_sit_in_one_frame() {
    for axis in [Axis::Down, Axis::Right] {
        let l = laid(WEB_PIPELINE, axis);
        let f = l.frames.iter().find(|f| f.id == "group-cicd").unwrap_or_else(|| panic!("{axis:?}: no group frame"));
        assert_eq!((f.label.as_str(), f.parent.as_deref()), ("CI/CD pipeline", Some("region")), "{axis:?}");
        for i in &l.icons {
            let inside = MEMBERS.contains(&i.id.as_str());
            assert_eq!(i.parent.as_deref() == Some("group-cicd"), inside, "{axis:?}: {} in {:?}", i.id, i.parent);
        }
        let ja = laid(&format!("{WEB_PIPELINE}set:\n  lang: ja\n"), axis);
        assert_eq!(ja.frames.iter().find(|f| f.id == "group-cicd").map(|f| f.label.as_str()), Some("CI/CD パイプライン"));
    }
}

// Fails if the frame does not stand right of the VPC running down and below it running right, or
// comes nearer the VPC than 80 pixels, or the VPC's top-left corner moves more than a few
// pixels for it.
#[test]
fn the_frame_stands_beside_the_vpc_and_leaves_it_in_place() {
    for axis in [Axis::Down, Axis::Right] {
        let (with, without) = (laid(WEB_PIPELINE, axis), laid(WEB, axis));
        let (vpc, g) = (frame(&with, "vpc").unwrap(), frame(&with, "group-cicd").unwrap());
        let gap = match axis {
            Axis::Down => g.x - (vpc.x + vpc.w),
            Axis::Right => g.y - (vpc.y + vpc.h),
        };
        assert!(gap >= 80, "{axis:?}: {gap} between the VPC and the group frame");
        let before = frame(&without, "vpc").unwrap();
        assert!((vpc.x - before.x).abs() <= 5 && (vpc.y - before.y).abs() <= 5, "{axis:?}: the VPC moved from {before:?} to {vpc:?}");
        // The VPC may grow, by the bands its lines into the pipeline's targets take, not shrink.
        assert!(vpc.w >= before.w && vpc.h >= before.h, "{axis:?}: {before:?} {vpc:?}");
    }
}

// Fails if the parts in the frame sit nearer one of its sides than the other, or the frame does
// not keep room round them and below its name, or the Region does not keep its margin round it.
#[test]
fn the_parts_sit_in_the_middle_of_their_frame() {
    for axis in [Axis::Down, Axis::Right] {
        for src in [WEB_PIPELINE.to_string(), format!("{WEB_PIPELINE}set:\n  lang: ja\n")] {
            let l = laid(&src, axis);
            let g = frame(&l, "group-cicd").unwrap();
            let boxes: Vec<Rect> = MEMBERS.iter().map(|id| boxed(&l, id)).collect();
            let left = boxes.iter().map(|b| b.x).min().unwrap() - g.x;
            let right = g.x + g.w - boxes.iter().map(|b| b.x + b.w).max().unwrap();
            assert!((left - right).abs() <= 1, "{axis:?}: {left} left and {right} right\n{src}");
            assert!(left >= 20, "{axis:?}: {left}");
            let top = l.icons.iter().filter(|i| MEMBERS.contains(&i.id.as_str())).map(|i| i.rect.y).min().unwrap() - g.y;
            let bottom = g.y + g.h - boxes.iter().map(|b| b.y + b.h).max().unwrap();
            assert!(top >= 40 && bottom >= 20, "{axis:?}: {top} above and {bottom} below");
            let region = frame(&l, "region").unwrap();
            assert!(region.x + region.w - (g.x + g.w) >= 30 && region.y + region.h - (g.y + g.h) >= 30, "{axis:?}: {region:?} {g:?}");
        }
    }
}

// Fails if a diagram without a VPC draws a group frame or moves the pipeline out of the Region.
#[test]
fn without_a_vpc_the_pipeline_has_no_frame() {
    let src = "flows:\n  - s3.source -> codepipeline -> codebuild -> ecr\n  - codepipeline -> s3.site\n";
    for axis in [Axis::Down, Axis::Right] {
        let l = laid(src, axis);
        assert!(frame(&l, "group-cicd").is_none(), "{axis:?}");
        assert!(l.icons.iter().all(|i| i.parent.as_deref() == Some("region")), "{axis:?}");
    }
}

// Fails if a line between the pipeline and a part inside the VPC does not cross the VPC's right
// side, or a definition with the pipeline names a line it could not draw, along either axis.
#[test]
fn lines_between_the_pipeline_and_the_vpc_cross_its_right_side() {
    let r = Rules::builtin();
    for axis in [Axis::Down, Axis::Right] {
        let (m, _) = crate::inference::infer(&crate::def::parse(WEB_PIPELINE).unwrap(), &r);
        let m = m.unwrap();
        let p = super::arrange(&m, &r, axis).unwrap();
        let vpc = p.layout.rect("vpc");
        let crossing: Vec<(String, String, (i32, i32))> = p
            .crossings
            .iter()
            .map(|c| (m.edges[c.edge].from.clone(), m.edges[c.edge].to.clone(), c.through.gate))
            .filter(|(f, t, _)| MEMBERS.iter().any(|x| x == f || x == t))
            .collect();
        assert!(crossing.len() >= 3, "{axis:?}: {crossing:?}");
        for (f, t, gate) in &crossing {
            assert_eq!(gate.0, vpc.x + vpc.w, "{axis:?}: {f} -> {t} at {gate:?}");
        }
        let src = format!("{WEB_PIPELINE}set:\n  direction: {}\n", if axis == Axis::Down { "down" } else { "right" });
        let out = crate::compile(&src);
        assert_eq!(out.diagnostics.exit_code(), 0, "{:?}", out.diagnostics.errors);
        let broken: Vec<&String> = out.diagnostics.notes.iter().filter(|n| n.contains("edge-")).collect();
        assert!(broken.is_empty(), "{axis:?}: {broken:?}");
    }
}

// Fails if the frame is drawn without its reason, or the reason does not name it as added.
#[test]
fn the_frame_carries_its_reason() {
    let out = crate::compile(WEB_PIPELINE);
    let d: Vec<_> = out.diagnostics.derived.iter().filter(|d| d.target == "group-cicd").collect();
    assert_eq!(d.len(), 1, "{:?}", out.diagnostics.derived);
    assert!(d[0].added && d[0].rule == "cicd-parts-in-one-frame", "{:?}", d[0]);
    let x = out.drawio.unwrap();
    let line = x.lines().find(|l| l.starts_with("<object id=\"group-cicd\"")).expect("the frame is written");
    assert!(line.contains("added=\"1\"") && line.contains("rule=\"cicd-parts-in-one-frame\"") && line.contains("kind=\"default\""), "{line}");
    // Without a VPC there is no frame and no reason for one.
    let alone = crate::compile("flows:\n  - codepipeline -> codebuild -> ecr\n");
    assert!(alone.diagnostics.derived.iter().all(|d| d.target != "group-cicd"));
    assert!(!alone.drawio.unwrap().contains("group-cicd"));
}

// Fails if one of the shapes this version does not draw is accepted.
#[test]
fn pipeline_shapes_not_drawn_stop() {
    for src in [
        "flows:\n  - codepipeline -> codedeploy -> s3\n",
        "flows:\n  - codepipeline -> codebuild -> ecr -> ecs\n",
        "flows:\n  - user -> alb -> ecs\n  - codepipeline -> codebuild -> ecs\n",
        "flows:\n  - user -> apigateway(http) -> lambda\n  - lambda -> ecr\n  - codepipeline -> codebuild -> ecr\n",
        "flows:\n  - ec2 -> rds\n  - codebuild -> ec2\n",
        "flows:\n  - codecommit -> codepipeline\n",
    ] {
        let out = crate::compile(src);
        assert!(out.drawio.is_none() && out.diagnostics.exit_code() == 1, "{src}");
        let codes: Vec<&str> = out.diagnostics.errors.iter().map(|e| e.code.as_str()).collect();
        assert!(codes.iter().all(|c| ["UNSUPPORTED", "UNKNOWN_SERVICE"].contains(c)), "{src}{codes:?}");
    }
}

// Fails if a pipeline deploying to ECS, EC2 or a function attached to the VPC, beside other
// Region parts, stops or names a line it could not draw, with two or three zones, either way
// the lines run, and the image pulled through a NAT gateway or an endpoint.
#[test]
fn pipelines_beside_the_usual_shapes_draw_cleanly() {
    let shapes = [
        "  - user -> cloudfront -> alb -> ecs -> aurora\n  - user -> apigateway(http) -> lambda.api -> dynamodb\n  - codepipeline -> codebuild -> ecr\n  - codepipeline -> lambda.api\n  - lambda.api -> sqs\n",
        "  - user -> cloudfront -> alb -> ecs -> aurora\n  - user -> apigateway(http) -> lambda.api -> dynamodb\n  - s3.source -> codepipeline -> codedeploy -> lambda.api\n  - lambda.api -> s3.data\n",
        "  - user -> alb -> ec2 -> rds\n  - codepipeline -> ec2\n",
        "  - user -> apigateway(http) -> lambda.f -> aurora\n  - codepipeline -> lambda.f\n",
        "  - user -> cloudfront -> alb -> ecs -> aurora\n  - user -> apigateway(http) -> lambda.api -> dynamodb\n  - codepipeline -> lambda.api\n  - codepipeline -> ecs\n",
        "  - user -> cloudfront -> alb -> ecs -> aurora\n  - codepipeline -> codebuild -> ecr\n  - codepipeline -> ecs\n  - ecs -> ecr\n  - ecs ~> cloudwatch\n",
        "  - user -> alb -> ec2 -> rds\n  - s3.source -> codepipeline -> codedeploy -> ec2\n  - ec2 -> secretsmanager\n",
        "  - user -> apigateway(http) -> lambda.f -> aurora\n  - codepipeline -> codedeploy -> lambda.f\n",
        "  - user -> cloudfront -> alb -> ecs -> aurora\n  - cloudfront -> s3.site\n  - s3.source -> codepipeline -> codebuild -> ecr\n  - codepipeline -> s3.site\n  - codepipeline -> codedeploy -> ecs\n  - ecs -> ecr\n",
    ];
    for flows in shapes {
        for (way, azs, route) in [("down", 2, "nat"), ("right", 2, "endpoint"), ("down", 3, "endpoint"), ("right", 3, "nat")] {
            let mut src = format!("flows:\n{flows}set:\n  direction: {way}\n  azs: {azs}\n");
            let routes: Vec<&str> = [("ecs -> ecr", "route.ecs.ecr"), ("ec2 -> secretsmanager", "route.ec2.secretsmanager")]
                .iter()
                .filter(|(line, _)| flows.contains(line))
                .map(|(_, hole)| *hole)
                .collect();
            if !routes.is_empty() {
                src.push_str("choose:\n");
                for hole in routes {
                    src.push_str(&format!("  {hole}: {route}\n"));
                }
            }
            let out = crate::compile(&src);
            assert_eq!(out.diagnostics.exit_code(), 0, "{src}{:?}", out.diagnostics.errors);
            let broken: Vec<&String> = out.diagnostics.notes.iter().filter(|n| n.contains("edge-")).collect();
            assert!(broken.is_empty(), "{src}{broken:?}");
        }
    }
}

/// The placement of `WEB_PIPELINE` and its model, along `axis`.
fn placed(axis: Axis) -> (crate::model::Model, super::Placement) {
    let r = Rules::builtin();
    let m = crate::inference::infer(&crate::def::parse(WEB_PIPELINE).unwrap(), &r).0.unwrap();
    let p = super::arrange(&m, &r, axis).unwrap();
    (m, p)
}

fn whats(problems: &[crate::diag::Problem]) -> Vec<String> {
    problems.iter().map(|p| p.message.clone()).collect()
}

// Fails if the layout's check lets a part outside the pipeline into the pipeline's frame, or lets
// the frame come into the VPC's frame.
#[test]
fn the_check_keeps_other_parts_and_the_vpc_out_of_the_frame() {
    let r = Rules::builtin();
    for axis in [Axis::Down, Axis::Right] {
        let (m, p) = placed(axis);
        assert!(super::check::check(&m, &r, &p).is_empty(), "{axis:?}");
        let g = p.layout.rect("group-cicd");
        let mut moved = p.clone();
        let cf = moved.layout.icons.iter_mut().find(|i| i.id == "cloudfront").unwrap();
        (cf.rect.x, cf.rect.y) = (g.x + g.w - 70, g.y + g.h - 100);
        let got = whats(&super::check::check(&m, &r, &moved));
        assert!(got.iter().any(|w| w.contains("cloudfront and group-cicd without staying out of the group's frame")), "{axis:?}: {got:?}");
        let mut over = p.clone();
        let vpc = over.layout.rect("vpc");
        let f = over.layout.frames.iter_mut().find(|f| f.id == "group-cicd").unwrap();
        (f.rect.x, f.rect.y) = (vpc.x + vpc.w - 10, vpc.y + vpc.h - 10);
        let got = whats(&super::check::check(&m, &r, &over));
        assert!(got.iter().any(|w| w.contains("group-cicd without staying out of the VPC's frame")), "{axis:?}: {got:?}");
    }
}

// Fails if the layout's check accepts a line between the pipeline and the VPC when the frame does
// not lie past the VPC across the main axis, or the line crosses another side of the VPC.
#[test]
fn the_check_wants_lines_to_the_vpc_to_reach_round_to_the_frame() {
    let r = Rules::builtin();
    for axis in [Axis::Down, Axis::Right] {
        let (m, p) = placed(axis);
        let vpc = p.layout.rect("vpc");
        let mut before = p.clone();
        let f = before.layout.frames.iter_mut().find(|f| f.id == "group-cicd").unwrap();
        match axis {
            Axis::Down => f.rect.x = vpc.x + vpc.w - 1,
            Axis::Right => f.rect.y = vpc.y + vpc.h - 1,
        }
        let got = whats(&super::check::check(&m, &r, &before));
        assert!(got.iter().any(|w| w.contains("edge-codedeploy-to-ecs-1a without running round the VPC to its group")), "{axis:?}: {got:?}");
        let mut left = p.clone();
        let c = left.crossings.iter_mut().find(|c| m.edges[c.edge].from == "codedeploy").unwrap();
        c.through.gate.0 = vpc.x;
        let got = whats(&super::check::check(&m, &r, &left));
        assert!(got.iter().any(|w| w.contains("without running round the VPC to its group")), "{axis:?}: {got:?}");
    }
}

// Fails if CodePipeline's own deploy actions to a function and to EC2 instances stop, if a
// function CodePipeline deploys to is moved into or out of the VPC by that line (it is in the VPC
// only when it reaches Aurora or RDS), or if the lines into the VPC do not cross its right side.
#[test]
fn codepipeline_deploys_straight_to_functions_and_instances() {
    let r = Rules::builtin();
    let cases = [
        ("flows:\n  - user -> apigateway(http) -> lambda -> dynamodb\n  - codepipeline -> codebuild\n  - codepipeline -> lambda\n", "lambda", false),
        ("flows:\n  - user -> apigateway(http) -> lambda -> aurora\n  - codepipeline -> lambda\n", "lambda-1a", true),
        ("flows:\n  - user -> alb -> ec2 -> rds\n  - s3.source -> codepipeline -> ec2\n", "ec2-1a", true),
    ];
    for (src, target, in_vpc) in cases {
        for axis in [Axis::Down, Axis::Right] {
            let (m, d) = crate::inference::infer(&crate::def::parse(src).unwrap(), &r);
            let m = m.unwrap_or_else(|| panic!("{src}{:?}", d.errors));
            let node = m.nodes.iter().find(|n| n.id == target).unwrap_or_else(|| panic!("no {target}\n{src}"));
            assert_eq!(matches!(node.area, crate::model::Area::Subnet(_)), in_vpc, "{src}");
            let p = super::arrange(&m, &r, axis).unwrap_or_else(|e| panic!("{axis:?}: {e:?}\n{src}"));
            for c in p.crossings.iter().filter(|c| m.edges[c.edge].from == "codepipeline") {
                let vpc = p.layout.rect("vpc");
                assert_eq!(c.through.gate.0, vpc.x + vpc.w, "{axis:?}\n{src}");
            }
            let way = if axis == Axis::Down { "down" } else { "right" };
            let out = crate::compile(&format!("{src}set:\n  direction: {way}\n"));
            assert_eq!(out.diagnostics.exit_code(), 0, "{src}{:?}", out.diagnostics.errors);
            let broken: Vec<&String> = out.diagnostics.notes.iter().filter(|n| n.contains("edge-")).collect();
            assert!(broken.is_empty(), "{axis:?}: {broken:?}\n{src}");
        }
    }
}
