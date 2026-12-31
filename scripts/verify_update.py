"""Check an update's signature the way the app will, before anyone downloads it.

    python scripts/verify_update.py <file> <file>.sig

The app accepts an update only if its signature matches the public key built
into it (`plugins.updater.pubkey` in src-tauri/tauri.conf.json). A signature
made with any other key — a regenerated one, say — would be refused by every
installed copy, and nobody would find out until they tried to update. So
publish-release.py runs this on each file before uploading anything, and this
checks against the key the app itself carries.

It is a separate implementation on purpose: Ed25519 from RFC 8032 section 6,
and minisign's signature format, in plain Python. Agreeing with the Tauri
signer is then evidence, rather than one program marking its own work.
Standard library only.
"""
import base64
import hashlib
import json
import os
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

# ---- Ed25519 verification, after RFC 8032 section 6 ----------------------

P = 2**255 - 19
Q = 2**252 + 27742317777372353535851937790883648493


def _inv(x):
    return pow(x, P - 2, P)


D = -121665 * _inv(121666) % P
SQRT_M1 = pow(2, (P - 1) // 4, P)


def _add(a, b):
    # Extended coordinates (X, Y, Z, T) with x = X/Z, y = Y/Z, x*y = T/Z.
    A = (a[1] - a[0]) * (b[1] - b[0]) % P
    B = (a[1] + a[0]) * (b[1] + b[0]) % P
    C = 2 * a[3] * b[3] * D % P
    E = 2 * a[2] * b[2] % P
    e, f, g, h = B - A, E - C, E + C, B + A
    return (e * f, g * h, f * g, e * h)


def _mul(s, point):
    out = (0, 1, 1, 0)
    while s > 0:
        if s & 1:
            out = _add(out, point)
        point = _add(point, point)
        s >>= 1
    return out


def _equal(a, b):
    return (a[0] * b[2] - b[0] * a[2]) % P == 0 and (a[1] * b[2] - b[1] * a[2]) % P == 0


def _recover_x(y, sign):
    if y >= P:
        return None
    x2 = (y * y - 1) * _inv(D * y * y + 1)
    if x2 == 0:
        return None if sign else 0
    x = pow(x2, (P + 3) // 8, P)
    if (x * x - x2) % P:
        x = x * SQRT_M1 % P
    if (x * x - x2) % P:
        return None
    if (x & 1) != sign:
        x = P - x
    return x


_GY = 4 * _inv(5) % P
_GX = _recover_x(_GY, 0)
G = (_GX, _GY, 1, _GX * _GY % P)


def _decompress(data):
    if len(data) != 32:
        return None
    y = int.from_bytes(data, "little")
    sign = y >> 255
    y &= (1 << 255) - 1
    x = _recover_x(y, sign)
    return None if x is None else (x, y, 1, x * y % P)


def ed25519_verify(public, message, signature):
    a = _decompress(public)
    r = _decompress(signature[:32])
    if not a or not r:
        return False
    s = int.from_bytes(signature[32:], "little")
    if s >= Q:
        return False
    h = int.from_bytes(hashlib.sha512(signature[:32] + public + message).digest(), "little") % Q
    return _equal(_mul(s, G), _add(r, _mul(h, a)))


# ---- minisign, as Tauri writes it -----------------------------------------


def _lines(blob):
    """Tauri stores minisign's text files base64-encoded, whole."""
    return base64.b64decode(blob).decode("utf-8").splitlines()


def public_key(pubkey_setting):
    """(key id, 32-byte key) from the app's `pubkey` setting."""
    raw = base64.b64decode(_lines(pubkey_setting)[1])
    if len(raw) != 42 or raw[:2] != b"Ed":
        raise ValueError(f"not a minisign Ed25519 public key ({len(raw)} bytes, algorithm {raw[:2]!r})")
    return raw[2:10], raw[10:]


def app_public_key():
    conf = json.load(open(os.path.join(ROOT, "src-tauri", "tauri.conf.json"), encoding="utf-8"))
    return public_key(conf["plugins"]["updater"]["pubkey"])


def verify(path, signature_text, key=None):
    """Raise ValueError saying exactly what is wrong, or return the trusted comment."""
    key_id, pk = key or app_public_key()
    lines = _lines(signature_text)
    if len(lines) < 4 or not lines[2].startswith("trusted comment: "):
        raise ValueError(f"not a minisign signature: {len(lines)} lines")
    raw = base64.b64decode(lines[1])
    if len(raw) != 74:
        raise ValueError(f"signature is {len(raw)} bytes, not 74")
    algorithm, sig_key, sig = raw[:2], raw[2:10], raw[10:]
    if sig_key != key_id:
        # minisign shows key ids byte-reversed; so does this, to match updater.key.pub.
        shown = lambda k: k[::-1].hex().upper()  # noqa: E731
        raise ValueError(f"signed with key {shown(sig_key)}, but the app trusts key {shown(key_id)}")
    data = open(path, "rb").read()
    if algorithm == b"ED":  # the file's BLAKE2b-512 hash is what was signed
        message = hashlib.blake2b(data, digest_size=64).digest()
    elif algorithm == b"Ed":
        message = data
    else:
        raise ValueError(f"unknown signature algorithm {algorithm!r}")
    if not ed25519_verify(pk, message, sig):
        raise ValueError(f"the signature does not match {os.path.basename(path)}")
    trusted = lines[2][len("trusted comment: "):]
    if not ed25519_verify(pk, sig + trusted.encode("utf-8"), base64.b64decode(lines[3])):
        raise ValueError("the signature's trusted comment has been altered")
    return trusted


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    path, sig_path = sys.argv[1], sys.argv[2]
    try:
        comment = verify(path, open(sig_path, encoding="utf-8").read().strip())
    except ValueError as e:
        sys.exit(f"REFUSED: {e}")
    print(f"accepted: {os.path.basename(path)} ({comment})")


if __name__ == "__main__":
    main()
