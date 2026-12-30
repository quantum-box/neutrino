#pragma once
/// A request in JSON goes in, an answer in JSON comes out. Give the answer to keys_free.
char *_Nullable keys_call(const char *_Nonnull request);
void keys_free(char *_Nullable answer);
