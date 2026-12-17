# Examples

Each example is a definition, the command that compiles it, the diagram, and the exit code to expect. Save the definition under the name given and run the command in the same folder.

## A Web architecture

This is the example in the [README](../README.md#example). Save this as `web.yaml`:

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

The exit code is 0.

![The diagram archwire writes for web.yaml, from top to bottom: users, CloudFront, and inside the Tokyo Region frame a VPC with the Internet Gateway at its top, two Availability Zones side by side with a NAT gateway in each public subnet, the Application Load Balancer on the border between the zones, ECS and Aurora in the private subnets, and S3 and CloudWatch to the right of the VPC](../assets/web-2az.png)

Four lines of definition produced the VPC, the Internet Gateway, the public and private subnets, the second Availability Zone, the NAT gateways, and the Aurora writer and reader. None of them were written in the definition. Each has a reason in the report, and the same reason is stored on the part inside the `.drawio` file (see [Reading the report](report.md)).

In this example these elements carry a reason: the AWS Cloud frame, the Region frame, the VPC frame, both Availability Zone frames, all four subnet frames, the Internet Gateway, both NAT gateways, and the parts whose place archwire chose (CloudFront, ECS, Aurora, S3 and CloudWatch). The users and the load balancer carry none.

To use three Availability Zones, change one setting and compile again:

<!-- archwire-test: run exit=0 -->
```sh
archwire set web.yaml set.azs 3
archwire compile web.yaml -o web.drawio
```

`set` prints nothing when it succeeds. It adds a `set:` section with `azs: 3` and leaves every other line as it was. The exit code of the compile is 0.

## An API without a VPC

A definition that writes no VPC service is drawn without a VPC. Save this as `api.yaml`:

<!-- archwire-test: compile exit=0 file=api.yaml -->
```yaml
flows:
  - user -> cloudfront -> s3
  - user -> apigateway(rest) -> lambda -> dynamodb
  - cognito -- apigateway
  - lambda ~> cloudwatch
  - waf -- cloudfront
  - acm -- cloudfront
set:
  lang: en
```

<!-- archwire-test: run exit=0 -->
```sh
archwire compile api.yaml -o api.drawio
```

The exit code is 0.

![The diagram archwire writes for api.yaml, from top to bottom: users, CloudFront with AWS WAF and Certificate Manager to its right, and inside the Tokyo Region frame S3 under CloudFront, and API Gateway (REST API) with Cognito to its right, Lambda with CloudWatch to its right, and DynamoDB](../assets/api.png)

The line from Cognito is labelled "Cognito authorizer" because the API is a REST API; with `apigateway(http)` it reads "JWT authorizer". Certificate Manager carries `us-east-1` under its name. The report gives the reasons for the AWS Cloud and Region frames, the Region, the place of each part, and the authorizer.

## A function in a VPC

A Lambda function that sends a main flow to Aurora is attached to the VPC Aurora is in. Save this as `mix.yaml`:

<!-- archwire-test: compile exit=2 file=mix.yaml case=mix-vpc-ja holes=route.lambda.s3 -->
```yaml
flows:
  - user -> apigateway(http) -> lambda -> aurora
  - lambda -> s3
  - lambda ~> cloudwatch
set:
  lang: ja
```

<!-- archwire-test: run exit=2 holes=route.lambda.s3 -->
```sh
archwire compile mix.yaml -o mix.drawio
```

The exit code is 2, because the route from the function to S3 is left open as the hole `route.lambda.s3` (see [choose](definition.md#choose)). The diagram is still written, with labels in Japanese:

![The diagram archwire writes for mix.yaml, from top to bottom: users, and inside the Tokyo Region frame API Gateway (HTTP API), then a VPC with two Availability Zones side by side, each with a private subnet holding a copy of Lambda above Aurora, the writer in the first zone and the reader in the second, and S3 and CloudWatch to the right of the VPC. The line to S3 is grey and dashed and labelled as an undecided route](../assets/mix-vpc.png)

The function is drawn once in the private subnet of each zone, and each copy reads and writes the writer and reads the reader. API Gateway, S3 and CloudWatch stay outside the VPC. The VPC has only private subnets, because no part here is placed in a public subnet. The report gives the reasons: the VPC because an Aurora DB cluster can be created only in a VPC, two zones because its DB subnet group covers at least two, and the function in the private subnets because it is attached to the VPC to reach Aurora. This definition and its expected output are the acceptance case `tests/cases/mix-vpc-ja`.

Answer the hole and compile again:

<!-- archwire-test: run exit=0 holes= -->
```sh
archwire set mix.yaml choose.route.lambda.s3 endpoint
archwire compile mix.yaml -o mix.drawio
```

`set` adds a `choose:` section with `route.lambda.s3: endpoint`. The exit code of the compile is 0. archwire adds no VPC endpoint icon; the line to S3 is drawn solid like the other main flows, its label says the traffic goes through a VPC endpoint, and the report's `notes` says that endpoint icons are not drawn. With `nat` instead of `endpoint`, archwire adds a public subnet and a NAT gateway in each zone, and the Internet Gateway.

## Direction

The diagrams above run from top to bottom, which is what you get when the definition says nothing about direction. To draw the main flows from left to right instead, add `direction: right` under `set`. The inside of a VPC stays the same either way: the Availability Zones side by side, the public subnets above the private ones. `api.yaml` with `direction: right` is the acceptance case `tests/cases/api-rest-en`, and `tests/cases/web-2az-ja-right` and `tests/cases/mix-vpc-ja-right` show a VPC drawn from left to right. Where each part goes is described in [How the parts are laid out with a VPC](definition.md#how-the-parts-are-laid-out-with-a-vpc).

## More shapes

Every folder under `tests/cases` holds a definition (`def.yaml`) and the output archwire must give for it, byte for byte. These cover the other shapes:

| Case | Shape |
|---|---|
| `detect-hub-ja`, `detect-respond-en`, `detect-trail-en`, `detect-config-en` | a flow from detection to notification, with no users; the last has Config and CloudTrail delivering to one bucket |
| `security-lake-en`, `trail-athena-ja` | log analysis with Security Lake, Athena and the Glue Data Catalog |
| `ec2-ssm-en`, `ec2-internet-en`, `web-ec2-ja` | EC2 instances in private subnets |
| `ec2-aurora-ja` | EC2 above Aurora in a VPC with no public subnet, in the middle of the subnets |
| `web-two-albs-ja`, `web-alb-attach-en`, `web-alb-lambda-en` | two load balancers, a certificate and web ACL attached to a load balancer, and a load balancer in front of ECS and of a function outside the VPC |
| `signin-api-ja`, `direct-upload-en` | users signing in to Cognito, and uploading straight to S3 |
| `api-stream-ja`, `api-bus-en-right` | a function invoked by the stream of a DynamoDB table, and a function sending events to an event bus whose rules send them to a function and a queue |
| `api-queue-ja`, `api-fanout-en-right`, `s3-event-en`, `mix-queue-ja`, `web-queue-ja` | events: a queue between two functions, a topic fanned out to two queues, event notifications from a bucket, a queue invoking a function attached to the VPC, and ECS sending to a queue through a VPC endpoint |
| `api-kms-ja`, `web-kms-en` | a KMS key attached to S3 and DynamoDB without a VPC, and to S3 in a Web architecture with a VPC |
| `web-route53-ja`, `edge-route53-en-right` | Route 53 attached to CloudFront, next to a certificate and a web ACL in a Web architecture, and on a static site drawn from left to right |
| `web-mysql-en` | a Web architecture with `aurora(mysql)`, whose writer and reader are named Amazon Aurora MySQL |
| `web-rds-ja`, `web-rds-3az-en`, `web-postgresql-en`, `mix-rds-en`, `web-aurora-rds-ja` | RDS drawn as a Multi-AZ DB instance deployment, the primary in the first zone and the standby in the second: a Web architecture with two and with three zones, `rds(postgresql)` sending logs to CloudWatch, a function attached to the VPC reaching `rds(mysql)`, and Aurora beside RDS in one VPC |
| `web-secrets-ja`, `api-secrets-en-right` | ECS reading a secret from Secrets Manager through a VPC endpoint in a Web architecture, and a function outside a VPC reading one, drawn from left to right |
| `etl-states-ja`, `api-states-en-right`, `web-states-ja` | a state machine: started by an EventBridge rule on a bucket's events with no users, started by a REST API and drawn from left to right, and started by an HTTP API next to a Web architecture, calling a function attached to the VPC |
| `s3-origin-en`, `s3-vpc-ja` | a flow that starts at a bucket with no users: a function invoked by one bucket writing to another, with a KMS key on the first, and a bucket invoking a function attached to the VPC that reaches Aurora |
| `web-cicd-ja`, `web-codedeploy-en-right`, `ec2-codedeploy-ja`, `mix-codepipeline-ja`, `cicd-site-en` | a CI/CD pipeline in its frame beside the VPC: CodePipeline deploying to ECS with the image pulled through NAT gateways, a source bucket and CodeDeploy deploying to ECS drawn from left to right with the image pulled through a VPC endpoint, CodeDeploy deploying to EC2, and CodePipeline deploying straight to EC2 and to a function outside the VPC; without a VPC, a pipeline deploying a static site to the bucket CloudFront reads, drawn with no frame |
| `web-eks-ja`, `web-eks-fargate-en` | EKS in each private subnet like ECS: a Web architecture with CodePipeline deploying to EKS and the image pulled through a VPC endpoint, and `eks(fargate)` with three zones reaching DynamoDB through a VPC endpoint and the internet through NAT gateways |
| `glue-crawler-en` | a function invoked by a bucket starting a Glue crawler, whose state change goes through EventBridge to a second function that starts a Glue ETL job writing to another bucket, with the Data Catalog attached to both |
| `firehose-logs-ja` | ECS putting records into a Data Firehose stream through a VPC endpoint, which invokes a function to transform them and delivers them to S3, with the Data Catalog's schema attached |
| `agent-kb-ja`, `kb-rag-en-right`, `web-bedrock-ja` | Amazon Bedrock: a function behind a REST API invoking an agent, which invokes a model, queries a knowledge base backed by OpenSearch Serverless and invokes a second function for its action group; a knowledge base ingesting a bucket into OpenSearch Serverless, retrieved by a function behind an HTTP API, drawn from left to right; and ECS in a Web architecture invoking a model and reading and writing an OpenSearch Serverless collection, with both routes left to choose; `ec2-opensearch-en` has EC2 behind a load balancer reading and writing a public OpenSearch Service domain, whose only route goes through NAT gateways, so the definition answers nothing |
| `web-shared-waf-en` | one web ACL attached to two CloudFront distributions, placed between them in a Web architecture |
| `err-unknown-service`, `err-unsupported`, `err-unsupported-aurora`, `err-unsupported-rds`, `err-unsupported-secrets`, `err-unsupported-links`, `err-unsupported-cicd`, `err-unsupported-eks-etl`, `err-unsupported-bedrock` | definitions that stop with an error; `err-unsupported-aurora` writes the main flows from Aurora back to ECS and EC2, the main flow from Aurora to CloudWatch and the auxiliary flow from Aurora to S3, `err-unsupported-rds` writes the same four from RDS, RDS reading its own secret and a KMS key on RDS, `err-unsupported-secrets` attaches Secrets Manager to ECS and writes Aurora's secret, a rotation function and a KMS key on Secrets Manager, `err-unsupported-links` writes ECS calling the load balancer, the users to Route 53 and API Gateway to ECS, and `err-unsupported-cicd` writes CodeDeploy deploying to a bucket, ECR sending to ECS, CodeBuild sending to ECS and a function pulling its image from ECR, and `err-unsupported-eks-etl` writes CodeDeploy deploying to EKS, EKS attached to the load balancer, an EventBridge rule starting a Glue job, a Glue job reaching Aurora, a web ACL sending its logs to Firehose and Firehose delivering to a queue, and `err-unsupported-bedrock` writes one function both invoking an agent and serving its action group, the users invoking a model, Firehose delivering to OpenSearch and OpenSearch sending to a knowledge base, none of which is accepted |
