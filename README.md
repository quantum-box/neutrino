# neutrino

プロジェクト名は neutrino。アプリの名前は未定で、画面では仮に「むすび」と出している。

家族や友だちと話すチャットアプリ。1人に1体、専用の AI 秘書が付きます。

| 場所 | 中身 |
| --- | --- |
| `server/` | Rust (Axum) + SQLite。Cloudflare の Workers でも動く。チャット、友だち、投票と予定、ボット、秘書 |
| `vault/` | 端末内の保存庫。メッセージ、送信待ち、書きかけを暗号化して保存する |
| `keys/` | 端末と本人の鍵、端末一覧、復元コード。サーバーとアプリが同じものを使う |
| `apple/` | SwiftUI。iPhone・iPad・Mac で同じコード |
| `android/` | Kotlin + Compose。鍵・会話・保存は iPhone と同じ部品を使う |
| `e2ee/` | 会話の暗号化。`vault/` を通してアプリに入っている |
| `stickers/` | スタンプの絵を描くスクリプト。iPhone 用と Android 用を一度に作る |
| `licenses/` | アプリの「ライセンス」に出す一覧を作る。使う部品を変えたら `./licenses/collect.py` を動かす |
| `docs/encryption.md` | 暗号化の設計と、手順ごとの結果 |

## 動かす

```bash
cd server && SMS=log FILES_DIR=files cargo run    # http://127.0.0.1:8787
cd apple && ./build-keys.sh && xcodegen generate && open Musubi.xcodeproj
cd android && ./build-native.sh && ./gradlew :app:installDebug   # Android SDK, NDK 29 and JDK 21
```

`SMS=log` は開発用で、確認コードをサーバーのログに出します。本番では使いません。
`FILES_DIR` は、端末が暗号化した写真を置くフォルダーです。付けないと写真は送れません。
データは `server/neutrino.db` に入ります。場所は `DATABASE_PATH` で変えられます。消すには、サーバーを止めてから `neutrino.db*` を消します。
以前の `chat.db` や TiDB の中身は引き継ぎません。
試験用の人を作る方法は `server/examples/demo.rs` の先頭にあります。

Android のエミュレーターからは、この Mac のサーバーに `10.0.2.2` でつながります。別のサーバーは `-Pserver=https://...` で選べます。

iPhone の通知と着信は Apple の APNs を通ります。登録と鍵の入れ方は [docs/apple-push.md](docs/apple-push.md) にあります。
届いたメッセージの Android の通知は Google の Firebase を通ります。登録と鍵の入れ方は [docs/android-push.md](docs/android-push.md) にあります。
登録がなくても、開発用のビルドなら `android/ring.sh` が Google の代わりをします。

テストは `server`、`keys`、`vault`、`bot` で `cargo test`、`e2ee` で `./run-tests.sh` と `cargo test --test real`、`android` で `./gradlew :app:testDebugUnitTest`。
`vault`、`bot`、`e2ee` の `real` は本物のサーバーを相手にするので、先に `server` で `cargo build` をします。
同じテストを Workers 版に向けるには、[Cloudflare で動かす](#cloudflare-で動かす)の用意と `worker-build --release` をしてから、`CHAT_SERVER` に `server/worker-tests/chat-server.mjs` の絶対パスを付けます。

秘書を使うには、サーバーに `TACHYON_CHAT_KEY` と `TACHYON_TENANT_ID` を渡します（[下の表](#コンテナで動かす)）。
モデルや指示の文を変えるときは、本物の AI で答えを確かめます。少し費用がかかるので、ふだんのテストには入りません。

```bash
cd server && cargo test --test secretary_live -- --ignored --nocapture
```

## Cloudflare で動かす

サーバーは Cloudflare の Workers でも動きます。プロトタイプは、Workers を動かす Tachyon Cloud Apps（https://neutrino.txcloud.app）で試しています。まだ一般には公開していません。

- 受付の Worker の後ろに Durable Object が1つだけあり、データ（中の SQLite）と新着の接続をすべて持ちます。書き込みの順番はここで決まります。
- 接続元ごとの回数も、ここで最初に数えます。登録やログインなどは1分に60回、全体は1分に1500回までです。`STRANGERS` と `EVERYBODY` で変えられます。
- 端末が暗号化した写真は R2 に置きます。バケットは Cloud Apps が作ります。手元では何も要りません。
- 予約したアカウントの削除は、だれも使っていなくても10分ごとに確かめます。

この Mac で試すには、Node.js 22 以降が要ります。Cloudflare のアカウントは要りません。

```bash
rustup target add wasm32-unknown-unknown
cargo install worker-build --version 0.10.0 --locked
(cd server/worker-tests && npm ci)
cd server && worker-tests/node_modules/.bin/wrangler dev --port 8787 --var SMS:log    # http://127.0.0.1:8787
```

`SMS=log` は localhost と 127.0.0.1 でだけ働き、ほかのアドレスでは、サーバー全体が 503 を返します。
設定は下の表と同じ名前です。鍵はファイルに書いてコミットせず、手元では `server/.dev.vars`、置いた先では Cloud Apps の秘密の値として渡します。`DATABASE_PATH`、`FILES_DIR`、`PORT`、`_FILE` の付く名前は使いません。

### Tachyon Cloud Apps に置く

設定は `tachyon.yaml` にあります。`main` が変わると、Cloud Apps が組み立てて置きます。

iPhone からここにつなぐには、有料の Apple の開発者チームが要ります。

```bash
rustup target add aarch64-apple-ios && cd apple && ./build-keys.sh aarch64-apple-ios
TEAM=<チーム ID> ./run-on-iphone.sh <iPhone の UDID> https://neutrino.txcloud.app
```

- Workers の設定は `tachyon.yaml` から作られます。`server/wrangler.toml` は手元と試験のためのもので、置いた先では使いません。Durable Object や日付を変えるときは、両方を直します。
- Cloud Apps は手前に自分の Worker を置くので、接続元は `x-txcloud-client-ip` で受け取ります。`TXCLOUD_ORIGIN_TOKEN` と同じ値が `x-txcloud-origin-token` に付いているときだけ信じます。この値は Cloud Apps が自動で渡します。

まだできないこと:

- 運営画面は、会社のログインを設定したときだけ、別のアドレスで開きます（[通報に対応する](#通報に対応する)）。鍵を作る `operator` の命令は、Workers では使えません
- Apple と Google への通知は、Workers からは試していません。

## コンテナで動かす

リポジトリの直下で作ります。中身はサーバーだけで、鍵や設定は入りません。

```bash
docker build -t neutrino .
docker run --rm -p 8080:8080 -v neutrino:/data neutrino    # http://127.0.0.1:8080/health
```

データは `/data` に入ります。消えない場所を必ずつなぎ、同じデータで2台を同時に動かさないでください。

| 環境変数 | 中身 |
| --- | --- |
| `DATABASE_PATH` | データのファイル。コンテナでは `/data/neutrino.db` |
| `PORT` | 待ち受ける番号。コンテナでは 8080。`BIND` があればそちらを使う |
| `FILES_DIR` | 暗号化した写真を置くフォルダー。コンテナでは `/data/files`。何も付けないと写真は使えない |
| `PUBLIC_URL` | 招待リンクに使うアドレス |
| `TACHYON_CHAT_KEY`、`TACHYON_TENANT_ID` | 秘書の AI を、Tachyon の model gateway から呼ぶための鍵と、費用をつけるテナントの ID。鍵に要る権限は `llms:CompletionChat` と `auth:GetOperatorById`。1回ごとに料金がかかる。どちらかがないと、秘書は「AI がまだ接続されていません」と答える |
| `SECRETARY_MODEL` | 秘書のモデル。何も付けないと `anthropic/claude-haiku-5-5`。ツールの使用を強制できるモデルだけ（Claude Opus 5.6 や Sonnet 5.6 は不可） |
| `SECRETARY_PER_DAY` | 1日に答える回数の、全員の合計。何も付けないと2000。1人の上限は1分10回、1日200回 |
| `TACHYON_API_KEY`、`TACHYON_TENANT_ID` | スタンプの絵を描く AI を、Tachyon の model gateway から呼ぶための鍵と、費用をつけるテナントの ID。1枚ごとに料金がかかる。どちらかがないと、アプリに「このサーバーでは、まだ使えません」と出る |
| `STICKERS_MODEL` | 絵を描くモデル。何も付けないと `gpt-image-2.5-flare`。透明な背景と、もとの絵を渡す編集ができるものだけ |
| `STICKERS_PER_DAY` | 1日に描ける枚数の、全員の合計。何も付けないと300。1人の上限は20枚 |
| `APPLE_BUNDLE_ID` | Apple でのサインインに使うアプリの ID |
| `APPLE_TEAM_ID` | Apple の開発者チームの ID。上の ID と両方あると、QR コードやリンクを iPhone のカメラで読んだときにアプリが開く |
| `ANDROID_PACKAGE`、`ANDROID_CERTS` | Android のアプリの ID と、署名の鍵の SHA-256（複数ならコンマで区切る）。両方あると、Android でも同じようにアプリが開く。確かめ方は [docs/android-push.md](docs/android-push.md#6-リンクでアプリを開く) |
| `GOOGLE_CLIENT_ID` | Google でのログインに使う、ウェブ用クライアントの ID。作り方は [docs/android-push.md](docs/android-push.md) |
| `MEMBER_ISSUER`、`MEMBER_CLIENT_ID`、`MEMBER_CLIENT_SECRET` | TACHYON の会員ログイン。3つそろうまでオフ。[使い方](#tachyon-の会員ログイン) |
| `FIELD_URL`、`FIELD_TENANT_ID`、`TACHYON_APP_ID` | 毎日の数字（登録、使った人、続けて使っている割合など）を送る TACHYON Field の API のアドレス、会社のテナントの ID、Tachyon Cloud Apps でのこのアプリの ID。3つそろうまで、数えも送りもしない。[送るもの](#field-に送る数字) |
| `APNS_KEY` | 通知の鍵（.p8）の中身。ファイルで渡すなら `APNS_KEY_FILE` |
| `APNS_KEY_ID` | 通知の鍵の番号。`APNS_KEY` と一緒に要る |
| `APNS_TEAM_ID`、`APNS_TOPIC` | なければ `APPLE_TEAM_ID` と `APPLE_BUNDLE_ID` を使う |
| `APNS_HOST` | なければ開発用の `https://api.sandbox.push.apple.com`。ストアや TestFlight で配るアプリには `https://api.push.apple.com` |
| `FCM_KEY` | Android の通知の鍵（サービスアカウントの JSON）の中身。ファイルで渡すなら `FCM_KEY_FILE` |
| `STUN_URLS` | 通話で、端末が自分の外向きのアドレスを知るために聞く先。何も付けないと Cloudflare の無料のもの（`stun:stun.cloudflare.com:3478`）。`off` で使わない |
| `TURN_KEY_ID`、`TURN_KEY_TOKEN` | 直接つながらない通話を中継する、Cloudflare Realtime の TURN の鍵。有料になることがある。付けないと中継なしで試す |

止める合図（SIGTERM）を受けると、接続を閉じ、残りを片づけて10秒以内に終わります。端末は自分でつなぎ直します。

## 機能を一時的に止める

費用や迷惑行為が急に増えたときに、新しい版を出さずに止められます。TACHYON の feature flag を見ていて（`server/src/switches.rs`）、オンにすると止まり、オフに戻すと動きます。効くまで、長くて2分ほどかかります。flag は、サーバーのテナントの親（platform）に、対象をサーバーのテナントだけにして（`TENANT_TARGETING`）、オフで作ります。

| flag | 止まるもの |
| --- | --- |
| `feature.neutrino.stop-signup` | 新しい登録。今いる人のログインは続けられる |
| `feature.neutrino.stop-bots` | ボットの追加 |
| `feature.neutrino.stop-photos` | 写真の送信。届いている写真は見られる |
| `feature.neutrino.stop-stickers` | AI スタンプの新しい注文。頼んだものは受け取れる |
| `feature.neutrino.stop-secretary` | AI の秘書と、トークの中の AI |
| `feature.neutrino.stop-relay` | 通話の中継。直接つながる通話は続けられる |

- メッセージは止められません。
- flag がないとき、TACHYON が答えないときは、止まりません。止めた後に答えなくなったときは、サーバーが起動し直すまで、止めたままです。
- `TACHYON_API_KEY` と `TACHYON_TENANT_ID` がそろうと働きます。送るのは flag の名前だけです。

## Field に送る数字

登録の数や使われ方は、TACHYON Field のダッシュボードで見ます。サーバーは1時間ごとと、日本時間の日付が変わる直前に数え、変わった分だけを送ります（`server/src/figures.rs`）。

- 送るのは日ごとの件数だけです。名前、ID、メッセージ、通報の中身は送りません。
- 数えるもの: 新しい登録、退会、登録している人、使った人（その日、7日間、30日間）、友だちがいる人、送られたメッセージ、メッセージを送った人、翌日・7日後・30日後も使った人、通報（来た数、未対応、24時間を過ぎたもの）。ボットは数えません。
- 「使った人」は、アプリを開いた人です。鍵をなくして最初からやり直した人は、1人のままで、新しい登録には入りません。
- 鍵は持ちません。Cloudflare が署名したこの Worker の身分証（`tachyon.yaml` の `worker.oidcTokens`、名前は `IDENTITY`、`alg` は `RS256`）を、Tachyon で数分だけ使える「数字を送るだけ」の通行証に替えて送ります。先に会社のテナントで、この Worker を `tachyon auth wif` で登録しておきます。
- 送れなかった分は、次に数えるときに送り直します。初めてつないだときは、後からでも数えられるものを、90日前までさかのぼって送ります。

## TACHYON の会員ログイン

電話番号、Apple、Google と並ぶ、本人確認の方法の1つです。端末の鍵、復元コード、会話の暗号化は変わりません。

1. TACHYON にアプリを登録する。戻り先は `PUBLIC_URL` に `/callback` を付けたもの、scope は `openid`
2. サーバーに `MEMBER_ISSUER`（`https://…/end-users/eud_…`）、`MEMBER_CLIENT_ID`、`MEMBER_CLIENT_SECRET` を渡す。最後のものは秘密なので、コミットしない。Tachyon Cloud では先に秘密の値として入れ、残りの2つを `tachyon.yaml` に書いて `main` に入れると、次の版から使われる
3. `/v1/methods` の `tachyon` が `true` になり、アプリに「TACHYON で続ける」が出る

- メールアドレスは TACHYON から届かないので、「ログイン方法」から TACHYON のアカウントの画面を開いて確かめます。そこに出るのは、会社の flag `auth.end_users.self_service` がオンのときです。
- サーバーが受け取るのは会員の番号だけです。TACHYON の token は、確かめたらすぐに失効させ、残しません。
- 同じ人でも、Apple や Google で直接ログインしたときとは別のアカウントになります。「ログイン方法」から、使っているアカウントに TACHYON を足せます。
- 会員がアプリの「アカウントの削除」を開くと、TACHYON の退会の画面に進みます。退会すると、neutrino のアカウントもすぐに閉じます。取り消せません。
- TACHYON の画面の「すべての端末からログアウト」は、neutrino の端末には効きません。TACHYON は本人確認にだけ使い、端末は neutrino が自分の一覧で管理するためです。
- 別のアプリから退会した会員は、6時間ごとに TACHYON に尋ねて見つけます。TACHYON が答えないときは、だれも消しません。

## 決めたこと

- 人同士の会話が中心。ボットは、追加した本人と1対1だけ。
- AI が会話を読むのは、本人がトークを選んだときと、トークの中の AI ボタンを押したときだけ。直近50件までを渡し、渡したことはそのトークの全員に出る。
- 秘書とのやりとりも、本人の端末だけが読める部屋に暗号化して残す。AI に渡した分は、その間サーバー、Tachyon の model gateway、Anthropic が読める。サーバーと gateway は内容を保存しない。
- 秘書はほかの人へ送信できない。下書きは相手とのトークの入力欄に入り、本人が送信を押すまで届かない。
- 1対1のメッセージは、お互いに友だちのときだけ送れる。
- 写真は端末で縮めて（長い辺が2048ピクセルまで）、撮影場所などの情報を落とし、1枚ごとの鍵で暗号化して送る。サーバーも AI も中身を見られない。秘書とボットには送れない。
- 用意したスタンプは16種類で、絵はアプリに入っている。送るのは「どれか」を表す短い名前だけで、暗号化した文章と同じ道を通り、圏外なら待ってから届く。入力欄の顔のボタンから、押すとすぐ送る。秘書とボットには送れない。絵の直し方と増やし方は `stickers/draw.py` の先頭にある。
- 自分だけのスタンプを、AI とチャットしながら作れる。写真をもとにもできる。続けて書くと、できた絵を直したり、同じキャラで次の1枚を作ったりできる。キャラが決まったら、ポーズと文字の違う8枚をまとめて作れる。どちらも、描いている間はアプリを閉じてよく、できたら通知が届く（iPhone は、サーバーに `APNS_KEY` があるとき）。気に入らない絵は2枚まで描き直せる。課金はまだつないでいない。文字は AI に描かせず、端末が重ねる（「ねむい」って入れて、と書いてもよい）。AI（OpenAI）に渡るのは、そのチャットに書いた文と、選んだ写真か、もとにする絵だけ。写真は端末で縮め、撮影場所などを落としてから渡す。やりとりは端末の保存庫にだけ、「新しく作る」を押すまで残る。サーバーは、頼まれた内容とできた絵を封をして預かり、端末が受け取ると消す（受け取らなくても7日）。秘書とは別の会社なので、同意も別に取る。
- 作ったスタンプは、その端末の中にだけ残る。機種変更では移らないが、自分が送ったものは、長押しの「自分のスタンプに加える」で取り戻せる。送るときは写真と同じで、1枚ごとの鍵で暗号化し、送信中にアプリが終わると選び直しになる。
- メッセージを左に払うか長押しすると、返信（元の文、写真、スタンプを引用）ができる。長押しでは、ほかにリアクション（6種類、1人1つ）と送信取消ができる。引用した文は、受け取った端末が自分の手元から出すので、書き換えられない。リアクションは通知しない。秘書とボットのトークでは使えない。
- 送信取消は、自分が送った文章、写真、スタンプだけ。期限はない。取り消したことは全員に出る。投票と予定は、カードの「取り消す」を使う。
- 検索は端末の中だけで行う。ひらがなとカタカナ、全角と半角、大文字と小文字を区別しない。秘書とのやりとりは出さない。
- トークを開くと「ここから未読」の線があり、そこから読める。
- 音声とビデオの通話は、友だちとの1対1だけ。声と映像は端末どうしを直接つなぎ、相手の端末でしか開けない。回線の都合で直接つながらないときは、中継の設定があれば中継を通す。
- 通話に出るまで、おたがいのネットワークのアドレスは相手に伝えない。出なかった側が断ったのか気づかなかったのかも、かけた側には出さない。
- 通知をオフにしたトークでは、通話も鳴らない。
- アプリを閉じていても鳴る。iPhone では、ふつうの電話と同じ着信の画面が出て、ロックしたまま出られる。通話の履歴は電話アプリに残さない。
- 友だちの追加は、QR コード（見せる・カメラ・写真）、招待リンク、ID、同じグループのメンバーから。
- どの QR コードも https のリンクで、スマホのカメラで読める。招待は `/i/`、新しい端末は `/d`、ボットは `/b`。鍵や秘密は `#` の後ろに置き、サーバーには届かない。端末とボットは、開いた後に必ず本人が確かめてから追加する。
- 招待の QR コードと招待リンクは同じもので、7日間有効。受け取った人は承認なしで友だちになれる。作り直すと、前のものは使えなくなる。
- 招待から友だちになった人は、招待した側のトーク画面の上に出る。そこから外せる。
- ID とグループからの追加は、相手の承認が必要。一度外した人は、招待リンクを使っても承認が必要。

## 画面の方針

標準アプリのような使い心地にする。独自の操作や飾りは作らず、OS の部品で組む。

- タブは「トーク」「予定」「秘書」の3つ。秘書に頼んだ用事は「予定」に並ぶ。
- 発言の長押しか、入力欄の「＋」から投票と予定を作る。投票は、同じ場所で予定に変わる。
- 投票と予定を変更したり取り消したりできるのは、作った人だけ。
- 色は青・水色・青緑・紺から選べる（最初は青）。色の定義は `Theme.swift` だけに置く。文字の大きさとダークモードは OS の設定に従う。

## ボットを作る

1行ずつの JSON を読み書きするプログラムなら、何でもボットになります。暗号化は `musubi-bot` が引き受けます。

```bash
(cd bot && cargo build --release)
```

```bash
./bot/target/release/musubi-bot ./my-bot -- python3 bot/examples/echo.py
```

1. 画面に出る QR コードを、スマホのカメラか、アプリの「アカウント」→「ボット」→「ボットを追加」で読み取ります。追加されるまで、コードは人に見せないでください。
2. プログラムには、持ち主が書いた文が `{"id","text","at"}` で1行ずつ届きます。`{"text":"..."}` を1行で出すと返事になります。出力はすぐに流してください(Python なら `flush=True`)。
3. `./my-bot` にはボットの鍵と会話が入ります。同じフォルダーで始めれば続きから動きます。バックアップから戻したり、2か所で同時に使ったりはできません。

- 話せるのは、追加した本人だけです。グループには入れません。
- 渡した後にプログラムが止まると、その文は渡し直しません。1時間送れなかった返事は捨てます。
- サーバーは `--server https://...` で選べます。何も付けないと、この Mac の開発用サーバーにつなぎます。

## 通報に対応する

運営画面は、アプリとは別のアドレスで動きます。アプリのアドレスからは開けません。

### 置いた先（Cloudflare）で開く

会社の TACHYON のアカウントでログインします。`OPERATORS` のほかの4つがそろうまで、画面は開きません。`OPERATORS` が空なら、だれも入れません。

| 名前 | 値 |
| --- | --- |
| `DESK_URL` | 運営画面のアドレス。アプリのアドレス（`PUBLIC_URL`）とは別のホスト名にする |
| `COMPANY_ISSUER` | `https://api.n1.tachy.one` |
| `COMPANY_CLIENT_ID`、`COMPANY_CLIENT_SECRET` | TACHYON に登録したクライアント。戻り先は `DESK_URL` に `/callback` を付けたもの、scope は `openid` |
| `OPERATORS` | 入れる人の、名前と TACHYON の番号。`佐藤=us_…, 鈴木=us_…`。秘密の値として入れ、コミットしない |

- 番号が分からないときは、先に一度ログインすると、画面に自分の番号が出ます。載っていない人は、その先に進めません。
- `OPERATORS` から外した人は、ログインしたままでも、次に開いたときから入れません。
- 通報が届いたときに知らせる相手は、一覧の下で、アプリの ID を入れて決めます。届くのは「通報が届きました」だけで、だれの、何の通報かは含みません。

### 手元で開く

`OPERATORS_BIND` を付けたときだけ、鍵で入る画面が開きます。インターネットには公開しないでください。

```bash
cd server
cargo run -- operator add 佐藤        # 鍵を1回だけ表示する。remove 佐藤 で外す。list で一覧
SMS=log OPERATORS_BIND=127.0.0.1:8788 cargo run    # http://127.0.0.1:8788
```

この Mac 以外から開くには HTTPS が必要です。

### 対応

- 見えるのは、通報した人が選んだメッセージだけです。相手が本当に書いたものかは、サーバーでは確かめられません。
- 対応は「停止せず」「1日・7日・30日・解除するまでの利用停止」「解除」。だれが、いつ、なぜ行ったかが残り、画面からは消せません。
- 停止中の人は、送信、友だちの追加、グループの作成、メンバーの追加と除外ができません。サーバーは送る中身を見分けられないので、投票への回答やグループからの退出もできません。読むこと、端末の管理、アカウントの削除はできます。
- アカウントを「はじめ直した」人の停止は、新しいアカウントに引き継ぎます。アカウントを削除して登録し直した人には引き継ぎません。

## まだできないこと

試作です。暗号の専門家の確認は受けていないので、本物の会話や秘密は入れないでください。

- 本物の Android と iPhone での通知の確認。手順は `docs/android-push.md` と `docs/apple-push.md`
- SMS で確認コードを送ること。今は開発用にログへ出すだけ
- 台帳に署名するサーバーの鍵を、アプリに埋め込むこと
- タイムライン
- グループの通話、画面の共有

暗号化の設計と分かっている限界は `docs/encryption.md`、専門家に見てほしい点は `docs/external-review.md` にあります。
