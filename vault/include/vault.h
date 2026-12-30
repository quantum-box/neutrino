#pragma once
/// Requests in JSON go in, answers in JSON come out. Give every answer to keys_free.
char *_Nullable keys_call(const char *_Nonnull request);
char *_Nullable vault_call(const char *_Nonnull request);
void keys_free(char *_Nullable answer);

/// Hands the server's answer back: {"status": 200, "body": "..."}.
typedef void (*talk_reply)(void *_Nonnull slot, const char *_Nonnull answer);
/// Sends one request to the server, {"method", "path", "body"}, and replies before it returns.
typedef void (*talk_ask)(const void *_Nullable ctx, const char *_Nonnull request, void *_Nonnull slot, talk_reply _Nonnull reply);
/// Encrypted chats. Waits for the server, so never call it on the main thread.
char *_Nullable talk_call(const char *_Nonnull request, talk_ask _Nonnull ask, const void *_Nullable ctx);
