# Android の通知とログインを Google につなぐ手順

アプリを閉じている間に届いたメッセージを、Android で知らせるための準備。Google のアカウントでの操作は、持ち主が行う。費用はかからない（Firebase Cloud Messaging は無料の Spark プランで使える）。

```
相手の端末 ──暗号文──▶ サーバー ──封をした「どのトークの何番目か」──▶ Firebase ──▶ 自分の端末
                          ▲                                                          │
                          └──────────── 暗号文を取りに行き、端末の中で開く ◀─────────┘
```

Google に見えるのは、いつ、どの端末に知らせたかだけ。本文も名前も渡さない。

## 1. Firebase にプロジェクトを作る

1. [Firebase コンソール](https://console.firebase.google.com/)で「プロジェクトを作成」を選ぶ。名前は `neutrino` など。
2. Google アナリティクスは**オフ**にする。使わない。

## 2. Android アプリを登録する

1. プロジェクトの画面で Android のアイコンを選ぶ。
2. パッケージ名に `com.quantumbox.neutrino` と入れる。**後から変えられない。** SHA-1 は、アプリに署名する鍵のものを入れる（4のログインで使う）。手元のビルドなら `keytool -list -v -keystore ~/.android/debug.keystore -storepass android` で分かる。
3. `google-services.json` をダウンロードし、`android/app/google-services.json` に置く。
4. 残りの「SDK の追加」は、もう済んでいるので飛ばす。

このファイルは秘密ではない（配ったアプリから、だれでも取り出せる）。ただし、どの Firebase を使うかは組み立てる人ごとに違うので、リポジトリには入れない。

## 3. サーバーの鍵を作る

送ることだけができる、専用のサービスアカウントを使う。Firebase が最初から作るものは、ほかの権限も持つので使わない。

1. [Google Cloud の「IAM と管理」→「サービス アカウント」](https://console.cloud.google.com/iam-admin/serviceaccounts)で、1のプロジェクトを選ぶ。
2. 「サービス アカウントを作成」。名前は `neutrino-push`（ID は6文字以上）、ロールは「Firebase Cloud Messaging API 管理者」（`roles/firebasecloudmessaging.admin`）だけにする。
3. できたアカウントの「鍵」→「鍵を追加」→「新しい鍵を作成」→「JSON」。ファイルが1つ落ちてくる。

**このファイルは秘密。** チャットに貼らず、リポジトリにも入れない。サーバーには秘密の値 `FCM_KEY` として、中身をそのまま渡す。手元なら `FCM_KEY_FILE=/場所/鍵.json`。

「組織のポリシーで禁止されています」と出たら、`iam.disableServiceAccountKeyCreation` が効いている。組織の管理者に、このプロジェクトだけ外してもらう。

## 4. Google のログインを用意する

1. [Google Auth Platform](https://console.cloud.google.com/auth/overview)で、1のプロジェクトを選び、アプリ名と連絡先を入れる。求める範囲は `openid` だけで、審査は要らない。
2. 「クライアント」で、種類「ウェブ アプリケーション」のクライアントを作る。その ID を、サーバーに `GOOGLE_CLIENT_ID` として渡す。秘密ではない。クライアント シークレットは使わない。
3. 種類「Android」のクライアントも作る。パッケージ名は2と同じ、SHA-1 は署名の鍵のもの。ID をどこかに書く必要はない。

アプリはサーバーから 2 の ID を受け取るので、作り直さなくてよい。サーバーに残るのは Google が付けた番号だけで、メールアドレスや名前は残さない。メールアドレスは、どのアカウントで登録したかを「ログイン方法」に出すために、その端末の中だけに残す。

ボタンを押しても何も起きずに戻るときは、3 のパッケージ名か SHA-1 が違う。

## 5. 確かめる

1. アプリを作り直して、本物の端末に入れる: `./gradlew :app:installDebug -Pserver=https://...`
2. アプリを開いて通知を許可し、ホームに戻る。
3. 別の端末から送る。名前と本文が出れば成功。

| 起きること | 見る所 |
| --- | --- |
| 何も出ない。サーバーのログに `SENDER_ID_MISMATCH` | 2 と 3 のプロジェクトが違う |
| 何も出ない。ログに `Google does not accept the key` | 鍵が消されたか、別のもの |
| ログに `403` と `PERMISSION_DENIED` | 3 のロールがないか、「Firebase Cloud Messaging API」が無効 |
| 「新しいメッセージ」とだけ出る | 端末からサーバーに届いていない。または、設定の「名前と本文を表示」がオフ |
| 設定から「強制停止」した後は出ない | Android の決まり。アプリを1度開けば戻る |

## 6. リンクでアプリを開く

QR コードは https のリンクなので、カメラアプリで読むとアプリが開く。Android は、アプリを入れたときにサーバーの `/.well-known/assetlinks.json` を見て、このアプリにリンクを任せてよいか確かめる。

- アプリは `-Pserver=https://...` で組み立てる。そのサーバーのリンクだけを受ける。
- サーバーには `ANDROID_PACKAGE` と `ANDROID_CERTS` を渡す。`ANDROID_CERTS` は署名の鍵の SHA-256 で、2 の `keytool` で分かる。Google Play で配るときは、Play Console に出る鍵の値も足す。

ブラウザーが開くときは、確かめた結果を見る。`verified` でなければ、サーバーを直してからやり直させる。

```bash
adb shell pm get-app-links com.quantumbox.neutrino
adb shell pm verify-app-links --re-verify com.quantumbox.neutrino
```

## 登録なしで試す

開発用のビルドは、`google-services.json` がなければ Google の代わりに `ring.sh` から受け取る。

```bash
cd server && SMS=log PUSH_FILE=/tmp/push.jsonl cargo run
cd android && ./ring.sh /tmp/push.jsonl      # エミュレーターに渡し続ける。jq と adb が要る
```
