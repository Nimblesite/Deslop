import pytest


def rates(table):
    for row in table:
        if row.active:
            yield row.rate * 2


def test_invoice_total(client):
    payload = {"invoice": "A-1", "currency": "AUD", "lines": [{"sku": "x", "qty": 2}]}
    response = client.post("/invoices", json=payload)
    assert response.status_code == 201
    assert response.json()["total"] == pytest.approx(12.5, rel=0.01)
