# Limits

This page is for archwire 0.1.1 with rules data 2026.12.08. The counts below were measured with rules data 2026.12.04, those under [Data Firehose and Glue beside other parts](#data-firehose-and-glue-beside-other-parts) with 2026.12.05, and those under [Bedrock and OpenSearch beside other parts](#bedrock-and-opensearch-beside-other-parts) with 2026.12.08, by compiling each definition and counting the notes that name a line (see [Notes](report.md#notes)). Notes that explain the drawing, such as the one on auxiliary flows or on three zones, may be there at any count and are not counted. Rules data 2026.12.05 adds EKS, Glue crawlers and jobs, and Data Firehose, and draws every definition without them as 2026.12.04 did, apart from the version in the output. Rules data 2026.12.06 gives ECS the reasons of the VPC and its zones, so a definition whose only part in the VPC is ECS, such as `codepipeline -> ecs`, is drawn instead of stopping; it draws every other definition as 2026.12.05 did, apart from the version and the reasons ECS adds to the VPC and its zones. Rules data 2026.12.07 adds Amazon Bedrock, its agents and knowledge bases, and OpenSearch Service, and draws every definition without them as 2026.12.06 did, apart from the version in the output and the list of services in an `UNKNOWN_SERVICE` error. Rules data 2026.12.08 gives a line from a private subnet to `opensearch` written without a kind, a public domain, its only route, `nat`, with no hole, and stops an answer of `endpoint` for it; it draws every other definition as 2026.12.07 did, apart from the version in the output.

A note naming a line means the diagram is still written, but that line could not avoid every icon, label and other line; look at it in the diagram. `LAYOUT_FAILED` means no diagram is written. Writing fewer parts avoids both. They are limits of this layout, not of AWS.

## Services behind one load balancer

Every service behind the load balancer is copied into each zone, and the load balancer sends a line to each copy. Start from this definition and add `- alb -> ecs.sNN` lines one at a time:

<!-- archwire-test: compile exit=0 -->
```yaml
flows:
  - user -> cloudfront -> alb -> ecs.s01 -> aurora
  - alb -> ecs.s02
  - alb -> ecs.s03
```

| Zones | No note naming a line | Notes naming lines | `LAYOUT_FAILED` |
|---|---|---|---|
| 2 | up to 6 services | from 7 | from 51 |
| 3 (`azs: 3`) | up to 3 services | from 4 | from 34 |

A function behind the load balancer (`- alb -> lambda.f -> aurora`) that is attached to the VPC is copied into each zone and counts as one of these services: five services and one such function with two zones, or two services and one function with three, are drawn without a note naming a line, and one more service gives one. A function outside the VPC is not copied into the zones; with six such functions added to the most services the table allows, the diagram was still drawn without a note naming a line, in both directions. With more than six, the count at which a note appears differs between the directions.

The counts are the same from top to bottom and from left to right. See [issue #11](https://github.com/sagochiko/archwire/issues/11).

## Several load balancers

Start from `- user -> alb.b01 -> ecs.b01` and add lines `- user -> alb.b02 -> ecs.b02` and so on, with two or three zones and in both directions. Up to seven load balancers are drawn without a note naming a line. From eight, the diagram is drawn with such notes, and from 51 the layout stops with `LAYOUT_FAILED` ([issue #16](https://github.com/sagochiko/archwire/issues/16)).

With a certificate and a web ACL attached to each load balancer (`- acm.b01 -- alb.b01` and `- waf.b01 -- alb.b01`, and so on), up to three load balancers are drawn without a note naming a line, and from four the diagram is drawn with such notes. The compile also gets slower with each load balancer added ([issue #17](https://github.com/sagochiko/archwire/issues/17)).

With two zones in a top-to-bottom diagram, the row of load balancers and the Internet Gateway sit over the second zone, and the space over the first zone stays empty ([issue #13](https://github.com/sagochiko/archwire/issues/13)).

In a VPC without private subnets, a line from a load balancer to a part outside the VPC, such as `alb.a ~> cloudwatch` with `alb.b` to its right, leaves from the right side of the load balancer and crosses the load balancer to its right, and a note names the line. The dashed line of a certificate or web ACL attached to that load balancer does the same ([issue #14](https://github.com/sagochiko/archwire/issues/14)).

## A CI/CD pipeline beside the VPC

The pipeline was measured on 936 definitions: a Web architecture with ECS, with EC2 and RDS, or with two load balancers and the pipeline deploying to both services; the same Web architecture beside an API whose function is outside the VPC, or with a bucket that is also the pipeline's source and sends events through a queue to a function, the pipeline deploying to ECS or to that function; and a function attached to the VPC behind API Gateway. The pipeline deploys with CodePipeline's own deploy action or through CodeDeploy, with or without a source bucket; there is nothing more, or a line from the first part it deploys to to S3, CloudWatch, Secrets Manager or SQS; with two and three zones, in both directions, and with the routes answered `nat` and `endpoint`. 8 stopped with `UNSUPPORTED`: a function that reads the queue and also sends to it closes a loop. Of the 928 drawn, 12 were drawn with notes naming a line, and the same definitions without the pipeline had none. These are examples of them; the list is not complete, and other shapes not measured may have such notes too.

Two load balancers, each with ECS behind it and the pipeline deploying to both, from left to right with a line from one service to CloudWatch:

<!-- archwire-test: compile exit=0 -->
```yaml
flows:
  - user -> alb.a -> ecs.a -> aurora
  - user -> alb.b -> ecs.b
  - codepipeline -> codebuild -> ecr
  - codepipeline -> ecs.a
  - ecs.a -> ecr
  - codepipeline -> ecs.b
  - ecs.b -> ecr
  - ecs.a ~> cloudwatch
set:
  direction: right
choose:
  route.[ecs.a].ecr: nat
  route.[ecs.b].ecr: nat
```

The notes name the lines from the first copies of the two services to their NAT gateway. With two zones from top to bottom, a line from `ecs.a` to Secrets Manager in place of the one to CloudWatch is drawn without such notes.

Two pipelines deploying to one service, with three zones from left to right. With rules data 2026.12.05 this definition is drawn without notes naming a line, in English and in Japanese, so it is no longer one of them:

<!-- archwire-test: compile exit=0 -->
```yaml
flows:
  - user -> cloudfront -> alb -> ecs -> aurora
  - codepipeline.a -> codebuild -> ecr
  - codepipeline.a -> ecs
  - codepipeline.b -> codedeploy -> ecs
  - ecs -> ecr
set:
  azs: 3
  direction: right
choose:
  route.ecs.ecr: nat
```

A source bucket that also sends its events through a queue to a function, which keeps the bucket out of the pipeline's frame; the notes name the image pull, the line from the function to DynamoDB with `endpoint`, and a line from the pipeline to ECS:

<!-- archwire-test: compile exit=0 -->
```yaml
flows:
  - user -> cloudfront -> alb -> ecs -> aurora
  - s3.source -> codepipeline -> codebuild -> ecr
  - codepipeline -> ecs
  - ecs -> ecr
  - s3.source -> sqs -> lambda.x -> dynamodb
set:
  lang: ja
choose:
  route.ecs.ecr: endpoint
```

With EC2 and RDS in place of ECS and Aurora, three zones and the deploy through CodeDeploy (`codepipeline -> codedeploy -> ec2`), the notes name the lines from CodeDeploy to the first two copies of EC2 and the line from the function to DynamoDB.

From left to right with two zones in Japanese, a source bucket and CodeDeploy deploying to ECS with the image pulled through a VPC endpoint, the line from ECS to the Aurora reader and the image pull are named when ECS is written without its kind:

<!-- archwire-test: compile exit=0 -->
```yaml
flows:
  - user -> cloudfront -> alb -> ecs -> aurora
  - s3.source -> codepipeline -> codebuild -> ecr
  - codepipeline -> codedeploy -> ecs
  - ecs -> ecr
set:
  direction: right
  lang: ja
choose:
  route.ecs.ecr: endpoint
```

Written as `ecs(fargate)`, the name under the icons is wider and the same definition is drawn without such notes, in English and in Japanese; in English it is the acceptance case `tests/cases/web-codedeploy-en-right`.

The lines from the pipeline into the VPC go one to each copy of the part they deploy to, so a VPC with a pipeline can be a band of tracks taller than the same VPC without it, and its top-left corner stays where it was.

## Data Firehose and Glue beside other parts

Data Firehose and the Glue crawler and job were measured on 1,952 different definitions: a Web architecture with ECS, EKS or EC2, a function attached to the VPC, or an API without a VPC, beside a part sending to Firehose, a subscription filter (`cloudwatch -> firehose`), the same with Firehose's own auxiliary flow back to CloudWatch (`firehose ~> cloudwatch`), a bucket starting a function that sends to Firehose, a function attached to the VPC starting a Glue job, a crawler and a job started by functions, or a job started by Step Functions; with and without a pipeline deploying to the first service, two and three zones, both directions, both languages, named parts, and the routes answered `nat` and `endpoint`. None stopped. 92 were drawn with notes naming a line, 50 in English and 42 in Japanese; these are examples, and other shapes not measured may have such notes too. The same definitions without Firehose and Glue have none. A note naming a line is one that names the line's id (`edge-…`), in either language.

| Language | Direction | Pipeline | Main and auxiliary flows between CloudWatch and Firehose | Other definitions |
|---|---|---|---|---|
| English | top to bottom | no | 12 of 60 | 0 of 184 |
| English | top to bottom | yes | 16 of 60 | 12 of 184 |
| English | left to right | no | 0 of 60 | 0 of 184 |
| English | left to right | yes | 2 of 60 | 8 of 184 |
| Japanese | top to bottom | no | 12 of 60 | 0 of 184 |
| Japanese | top to bottom | yes | 12 of 60 | 12 of 184 |
| Japanese | left to right | no | 0 of 60 | 0 of 184 |
| Japanese | left to right | yes | 2 of 60 | 4 of 184 |

56 of them write `cloudwatch -> firehose` and `firehose ~> cloudwatch` in one definition, so a main flow and an auxiliary flow join the same two parts in opposite directions. From left to right the two parts stand level, and the auxiliary line leaves Firehose by its bottom and enters CloudWatch by its bottom, below both names, so it crosses neither the main line between them nor its label ([issue #70](https://github.com/sagochiko/archwire/issues/70)). The smallest example is drawn without notes naming a line, in English and in Japanese:

<!-- archwire-test: compile exit=0 case=firehose-back-en-right -->
```yaml
flows:
  - user -> apigateway(http) -> lambda.api
  - cloudwatch -> firehose -> s3.logs
  - firehose ~> cloudwatch
set:
  direction: right
```

4 of the 56 are drawn from left to right: a function attached to the VPC behind API Gateway, with three zones, the pipeline, Firehose's transformation function and the Glue Data Catalog, and the route answered `endpoint`. The notes name the label of the line from CloudWatch to Firehose and the line from the pipeline to the copy of the function in the third zone, and in Japanese the line from Firehose to CloudWatch too. Without `firehose ~> cloudwatch` all 4 have no such notes.

The other 52 are drawn from top to bottom, and in all of them a service or a function also sends its own logs to CloudWatch (`ecs ~> cloudwatch`, `lambda ~> cloudwatch`). In `user -> alb -> ecs -> aurora` with `ecs ~> cloudwatch`, the auxiliary line leaves Firehose by its right side and runs up beside the main line from CloudWatch, where that line's label sits, round the top of CloudWatch and into its left side. In 48 the notes name the label of the line from CloudWatch to Firehose and the line from Firehose to CloudWatch, with lines from the pipeline to copies of the service where there is one, and in 4, in English with the pipeline and an API without a VPC, the label of the line from Firehose to CloudWatch and the line from the function to CloudWatch. Without `firehose ~> cloudwatch`, 28 of the 52 have no such notes.

The other 36 definitions with such notes all have the pipeline. In 28, 14 in each language, a service in the VPC sends its logs to CloudWatch (`ecs ~> cloudwatch`) and CloudWatch to Firehose, and the notes name the label of the line from CloudWatch to Firehose and lines from the pipeline to copies of the service; the same definitions with `cloudwatch -> sns` in place of Firehose have none. In 8, 6 in English and 2 in Japanese, a function attached to the VPC behind API Gateway is beside a bucket starting a function, drawn from left to right, and the notes name the label of the line from the bucket and lines from the pipeline to copies of the function; with a queue in place of Firehose or Glue, the 6 in English still have notes naming a line and the 2 in Japanese have none.

## Bedrock and OpenSearch beside other parts

Bedrock and OpenSearch were measured on 740 different definitions, each of nine heads beside each of eight shapes. The heads are `user -> alb -> ecs -> aurora`, `user -> cloudfront -> alb -> ec2 -> rds`, `user -> alb -> ec2 -> aurora`, `ec2 -> aurora`, `user -> alb -> eks -> aurora`, `user -> alb -> ecs(fargate) -> rds`, two load balancers (`user -> alb.a -> ecs.a -> aurora` and `user -> alb.b -> ecs.b`), `user -> apigateway(http) -> lambda -> aurora` (a function attached to the VPC), and `user -> apigateway(http) -> lambda -> dynamodb` (an API without a VPC). The shapes, where the head's ECS, EC2, EKS or function (`ecs.a` with two load balancers) is the sender, are: the sender to `bedrock`; the sender to `opensearch`; the sender to `opensearch(serverless)`; `eventbridge -> lambda.r -> bedrockkb -> opensearch(serverless)` with `s3.docs -> bedrockkb -> bedrock`; `eventbridge -> lambda.ag -> bedrockagent -> lambda.act -> dynamodb` with `bedrockagent -> bedrockkb -> opensearch(serverless)`, `s3.docs -> bedrockkb -> bedrock` and `bedrockagent -> bedrock`; the same with `lambda.act -> aurora`, which attaches the action group function to the VPC; `s3.docs -> bedrockkb -> opensearch` alone; and the sender to `bedrock` and to `opensearch` with `eventbridge -> lambda.ag -> bedrockagent -> bedrock`. Each is written with two and three zones (one definition without zones when there is no VPC), both directions and both languages. Where routes are left to choose, every route is answered `endpoint`, then every route `nat`; a line to `opensearch` without a kind leaves no route to choose, and the same definition made twice is counted once. None stopped, none gave `LAYOUT_FAILED`, and none had a note naming a line, counted by the line's id (`edge-…`) in the note, in either language. 120 of them write `ec2 -> opensearch` or `ec2 -> opensearch(serverless)`. These are the shapes measured; other shapes may have such notes.

A function that invokes an agent and the function the agent invokes for its action group are written as two parts, such as `lambda.api` and `lambda.action`; written as one, the main flows close a loop and the definition stops with `UNSUPPORTED`:

<!-- archwire-test: compile exit=0 -->
```yaml
flows:
  - user -> apigateway(http) -> lambda.api -> bedrockagent -> lambda.action -> dynamodb
  - bedrockagent -> bedrockkb -> opensearch(serverless)
  - s3.docs -> bedrockkb -> bedrock
  - bedrockagent -> bedrock
```

## Diagrams that are harder to read than they could be

Each of these diagrams is correct.

- In a top-to-bottom diagram without a VPC, where a line from the users comes down past them, or where the users come into a CloudFront from its right, two or more parts attached to CloudFront (WAF, Certificate Manager, Route 53) stand one under the other to its right, which makes the row of global services tall ([issue #4](https://github.com/sagochiko/archwire/issues/4)). With a VPC they sit in CloudFront's row; where they cannot be split between its two sides (a line from CloudFront runs round the VPC, or the left side would reach past the Region), or three of them in a narrow Region, the row reaches past the Region's right edge and the diagram is wider than the Region.
- An auxiliary line from the load balancer to a part right of the VPC, such as `alb ~> s3`, can go round the far side of that part and enter it from the right ([issue #5](https://github.com/sagochiko/archwire/issues/5)).
- With two zones, each NAT gateway sits to the right of the ECS copy in its zone, so in the first zone the line from the load balancer to ECS crosses the line from ECS to the NAT gateway ([issue #6](https://github.com/sagochiko/archwire/issues/6)).
- In a left-to-right diagram, S3 fed by CloudFront sits below the VPC, so the line to it is long ([issue #15](https://github.com/sagochiko/archwire/issues/15)).
- In a left-to-right diagram, a line between two parts in the Region can go round outside the Region frame where no way inside is open: some lines from a CI/CD pipeline to the services it deploys to, mostly to the second of two services, some image pulls from ECS to ECR, and, with seven load balancers each with a certificate and a web ACL, the dashed line of one web ACL. The line is clear of icons, text and other lines, and no note names it ([issue #66](https://github.com/sagochiko/archwire/issues/66)).
- In a left-to-right Japanese diagram with two zones, EC2 above Aurora and no public subnet, the label of a line from EC2 to S3 or Systems Manager through a VPC endpoint is written on one line and crosses the sides of the private subnet, the zone and the VPC. The gap between the VPC and the part right of it is too narrow for the label stacked in three lines.

## What this version does not draw

A connection or shape not listed in [Which connections are accepted](definition.md#which-connections-are-accepted) stops with `UNSUPPORTED`. These are not drawn in this version:

- A Lambda function is drawn in a VPC only in its private subnets, and only when it sends a main flow to Aurora or RDS. The line from a function to Aurora or RDS is drawn directly; RDS Proxy is not drawn.
- RDS is drawn only as a Multi-AZ DB instance deployment, a primary and one standby. A Single-AZ deployment (no setting drops the standby), a Multi-AZ DB cluster deployment, read replicas and RDS Proxy are not drawn. RDS is reached only by ECS, EC2 and a Lambda function, and sends only an auxiliary flow to CloudWatch (`rds ~> cloudwatch`); `rds -> s3`, `rds -> internet` and the main flows from RDS stop with `UNSUPPORTED`.
- A route answered with `endpoint` adds no VPC endpoint icon.
- The endpoint types of API Gateway (edge-optimized, Regional, private) and WebSocket APIs are not drawn. WAF does not attach to API Gateway; `waf` attaches only to `cloudfront` and `alb`. Which API types support AWS WAF is in the AWS comparison [Choose between REST APIs and HTTP APIs](https://docs.aws.amazon.com/apigateway/latest/developerguide/http-api-vs-rest.html).
- Cognito identity pools are not drawn; a user's upload straight to S3 is one line, `user -> s3`.
- Route 53 attaches only to CloudFront (`route53 -- cloudfront`). It cannot be attached to a load balancer or API Gateway, and it cannot be written on a main or auxiliary flow, such as `user -> route53` or `route53 -> cloudfront`. Hosted zone types, health checks and routing policies are not drawn.
- A KMS key attaches only to S3 and DynamoDB (`kms -- s3`, `kms -- dynamodb`). It cannot be attached to Aurora, RDS, ECS, Lambda, Secrets Manager or other services, and multi-Region keys are not drawn.
- AWS Secrets Manager is drawn only as the target of a main flow from ECS, EC2 or a Lambda function (`ecs -> secretsmanager`, `ec2 -> secretsmanager`, `lambda -> secretsmanager`). It cannot be attached with `--`, Aurora's or RDS's own secret for its master user (`aurora -> secretsmanager`, `rds -> secretsmanager`) and rotation functions (`secretsmanager -> lambda`) are not drawn, and a route answered with `endpoint` adds no VPC endpoint icon here either.
- Events between EventBridge, SNS, SQS, Lambda, S3 and DynamoDB streams are drawn only along the pairs in the list. A stream invokes only a function (`dynamodb -> lambda`), and only a function or a bucket sends events to an event bus (`lambda -> eventbridge`, `s3 -> eventbridge`). The kinds of SNS topics and SQS queues (standard or FIFO) and dead-letter queues are not drawn. A queue or a topic does not send to ECS or EC2 (`sqs -> ecs` stops); a service that reads a queue is written as the function it invokes.
- A service does not call a load balancer (`ecs -> alb`), and API Gateway does not send to ECS (`apigateway -> ecs`). The load balancer is not a starting point.
- A main flow back to a part it left through a part outside the subnets of the VPC, such as `lambda.a -> sqs -> lambda.a`, stops with `UNSUPPORTED`.
- A main flow that leaves the subnets of the VPC and comes back into them, such as `ecs -> s3 -> lambda` with the function reaching Aurora, stops with `UNSUPPORTED`. Leaving the subnets without coming back, or coming into them from outside, is drawn.
- The settings of Security Lake's subscribers are not drawn; a function that reads the queue Security Lake notifies through can be drawn after it, as `securitylake -> sqs -> lambda`. Lake Formation and rollup Regions are not drawn.
- A CI/CD pipeline is drawn with CodePipeline, CodeBuild, CodeDeploy and ECR, and its source is an S3 bucket (`s3 -> codepipeline`) or not drawn. CodeCommit and sources outside AWS, such as GitHub, Bitbucket or GitLab, are not drawn. A blue/green deployment to ECS through CodeDeploy is one line, `codedeploy -> ecs`: the switch between the load balancer's target groups is not drawn. CodeBuild is drawn outside the VPC, and CodeBuild attached to a VPC is not drawn. A function pulling its container image from ECR (`lambda -> ecr`) stops with `UNSUPPORTED`, and the pipeline's artifact bucket is not drawn. The pipeline's type (V1 or V2) is not drawn, although the Amazon EC2, AWS Lambda and Amazon EKS deploy actions (`codepipeline -> ec2`, `codepipeline -> lambda`, `codepipeline -> eks`) work only in V2 type pipelines. A function that writes to the bucket the pipeline takes its source from, written with `lambda -> s3.source` and `s3.source -> codepipeline -> codedeploy -> lambda`, closes a loop of main flows and stops with `UNSUPPORTED`.
- EKS is drawn once in the private subnet of each zone, like ECS, to show where the workloads run; this is not the unit of a node group. The control plane, node groups, Pods, Kubernetes Services, EKS Auto Mode, Karpenter and a Network Load Balancer in front of the cluster are not drawn. archwire does not draw CodeDeploy deploying to EKS (`codedeploy -> eks` stops with `UNSUPPORTED`). `eks(fargate)` changes only the name: its copies get the same default reason as plain `eks`, AWS's recommendation to put nodes in private subnets, although Pods on Fargate run only in private subnets, because a Fargate profile accepts "only private subnets with no direct route to an Internet Gateway" ([Define which Pods use AWS Fargate when launched](https://docs.aws.amazon.com/eks/latest/userguide/fargate-profile.html)). archwire does not check what Fargate does not support either, such as mounting Secrets Manager secrets with the AWS Secrets and Configuration Provider.
- A Glue crawler or job is drawn only in the Region outside the VPC: a job that reaches Aurora or RDS through the VPC (`gluejob -> aurora`, `gluejob -> rds`) is not drawn. An EventBridge rule starting a job (`eventbridge -> gluejob`), Glue workflows and triggers, and AWS Glue DataBrew are not drawn.
- archwire draws Data Firehose delivering only to S3 and invoking only a transformation function, although Firehose can also deliver to other destinations. Delivery to OpenSearch, Redshift, Splunk, Apache Iceberg tables or HTTP endpoints, Kinesis Data Streams as a source, VPC flow logs, web ACL logs (`waf -> firehose`) and an EventBridge rule targeting a stream (`eventbridge -> firehose`) are not drawn.
- Amazon Bedrock is drawn as the models (`bedrock`), Amazon Bedrock Agents Classic (`bedrockagent`) and Amazon Bedrock Knowledge Bases (`bedrockkb`), each in the Region outside the VPC. AWS writes that Amazon Bedrock Agents "is now Amazon Bedrock Agents Classic and will no longer be open to new customers starting on July 30, 2026" ([Amazon Bedrock Agents Classic maintenance mode](https://docs.aws.amazon.com/bedrock/latest/userguide/agents-classic-maintenance-mode.html)); archwire draws an agent all the same. Amazon Bedrock AgentCore, guardrails, Prompt management, vector stores other than OpenSearch (such as S3 Vectors or Aurora), and an OpenSearch Service domain in a VPC are not drawn: `opensearch` is drawn only in the Region outside the VPC, and its kind changes only the name. Firehose delivering to OpenSearch (`firehose -> opensearch`) and Step Functions invoking a model (`stepfunctions -> bedrock`) are not drawn either.
- A line from a private subnet to `opensearch` written without a kind, a public domain, leaves no route to choose and goes out through NAT gateways; an answer of `endpoint` for it stops with `BAD_CHOICE`. Under "Considerations and limitations for OpenSearch Service" AWS writes that "You can only use interface VPC endpoints to connect to VPC domains. Public domains aren't supported." ([Access Amazon OpenSearch Service using an OpenSearch Service-managed VPC endpoint](https://docs.aws.amazon.com/opensearch-service/latest/developerguide/vpc-interface-endpoints.html)). A line to `opensearch(serverless)` leaves the route to choose, `endpoint` or `nat`. For OpenSearch Serverless AWS writes that "You can use AWS PrivateLink to create a private connection between your VPC and Amazon OpenSearch Serverless", and under "DNS resolution of Classic collection endpoints" that "Clients in VPCs that don't have an OpenSearch Serverless VPC endpoint or clients in public networks can use the public Route 53 resolver and access the collections and Dashboards with those IP addresses" ([Data plane access through AWS PrivateLink](https://docs.aws.amazon.com/opensearch-service/latest/developerguide/serverless-vpc.html)), so `endpoint` fits `opensearch(serverless)`, and `nat` fits it when the collection's network policy allows access from public networks: "The network settings for an Amazon OpenSearch Serverless collection determine whether the collection is accessible over the internet from public networks, or whether it must be accessed privately" ([Network access for Amazon OpenSearch Serverless](https://docs.aws.amazon.com/opensearch-service/latest/developerguide/serverless-network.html)).
- More than one VPC, Transit Gateway, on-premises networks, several accounts and other clouds are not drawn.
- archwire does not simulate failures, show migration stages, compare a diagram with Terraform, or read a `.drawio` file back into a definition.
