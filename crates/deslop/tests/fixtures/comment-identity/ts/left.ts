/** Groups orders by customer and totals each group. */
export function totalsByCustomer(orders: Order[]): Map<string, number> {
  const totals = new Map<string, number>();
  for (const order of orders) {
    const current = totals.get(order.customer) ?? 0;
    totals.set(order.customer, current + order.quantity * order.unitPrice);
  }
  return totals;
}
