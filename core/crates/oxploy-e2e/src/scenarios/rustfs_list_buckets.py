
import base64, hashlib, hmac, os, ssl, sys, urllib.request, urllib.error
from datetime import datetime, timezone
ca = base64.b64decode(os.environ["CA_B64"])
open("/tmp/ca.crt", "wb").write(ca)
ctx = ssl.create_default_context(cafile="/tmp/ca.crt")
access, secret = os.environ["AWS_ACCESS_KEY_ID"], os.environ["AWS_SECRET_ACCESS_KEY"]
host, now = "tls-rustfs:9000", datetime.now(timezone.utc)
amzdate = now.strftime("%Y%m%dT%H%M%SZ")
payload = b""
signed = "host;x-amz-content-sha256;x-amz-date"
canon = "\n".join(["GET", "/", "", f"host:{host}", f"x-amz-content-sha256:{hashlib.sha256(payload).hexdigest()}", f"x-amz-date:{amzdate}", "", signed, hashlib.sha256(payload).hexdigest()])
scope = f"{amzdate[:8]}/us-east-1/s3/aws4_request"
to_sign = "\n".join(["AWS4-HMAC-SHA256", amzdate, scope, hashlib.sha256(canon.encode()).hexdigest()])
def sign(key, msg):
    return hmac.new(key, msg.encode(), hashlib.sha256).digest()
k = sign(sign(sign(sign(("AWS4" + secret).encode(), amzdate[:8]), "us-east-1"), "s3"), "aws4_request")
sig = hmac.new(k, to_sign.encode(), hashlib.sha256).hexdigest()
auth = f"AWS4-HMAC-SHA256 Credential={access}/{scope}, SignedHeaders={signed}, Signature={sig}"
req = urllib.request.Request(f"https://{host}/", headers={"Authorization": auth, "x-amz-content-sha256": hashlib.sha256(payload).hexdigest(), "x-amz-date": amzdate})
try:
    with urllib.request.urlopen(req, context=ctx, timeout=20) as r:
        print("STATUS", r.status)
except urllib.error.HTTPError as e:
    print("STATUS", e.code)
except Exception as e:
    print("STATUS error", type(e).__name__)
