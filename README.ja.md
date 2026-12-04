# archwire

[English](https://github.com/sagochiko/archwire/blob/main/README.md)

archwire は、サービスどうしのつながりを短く書いた定義から、AWS の構成図を draw.io の形式で組み立てる。AI ではなく規則で動く。同じ定義を同じ版の archwire と同じ規則のデータで変換すれば、macOS でも Linux でも1バイトも違わない同じ図が出る。

archwire が自分で足した部品や設定には、レポートと図の両方に理由が付く。定義に書いていない設定は archwire の既定値で補い、そのことを書き残す。つながりだけでは構成が決まらないところは archwire が選ばず、穴としてレポートに返す。答えは定義に書く。これは 0.1.1 の版。

## 例

次の内容を `web.yaml` として保存する。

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

コマンドは `web.drawio` を書き出し、JSON のレポートを表示し、終了コード0で終わる。図はこうなる。

![archwire が web.yaml から書き出す図。上から順に、利用者、CloudFront があり、東京リージョンの枠の中に VPC がある。VPC の上端に Internet Gateway があり、2つの Availability Zone が横に並び、それぞれのパブリックサブネットに NAT gateway がある。ゾーンの境目に Application Load Balancer、プライベートサブネットに ECS と Aurora があり、VPC の右に S3 と CloudWatch がある](https://raw.githubusercontent.com/sagochiko/archwire/main/assets/web-2az.png)

VPC、Internet Gateway、サブネット、2つ目の Availability Zone、NAT gateway、Aurora のライターとリーダーは、どれも定義に書いていない。archwire がそれらを足し、それぞれの理由をレポートと `.drawio` ファイルの中の部品に入れる。ファイルは draw.io で開いて見たり直したりできる。VPC の無い API、VPC に入る関数などの例は [Examples](https://github.com/sagochiko/archwire/blob/main/docs/examples.md) にある（英語）。

## インストール

archwire は、コマンドを入れたホイールとして PyPI に置いてある。macOS と Linux で使える。[uv](https://docs.astral.sh/uv/) があれば、インストールせずにそのまま動かせる。

```sh
uvx archwire --version
```

`uv tool install archwire` か `pip install archwire` で入れてもよい。どちらも Rust は要らない。

ソースから作るときは、新しめの安定版の Rust ツールチェーンが要る。

```sh
git clone https://github.com/sagochiko/archwire.git
cd archwire
cargo install --path crates/archwire
```

`archwire` は Cargo の bin フォルダに入る。ふつうは `~/.cargo/bin` になる。

## 使い方

```sh
archwire compile <definition> -o <diagram.drawio>
archwire set <definition> <place> <value>
archwire list
```

`compile` は図を書き出し、レポートを JSON で標準出力に出す。レポートを残すなら、出力を振り向ける。

<!-- archwire-test: run exit=0 -->
```sh
archwire compile web.yaml -o web.drawio > web.json
```

| 終了コード | 意味 |
|---|---|
| 0 | 図を書き出し、決まっていないところは無い。 |
| 1 | 定義かファイルに誤りがある。図は書き出さず、前の変換で `-o` の場所に残ったファイルを消す。消せないときは `CANNOT_WRITE` として報告する。レポートは出す。 |
| 2 | 図は書き出したが、穴が1つ以上残っている。 |

穴とは、つながりだけでは決められないところのこと。`web.yaml` に `- ecs -> s3` を足して変換し直すと、ECS から S3 への通信は VPC エンドポイントからも NAT gateway からも VPC の外へ出られるので、レポートに穴 `route.ecs.s3` が選択肢 `endpoint` と `nat` 付きで載る。図は書き出され、その線は灰色の破線になり、終了コードは2になる。もう1種類の穴は、`(http)` も `(rest)` も付けずに書いた API Gateway の種類。

<!-- archwire-test: append file=web.yaml line="  - ecs -> s3" -->
<!-- archwire-test: compile file=web.yaml exit=2 holes=route.ecs.s3 -->

`set` は定義の1か所を書きかえ、ほかの行はそのまま残す。これで穴に答えて変換し直すと、終了コードは0になる。

<!-- archwire-test: run exit=0 -->
```sh
archwire set web.yaml choose.route.ecs.s3 endpoint
archwire compile web.yaml -o web.drawio
```

`list` は、定義に書けるサービス、受け付けるつながり、設定を、組み込みの規則のデータから JSON で出す。AI エージェントのように定義を書くプログラムは、先に文書を読まなくても、何を書けるかが分かる。

<!-- archwire-test: run exit=0 -->
```sh
archwire list > list.json
```

定義の書き方と穴ごとの答え方は [Writing a definition](https://github.com/sagochiko/archwire/blob/main/docs/definition.md) にある。レポートの項目、図に入る理由、`list` の出す項目は [Reading the report](https://github.com/sagochiko/archwire/blob/main/docs/report.md) にある（どちらも英語）。

## Claude Code から使う

[`skills/archwire`](https://github.com/sagochiko/archwire/blob/main/skills/archwire/SKILL.md) は Claude Code の skill。入れておくと、構成を言葉で伝えるだけで、エージェントが定義を書き、変換し、図を見せる。フォルダを skill の置き場にコピーする。

```sh
git clone https://github.com/sagochiko/archwire.git
cp -r archwire/skills/archwire ~/.claude/skills/
```

skill はエージェントに3つのことを指示している。定義を書く前に `archwire list` を読む。穴に答えが要るときは利用者に聞く。頼まれた構成を archwire が描けないときは、部品を削ったり置き換えたりせずに利用者に返す。

## 描ける構成

- Application Load Balancer、ECS か EKS か EC2、Aurora か RDS を使う Web 構成。Aurora は MySQL 互換か PostgreSQL 互換かも書ける。RDS は MySQL、PostgreSQL、MariaDB、Oracle、SQL Server のどれかを書けて、プライマリとスタンバイのマルチ AZ の DB インスタンス配置で描く。VPC は1つで、Availability Zone は2つか3つ。Lambda 関数もロードバランサーのターゲットにできる
- VPC の無い API。CloudFront、S3、API Gateway、Lambda、DynamoDB、Cognito を使う
- その2つを1つの定義に並べた形。Aurora か RDS につなぐ Lambda 関数は VPC の中に描く
- 検出から通知への流れ。GuardDuty、Inspector、Security Hub、Config、CloudTrail から、EventBridge、SNS、Step Functions、Systems Manager へつなぐ。Config が S3 へ届ける設定の履歴も描ける
- API Gateway（HTTP API か REST API）や EventBridge のルールが実行を始める Step Functions のステートマシン。タスクから Lambda、DynamoDB、SQS、SNS、Systems Manager を呼ぶ
- Security Lake、Athena、Glue Data Catalog を使うログ分析
- S3 のバケットや DynamoDB のテーブルに付ける KMS のキー
- ECS、EC2、Lambda 関数が AWS Secrets Manager から読むシークレット。VPC から出る経路は定義で選ぶ
- CloudFront のディストリビューションに付ける Route 53。DNS は名前を引くだけで利用者の通信は通らないので、本流ではなく関連の点線で描く
- EventBridge、SNS、SQS、Lambda、S3 のあいだのイベント。2つの関数のあいだにキューを挟む形、トピックから複数のキューに分ける形、バケットのイベント通知、バケットが EventBridge へ送るイベント、利用者を描かずにバケットから始まる流れ、DynamoDB のテーブルのストリーム、関数がイベントバスへ送るイベントなど
- 自分から通信を始める、プライベートサブネットの EC2 インスタンス
- CodePipeline、CodeBuild、CodeDeploy、ECR を使う CI/CD パイプライン。S3 のソースのバケットから ECS、EC2、Lambda 関数へ、CodePipeline のデプロイアクションか CodeDeploy で配る形を、VPC の横の専用の枠にまとめて描く。CodePipeline から EKS へも配れる。CodeCommit と GitHub のような AWS の外のソース、Blue/Green デプロイでのターゲットグループの切り替え、VPC に入れた CodeBuild、関数が ECR から取るイメージ、パイプラインの成果物のバケットは描かない
- ECS と同じく、プライベートサブネットに AZ ごとに1つずつ描く EKS。ワークロードの動く場所として描き、コントロールプレーン、ノードグループ、ポッドは描かない
- Lambda 関数が始める Glue のクローラと、Lambda 関数か Step Functions が始める Glue の ETL ジョブ。S3 を読み書きし、状態の変化を EventBridge へ送る。Glue Data Catalog も付けられる
- EC2、ECS、EKS、Lambda 関数、CloudWatch Logs のサブスクリプションフィルターからレコードを受け取り、変換の関数を通して S3 へ届ける Data Firehose のストリーム
- Amazon Bedrock。Lambda 関数、ECS、EKS、EC2 が呼ぶモデル、関数が呼ぶエージェントとそのアクショングループの関数とナレッジベース、S3 から取り込んでベクトルを OpenSearch Service か OpenSearch Serverless に置くナレッジベース、Lambda、ECS、EKS、EC2 のアプリケーションが読み書きする OpenSearch を描ける

1つの図に描ける VPC は1つまで。リージョンは `ap-northeast-1` で、この版ではほかを選べない。ラベルは英語で、`set` の下に `lang: ja` と書けば日本語になる。図は上から下へ流れ、`direction: right` と書けば左から右へ流れる。サービスと設定の一覧は [Writing a definition](https://github.com/sagochiko/archwire/blob/main/docs/definition.md#services) にある。

## 制限

archwire は、この版が対応するサービスとつながりの範囲に入っているかを検査する。受け付けるのは [Which connections are accepted](https://github.com/sagochiko/archwire/blob/main/docs/definition.md#which-connections-are-accepted) に並べたつながりだけで、それ以外は `UNSUPPORTED` で止まる。

込み合った図では、アイコン、ラベル、ほかの線を避けきれない線が出ることがある。図は書き出し、そうした線をレポートの注記で1本ずつ名指しする。ある数を超えると、配置が `LAYOUT_FAILED` で止まる。1つのロードバランサーの先に置けるサービスの数のような測った数と、この版で描かないものは [Limits](https://github.com/sagochiko/archwire/blob/main/docs/limits.md) にある。

変換が通ったというのは、この規則の範囲で矛盾が無いという意味にとどまる。その構成が AWS で動くことは保証しない。

## 文書と開発への参加

- [Writing a definition](https://github.com/sagochiko/archwire/blob/main/docs/definition.md)、[Reading the report](https://github.com/sagochiko/archwire/blob/main/docs/report.md)、[Examples](https://github.com/sagochiko/archwire/blob/main/docs/examples.md)、[Limits](https://github.com/sagochiko/archwire/blob/main/docs/limits.md)、[Rules](https://github.com/sagochiko/archwire/blob/main/docs/rules.md)
- テスト、図の検査、問題の報告の仕方は [Contributing](https://github.com/sagochiko/archwire/blob/main/CONTRIBUTING.md) にある
- [Issues](https://github.com/sagochiko/archwire/issues)

## ライセンス

Apache License 2.0。[LICENSE](https://github.com/sagochiko/archwire/blob/main/LICENSE) を参照。スタイルの文字列、色、図形の名前の一部の出どころは [NOTICE](https://github.com/sagochiko/archwire/blob/main/NOTICE) にある。

archwire は AWS の公式ツールではなく、Amazon Web Services とは提携していない。
