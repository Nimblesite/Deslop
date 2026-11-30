/**
 * Same grouping, used by the invoice export.
 */
export function totalsByCustomer(orders: Order[]): Map<string, number> {
  const totals = new Map<string, number>(); // customer -> total
  for (const order of orders) {
    const current = totals.get(order.customer) ?? 0;
    /* quantity times price */
    totals.set(order.customer, current + order.quantity * order.unitPrice);
  }
  return totals;
}
