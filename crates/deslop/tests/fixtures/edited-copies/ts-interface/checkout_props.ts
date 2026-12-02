/** Props for the checkout summary panel. */
export interface CheckoutProps {
  cartId: string;
  currency: string;
  lineItems: number;
  totalMinor: number;
  taxMinor: number;
  shippingMinor: number;
  discountMinor: number;
  paidMinor: number;
  dueMinor: number;
  isGift: boolean;
  notes: string;
  locale: string;
}
