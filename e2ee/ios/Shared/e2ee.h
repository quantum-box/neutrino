#pragma once
char *_Nullable e2ee_sync(const char *_Nonnull file, const char *_Nonnull server, const char *_Nonnull account, const char *_Nonnull room);
char *_Nullable e2ee_send(const char *_Nonnull file, const char *_Nonnull server, const char *_Nonnull room, const char *_Nonnull message);
char *_Nullable e2ee_flush(const char *_Nonnull file, const char *_Nonnull server, const char *_Nonnull room);
void e2ee_free(char *_Nullable text);
