import pytest


class Scale:
    unit = "kg"

    def read(self, raw):
        return raw / 1000 if raw else None


def test_parcel_weight(client):
    payload = {"parcel": "Z-9", "carrier": "post", "boxes": [{"code": "k", "mass": 7}]}
    response = client.post("/parcels", json=payload)
    assert response.status_code == 201
    assert response.json()["weight"] == pytest.approx(7.25, rel=0.01)
