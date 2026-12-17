# Writing a definition

A definition is a text file with up to three sections: `flows`, `set` and `choose`. Only `flows` is required. Only a small part of YAML is accepted, so that `archwire set` can change one place by editing a single line. There are no lists inside lists, no quoting, no multi-line values and no anchors. A `#` starts a comment that runs to the end of the line. Blank lines and Windows line endings are fine. Section headings start at the left edge, and the lines under them are indented with spaces. archwire also reads a definition indented with tabs, but YAML does not allow tabs for indentation, so other YAML tools reject such a file.

<!-- archwire-test: compile exit=0 -->
```yaml
flows:
  - user -> cloudfront -> alb -> ecs(fargate) -> aurora
  - cloudfront -> s3
  - ecs -> s3
  - ecs -> internet
  - ecs ~> cloudwatch
  - waf -- cloudfront
set:
  azs: 3
  lang: ja
choose:
  route.ecs.s3: nat
```

## flows

Each line is `- ` followed by parts joined by connection symbols. A line may chain several parts, and `a -> b -> c` means `a -> b` and `b -> c`. The same line written twice counts once.

A part is a service name made of `a-z`, `0-9` and `_`, optionally followed by a name after a dot and a kind in parentheses, in that order: `service[.name][(kind)]`, such as `ecs(fargate)`, `s3.web` or `apigateway.public(http)`. Names after a dot are described under [Naming parts](#naming-parts).

There are three connection symbols.

`->` is a main flow, the path traffic takes. `~>` is an auxiliary flow, such as logs going to CloudWatch. It is drawn as a dashed line, and archwire does not work out a network route for it. `--` is an association, for something attached to something else. Write the thing being attached first. An association is drawn as a dashed line without an arrowhead, because nothing flows along it. Which connections are accepted is listed under [Which connections are accepted](#which-connections-are-accepted). `waf`, `acm` and `route53` are attachments: they may not be the source or the target of `->` or `~>`. `cognito` is attached to API Gateway with `--`, and may be the target of one main flow only, the sign-in `user -> cognito`; it may not be the source of `->` or `~>`.

One pair of parts can be connected with one relation only. `ecs -> s3` together with `ecs ~> s3` is the error `CONFLICTING_RELATION`. Direction matters. `lambda -> sqs` and `sqs -> lambda` are two different pairs.

The order of the lines changes the diagram only through the main flows and through the associations among themselves. The main flows are read in the order they are written, so where a part first appears on them decides where it goes in its rank. The associations of one part keep the order they are written in, which decides where the parts attached to it go, see [How the parts are laid out](#how-the-parts-are-laid-out). The auxiliary flows may be written in any order, and the auxiliary flows and associations anywhere among the main flows: the diagram is the same, byte for byte. So `- alb ~> cloudwatch` written before or after `- ecs ~> cloudwatch`, or before the main flows, gives the same file.

### With a VPC or without

A definition that writes a service that sits in a VPC (`alb`, `ecs`, `eks`, `ec2`, `aurora` or `rds`) is drawn with one VPC, as described under [Definitions with a VPC](#definitions-with-a-vpc). A definition without them is drawn without a VPC, as described under [Definitions without a VPC](#definitions-without-a-vpc). Which settings may be written depends on this, see [set](#set).

The other services can be written in either. In a definition with a VPC, a Lambda function that sends a main flow to Aurora or RDS is attached to the VPC, as described under [A function attached to the VPC](#a-function-attached-to-the-vpc). Every other part of those services is drawn outside the VPC, as it would be without one.

### Services

| Name | Service | Kinds | Where it is drawn |
|---|---|---|---|
| `user` | Users | | outside the AWS Cloud frame |
| `internet` | The internet. Only as the target of `->`, see below | | not drawn |
| `cloudfront` | Amazon CloudFront | | in the AWS Cloud frame, outside the Region |
| `waf` | AWS WAF. Only as `waf -- cloudfront` or `waf -- alb` | | in the AWS Cloud frame, outside the Region, when attached to `cloudfront`; in the Region, right of the VPC, when attached to `alb` |
| `acm` | AWS Certificate Manager. Only as `acm -- cloudfront` or `acm -- alb` | | in the AWS Cloud frame, outside the Region, when attached to `cloudfront`; in the Region, right of the VPC, when attached to `alb` |
| `route53` | Amazon Route 53. Only as `route53 -- cloudfront` | | in the AWS Cloud frame, outside the Region |
| `alb` | Application Load Balancer | | in the VPC, spanning the public subnets |
| `ecs` | Amazon ECS | `fargate` | in the VPC, in each private subnet |
| `eks` | Amazon EKS, drawn as the place its workloads run | `fargate` | in the VPC, in each private subnet |
| `ec2` | Amazon EC2 | | in the VPC, in each private subnet |
| `aurora` | Amazon Aurora | `mysql`, `postgresql` | in the VPC, the writer and readers in the private subnets |
| `rds` | Amazon RDS, drawn as a Multi-AZ DB instance deployment | `mariadb`, `mysql`, `oracle`, `postgresql`, `sqlserver` | in the VPC, the primary in the private subnet of the first zone and the standby in that of the second |
| `s3` | Amazon S3 | | in the Region |
| `cloudwatch` | Amazon CloudWatch | | in the Region |
| `apigateway` | Amazon API Gateway | `http`, `rest` | in the Region |
| `lambda` | AWS Lambda | | in the Region, or in each private subnet of the VPC when it sends a main flow to `aurora` or `rds` |
| `dynamodb` | Amazon DynamoDB | | in the Region |
| `cognito` | Amazon Cognito user pool. Only as `user -> cognito` or `cognito -- apigateway` | | in the Region |
| `guardduty` | Amazon GuardDuty | | in the Region |
| `inspector` | Amazon Inspector | | in the Region |
| `securityhub` | AWS Security Hub | | in the Region |
| `config` | AWS Config | | in the Region |
| `cloudtrail` | AWS CloudTrail | | in the Region |
| `eventbridge` | Amazon EventBridge | | in the Region |
| `sns` | Amazon SNS | | in the Region |
| `stepfunctions` | AWS Step Functions | | in the Region |
| `ssm` | AWS Systems Manager | | in the Region |
| `athena` | Amazon Athena | | in the Region |
| `glue` | AWS Glue Data Catalog. Only as `glue -- athena`, `glue -- gluecrawler`, `glue -- gluejob` or `glue -- firehose` | | in the Region |
| `gluecrawler` | AWS Glue crawler | | in the Region |
| `gluejob` | AWS Glue ETL job | | in the Region |
| `kms` | AWS KMS key. Only as `kms -- s3` or `kms -- dynamodb` | | in the Region |
| `securitylake` | Amazon Security Lake | | in the Region |
| `sqs` | Amazon SQS | | in the Region |
| `secretsmanager` | AWS Secrets Manager. Only as the target of `ecs ->`, `ec2 ->` or `lambda ->` | | in the Region |
| `codepipeline` | AWS CodePipeline | | in the Region; with a VPC, in the CI/CD pipeline frame beside the VPC |
| `codebuild` | AWS CodeBuild | | in the Region; with a VPC, in the CI/CD pipeline frame beside the VPC |
| `codedeploy` | AWS CodeDeploy | | in the Region; with a VPC, in the CI/CD pipeline frame beside the VPC |
| `ecr` | Amazon ECR | | in the Region; with a VPC, in the CI/CD pipeline frame beside the VPC |
| `firehose` | Amazon Data Firehose | | in the Region |
| `bedrock` | Amazon Bedrock, the models | | in the Region |
| `bedrockagent` | Amazon Bedrock Agents Classic, an agent | | in the Region |
| `bedrockkb` | Amazon Bedrock Knowledge Bases, a knowledge base | | in the Region |
| `opensearch` | Amazon OpenSearch Service | `serverless` | in the Region |

The Internet Gateway and the NAT gateways are added by archwire and cannot be written. Writing `nat` is `UNKNOWN_SERVICE`.

A kind is written once or on every mention of the part. `ecs(fargate)` on one line and plain `ecs` on another are the same part, and both get the kind. Two different kinds for one part are the error `CONFLICTING_OPTION`. `fargate` changes the icon's label to Amazon ECS (Fargate), and on `eks` to Amazon EKS (Fargate); the EKS icon stays the same. `mysql` and `postgresql` change the name of the Aurora writer and readers to Amazon Aurora MySQL or Amazon Aurora PostgreSQL; the icon, the place and the lines stay those of plain `aurora`, which can still be written without a kind. `http` and `rest` change the label of API Gateway to Amazon API Gateway with HTTP API or REST API on the next line. Leaving out the kind of `apigateway` leaves a hole, see [The kind of API Gateway](#the-kind-of-api-gateway).

A certificate used with CloudFront lives in US East (N. Virginia), whatever Region the diagram shows, so archwire draws `acm` outside the Region frame with `us-east-1` on the line under its name, and records the reason with its AWS source.

A certificate attached to a load balancer, `acm -- alb`, is drawn inside the Region frame, because certificates in Certificate Manager are Regional resources; its reason is `alb-certificate-in-load-balancer-region`. A web ACL attached to a load balancer, `waf -- alb`, is drawn inside the Region frame too, because a web ACL is in the same Region as the resources it protects; its reason is `regional-web-acl-in-resource-region`. One part is drawn in one place, so one `acm` or `waf` cannot be attached to both CloudFront and a load balancer, see [Which connections are accepted](#which-connections-are-accepted).

A KMS key attached to a bucket or a table, `kms -- s3` or `kms -- dynamodb`, is drawn inside the Region frame, with or without a VPC, and joined to the bucket or table by a dashed line labelled Encryption key. It stands for the key the bucket or table is encrypted with. One `kms` may be attached to both S3 and DynamoDB, and a key can be named like any other part (`kms.assets -- s3`). A key cannot be attached to Aurora, ECS, Lambda or any other service, see [What this version does not draw](limits.md#what-this-version-does-not-draw).

Route 53 attached to a distribution, `route53 -- cloudfront`, is drawn in the AWS Cloud frame outside the Region, next to CloudFront like WAF and Certificate Manager, and joined to it by a dashed line labelled Alias record. It stands for the DNS record that points a domain name at the distribution. DNS only answers the name, and the users' traffic does not pass through Route 53, so it is drawn as an association and not on the main flow: `user -> route53` and `route53 -> cloudfront` stop with `UNSUPPORTED`. One `route53` may be attached to several distributions, and it can be named like any other part (`route53.apex -- cloudfront`). Route 53 cannot be attached to a load balancer or API Gateway, see [What this version does not draw](limits.md#what-this-version-does-not-draw).

Amazon EKS, `eks`, is placed like ECS: once in the private subnet of each Availability Zone. Each copy shows where the cluster's workloads run in that zone; it is not the unit of a node group: a managed node group spans every subnet it is given. The control plane, node groups, Pods and Kubernetes Services are not drawn. EKS accepts the same connections as ECS, except CodeDeploy: `codepipeline -> eks` is CodePipeline's Amazon EKS deploy action, which AWS documents as available only for V2 type pipelines (archwire does not draw the pipeline's type), and `codedeploy -> eks` stops with `UNSUPPORTED`. The part gets `eks-workload-in-private`, a default, for its subnets, and gives the VPC `eks-cluster-in-vpc` and the zones `eks-subnets-two-azs`, both constraints.

### Naming parts

The same name is the same part. To draw two parts of one service, give each a name after a dot:

<!-- archwire-test: compile exit=0 -->
```yaml
flows:
  - user -> cloudfront -> s3.web
  - user -> apigateway(http) -> lambda -> dynamodb
  - lambda -> s3.uploads
set:
  lang: ja
```

`s3.web` and `s3.uploads` are two buckets. The diagram shows the name on the line under the service's name, so the first bucket reads Amazon S3 and then web. The part's id in the report and in the `.drawio` file is the name as written, such as `s3.web`. With `direction: right` added under `set`, this definition and its expected output are the acceptance case `tests/cases/api-names-ja`.

Names work the same way in a definition with a VPC:

<!-- archwire-test: compile exit=0 case=web-named-ja -->
```yaml
flows:
  - user -> cloudfront -> alb -> ecs.web -> aurora.web
  - alb -> ecs.admin -> aurora.admin
set:
  lang: ja
```

This draws two services and two databases behind one load balancer, and is the acceptance case `tests/cases/web-named-ja`. A part drawn once in each zone gets one id per zone. For a part without a name the id is the name, a hyphen and the zone, such as `ecs-1a`; for a named part it is the name, `@` and the zone, such as `ecs.web@1a` and `aurora.admin@1c`. `@` cannot be written in a name, so these ids cannot collide with another part's id. A route hole puts a named part in square brackets, such as `route.ecs.[s3.web]` or `route.[lambda.api].s3`; see [choose](#choose). The hole for the kind of a named API Gateway has no brackets: `apigateway.public` gives `kind.apigateway.public`.

A VPC can hold more than one load balancer, each with a name:

<!-- archwire-test: compile exit=0 case=web-two-albs-ja -->
```yaml
flows:
  - user -> cloudfront -> alb.web -> ecs.web -> aurora.web
  - user -> alb.admin -> ecs.admin -> aurora.admin
set:
  lang: ja
```

This draws two load balancers, each with its own service and database, and is the acceptance case `tests/cases/web-two-albs-ja`. Where the load balancers go is described under [How the parts are laid out with a VPC](#how-the-parts-are-laid-out-with-a-vpc).

The name after the dot is made of `a-z`, `0-9` and `-`. It may not start or end with `-`, and a part has at most one dot. It is at most 24 characters long; a longer one is the error `NAME_TOO_LONG`, for example `lambda.resize-images-for-the-web` in `- user -> apigateway(http) -> lambda.resize-images-for-the-web` gives `at` `flows[0][2]` and `got` `resize-images-for-the-web`. `--` is always read as the association symbol, even inside a name, so `s3.foo--bar` is read as `s3.foo -- bar`; in `- user -> cloudfront -> s3.foo--bar` that gives `UNKNOWN_SERVICE` for `bar` at `flows[0][3]`. Write the kind after the name: `apigateway.public(http)`.

## Which connections are accepted

The accepted connections are listed pair by pair in `rules/aws/links.toml`, and the same list holds for every definition. Anything not in the list is `UNSUPPORTED`, with the line in `at` and the connection in `got`.

| From | Symbol | To | Line label |
|---|---|---|---|
| `user` | `->` | `cloudfront` | HTTPS |
| `user` | `->` | `apigateway` | HTTPS |
| `user` | `->` | `alb` | HTTPS |
| `user` | `->` | `cognito` | Sign-in |
| `user` | `->` | `s3` | Upload/Download |
| `user` | `->` | `athena` | Query |
| `cloudfront` | `->` | `s3` | Static files |
| `cloudfront` | `->` | `apigateway` | HTTPS |
| `cloudfront` | `->` | `alb` | HTTPS |
| `cloudfront` | `~>` | `s3` | Logs |
| `cloudfront` | `~>` | `cloudwatch` | Logs and metrics |
| `waf` | `--` | `cloudfront` | Web ACL |
| `acm` | `--` | `cloudfront` | Certificate |
| `acm` | `--` | `alb` | Certificate |
| `waf` | `--` | `alb` | Web ACL |
| `route53` | `--` | `cloudfront` | Alias record |
| `apigateway` | `->` | `lambda` | Invoke |
| `apigateway` | `~>` | `cloudwatch` | Logs and metrics |
| `cognito` | `--` | `apigateway` | JWT authorizer for `http`, Cognito authorizer for `rest`, Verify tokens while the kind is undecided |
| `lambda` | `->` | `dynamodb` | Read/Write |
| `lambda` | `->` | `s3` | Read/Write |
| `lambda` | `->` | `aurora` | Read/Write to the writer, Read to a reader |
| `lambda` | `->` | `internet` | Outbound |
| `lambda` | `~>` | `cloudwatch` | Logs and metrics |
| `alb` | `->` | `ecs` | HTTP |
| `alb` | `~>` | `s3` | Logs |
| `alb` | `~>` | `cloudwatch` | Logs and metrics |
| `ecs` | `->` | `aurora` | Read/Write to the writer, Read to a reader |
| `ecs` | `->` | `s3` | Read/Write |
| `ecs` | `->` | `dynamodb` | Read/Write |
| `ecs` | `->` | `cloudwatch` | Logs and metrics |
| `ecs` | `->` | `internet` | Outbound |
| `ecs` | `~>` | `s3` | Logs |
| `ecs` | `~>` | `cloudwatch` | Logs and metrics |
| `alb` | `->` | `ec2` | HTTP |
| `alb` | `->` | `lambda` | Invoke |
| `ec2` | `->` | `aurora` | Read/Write to the writer, Read to a reader |
| `ec2` | `->` | `s3` | Read/Write |
| `ec2` | `->` | `dynamodb` | Read/Write |
| `ec2` | `->` | `cloudwatch` | Logs and metrics |
| `ec2` | `->` | `ssm` | HTTPS |
| `ec2` | `->` | `internet` | Outbound |
| `ec2` | `~>` | `s3` | Logs |
| `ec2` | `~>` | `cloudwatch` | Logs and metrics |
| `aurora` | `->` | `s3` | Read/Write |
| `aurora` | `->` | `internet` | Outbound |
| `aurora` | `~>` | `cloudwatch` | Logs and metrics |
| `ecs` | `->` | `rds` | Read/Write |
| `ec2` | `->` | `rds` | Read/Write |
| `lambda` | `->` | `rds` | Read/Write |
| `rds` | `~>` | `cloudwatch` | Logs and metrics |
| `guardduty` | `->` | `eventbridge` | Findings |
| `guardduty` | `->` | `securityhub` | Findings |
| `inspector` | `->` | `eventbridge` | Findings |
| `inspector` | `->` | `securityhub` | Findings |
| `securityhub` | `->` | `eventbridge` | Findings |
| `config` | `->` | `eventbridge` | Compliance changes |
| `config` | `->` | `securityhub` | Findings |
| `config` | `->` | `sns` | Notifications |
| `config` | `->` | `ssm` | Remediation |
| `config` | `->` | `s3` | Configuration history |
| `cloudtrail` | `->` | `s3` | Log files |
| `cloudtrail` | `->` | `cloudwatch` | Logs |
| `cloudtrail` | `->` | `eventbridge` | API calls |
| `cloudwatch` | `->` | `sns` | Alarms |
| `eventbridge` | `->` | `sns` | Rule |
| `eventbridge` | `->` | `stepfunctions` | Rule |
| `eventbridge` | `->` | `ssm` | Rule |
| `stepfunctions` | `->` | `sns` | Publish |
| `stepfunctions` | `->` | `lambda` | Invoke |
| `stepfunctions` | `->` | `ssm` | Call |
| `stepfunctions` | `->` | `dynamodb` | Read/Write |
| `stepfunctions` | `->` | `sqs` | Send messages |
| `apigateway` | `->` | `stepfunctions` | Start execution |
| `eventbridge` | `->` | `lambda` | Rule |
| `eventbridge` | `->` | `sqs` | Rule |
| `sns` | `->` | `lambda` | Notifications |
| `sns` | `->` | `sqs` | Notifications |
| `sqs` | `->` | `lambda` | Messages |
| `lambda` | `->` | `sqs` | Send messages |
| `lambda` | `->` | `sns` | Publish |
| `ecs` | `->` | `sqs` | Send messages |
| `ecs` | `->` | `sns` | Publish |
| `ec2` | `->` | `sqs` | Send messages |
| `ec2` | `->` | `sns` | Publish |
| `ecs` | `->` | `secretsmanager` | Get secrets |
| `ec2` | `->` | `secretsmanager` | Get secrets |
| `lambda` | `->` | `secretsmanager` | Get secrets |
| `s3` | `->` | `lambda` | Event notifications |
| `s3` | `->` | `sqs` | Event notifications |
| `s3` | `->` | `sns` | Event notifications |
| `s3` | `->` | `eventbridge` | Events |
| `dynamodb` | `->` | `lambda` | Stream records |
| `lambda` | `->` | `eventbridge` | Events |
| `athena` | `->` | `s3` | Query |
| `athena` | `->` | `securitylake` | Query |
| `glue` | `--` | `athena` | Table definitions |
| `kms` | `--` | `s3` | Encryption key |
| `kms` | `--` | `dynamodb` | Encryption key |
| `cloudtrail` | `->` | `securitylake` | Logs |
| `securityhub` | `->` | `securitylake` | Findings |
| `securitylake` | `->` | `s3` | Data lake |
| `securitylake` | `->` | `sqs` | New objects |
| `s3` | `->` | `codepipeline` | Source |
| `codepipeline` | `->` | `codebuild` | Build |
| `codebuild` | `->` | `ecr` | Push image |
| `codepipeline` | `->` | `codedeploy` | Deploy |
| `codedeploy` | `->` | `ecs` | Deploy |
| `codedeploy` | `->` | `ec2` | Deploy |
| `codedeploy` | `->` | `lambda` | Deploy |
| `codepipeline` | `->` | `ecs` | Deploy |
| `codepipeline` | `->` | `lambda` | Deploy |
| `codepipeline` | `->` | `ec2` | Deploy |
| `codepipeline` | `->` | `s3` | Deploy |
| `ecs` | `->` | `ecr` | Pull image |
| `alb` | `->` | `eks` | HTTP |
| `eks` | `->` | `aurora` | Read/Write to the writer, Read to a reader |
| `eks` | `->` | `rds` | Read/Write |
| `eks` | `->` | `s3` | Read/Write |
| `eks` | `->` | `dynamodb` | Read/Write |
| `eks` | `->` | `cloudwatch` | Logs and metrics |
| `eks` | `->` | `internet` | Outbound |
| `eks` | `->` | `sqs` | Send messages |
| `eks` | `->` | `sns` | Publish |
| `eks` | `->` | `secretsmanager` | Get secrets |
| `eks` | `->` | `ecr` | Pull image |
| `eks` | `~>` | `s3` | Logs |
| `eks` | `~>` | `cloudwatch` | Logs and metrics |
| `codepipeline` | `->` | `eks` | Deploy |
| `lambda` | `->` | `gluecrawler` | Start crawler |
| `gluecrawler` | `->` | `s3` | Crawl |
| `lambda` | `->` | `gluejob` | Start job run |
| `stepfunctions` | `->` | `gluejob` | Start job run |
| `gluejob` | `->` | `s3` | Read/Write |
| `gluecrawler` | `->` | `eventbridge` | State changes |
| `gluejob` | `->` | `eventbridge` | State changes |
| `glue` | `--` | `gluecrawler` | Table definitions |
| `glue` | `--` | `gluejob` | Table definitions |
| `ec2` | `->` | `firehose` | Put records |
| `ecs` | `->` | `firehose` | Put records |
| `eks` | `->` | `firehose` | Put records |
| `lambda` | `->` | `firehose` | Put records |
| `cloudwatch` | `->` | `firehose` | Subscription filter |
| `firehose` | `->` | `s3` | Delivery |
| `firehose` | `->` | `lambda` | Transform records |
| `firehose` | `~>` | `cloudwatch` | Logs and metrics |
| `glue` | `--` | `firehose` | Schema |
| `lambda` | `->` | `bedrock` | Invoke model |
| `ecs` | `->` | `bedrock` | Invoke model |
| `ec2` | `->` | `bedrock` | Invoke model |
| `eks` | `->` | `bedrock` | Invoke model |
| `lambda` | `->` | `bedrockagent` | Invoke agent |
| `bedrockagent` | `->` | `bedrock` | Invoke model |
| `bedrockagent` | `->` | `bedrockkb` | Retrieve |
| `bedrockagent` | `->` | `lambda` | Action group |
| `s3` | `->` | `bedrockkb` | Ingest |
| `bedrockkb` | `->` | `opensearch` | Store and search vectors |
| `bedrockkb` | `->` | `bedrock` | Embed and generate |
| `lambda` | `->` | `bedrockkb` | Retrieve |
| `lambda` | `->` | `opensearch` | Read/Write |
| `ecs` | `->` | `opensearch` | Read/Write |
| `ec2` | `->` | `opensearch` | Read/Write |
| `eks` | `->` | `opensearch` | Read/Write |

A pair means the services, whatever the parts are named: `lambda.resize -> s3.uploads` is the pair `lambda -> s3`.

`ecs -> cloudwatch` and `ec2 -> cloudwatch` may be written as a main flow or as an auxiliary flow. Write the main flow when the diagram should show how the logs leave the private subnets: it leaves a route to choose, a NAT gateway or a VPC endpoint, like the other lines out of the VPC. Write `~>` when the route is not to be drawn. `aurora` sends to CloudWatch with `~>` only, because Aurora sends its metrics to CloudWatch itself: "By default, Amazon Aurora automatically sends metric data to CloudWatch in 1-minute periods." ([Monitoring Amazon Aurora metrics with Amazon CloudWatch](https://docs.aws.amazon.com/AmazonRDS/latest/AuroraUserGuide/monitoring-cloudwatch.html)). An auxiliary flow to S3 is labelled Logs, and one to CloudWatch Logs and metrics.

`config -> s3` is the bucket AWS Config delivers its configuration history files and configuration snapshots to, drawn as a main flow like `cloudtrail -> s3`. `config -> securityhub` is drawn as one line. AWS Config sends its rule evaluations to Security Hub through EventBridge, but that is a link between the two services, not an EventBridge rule the definition writes.

`user -> cognito` is the sign-in to a user pool, drawn from the users although the tokens go to their app. `user -> s3` is an upload or download straight to a bucket, with a presigned URL or with temporary credentials from a Cognito identity pool; the identity pool is not drawn. The users of `user -> athena` are the people who run the queries. Security Lake keeps its data lake in S3 buckets in the account, so `securitylake -> s3` is drawn as a main flow. GuardDuty, Inspector and Config findings reach Security Lake through Security Hub, so there is no line from them to `securitylake`; write `securityhub -> securitylake`. The settings of Security Lake's subscribers are not drawn. `securitylake -> sqs` is the SQS queue Security Lake creates for a data access subscriber, and a function that reads that queue can be drawn after it, as in `- cloudtrail -> securitylake -> sqs -> lambda`.

Events between EventBridge, SNS, SQS, Lambda and S3 are main flows. `eventbridge -> lambda` and `eventbridge -> sqs` are targets of an EventBridge rule; EventBridge is a starting point, so a schedule such as `- eventbridge -> lambda -> dynamodb` is accepted without users. `sns -> lambda` and `sns -> sqs` are subscriptions to a topic, so one topic can fan out to several queues, such as `- sns -> sqs.mail -> lambda.mail` and `- sns -> sqs.audit -> lambda.audit`. `sqs -> lambda` is drawn from the queue to the function, the way the messages go, although the Lambda service polls the queue. `lambda -> sqs` and `lambda -> sns` are a function sending messages to a queue or publishing to a topic; `ecs -> sqs`, `ecs -> sns`, `ec2 -> sqs` and `ec2 -> sns` are the same from a service or an instance in a private subnet, and leave a route to choose like its other lines out of the VPC. `s3 -> lambda`, `s3 -> sqs` and `s3 -> sns` are event notifications of a bucket, and `s3 -> eventbridge` is a bucket sending its events to EventBridge, whose rules then send them on. A bucket is a starting point, so `- s3 -> lambda -> dynamodb` is accepted without users; write `user -> s3` or `cloudfront -> s3` before it when the diagram should show who puts the objects. `dynamodb -> lambda` is a function invoked with the records of a table's stream, drawn from the table to the function like a queue's messages. `lambda -> eventbridge` is a function sending events to an event bus, whose rules then send them on, such as `- lambda.order -> eventbridge` with `- eventbridge -> lambda.ship` and `- eventbridge -> sqs -> lambda.bill`; from a function attached to the VPC it leaves a route to choose. A queue or a topic is not a starting point: its main flows are accepted once a main flow from a starting point reaches it, so `- sqs -> lambda -> dynamodb` alone stops with `UNSUPPORTED`. A main flow back to a part it left, such as `- user -> apigateway(http) -> lambda.a -> sqs -> lambda.a`, stops with `UNSUPPORTED` too, see below.

`alb -> lambda` is a function registered as a target of the load balancer, which invokes it directly instead of using a network connection, so the line leaves no route to choose. The function is drawn outside the VPC, in the Region, unless it sends a main flow to `aurora`; then it is drawn in each private subnet like any function attached to the VPC.

`stepfunctions -> lambda`, `stepfunctions -> sns`, `stepfunctions -> sqs`, `stepfunctions -> dynamodb` and `stepfunctions -> ssm` are tasks of a state machine calling those services. `apigateway -> stepfunctions` is an API that starts an execution of the state machine, from an HTTP API or a REST API, so an API can start a workflow without a function in between: `- user -> apigateway(http) -> stepfunctions -> dynamodb`. A state machine is not a starting point; write the API or the EventBridge rule that starts it. A service calling a load balancer (`ecs -> alb`), the users resolving a name in Route 53 (`user -> route53`) and API Gateway sending to ECS (`apigateway -> ecs`) are not accepted.

A CI/CD pipeline is drawn with CodePipeline, CodeBuild, CodeDeploy and ECR. `s3 -> codepipeline` is a bucket used as the pipeline's source action; CodePipeline is a starting point, so a pipeline can be written without its source, as in `- codepipeline -> codebuild -> ecr`. `codepipeline -> codebuild` is CodeBuild as the pipeline's build action, and `codebuild -> ecr` a build that pushes the image it builds to an ECR repository. `codepipeline -> codedeploy` is CodeDeploy as the pipeline's deploy action, and `codedeploy -> ecs`, `codedeploy -> ec2` and `codedeploy -> lambda` the three compute platforms CodeDeploy deploys to. `codepipeline -> ecs`, `codepipeline -> ec2`, `codepipeline -> lambda` and `codepipeline -> s3` are the pipeline's own deploy actions for Amazon ECS, Amazon EC2, AWS Lambda and Amazon S3. AWS documents the Amazon EC2, AWS Lambda and Amazon EKS deploy actions as supported only for V2 type pipelines; archwire does not draw the pipeline's type. A function a pipeline deploys to is drawn in the VPC only when it sends a main flow to `aurora` or `rds`, as any function is. The image pull is written in the direction of the traffic, from the service that pulls the image to the repository: `ecs -> ecr`, and the arrow points from ECS to ECR; some AWS diagrams draw the arrow from ECR to ECS instead. From a private subnet it leaves a route to choose like the other lines out of the VPC, `route.ecs.ecr` answered `endpoint` or `nat`. `ecr -> ecs`, `codebuild -> ecs`, `codedeploy -> s3` and `lambda -> ecr` stop with `UNSUPPORTED`. How the pipeline is placed is described under [How the parts are laid out with a VPC](#how-the-parts-are-laid-out-with-a-vpc).

AWS Glue's crawler and ETL job are drawn in the Region outside the VPC, one each, apart from the Data Catalog, `glue`. `lambda -> gluecrawler` and `lambda -> gluejob` are a function starting a crawler or a job run, and `stepfunctions -> gluejob` a Step Functions task starting a job run. `gluecrawler -> s3` is a crawler crawling a bucket, and `gluejob -> s3` a job reading from and writing to buckets. `gluecrawler -> eventbridge` and `gluejob -> eventbridge` are the state change events AWS Glue sends to EventBridge, whose rules then send them on, such as `- gluecrawler -> eventbridge -> lambda.etl -> gluejob -> s3.processed`. `glue -- gluecrawler` and `glue -- gluejob` attach the Data Catalog whose tables the crawler creates and the job uses. A rule that targets a job (`eventbridge -> gluejob`), a job reaching Aurora or RDS (`gluejob -> aurora`, `gluejob -> rds`), and a crawler or a job writing on a main flow to the Data Catalog (`gluecrawler -> glue`) stop with `UNSUPPORTED`. A crawler that crawls the bucket whose event started it, `s3.raw -> lambda -> gluecrawler -> s3.raw`, closes a loop of main flows and stops with `UNSUPPORTED` too.

Amazon Data Firehose, `firehose`, is drawn in the Region outside the VPC. `ec2 -> firehose`, `ecs -> firehose`, `eks -> firehose` and `lambda -> firehose` are an application putting records into a Firehose stream; from a private subnet, or from a function attached to the VPC, the line leaves a route to choose, `endpoint` or `nat`, like the other lines out of the VPC. `cloudwatch -> firehose` is a CloudWatch Logs subscription filter sending log events to the stream. `firehose -> s3` is the delivery to a bucket, and `firehose -> lambda` the function Firehose invokes to transform the records; the arrow points from Firehose to the function, because Firehose invokes it. `glue -- firehose` attaches the Data Catalog table whose schema Firehose uses to convert the record format, and `firehose ~> cloudwatch` is the stream's logs and metrics. A web ACL sending its logs (`waf -> firehose`), a rule targeting a stream (`eventbridge -> firehose`), and delivery to anything but S3 and a function stop with `UNSUPPORTED`.

Amazon Bedrock is drawn with four services, each in the Region outside the VPC, one part each: `bedrock` for the models, `bedrockagent` for an agent, `bedrockkb` for a knowledge base, and `opensearch` for Amazon OpenSearch Service, with the kind `serverless` for an OpenSearch Serverless collection. The three Bedrock services share the Bedrock icon and differ by name; `opensearch(serverless)` changes only the name. `lambda -> bedrock`, `ecs -> bedrock`, `ec2 -> bedrock` and `eks -> bedrock` are an application invoking a model. `lambda -> bedrockagent` is a function invoking an agent, `bedrockagent -> bedrock` the foundation model the agent invokes, `bedrockagent -> bedrockkb` the agent querying its knowledge base, and `bedrockagent -> lambda` the Lambda function of an action group, which the agent invokes; the arrow points from the agent to that function. `s3 -> bedrockkb` is the data source the knowledge base ingests, `bedrockkb -> opensearch` the vector store where it stores the embeddings and searches them, and `bedrockkb -> bedrock` the models it uses to make the embeddings and, when asked, to generate a response. `lambda -> bedrockkb` is a function retrieving from a knowledge base, and `lambda -> opensearch`, `ecs -> opensearch`, `ec2 -> opensearch` and `eks -> opensearch` an application reading and writing OpenSearch itself. From a private subnet, or from a function attached to the VPC, each of these lines leaves a route to choose, `endpoint` or `nat`, like the other lines out of the VPC, except a line to `opensearch` written without a kind. That is a public domain, and AWS writes that "You can only use interface VPC endpoints to connect to VPC domains. Public domains aren't supported." ([Access Amazon OpenSearch Service using an OpenSearch Service-managed VPC endpoint](https://docs.aws.amazon.com/opensearch-service/latest/developerguide/vpc-interface-endpoints.html)). So the line leaves no hole: it goes out through NAT gateways, which archwire adds, and the domain gets the reason `opensearch-public-domain-no-vpc-endpoint`. An answer of `nat` for it, such as `route.ec2.opensearch: nat`, is accepted and changes nothing; `endpoint` stops with `BAD_CHOICE`, whose `allowed` is `nat` and whose `rule` is that reason. For `opensearch(serverless)` both routes are offered: `endpoint` fits, and `nat` fits when the collection's network policy allows access from public networks; the sources for both kinds are under [What this version does not draw](limits.md#what-this-version-does-not-draw). archwire does not accept a line from the users or API Gateway straight to a model or an agent; write a function between them (`user -> bedrock` and `apigateway -> bedrockagent` stop with `UNSUPPORTED`). Step Functions invoking a model (`stepfunctions -> bedrock`) stops with `UNSUPPORTED` too, and the lines do not run backwards, such as `opensearch -> bedrockkb`.

EC2 reading and writing a public domain, with the route answered `endpoint`:

<!-- archwire-test: compile exit=1 errors=BAD_CHOICE@choose.route.ec2.opensearch -->
```yaml
flows:
  - ec2 -> opensearch
choose:
  route.ec2.opensearch: endpoint
```

`compile` exits with 1, with `BAD_CHOICE` at `choose.route.ec2.opensearch`, `allowed` `nat`. Without the `choose:` section it exits with 0, with no hole, and the line from each copy of EC2 goes out through the NAT gateway in its zone.

The function that invokes the agent and the function of its action group are two parts. Written as one, `- user -> apigateway(http) -> lambda -> bedrockagent -> lambda` closes a loop of main flows and stops with `UNSUPPORTED`. Give them two names:

<!-- archwire-test: compile exit=0 case=agent-kb-ja -->
```yaml
flows:
  - user -> cloudfront -> s3.web
  - user -> apigateway(rest) -> lambda.api -> bedrockagent -> lambda.action -> dynamodb
  - bedrockagent -> bedrockkb -> opensearch(serverless)
  - bedrockagent -> bedrock
  - cognito -- apigateway
set:
  lang: ja
```

`lambda.api` invokes the agent and `lambda.action` serves its action group; both are drawn in the Region, outside any VPC. This is the acceptance case `tests/cases/agent-kb-ja`.

`ecs -> secretsmanager`, `ec2 -> secretsmanager` and `lambda -> secretsmanager` are a service, an instance or a function reading a secret, drawn from the part that reads it to Secrets Manager inside the Region frame. From a part in a private subnet, including a function attached to the VPC, the line leaves a route to choose like its other lines out of the VPC, `route.ecs.secretsmanager` answered `endpoint` or `nat`; a function outside the VPC reads it without a route. Secrets Manager is not attached to a part with `--`, because an association line would not show how a private subnet reaches it. The secret Aurora keeps for its master user (`aurora -> secretsmanager`), a rotation function (`secretsmanager -> lambda`) and a KMS key on a secret (`kms -- secretsmanager`) are not drawn.

Besides the list, archwire checks the following, and stops with `UNSUPPORTED` when one does not hold:

- There is at least one main flow (`at` `flows`), and every main flow can be reached along main flows from a starting point (`at` the line that cannot be reached). The starting points are `user` and the services that start a flow by themselves: `guardduty`, `inspector`, `securityhub`, `config`, `cloudtrail`, `eventbridge`, `cloudwatch`, `ec2`, `s3` and `codepipeline`. EC2 instances start flows of their own, so `- ec2 -> s3` alone is accepted, and a bucket sends its events, so `- s3 -> sqs -> lambda` alone is accepted; ECS, Lambda and the load balancer are not starting points. `sns`, `sqs`, `stepfunctions`, `ssm`, `athena`, `securitylake` and the other services are not starting points: a main flow from one of them is accepted once a main flow from a starting point reaches it, so a definition cannot start with them.
- The source of an auxiliary flow and the target of an association are on a main flow reached from a starting point.
- No main flow comes back to a part it left through a part outside the subnets of the VPC (`at` the line that closes the loop: of the lines in the loop, the one written last). None of the accepted pairs closes a loop that stays inside the subnets.
- No main flow that leaves the subnets of the VPC comes back into them (`at` the line from a part outside the subnets to a part in them, when that outside part is reached along main flows from a part in the subnets). So `- user -> cloudfront -> alb -> ecs -> aurora` with `- ecs -> sqs -> lambda -> aurora` stops at the second line with `got` `sqs -> lambda`, while `- ecs -> sqs -> lambda.worker` with a function outside the VPC, and `- eventbridge -> sqs -> lambda -> aurora` and `- eventbridge -> lambda -> aurora`, which only come in, are drawn.
- A main flow to `internet` comes from a part in a private subnet of the VPC: ECS, EC2, Aurora, or a function attached to the VPC.

One CloudFront distribution or one load balancer takes one WAF. With `- user -> cloudfront -> s3`, `- waf.front -- cloudfront` and `- waf.extra -- cloudfront`, the third line stops with `TOO_MANY_ATTACHED`, `got` `waf.extra`, and `rule` `one-web-acl-per-resource`; the reason is in [docs/rules.md](rules.md). `- user -> alb -> ecs`, `- waf.a -- alb` and `- waf.b -- alb` stop the same way, at `flows[2]` with `got` `waf.b`. One WAF attached to two distributions is accepted, and so is one WAF attached to two load balancers, such as `- waf -- alb.web` and `- waf -- alb.admin`.

A certificate or web ACL attached to CloudFront is drawn outside the Region frame, and one attached to a load balancer inside it, so one part cannot be attached to both. With `- user -> cloudfront -> alb -> ecs`, `- acm -- cloudfront` and `- acm -- alb`, the third line stops with `UNSUPPORTED`, `at` `flows[2]`, `got` `acm`, and the message ``"`acm` is attached to both `cloudfront` and `alb`, which need it in different places; write them as two parts, such as `acm.cloudfront -- cloudfront` and `acm.alb -- alb`"``. `waf` attached to both stops the same way. The message names the two parts after what they are attached to; for a named part it uses the whole name with the dot written as `-`, so `acm -- cloudfront.web` with `acm -- alb.web` suggests `acm.cloudfront-web -- cloudfront.web` and `acm.alb-web -- alb.web`. Any two names will do.

For example, each of these stops with `UNSUPPORTED`:

| Definition | `at` | Message |
|---|---|---|
| `- user -> dynamodb` | `flows[0]` | ``"`user -> dynamodb` is not a supported connection"`` |
| `- user -> cloudfront -> lambda` | `flows[0]` | ``"`cloudfront -> lambda` is not a supported connection"`` |
| `- user -> cloudfront -> ecs` | `flows[0]` | ``"`cloudfront -> ecs` is not a supported connection"`` |
| `- user -> alb -> ecs -> aurora` and `- alb -> aurora` | `flows[1]` | ``"`alb -> aurora` is not a supported connection"`` |
| `- user -> cloudfront -> alb -> ecs` and `- cloudfront -> cloudwatch` | `flows[1]` | ``"`cloudfront -> cloudwatch` is not a supported connection"`` |
| `- user -> cloudfront -> alb -> ecs` and `- alb -- acm` | `flows[1]` | ``"`alb -- acm` is not a supported connection"`` |
| `- user -> cloudfront -> alb -> ecs` and `- route53 -- alb` | `flows[1]` | ``"`route53 -- alb` is not a supported connection"`` |
| `- stepfunctions -> sns` alone | `flows[0]` | ``"`stepfunctions -> sns` is not reached by main flows (->) from `cloudtrail`, `cloudwatch`, `codepipeline`, `config`, `ec2`, `eventbridge`, `guardduty`, `inspector`, `s3`, `securityhub`, `user`"`` |
| `- lambda -> dynamodb` alone | `flows[0]` | ``"`lambda -> dynamodb` is not reached by main flows (->) from `cloudtrail`, `cloudwatch`, `codepipeline`, `config`, `ec2`, `eventbridge`, `guardduty`, `inspector`, `s3`, `securityhub`, `user`"`` |
| `- user -> alb -> ecs` and `- aurora -> s3` | `flows[1]` | ``"`aurora -> s3` is not reached by main flows (->) from `cloudtrail`, `cloudwatch`, `codepipeline`, `config`, `ec2`, `eventbridge`, `guardduty`, `inspector`, `s3`, `securityhub`, `user`"`` |
| `- user -> cloudfront -> s3` and `- cognito -- apigateway` | `flows[1]` | ``"`cognito -- apigateway` needs `apigateway` on a main flow (->) from `cloudtrail`, `cloudwatch`, `codepipeline`, `config`, `ec2`, `eventbridge`, `guardduty`, `inspector`, `s3`, `securityhub`, `user`"`` |
| `- user -> apigateway(http) -> lambda -> sqs` and `- sqs -> lambda` | `flows[1]` | ``"`sqs -> lambda` closes a loop of main flows (->) through `lambda`, `sqs`; this version does not draw main flows that come back to a part"`` |
| `- user -> cloudfront -> alb -> ecs -> aurora` and `- ecs -> s3 -> lambda -> aurora` | `flows[1]` | ``"`s3 -> lambda` brings a main flow (->) that left the subnets of the VPC at `ecs` back into them; this version does not draw main flows that leave the subnets and come back"`` |
| `- user -> apigateway(http) -> lambda -> bedrockagent -> lambda` | `flows[0]` | ``"`bedrockagent -> lambda` closes a loop of main flows (->) through `lambda`, `bedrockagent`; this version does not draw main flows that come back to a part"`` |
| `- user -> bedrock` | `flows[0]` | ``"`user -> bedrock` is not a supported connection"`` |
| `- user -> apigateway(http) -> lambda -> internet` | `flows[0]` | ``"`lambda -> internet` needs `lambda` in a VPC; connect it to a part in a private subnet"`` |

`alb -- waf` stops the same way as `alb -- acm`: write the attached part first. So do `user -> aurora`, `alb -> s3`, `user ~> alb`, `internet -> alb`, `ecs -> user` and `waf -> alb` in a definition with a VPC. The auxiliary flows `cloudfront ~> s3` and `cloudfront ~> cloudwatch` are accepted in every definition, and so is `- user -> alb` alone.

A main flow from a part in a private subnet to a part in the Region outside the VPC leaves a hole for its route, see [choose](#choose). With the list above that is `ecs` to `s3`, `dynamodb`, `cloudwatch`, `sqs`, `sns`, `secretsmanager` or `ecr`, `ec2` to `s3`, `dynamodb`, `cloudwatch`, `ssm`, `sqs`, `sns` or `secretsmanager`, `aurora` to `s3`, and a function attached to the VPC to `s3`, `dynamodb`, `sqs`, `sns`, `eventbridge` or `secretsmanager`. Lines to `bedrock` from ECS, EKS, EC2 and a function attached to the VPC, to `opensearch(serverless)` from ECS, EKS, EC2 and such a function, and to `bedrockagent` and `bedrockkb` from such a function leave a hole too. The same lines to `opensearch` written without a kind, a public domain, leave none: their only route is `nat`, as described with Bedrock above. A queue that invokes a function attached to the VPC, `sqs -> lambda`, leaves no hole: the Lambda service reads the queue and passes the messages to the function. A table's stream, `dynamodb -> lambda`, leaves none either.

## Definitions with a VPC

archwire adds what the path needs and lays the parts out as described under [How the parts are laid out with a VPC](#how-the-parts-are-laid-out-with-a-vpc). Public subnets are drawn when a part goes in one: the load balancer, or the NAT gateways. Private subnets are drawn when a part goes in one: ECS, EKS, EC2, Aurora, RDS, or a function attached to the VPC. The Internet Gateway is added for an internet-facing load balancer, and for traffic going out to the internet. A note in the report says that auxiliary flows are not given a network route.

`internet` is never drawn. `ecs -> internet` says the ECS tasks make outbound requests; `ec2 -> internet`, `aurora -> internet` and `lambda -> internet` for a function attached to the VPC say the same. archwire adds a NAT gateway in each public subnet, one per Availability Zone unless `nat` is `single`, and the lines from each copy of the part to the NAT gateway in its zone and on to the Internet Gateway, all labelled "Outbound". Parts that go out share the same NAT gateways.

### A function attached to the VPC

A Lambda function that sends a main flow to Aurora or RDS is attached to the VPC and drawn in the private subnet of each Availability Zone, one copy per zone, like ECS. Functions are never drawn in a public subnet. A function without a main flow to Aurora or RDS stays outside the VPC, even in a definition with one. The `mix.yaml` of [the examples](examples.md#a-function-in-a-vpc) shows the first:

<!-- archwire-test: compile exit=2 case=mix-vpc-ja holes=route.lambda.s3 -->
```yaml
flows:
  - user -> apigateway(http) -> lambda -> aurora
  - lambda -> s3
  - lambda ~> cloudwatch
set:
  lang: ja
```

`compile` exits with 2, with the hole `route.lambda.s3`. API Gateway, S3 and CloudWatch are in the Region outside the VPC. Each copy of the function has a line to the writer, labelled Read/Write, and a line to the reader, labelled Read. The function gets two reasons: `function-attaches-to-resource-vpc`, a constraint, for being in the private subnets, and `attached-function-per-az`, a default, for being drawn once per zone. The VPC and its zones get the reasons of every part that has them, the load balancer, EC2, Aurora and RDS, whatever order the lines are written in. Here Aurora is the only one, so the VPC gets `aurora-cluster-in-vpc`, the zones `aurora-subnet-group-two-azs`, and their number `default-two-azs-for-database`. With EC2 beside Aurora (`ec2 -> aurora`), the VPC gets `aurora-cluster-in-vpc` and `ec2-instance-in-subnet`, and the zones `aurora-subnet-group-two-azs`, `subnet-in-one-az` and `default-two-azs-for-database`. With a load balancer too, the VPC also gets `load-balancer-in-vpc`, the zones `alb-spans-two-azs`, and the number of zones `default-two-azs` in place of the other default. How the reasons are ordered and which default is given is in [Reasons of the VPC and its zones](report.md#reasons-of-the-vpc-and-its-zones). With `set: direction: right` this definition is the acceptance case `tests/cases/mix-vpc-ja-right`, and without the direction `tests/cases/mix-vpc-ja`.

With `lambda -> internet` added, the function gets `attached-function-internet-through-nat` too, and its traffic goes out through NAT gateways. `lambda -> internet` for a function outside the VPC stops, as in the table above.

A web architecture and an API can stand side by side:

<!-- archwire-test: compile exit=0 -->
```yaml
flows:
  - user -> alb -> ecs
  - user -> apigateway(http) -> lambda
```

`compile` exits with 0. The function is not connected to Aurora, so it is drawn outside the VPC. In the acceptance case `tests/cases/mix-web-ja`, `lambda.api` reaches Aurora and is drawn in the VPC next to ECS, while `lambda.report` reaches only DynamoDB and is drawn outside the VPC. `tests/cases/mix-beside-ja` has the same two kinds of function without a load balancer.

archwire does not draw RDS Proxy: the line from a function to Aurora or RDS goes to the database directly.

### How the parts are laid out with a VPC

Outside the VPC, the parts are laid out as in a definition without a VPC (see [How the parts are laid out](#how-the-parts-are-laid-out)), in the direction `set.direction` gives: from top to bottom, or from left to right with `direction: right`. Users and CloudFront come first, then the Region frame, which holds the VPC and the Regional services. The VPC takes a place in its rank like one large part, and comes first in that rank. When no main flow enters or leaves the VPC, as in `- ec2 -> internet` or `- ec2 -> aurora` alone, the VPC is the first rank. So S3 in `cloudfront -> s3` goes to the right of the VPC in a top-to-bottom diagram, and below it in a left-to-right one. A Regional part that flows into the VPC, such as API Gateway in `apigateway -> lambda` with the function attached, comes in a rank before the VPC, and so does a starting point that sends a main flow straight into it, such as the bucket in `- s3 -> lambda -> aurora` (the acceptance case `tests/cases/s3-vpc-ja`). A part that only parts inside the VPC connect to and that sends no main flow into it, such as CloudWatch in `ecs ~> cloudwatch`, goes to the right of the VPC in both directions.

The inside of the VPC is the same in both directions. The Availability Zones stand side by side, and in each zone the public subnet is above the private one. Inside the subnets the main flows run from top to bottom, so in `alb -> ecs -> aurora` ECS is above Aurora. ECS, EKS, EC2 and a function attached to the VPC get a copy in each zone. Aurora's writer is in the first zone and its readers in the zones after it. RDS is drawn as a Multi-AZ DB instance deployment: the primary is in the first zone and the standby in the second, and with three zones the third has no copy of it. The standby does not serve reads, so every line written to or from RDS joins the primary only, and a dashed line labelled Synchronous replication runs from the primary to the standby. RDS gets three reasons: `db-instance-in-private` and `multi-az-db-instance-by-default`, defaults, for its subnets and for drawing a primary and a standby, and `multi-az-standby-serves-no-reads`, a constraint, for the lines.

When no line comes down into the private subnets from above, which is when the VPC has no public subnet, nothing spans the zones and no line from outside the VPC enters a private part, the parts stand in the middle of their private subnet, with as much room on the left as on the right. When lines run between private parts, as in `ec2 -> aurora`, each subnet is made wider by the same amount on both sides, so that the labels beside those lines, and the label of the replication line to the next zone, stay inside the subnet. Otherwise the first column keeps to the right of the zone's and the subnet's names, so that the lines coming down pass them. The acceptance case `tests/cases/ec2-aurora-ja` shows EC2 above Aurora in the middle of the subnets.

The Internet Gateway sits inside the VPC on the side where the traffic comes in: the top side in a top-to-bottom diagram, the left side in a left-to-right one. A part that sends a main flow to the Internet Gateway, such as CloudFront, is lined up with it, so CloudFront, the Internet Gateway and the load balancer stand on one straight line, and a line from CloudFront to S3 bends on its way.

The load balancer spans the zones. With two zones it sits in the public tier on the border between them, level with the NAT gateways in a top-to-bottom diagram. With three zones it sits above the zone frames. Two or more load balancers stand in one row above the zone frames, with two zones or three and in both directions, in the order they first appear on the main flows of the definition. The line from the Internet Gateway goes straight to the first one; the lines to the others leave the Internet Gateway at separate points on the side facing the flow (the bottom side in a top-to-bottom diagram, the right side in a left-to-right one) and enter each load balancer from the top.

Certificate Manager and WAF attached to a load balancer stand one under the other to the right of the VPC, inside the Region frame, in both directions. Their dashed lines leave the load balancer from its right side, or from its bottom side when another part stands to its right in the same row. Their labels sit on the stretch of the line outside the VPC, where there is room, so they are not read as labels of the lines inside it. In a VPC without private subnets, the line of a load balancer with another load balancer to its right crosses that load balancer, see [Limits](limits.md#several-load-balancers). This definition and its expected output are the acceptance case `tests/cases/web-alb-attach-en`:

<!-- archwire-test: compile exit=0 case=web-alb-attach-en -->
```yaml
flows:
  - user -> cloudfront -> alb -> ecs(fargate) -> aurora
  - cloudfront -> s3
  - ecs -> internet
  - ecs ~> cloudwatch
  - acm.cdn -- cloudfront
  - acm.alb -- alb
  - waf -- alb
```

A line's label says which zones it stands for. With two zones, archwire draws the lines between parts in different zones. With three zones it draws no line between copies of two different services in different zones: the line inside the target's zone stands for the lines from every zone into the same part, and a note in the report says so. The replication line from Aurora's writer to each reader, and the one from the RDS primary to its standby, still cross zones. A label ends with "(all AZs)" when the sender has a copy in every zone, and names the zones otherwise. For example, with `azs: 3` and `readers: 1`, Aurora has a copy in two zones only, and `aurora ~> cloudwatch` is labelled "Logs and metrics (from 1a, 1c)". No accepted pair sends from Aurora to a part with a copy in every zone, so every target with a copy in each zone has a sender in its own zone.

The parts of a CI/CD pipeline, CodePipeline, CodeBuild, CodeDeploy and ECR, are drawn together in a frame named CI/CD pipeline inside the Region frame, and so is a bucket that only feeds them: one with no main flow coming into it that sends at least one main flow, every line of which joins a part of the pipeline, such as `s3.source` in `- s3.source -> codepipeline`. A bucket the pipeline deploys to, or one that CloudFront also reads, stays outside the frame. A main flow between a part in the frame and a part outside it, such as a deploy line, the image pull or a deploy to a bucket, does not decide where either part goes, so the pipeline is laid out on its own, as if it started in the VPC's rank: it stands to the right of the VPC in a top-to-bottom diagram and below it in a left-to-right one, past the parts that stand right of the VPC, and the VPC stays where it would be without the pipeline. Its parts come after every other part of their rank. The lines from the pipeline into the private subnets, such as `codedeploy -> ecs`, come in through the right side of the VPC, as the lines out of the VPC to Regional parts leave it, so they do not run round the VPC's far side. The frame keeps 20 pixels round its parts and their names and its name above them, with the same room left and right of them; in a top-to-bottom diagram that room also holds the labels beside the lines between them. The frame gets the reason `cicd-parts-in-one-frame`, a default, see [docs/rules.md](rules.md). A diagram without a VPC draws no such frame: the pipeline's parts are laid out like any other Regional parts. This definition and its expected output are the acceptance case `tests/cases/web-cicd-ja`:

<!-- archwire-test: compile exit=0 case=web-cicd-ja -->
```yaml
flows:
  - user -> cloudfront -> alb -> ecs(fargate) -> aurora
  - codepipeline -> codebuild -> ecr
  - codepipeline -> ecs
  - ecs -> ecr
set:
  lang: ja
choose:
  route.ecs.ecr: nat
```

Some diagrams are correct but harder to read than they could be, and many services behind one load balancer crowd its lines. Both are described, with the counts measured, in [Limits](limits.md).

## Definitions without a VPC

### Settings without a VPC

Only `direction`, `lang` and `region` can be set. Any other key, including `azs`, `nat` and `readers`, is `UNKNOWN_SETTING` with `allowed` `direction`, `lang` and `region`.

### How the parts are laid out

The main flows run from top to bottom, or from left to right with `direction: right` (see [set](#set)). Below, a rank is a row in a top-to-bottom diagram and a column in a left-to-right one, and across means along the rank: from left to right along a row, or from top to bottom down a column. Users come first, then a rank for global services (CloudFront, WAF and Certificate Manager) inside the AWS Cloud frame, then the Region frame. archwire works out the layout from the definition alone; the definition cannot move a part.

Inside the Region, each part on a main flow goes in the rank one past the furthest part that flows into it within the Region; a part with nothing flowing into it within the Region goes in the first rank. Within a rank, parts are placed across in the order they first appear on the main flows of the definition. A rank after the first is instead put in the order of the parts in the rank before that flow into its parts (by the middle of the first and the last of them, keeping the definition's order between parts level so), when that leaves fewer pairs of crossing lines from the rank before and no part of the rank has a main flow from outside the Region. So in `eventbridge.a -> stepfunctions.a1`, `eventbridge.a -> stepfunctions.a2`, `eventbridge.b -> stepfunctions.b`, `stepfunctions.b -> sns.z`, `stepfunctions.a1 -> sns.x` and `stepfunctions.a2 -> sns.y`, the topics come in the order x, y, z, each across from the state machine that publishes to it. A part is centred on the parts that flow into it: its place across is halfway between the first and the last of them, rounded down to a whole pixel, unless that would bring it too close to the part before it. A part whose main flows all go to parts that only it flows into is moved past the parts that the parts before it in its rank alone flow into, when all of those parts are in the next rank and, in the next rank, the parts that only one part of this rank flows into come in the order of those parts. So in `cloudtrail -> cloudwatch`, `cloudtrail -> s3` and `config -> ssm`, Config comes past S3, above Systems Manager, instead of above S3. When these conditions do not hold, or the moves do not settle, no part is moved this way, and lines from two parts can still meet. A part that sends main flows to two or more parts is then moved, where there is room, to halfway between the first and the last of them. A part that stands beside the VPC, because every main flow into it within the Region comes from the parts in the VPC's rank or from such parts in turn, is not moved closer to the VPC than those parts stand, so it stays out of the VPC's frame. Ranks move apart when the names or line labels between them are wide.

The lines leaving one side of a part outside the Region, such as the users or CloudFront, leave it at points in the order of the parts they go to. When two of them still cross while turning the same way, because one turned short of a line leaving farther out on the same side, the lines are drawn again with the lines leaving farthest out on each such side drawn first, so that they turn nearest the part they leave. That drawing is kept when it has fewer crossing lines than the first and no note the first does not have. Then the lines that run out, across and on into the part they go to get their turns shared out again, the line leaving farthest out taking the turn nearest the part and each line inside it the next; where that leaves a line that is not clear, they turn 8 pixels apart instead, outward from the nearest of their turns. This is tried in four ways (sharing the turns out or spacing them, each in the first order and with the outer lines first), and one of them replaces the drawing kept so far only when it has fewer crossing lines than it, no note it does not have and no more frame sides under line labels; of those, the one with the fewest crossing lines is kept. So in `user -> cloudfront -> s3`, `user -> cognito`, `user -> s3.uploads` and `user -> athena -> s3.logs`, drawn from top to bottom, the line to Athena turns right above the line to the uploads bucket instead of coming down through it; this is the acceptance case `tests/cases/user-lines-ja`. With `user -> cloudfront -> alb -> ecs -> aurora` in place of the first line, the line to Cognito turns below the line to the uploads bucket instead of above it (`tests/cases/user-lines-web-ja`); the same beside an API is `tests/cases/user-lines-api-ja`, and the lines leaving CloudFront for two buckets and an API are `tests/cases/cloudfront-lines-ja`. A line that runs straight on can still be crossed: in `tests/cases/cloudfront-lines-ja` the line from CloudFront straight on to the web stack leaves the middle of the side, and the line to the first bucket leaves before it and turns across it.

When the label of a line has no place clear of every icon, text and other line, the other lines leaving the same side of its part that run out, across and on into the part they go to turn nearer the part, all by 8 pixels at a time, until the labels have a place. The first turns that leave fewer labels without a place are kept, when every moved line is clear and turns at no corner of a line it shares no end with, no label that had a place loses it, and the lines cross no more lines than before with no more frame sides under line labels; else the lines stay as they were. So with `user -> s3.up -> lambda.t`, `user -> s3.up -> sqs.u` and `s3.up -> sns.u`, drawn from left to right, the lines to the function above and the topic below turn nearer the bucket, and the label of the line straight on to the queue sits between their turns and the queue; this is the acceptance case `tests/cases/s3-fanout-en-right`.

When the lines are drawn and one, two or three notes name a line or a label, the lines are drawn once more with more places to run in the gaps 32 pixels wide or more: besides the three such a gap usually has (its middle and 8 pixels to either side), one every 8 pixels further out, none nearer than 16 pixels to either edge of the gap. That drawing is kept when it has no note the first does not have and fewer notes, and either its lines cross one another no more often than in the first drawing or it leaves no line or label named in a note at all. A drawing kept for leaving no such note can have more crossings than the first, and a line in it can take a longer way round, in a crowded diagram even outside the Region frame. A diagram with four or more such notes, or with none, is not drawn again.

A line that the router searches for, and that comes out leaving a frame holding both its ends, such as the Region frame around a pipeline and the service it deploys to, is searched again over the places to run inside the smallest such frame, and takes that way if there is one; outside, it would read as traffic leaving the frame. When any line was kept inside so, the lines are also drawn without keeping lines inside, and the drawing with lines kept inside is taken only when it has no note naming a line or a label the other does not have, and no more notes. A line still runs outside such a frame where no way inside is open, or where keeping it inside leaves lines named in notes: from left to right, some lines from a pipeline to the services it deploys to, and some image pulls to ECR, go round outside the Region frame, and so can a line in a crowded diagram drawn again with more places to run. Such a line is clear of icons, text and other lines, and no note names it.

Parts that carry no main flow, such as Cognito and CloudWatch, go one step across past the parts on main flows (to their right in a top-to-bottom diagram, below them in a left-to-right one), in the rank of the part they are attached to (for an association) or of the part sending to them that first appears on the main flows (for an auxiliary flow). That rank is tried first; when another such part or its name is already there, the part moves to the next free rank. WAF, Certificate Manager and Route 53 go one step across from the CloudFront they are attached to, one after another in the direction of the main flows; one attached to two or more distributions goes past everything else in the global rank, except in a top-to-bottom diagram when those distributions are next to each other in the rank: then it goes between two of them, after the first of two and after the second of three, where fewer of its dotted lines cross the lines from the users coming down into the distributions (none with two). In a top-to-bottom diagram with a VPC, two or more parts attached to one CloudFront sit instead in its row, one step apart, so the global rank stays one row tall: the dotted line to the nearest on each side runs straight across, and the lines to the farther ones run over the row, with 20 pixels of room above it for each. When nothing is left of CloudFront (no main line from it to a part in the Region across from the VPC, which would run round the VPC on that side, and no line from the users coming down there), the parts are split between its two sides: the first written go right, nearest first, and the last left, as many as keep the row within the Region's left edge, choosing the split that reaches least far past the Region's right edge, and of two that reach equally far, the one with fewer parts left. With two or more on the left, no user may come into CloudFront from the left. The other conditions are checked for each CloudFront on its own, this one for the whole diagram: if the users come from the left into any CloudFront with two or more parts on its left, no CloudFront in the diagram has its parts split, and each has them all to its right in the order they are written. If the users come into any one CloudFront from its right, every CloudFront in the diagram has its parts one under the other again. They stay one under the other when a line from the users comes down into the Region past them, or comes into a CloudFront from past them, since the lines over the row would cross it; and in a diagram without a VPC. Adding or removing such a part does not move the parts on main flows within the Region.

When several parts of the same service send the same auxiliary flow (`~>`) or association (`--`), with the same label, to the same part, the diagram draws one line for them. Main flows (`->`) are never merged; each is drawn. The merged line is labelled with the count, such as "Logs and metrics (3 sources)" or 「ログ・メトリクス （3か所から）」. The report's `notes` names the parts, such as `"The line from lambda.search to cloudwatch stands for the lines from lambda.orders, lambda.users, lambda.search."`. The acceptance case `tests/cases/api-merged-ja` shows this with three Lambda functions sending logs to one CloudWatch.

When no part belongs to a Region, as in `- user -> cloudfront` with `- waf -- cloudfront` (the acceptance case `tests/cases/edge-waf-en`, drawn with `direction: right`), no Region frame is drawn, and the report gives no reason for one.

A diagram without a VPC gets these reasons: the AWS Cloud frame, the Region frame and the Region chosen when `set.region` is left out, and the place of each part the definition wrote (global services outside the Region frame, Regional services inside it, Cognito inside it because a user pool is created in one Region, and Certificate Manager outside it because a certificate used with CloudFront is in us-east-1). With `apigateway(http)` or `apigateway(rest)` and a `cognito -- apigateway` line, the API Gateway also gets the reason why the association is drawn as that authorizer.

If archwire cannot lay out a definition, with or without a VPC, without parts or names overlapping or leaving their frame, without a part outside the VPC coming into the VPC's frame, without a part outside a CI/CD pipeline frame coming into that frame, or without a spot of its own for each line on a side of a part, it writes no diagram and reports `LAYOUT_FAILED`.

## The kind of API Gateway

When `apigateway` is written without a kind, archwire does not pick one. It reports a hole and still writes the diagram, and the exit code is 2. Save this as `hole.yaml`:

<!-- archwire-test: compile exit=2 file=hole.yaml holes=kind.apigateway -->
```yaml
flows:
  - user -> apigateway -> lambda
  - cognito -- apigateway
```

The report contains:

<!-- archwire-test: report-part -->
```json
"holes": [
  {
    "hole": "kind.apigateway",
    "at": "flows[0][1]",
    "need": "Kind of apigateway",
    "choices": [
      "http",
      "rest"
    ]
  }
]
```

In the diagram the API Gateway reads Amazon API Gateway with "type undecided" (「種類未定」 in Japanese) on the next line, and the line from Cognito is labelled "Verify tokens". With `set:` and `direction: right` added, this definition and its expected output are the acceptance case `tests/cases/hole-apigateway`. A named part has its own hole: `apigateway.public` gives `kind.apigateway.public`.

Answer the hole in one of two ways. Write the kind in the definition, as in `apigateway(http)`, or answer in `choose`:

<!-- archwire-test: run exit=0 -->
```sh
archwire set hole.yaml choose.kind.apigateway http
```

<!-- archwire-test: compile file=hole.yaml exit=0 holes= -->

Compile again and the exit code is 0. Do not do both: when the definition already says `apigateway(http)`, there is no hole, and `choose` with `kind.apigateway` is the error `UNKNOWN_HOLE`, even with the same value. An answer that is not `http` or `rest` is `BAD_CHOICE`, with `allowed` `http` and `rest`.

## set

<!-- archwire-test: skip -->
```yaml
set:
  azs: 3
```

The table is for definitions with a VPC. A definition without a VPC accepts only `direction`, `lang` and `region`, see [Settings without a VPC](#settings-without-a-vpc).

| Key | Values | Default |
|---|---|---|
| `azs` | `2` or `3`, the number of Availability Zones | `2` |
| `region` | `ap-northeast-1`. No other Region in this version | `ap-northeast-1` |
| `readers` | the number of Aurora readers, from `1` up to `azs` minus 1; RDS always has one standby | `azs` minus 1 |
| `nat` | `per-az` (a NAT gateway in each zone) or `single` (one, in the first zone) | `per-az` |
| `lang` | `en` or `ja`, the language of labels, reasons and notes. Service names stay in English | `en` |
| `direction` | `down` (the main flows run from top to bottom) or `right` (from left to right) | `down` |

When `azs`, `region`, `readers` or `nat` is left out, archwire uses the default and records it in the report as a `default` reason where it applies. `direction` and `lang` change only how the diagram is drawn and get no reason. A value outside the list is `BAD_SETTING`; `direction: left` gives `allowed` `down` and `right`. A key that is not in the table is `UNKNOWN_SETTING`.

## choose

<!-- archwire-test: skip -->
```yaml
choose:
  route.ecs.s3: endpoint
```

`choose` answers holes. There are two kinds of hole: the route of a main flow out of the VPC's private subnets, described here, and [the kind of API Gateway](#the-kind-of-api-gateway).

A main flow from a part in the VPC's private subnets (ECS, EC2, Aurora, or a function attached to the VPC) to a Regional service outside the VPC can leave the VPC through a VPC endpoint or through a NAT gateway, and archwire does not pick. The one exception is a public OpenSearch Service domain, `opensearch` written without a kind: it cannot be reached through a VPC endpoint, so the line goes through a NAT gateway and leaves no hole (see the Amazon Bedrock paragraph under [Which connections are accepted](#which-connections-are-accepted)). Save this as `route.yaml`:

<!-- archwire-test: compile exit=2 file=route.yaml holes=route.ecs.s3 -->
```yaml
flows:
  - user -> alb -> ecs
  - ecs -> s3
```

`archwire compile route.yaml -o route.drawio` exits with 2. The report contains:

<!-- archwire-test: report-part -->
```json
"holes": [
  {
    "hole": "route.ecs.s3",
    "at": "flows[1]",
    "need": "Route from ecs to s3",
    "choices": [
      "endpoint",
      "nat"
    ]
  }
]
```

The diagram is still written. The undecided line is drawn grey and dashed with the label "Route undecided". Answer with `archwire set route.yaml choose.route.ecs.s3 endpoint`, which adds a `choose:` section with `route.ecs.s3: endpoint`, and compile again: the exit code is 0.

For the route, the key is the hole id from the report, `route.<from>.<to>`, and the value is `endpoint` (the traffic goes through a VPC endpoint; archwire draws no endpoint icon, and the line's label adds "(via VPC endpoint)") or `nat` (it goes out through NAT gateways, which archwire adds). A named part is put in square brackets: `lambda.api -> s3` gives `route.[lambda.api].s3`, and `ecs -> s3.web` gives `route.ecs.[s3.web]`. The id depends on the part names only, so adding or moving lines does not change it. `archwire set <definition> choose.route.ecs.s3 endpoint` writes the entry for you. Quote a place with brackets, as in `archwire set mix.yaml 'choose.route.[lambda.api].s3' endpoint`: shells such as zsh read unquoted brackets as a file pattern and stop with `no matches found` before archwire runs, leaving the file as it was.

### Answering with nat

<!-- archwire-test: compile exit=0 holes= -->
```yaml
flows:
  - user -> alb -> ecs -> s3
choose:
  route.ecs.s3: nat
```

`compile` exits with 0. archwire adds a NAT gateway in each public subnet, with a line from each ECS task to its NAT gateway and on to the Internet Gateway, all labelled "Outbound". The line to S3 is labelled "Read/Write (all AZs)" on one line. The report gives each NAT gateway two reasons:

<!-- archwire-test: report-part -->
```json
{
  "target": "nat-1a",
  "added": true,
  "kind": "constraint",
  "rule": "private-egress-through-nat",
  "reason": "Resources in a private subnet can connect to the internet through a NAT device in a public subnet, which replaces their source IPv4 addresses with its own.",
  "source": "https://docs.aws.amazon.com/vpc/latest/userguide/vpc-nat.html"
},
{
  "target": "nat-1a",
  "added": true,
  "kind": "default",
  "rule": "nat-device-is-nat-gateway",
  "reason": "You can use the managed NAT device AWS offers, the NAT gateway, or build your own NAT device on EC2, a NAT instance; AWS recommends NAT gateways for better availability and bandwidth and less administration. archwire draws a NAT gateway.",
  "source": "https://docs.aws.amazon.com/vpc/latest/userguide/vpc-nat.html"
},
```

The same two entries follow for `nat-1c`, and then `nat-per-az`, the default that puts one NAT gateway in each zone. `notes` is empty.

### Answering with endpoint

<!-- archwire-test: compile exit=0 case=endpoint-ja -->
```yaml
flows:
  - user -> alb -> ecs -> s3
set:
  lang: ja
choose:
  route.ecs.s3: endpoint
```

`compile` exits with 0. archwire adds no NAT gateway and no endpoint icon. The line to S3 is labelled with one part per line: 「読み書き」, 「（VPC エンドポイント経由）」 and 「（全 AZ から）」. The report's `notes` says that endpoint icons are not drawn:

<!-- archwire-test: report-part -->
```json
"notes": [
  "VPC エンドポイントのアイコンは描かない。"
]
```

This definition and its expected output are the acceptance case `tests/cases/endpoint-ja`.

## Editing with set

```sh
archwire set <definition> <place> <value>
```

The place is `flows[i][j]`, `set.<key>` or `choose.<hole id>`. For `set` and `choose`, the section or the key is added if it is missing, and an existing value is replaced in place. An added line copies the indentation of the other lines in its section, or of the file's first indented line when the section is new, so a file keeps its own indentation. For `flows[i][j]`, the j-th part of the i-th flow line (both counting from 0, and only flow lines are counted) is replaced; the value may carry a name and a kind, as in `ecs(fargate)` or `apigateway.public(http)`, and must read as one part, so that the edit cannot change the shape of the line; `s3.foo--bar` is `BAD_VALUE`. The length of a name after the dot is not checked by `set`; `compile` reports `NAME_TOO_LONG`. The value must be one non-empty line without `#`. `set` does not check that the result is a valid definition. `compile` does. Quote a place that holds square brackets, such as `'choose.route.[lambda.api].s3'`.

## Errors

When a definition has errors, `compile` writes no diagram, removes a diagram left at the `-o` path by an earlier compile (when it cannot, the report adds `CANNOT_WRITE`), prints the report with an `errors` list, and exits with 1. Several errors can be reported at once. Each example below shows the report's `code`, `at` and `got`. The last column says whether `archwire set <definition> <at> <value>` can fix the error at the place the report gives, and what to do otherwise. The examples for `BAD_CHOICE` and `UNKNOWN_HOLE` assume the definition contains `ecs -> s3`, so that the hole `route.ecs.s3` exists.

| Code | Meaning | Example and result | Fixed with `set` at `at`? |
|---|---|---|---|
| `EMPTY_DEFINITION` | there are no flows | an empty file: `at` is `flows` | No. Write a `flows:` section with at least one line in the file |
| `BAD_SYNTAX` | a line is not in the accepted form | `- user => alb` under `flows:` gives `at` `flows[0]` | No. `at` is a whole line (`flows[i]`, `set[i]`, `choose[i]` or `line n`); edit that line in the file |
| `UNKNOWN_SECTION` | a heading other than `flows`, `set`, `choose` | `extra:` as a heading gives `at` `line 3`, `allowed` lists the three sections | No. Rename or remove the heading in the file |
| `NAME_TOO_LONG` | a name after the dot is longer than 24 characters | `- user -> apigateway(http) -> lambda.resize-images-for-the-web` gives `at` `flows[0][2]`, `got` `resize-images-for-the-web` | Yes, with a shorter name, such as `archwire set api.yaml 'flows[0][2]' lambda.resize` |
| `SELF_LINK` | a part connected to itself | `- ecs -> ecs` gives `at` `flows[0]` | No. `at` is the whole flow line; change one of its parts with `flows[i][j]` or edit the line |
| `CONFLICTING_OPTION` | one part written with two kinds | `- alb -> ecs(fargate)` and `- ecs(ec2) -> aurora` give `at` `flows[1][0]`, `allowed` is `fargate` | Yes, with a value from `allowed`, such as `archwire set web.yaml 'flows[1][0]' 'ecs(fargate)'` |
| `CONFLICTING_RELATION` | one pair of parts with two relations | `- ecs -> s3` and then `- ecs ~> s3` give `at` `flows[1]` | No. `set` changes parts, not symbols; remove one of the two lines in the file |
| `DUPLICATE_KEY` | a key written twice in `set` or `choose` | `azs: 2` and `azs: 3` give `at` `set.azs` | No. `set` would change only the first of the two; delete one line in the file |
| `UNKNOWN_SERVICE` | a name that is not a writable service | `- user -> cloudfrnt -> alb -> ecs` gives `at` `flows[0][1]`, `allowed` lists the writable names | Yes, with a name from `allowed` |
| `UNKNOWN_OPTION` | a kind the service does not have | `ecs(lambda)` gives `allowed` `fargate` | Yes, with the part and a kind from `allowed`, or the bare name |
| `BAD_SETTING` | a value outside the list | `azs: 4` gives `at` `set.azs`, `allowed` is `2` and `3` | Yes, with a value from `allowed` |
| `UNKNOWN_SETTING` | a key that is not a setting | `colour: red` gives `at` `set.colour`, `allowed` lists the six keys; without a VPC, `azs: 3` gives `at` `set.azs`, `allowed` `direction`, `lang` and `region` | No. `set` can change only the value; delete the line in the file |
| `BAD_CHOICE` | an answer that is not one of the hole's choices | `route.ecs.s3: tunnel` gives `at` `choose.route.ecs.s3`, `allowed` `endpoint` and `nat`; `kind.apigateway: websocket` gives `allowed` `http` and `rest`; `route.ec2.opensearch: endpoint` with `- ec2 -> opensearch` gives `allowed` `nat` and `rule` `opensearch-public-domain-no-vpc-endpoint`, because a public domain has no VPC endpoint | Yes, with a value from `allowed` |
| `UNKNOWN_HOLE` | an answer for a hole that does not exist | `route.ecs.rds: nat` gives `at` `choose.route.ecs.rds`; so does `kind.apigateway: http` when the definition already says `apigateway(http)` | No. `set` can change only the value; delete the line in the file, and answer a hole from `allowed` with `archwire set <definition> choose.<hole> <value>` |
| `UNSUPPORTED` | a connection or shape this version does not draw | `- user -> dynamodb` gives `at` `flows[0]`; `- acm -- cloudfront` and `- acm -- alb` after `- user -> cloudfront -> alb -> ecs` give `at` `flows[2]`, `got` `acm`; more under [Which connections are accepted](#which-connections-are-accepted) | Sometimes. `at` is a flow line (`flows[i]`) or `flows`; change a part with `flows[i][j]`, or edit or remove the line in the file |
| `TOO_MANY_ATTACHED` | more parts attached to one part than AWS allows | `- user -> cloudfront -> s3`, `- waf.front -- cloudfront` and `- waf.extra -- cloudfront` give `at` `flows[2]`, `got` `waf.extra`, `rule` `one-web-acl-per-resource` | No. Remove the extra line in the file |
| `LAYOUT_FAILED` | archwire could not lay out the definition; the message names the parts or lines involved | 34 named services behind one load balancer with `azs: 3`, see [Services behind one load balancer](limits.md#services-behind-one-load-balancer) | No. Write fewer parts, or report the definition. Fewer parts is a way around a limit of the layout, not a limit of AWS |
| `BAD_PATH` | the place given to `set` does not exist | `archwire set web.yaml 'flows[9][0]' x`, on a file with fewer flow lines | Run `set` again with an existing place |
| `BAD_VALUE` | the value given to `set` is empty or has a line break or `#`, or a value for `flows[i][j]` does not read as one part | `archwire set web.yaml set.azs ""`; `archwire set api.yaml 'flows[0][2]' 's3.foo--bar'` | Run `set` again with one non-empty line, or one part |
| `CANNOT_READ` | `compile` or `set` could not read the definition file | `archwire compile missing.yaml -o out.drawio` | No. Check the path and the file's permissions |
| `CANNOT_WRITE` | `compile` could not write the diagram or remove an old one, or `set` could not write the definition | `archwire compile web.yaml -o no/such/dir/web.drawio`. The report is still printed, and the exit code is 1 | No. Check the path and the permissions |

The reports that `set` prints (for `BAD_PATH`, `BAD_VALUE`, `CANNOT_READ` and `CANNOT_WRITE`) have both versions filled in and empty `derived`, `holes` and `notes`. When `set` succeeds it prints nothing.

### The order of errors

The errors come in the order of the checks. Within a check on the flows, they come in the order of the lines. Keys that are not settings, and the answers in `choose`, are checked in the alphabetical order of their keys, whatever order they are written in: `choose` with `z.hole` and then `a.hole` gives `UNKNOWN_HOLE` at `choose.a.hole` first. A file that cannot be read as a definition gives only its reading errors (`EMPTY_DEFINITION`, `BAD_SYNTAX`, `UNKNOWN_SECTION`, `NAME_TOO_LONG`, `SELF_LINK`, `CONFLICTING_OPTION`, `CONFLICTING_RELATION`, `DUPLICATE_KEY`). Otherwise the checks run in this order:

1. names: `UNKNOWN_SERVICE`, `UNKNOWN_OPTION`
2. settings, by key in the order `azs`, `region`, `lang`, `direction`, `nat`, `readers`, then the keys that are not settings
3. connections: those not in the list, then a main flow to `internet` from outside a private subnet, then the main flows not reached from a starting point and the auxiliary flows and associations hanging off them, then the main flows that close a loop, then the main flows that come back into the subnets of the VPC, then `TOO_MANY_ATTACHED`, then a part attached to both CloudFront and a load balancer
4. the answers in `choose`: `BAD_CHOICE`, `UNKNOWN_HOLE`

When a name is unknown, the connections are not checked. For example, this definition gives five errors:

<!-- archwire-test: compile exit=1 errors=BAD_SETTING@set.azs,BAD_SETTING@set.lang,UNKNOWN_SETTING@set.colour,UNSUPPORTED@flows[1],UNKNOWN_HOLE@choose.route.ecs.rds -->
```yaml
flows:
  - user -> alb -> ecs
  - alb -> aurora
  - ecs -> s3
set:
  colour: red
  lang: fr
  azs: 4
choose:
  route.ecs.rds: nat
```

`BAD_SETTING` at `set.azs`, `BAD_SETTING` at `set.lang`, `UNKNOWN_SETTING` at `set.colour`, `UNSUPPORTED` at `flows[1]`, and `UNKNOWN_HOLE` at `choose.route.ecs.rds`, in that order.

Here is a full report for a misspelled name. For this definition:

<!-- archwire-test: compile exit=1 errors=UNKNOWN_SERVICE@flows[0][1] -->
```yaml
flows:
  - user -> cloudfrnt -> alb -> ecs
```

`compile` exits with 1 and prints:

<!-- archwire-test: report -->
```json
{
  "versions": {
    "archwire": "0.1.1",
    "rules": "2026.12.08"
  },
  "derived": [],
  "holes": [],
  "errors": [
    {
      "code": "UNKNOWN_SERVICE",
      "at": "flows[0][1]",
      "got": "cloudfrnt",
      "allowed": [
        "acm",
        "alb",
        "apigateway",
        "athena",
        "aurora",
        "bedrock",
        "bedrockagent",
        "bedrockkb",
        "cloudfront",
        "cloudtrail",
        "cloudwatch",
        "codebuild",
        "codedeploy",
        "codepipeline",
        "cognito",
        "config",
        "dynamodb",
        "ec2",
        "ecr",
        "ecs",
        "eks",
        "eventbridge",
        "firehose",
        "glue",
        "gluecrawler",
        "gluejob",
        "guardduty",
        "inspector",
        "internet",
        "kms",
        "lambda",
        "opensearch",
        "rds",
        "route53",
        "s3",
        "secretsmanager",
        "securityhub",
        "securitylake",
        "sns",
        "sqs",
        "ssm",
        "stepfunctions",
        "user",
        "waf"
      ],
      "rule": null,
      "message": "unknown service `cloudfrnt`"
    }
  ],
  "warnings": [],
  "notes": []
}
```

Fix it with `archwire set web.yaml 'flows[0][1]' cloudfront`.
