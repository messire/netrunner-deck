import json, os, sys, urllib.request
g = json.load(sys.stdin)
# Who wrote it is in no config: two bots with another one would be no duplicates.
by = os.path.basename(os.path.dirname(os.environ["BOT_DATA"].rstrip("/")))
body = json.dumps({"key": g["event"]["key"], "by": by, "text": g.get("result")}).encode()
print(json.dumps({"written": json.load(urllib.request.urlopen(g["config"]["url"] + "/write", data=body, timeout=10))}))
