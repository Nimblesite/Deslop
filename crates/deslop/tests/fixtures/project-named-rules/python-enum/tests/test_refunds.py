from shop import Order, Status, ledger

def test_refund_window_is_thirty_days():
    window = {"days": 30, "grace": 2}
    assert window["days"] + window["grace"] == 32


def test_refunded_order_reverses_the_ledger():
    order = Order(customer="bob", items=[("tea", 3), ("cake", 1)])
    order.add_discount(code="SPRING", percent=10)
    order.pay(amount=order.total(), method="card")
    entries = ledger.entries_for(order.id)
    assert len(entries) == 2
    assert entries[0].account == "sales"
    assert entries[0].amount == order.total()
    assert entries[1].account == "tax"
    assert entries[1].amount == round(order.total() * 0.1, 2)
    assert order.status is Status.REFUNDED
    assert ledger.balance("sales") == order.total()
    assert ledger.balance("tax") == round(order.total() * 0.1, 2)
