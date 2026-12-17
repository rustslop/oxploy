
import hashlib, hmac, os, urllib.request, urllib.error
from datetime import datetime, timezone
access, secret = os.environ["AWS_ACCESS_KEY_ID"], os.environ["AWS_SECRET_ACCESS_KEY"]
op, key, body = os.environ["OP"], os.environ["KEY"], os.environ["BODY"].encode()
host = os.environ["HOST"] + ":9000"
now = datetime.now(timezone.utc)
amzdate = now.strftime("%Y%m%dT%H%M%SZ")
payload_hash = hashlib.sha256(body).hexdigest()
signed = "host;x-amz-content-sha256;x-amz-date"
uri = "/" if op == "list" else ("/bucket1" if op == "create-bucket" else f"/bucket1/{key}")
method = "GET" if op in ("list", "get") else "PUT"
canon = "\n".join([method, uri, "", f"host:{host}", f"x-amz-content-sha256:{payload_hash}", f"x-amz-date:{amzdate}", "", signed, payload_hash])
scope = f"{amzdate[:8]}/us-east-1/s3/aws4_request"
to_sign = "\n".join(["AWS4-HMAC-SHA256", amzdate, scope, hashlib.sha256(canon.encode()).hexdigest()])
def sign(k, m):
    return hmac.new(k, m.encode(), hashlib.sha256).digest()
k = sign(sign(sign(sign(("AWS4" + secret).encode(), amzdate[:8]), "us-east-1"), "s3"), "aws4_request")
sig = hmac.new(k, to_sign.encode(), hashlib.sha256).hexdigest()
auth = f"AWS4-HMAC-SHA256 Credential={access}/{scope}, SignedHeaders={signed}, Signature={sig}"
req = urllib.request.Request(f"http://{host}{uri}", data=body if method == "PUT" else None, method=method,
                             headers={"Authorization": auth, "x-amz-content-sha256": payload_hash, "x-amz-date": amzdate})
try:
    with urllib.request.urlopen(req, timeout=20) as r:
        print("STATUS", r.status)
        print("BODY", r.read().decode())
except urllib.error.HTTPError as e:
    print("STATUS", e.code)
    print("BODY", e.read().decode()[:200])
except Exception as e:
    print("STATUS error", type(e).__name__)
