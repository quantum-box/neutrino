#!/usr/bin/env python3
"""The smallest bot: says back what it hears."""
import json, sys

for line in sys.stdin:
    message = json.loads(line)
    print(json.dumps({"text": f"「{message['text']}」と聞きました。"}, ensure_ascii=False), flush=True)
