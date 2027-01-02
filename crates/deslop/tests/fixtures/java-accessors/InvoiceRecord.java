package com.example.models;

public final class InvoiceRecord {
    private String invoiceId;
    private String customerName;
    private int amountCents;
    private boolean settled;

    public InvoiceRecord(String invoiceId, String customerName, int amountCents, boolean settled) {
        this.invoiceId = invoiceId;
        this.customerName = customerName;
        this.amountCents = amountCents;
        this.settled = settled;
    }

    public String getInvoiceId() {
        return this.invoiceId;
    }

    public void setInvoiceId(String invoiceId) {
        this.invoiceId = invoiceId;
    }

    public String getCustomerName() {
        return this.customerName;
    }

    public void setCustomerName(String customerName) {
        this.customerName = customerName;
    }

    public int getAmountCents() {
        return amountCents;
    }

    public void setAmountCents(int amountCents) {
        this.amountCents = amountCents;
    }

    public boolean isSettled() {
        return settled;
    }

    public void setSettled(boolean settled) {
        this.settled = settled;
    }
}
