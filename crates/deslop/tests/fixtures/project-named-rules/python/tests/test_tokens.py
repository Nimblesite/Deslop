import base64
import hashlib
import hmac
import json

from src.tokens import sign_token


def make_token(payload: dict, key: bytes) -> str:
    header = {"alg": "HS256", "typ": "JWT"}
    segments = [
        base64.urlsafe_b64encode(json.dumps(part).encode()).rstrip(b"=")
        for part in (header, payload)
    ]
    signing_input = b".".join(segments)
    signature = hmac.new(key, signing_input, hashlib.sha256).digest()
    segments.append(base64.urlsafe_b64encode(signature).rstrip(b"="))
    return b".".join(segments).decode()


def test_sign_token_matches_copy():
    assert sign_token({"sub": "a"}, b"k") == make_token({"sub": "a"}, b"k")
