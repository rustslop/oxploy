import base64, os, ssl, urllib.request, urllib.error
ca = base64.b64decode(os.environ["CA_B64"])
open("/tmp/ca.crt", "wb").write(ca)
ctx = ssl.create_default_context(cafile="/tmp/ca.crt")
credentials = base64.b64encode(os.environ["BASIC"].encode()).decode()
req = urllib.request.Request(
    f"https://{os.environ['HOST']}:8443/v2/pipeline",
    data=os.environ["BODY"].encode(),
    method="POST",
    headers={"Authorization": f"Basic {credentials}", "Content-Type": "application/json"},
)
try:
    with urllib.request.urlopen(req, context=ctx, timeout=20) as r:
        print("STATUS", r.status)
        print(r.read().decode())
except urllib.error.HTTPError as e:
    print("STATUS", e.code)
    print(e.read().decode()[:400])
except Exception as e:
    print("STATUS error", type(e).__name__, e)