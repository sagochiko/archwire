# archwire

[日本語](https://github.com/sagochiko/archwire/blob/main/README.ja.md)

archwire turns a short definition of how services connect into a draw.io diagram of an AWS architecture. It works by rules, not by an AI. The same definition, compiled by the same version of archwire with the same rules data, gives the same diagram, byte for byte, on macOS and Linux.

Every part or setting archwire adds on its own carries a reason, in the report and in the diagram. Where a setting is left out, archwire uses its default and says so. Where the connections alone cannot decide the architecture, archwire does not pick: it returns a hole in the report for you to answer in the definition. This is version 0.1.1.

## Example

Save this as `web.yaml`:

<!-- archwire-test: compile exit=0 file=web.yaml -->
```yaml
flows:
  - user -> cloudfront -> alb -> ecs(fargate) -> aurora
  - cloudfront -> s3
  - ecs -> internet
  - ecs ~> cloudwatch
```

<!-- archwire-test: run exit=0 -->
```sh
archwire compile web.yaml -o web.drawio
```

The command writes `web.drawio`, prints a JSON report, and exits with 0. This is the diagram:

![The diagram archwire writes for web.yaml, from top to bottom: users, CloudFront, and inside the Tokyo Region frame a VPC with the Internet Gateway at its top, two Availability Zones side by side with a NAT gateway in each public subnet, the Application Load Balancer on the border between the zones, ECS and Aurora in the private subnets, and S3 and CloudWatch to the right of the VPC](https://raw.githubusercontent.com/sagochiko/archwire/main/assets/web-2az.png)

The VPC, the Internet Gateway, the subnets, the second Availability Zone, the NAT gateways and the Aurora writer and reader are not in the definition. archwire adds them, and each has a reason in the report and on the part in the `.drawio` file. Open the file in draw.io to look at it or edit it. An API without a VPC, a function in a VPC, and more are in [Examples](https://github.com/sagochiko/archwire/blob/main/docs/examples.md).

## Install

archwire is published on PyPI as a wheel that carries the command, for macOS and Linux. With [uv](https://docs.astral.sh/uv/), run it without installing:

```sh
uvx archwire --version
```

Or install it with `uv tool install archwire` or `pip install archwire`. Rust is not needed for these.

To build from source, you need a recent stable Rust toolchain:

```sh
git clone https://github.com/sagochiko/archwire.git
cd archwire
cargo install --path crates/archwire
```

This puts `archwire` in Cargo's bin folder, usually `~/.cargo/bin`.

## Use

```sh
archwire compile <definition> -o <diagram.drawio>
archwire set <definition> <place> <value>
archwire list
```

`compile` writes the diagram and prints the report as JSON on standard output. To keep the report, redirect it:

<!-- archwire-test: run exit=0 -->
```sh
archwire compile web.yaml -o web.drawio > web.json
```

| Exit code | Meaning |
|---|---|
| 0 | The diagram was written and nothing is left undecided. |
| 1 | The definition or a file has an error. No diagram is written, and a file left at the `-o` path by an earlier compile is removed, or reported as `CANNOT_WRITE` when it cannot be. The report is still printed. |
| 2 | The diagram was written, but at least one hole is left. |

A hole is a decision the connections alone cannot make. Add `- ecs -> s3` to `web.yaml` and compile again: traffic from ECS to S3 can leave the VPC through a VPC endpoint or a NAT gateway, so the report has the hole `route.ecs.s3` with the choices `endpoint` and `nat`. The diagram is still written, with that line grey and dashed, and the exit code is 2. The other kind of hole is the kind of an API Gateway written without `(http)` or `(rest)`.

<!-- archwire-test: append file=web.yaml line="  - ecs -> s3" -->
<!-- archwire-test: compile file=web.yaml exit=2 holes=route.ecs.s3 -->

`set` rewrites one place in the definition and leaves every other line as it was. Answer the hole with it and compile again; the exit code is 0:

<!-- archwire-test: run exit=0 -->
```sh
archwire set web.yaml choose.route.ecs.s3 endpoint
archwire compile web.yaml -o web.drawio
```

`list` prints, as JSON, the services, the accepted connections and the settings a definition can use, taken from the built-in rules data, so that a program writing definitions, such as an AI agent, does not need to read the documents first:

<!-- archwire-test: run exit=0 -->
```sh
archwire list > list.json
```

How to write a definition and answer each hole is in [Writing a definition](https://github.com/sagochiko/archwire/blob/main/docs/definition.md). The report's fields, the reasons stored in the diagram and the fields of `list` are in [Reading the report](https://github.com/sagochiko/archwire/blob/main/docs/report.md).

## Use from Claude Code

[`skills/archwire`](https://github.com/sagochiko/archwire/blob/main/skills/archwire/SKILL.md) is a skill for Claude Code. With it, you describe an architecture in your own words, and the agent writes the definition, compiles it and shows the diagram. Copy the folder into your skills folder:

```sh
git clone https://github.com/sagochiko/archwire.git
cp -r archwire/skills/archwire ~/.claude/skills/
```

The skill tells the agent to read `archwire list` before writing, to ask you when a hole needs an answer, and to come back to you instead of dropping or replacing a part when archwire cannot draw what you asked for.

## Supported architectures

- A Web architecture with an Application Load Balancer, ECS, EKS or EC2, and Aurora (MySQL or PostgreSQL compatible, if written) or RDS (MySQL, PostgreSQL, MariaDB, Oracle or SQL Server, if written; drawn as a Multi-AZ DB instance deployment with a primary and a standby), in one VPC with two or three Availability Zones; a Lambda function can also be a target of the load balancer
- An API without a VPC, with CloudFront, S3, API Gateway, Lambda, DynamoDB and Cognito
- Both in one definition, with a Lambda function that reaches Aurora or RDS drawn in the VPC
- A flow from detection to notification, from GuardDuty, Inspector, Security Hub, Config or CloudTrail to EventBridge, SNS, Step Functions or Systems Manager, and the configuration history Config delivers to S3
- A Step Functions state machine started by API Gateway (HTTP API or REST API) or an EventBridge rule, whose tasks call Lambda, DynamoDB, SQS, SNS or Systems Manager
- Log analysis with Security Lake, Athena and the Glue Data Catalog
- A KMS key attached to an S3 bucket or a DynamoDB table
- Secrets read from AWS Secrets Manager by ECS, EC2 or a Lambda function, with the route out of the VPC left for you to choose
- Route 53 attached to a CloudFront distribution, drawn as an association because DNS only answers the name and the users' traffic does not pass through it
- Events between EventBridge, SNS, SQS, Lambda and S3, such as a queue between two functions, a topic fanned out to queues, event notifications from a bucket, events a bucket sends to EventBridge, flows that start at a bucket without users, the stream of a DynamoDB table, or events a function sends to an event bus
- EC2 instances in private subnets that start flows of their own
- A CI/CD pipeline with CodePipeline, CodeBuild, CodeDeploy and ECR, from an S3 source bucket to ECS, EC2 or a Lambda function, with CodePipeline's own deploy actions or through CodeDeploy, drawn in a frame of its own beside the VPC; CodePipeline also deploys to EKS. CodeCommit, sources outside AWS such as GitHub, the switch between target groups in a blue/green deployment, CodeBuild in a VPC, a function pulling its image from ECR and the pipeline's artifact bucket are not drawn
- EKS drawn once in each private subnet like ECS, to show where its workloads run; the control plane, node groups and Pods are not drawn
- A Glue crawler started by a Lambda function and an ETL job started by a Lambda function or Step Functions, reading and writing S3 and sending their state changes to EventBridge, with the Glue Data Catalog attached
- A Data Firehose stream that EC2, ECS, EKS, a Lambda function or a CloudWatch Logs subscription filter puts records into, delivering to S3 through a transformation function
- Amazon Bedrock: a model invoked by a Lambda function, ECS, EKS or EC2, an agent a function invokes with its action group function and knowledge base, a knowledge base that ingests from S3 and stores its vectors in OpenSearch Service or OpenSearch Serverless, and an application on Lambda, ECS, EKS or EC2 that reads and writes OpenSearch

A diagram has at most one VPC. The Region is `ap-northeast-1`, the only one in this version. Labels are in English, or in Japanese with `lang: ja` under `set`. Diagrams run from top to bottom, or from left to right with `direction: right`. Every service and setting is listed in [Writing a definition](https://github.com/sagochiko/archwire/blob/main/docs/definition.md#services).

## Limitations

archwire checks the services and connections against what this version supports. Only the connections listed in [Which connections are accepted](https://github.com/sagochiko/archwire/blob/main/docs/definition.md#which-connections-are-accepted) are accepted, and anything else stops with `UNSUPPORTED`.

A crowded diagram can have lines that cannot avoid every icon, label and other line. The diagram is still written, and the report has a note naming each such line. Past a point, the layout stops with `LAYOUT_FAILED`. The measured counts, such as how many services one load balancer takes, and what this version does not draw are in [Limits](https://github.com/sagochiko/archwire/blob/main/docs/limits.md).

A diagram that compiles is consistent under these rules. It does not mean the architecture is guaranteed to work in AWS.

## Documentation and contributing

- [Writing a definition](https://github.com/sagochiko/archwire/blob/main/docs/definition.md), [Reading the report](https://github.com/sagochiko/archwire/blob/main/docs/report.md), [Examples](https://github.com/sagochiko/archwire/blob/main/docs/examples.md), [Limits](https://github.com/sagochiko/archwire/blob/main/docs/limits.md), [Rules](https://github.com/sagochiko/archwire/blob/main/docs/rules.md)
- [Contributing](https://github.com/sagochiko/archwire/blob/main/CONTRIBUTING.md), for the tests, the diagram checks, and how to report a problem
- [Issues](https://github.com/sagochiko/archwire/issues)

## License

Apache License 2.0, see [LICENSE](https://github.com/sagochiko/archwire/blob/main/LICENSE). Where some of the style strings, colors and shape names come from is in [NOTICE](https://github.com/sagochiko/archwire/blob/main/NOTICE).

archwire is not an official AWS tool and is not affiliated with Amazon Web Services.
