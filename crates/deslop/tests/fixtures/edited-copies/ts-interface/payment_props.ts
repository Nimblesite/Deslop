/** Props for the checkout summary panel. */
export interface PaymentProps {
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
  memo: string;
  locale: string;
}
