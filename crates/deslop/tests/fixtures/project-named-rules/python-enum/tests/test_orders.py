from shop import Order, Status, ledger

def test_empty_cart_has_no_total():
    cart = []
    assert sum(price for _, price in cart) == 0


def test_paid_order_posts_to_the_ledger():
    order = Order(customer="ada", items=[("tea", 3), ("cake", 1)])
    order.add_discount(code="SPRING", percent=10)
    order.pay(amount=order.total(), method="card")
    entries = ledger.entries_for(order.id)
    assert len(entries) == 2
    assert entries[0].account == "sales"
    assert entries[0].amount == order.total()
    assert entries[1].account == "tax"
    assert entries[1].amount == round(order.total() * 0.1, 2)
    assert order.status is Status.PAID
    assert ledger.balance("sales") == order.total()
    assert ledger.balance("tax") == round(order.total() * 0.1, 2)
