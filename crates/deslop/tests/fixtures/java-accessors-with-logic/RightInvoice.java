package com.example.billing;

public final class RightInvoice {
    private String label;
    private double amount;
    private double rebate;

    public RightInvoice(String label, double amount, double rate, double rebate, double limit) {
        this.label = label;
        this.amount = amount * rate;
        this.rebate = Math.max(rebate, 0.0);
        if (this.amount > limit) {
            this.amount = limit;
        }
    }

    public double getNetAmount() {
        return Math.max(0.0, this.amount - this.rebate);
    }

    public String getLabel() {
        return this.label;
    }
}
