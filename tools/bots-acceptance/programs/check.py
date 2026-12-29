import json, sys, urllib.request
given = json.load(sys.stdin)
c = given["config"]
after = given["cursor"] or 0
try:
    items = json.load(urllib.request.urlopen(f"{c['url']}/feed/{c['feed']}?after={after}", timeout=10))
except Exception as e:
    print(json.dumps({"error": f"the source is away: {type(e).__name__}"}))
    sys.exit(1)
for i in items:
    after = i["n"]
    if c.get("only", "") in i["text"]:
        print(json.dumps({"event": {"key": f"{c['feed']}/{i['key']}", "target": "acme/app", "author": "dev", "data": i}}))
print(json.dumps({"cursor": after}))
