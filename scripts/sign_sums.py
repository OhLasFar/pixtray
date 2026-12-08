"""Sign dist/SHA256SUMS.txt with the release key (REL-01).

The key is the base64 Ed25519 seed in the RELEASE_SIGNING_KEY secret; the
signature goes to SHA256SUMS.txt.sig (base64). PixTray's updater refuses
an update whose checksums this key did not sign. Never prints the key.
Usage: python scripts/sign_sums.py dist/SHA256SUMS.txt
"""
import base64
import os
import sys

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

seed = os.environ.get("RELEASE_SIGNING_KEY", "").strip()
if not seed:
    sys.exit("RELEASE_SIGNING_KEY is not set: a release must be signed")
key = Ed25519PrivateKey.from_private_bytes(base64.b64decode(seed))
path = sys.argv[1]
with open(path, "rb") as f:
    data = f.read()
sig = key.sign(data)
key.public_key().verify(sig, data)
with open(path + ".sig", "w", encoding="ascii") as f:
    f.write(base64.b64encode(sig).decode() + "\n")
print("signed", path)
