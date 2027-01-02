# iPhone の通知と着信を Apple につなぐ手順

アプリを閉じている間に届いたメッセージと通話を、iPhone で知らせるための準備。有料の Apple Developer Program の、管理者の権限が要る。

```
相手の端末 ──暗号文──▶ サーバー ──封をした「どのトークの何番目か」──▶ Apple ──▶ 自分の iPhone
                          ▲                                                        │
                          └─────────── 暗号文を取りに行き、端末の中で開く ◀────────┘
```

| | メッセージ | 通話 |
| --- | --- | --- |
| Apple への送り方 | ふつうの通知 | 着信専用の通知（PushKit）。宛先の番号も別 |
| iPhone で受けるもの | 通知の拡張機能（`apple/Notify`） | アプリ（`apple/Musubi/PhoneCalls.swift`） |
| 出るもの | 名前と本文。開けなければ「新しいメッセージ」 | 電話と同じ着信の画面（CallKit） |

## 1. 鍵を作る

1. [Apple Developer の「Keys」](https://developer.apple.com/account/resources/authkeys/list)で「+」を押し、「Apple Push Notifications service」にチェックを入れて「Configure」を押す。
2. 環境は「Sandbox」、種類は「Topic Specific」にし、このアプリの bundle ID だけを選ぶ。Xcode から直接入れたアプリは Sandbox を使う。
3. 登録して `AuthKey_….p8` をダウンロードする。**ダウンロードは1回だけ。** 鍵の番号（Key ID）も控える。

**このファイルは秘密。** チャットに貼らず、リポジトリにも入れない。

「maximum allowed number of team scoped Keys」と出るのは、チーム全体に効く種類（Team Scoped）の数が上限に達しているため。ほかのアプリの鍵を消さず、「Topic Specific」を選ぶ。

TestFlight や App Store で配るときは、環境が「Production」の鍵を別に作り、サーバーの `APNS_HOST` を `https://api.push.apple.com` にする。

## 2. サーバーに入れる

秘密の値 `APNS_KEY`（ファイルの中身）と `APNS_KEY_ID` を渡す。チームと bundle ID は、ログインとリンクに使う `APPLE_TEAM_ID` と `APPLE_BUNDLE_ID` を使う。違うものにするなら `APNS_TEAM_ID` と `APNS_TOPIC`。

手元のサーバーなら `APNS_KEY_FILE=/場所/AuthKey_….p8`。

## 3. アプリを入れる

`apple/run-on-iphone.sh` を使う。初回に Xcode が、通知の権利と App Group（`group.com.quantumbox.neutrino`）を Apple に登録する。

App Group がないころの版から上げると、会話の保存先がアプリと拡張機能の共用の場所に移る。**その後で古い版に戻すと、会話が見えず、ログインしていないように見える。**

## 4. 確かめる

1. アプリを開いて通知を許可し、通話を1度かけてマイクも許可する。
2. アプリを閉じて（上に払って終わらせてもよい）、ロックする。
3. 別の端末からメッセージを送り、次に電話をかける。

| 起きること | 見る所 |
| --- | --- |
| 何も出ない。サーバーのログに `iPhones are not rung` | 鍵の中身か `APNS_KEY_ID` がない、または違う |
| ログに `BadDeviceToken` | 環境が違う。Xcode から入れたアプリは Sandbox |
| ログに `InvalidProviderToken` | 鍵の番号かチームが違う |
| ログに `TopicDisallowed` | 鍵で選んだ bundle ID が違う |
| 「新しいメッセージ」とだけ出る | iPhone からサーバーに届いていない。または、設定の「名前と本文を表示」がオフ |
| 鳴るが、出るとすぐ切れる | マイクを許可していない |
| おやすみモードや集中モードでは鳴らない | iPhone の決まり。後から「不在着信」の通知が出る |
