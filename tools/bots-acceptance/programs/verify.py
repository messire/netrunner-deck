import json, os, sys, urllib.parse, urllib.request
g = json.load(sys.stdin)
by = os.path.basename(os.path.dirname(os.environ["BOT_DATA"].rstrip("/")))
try:
    there = json.load(urllib.request.urlopen(f"{g['config']['url']}/written?" + urllib.parse.urlencode({"key": g["event"]["key"], "by": by}), timeout=10))
except Exception as e:
    print(json.dumps({"error": type(e).__name__}))
    sys.exit(2)
sys.exit(0 if there else 1)
