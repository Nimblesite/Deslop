package com.example.orders;

public final class LeftOrder {
    private String name;
    private double price;
    private double discount;

    public LeftOrder(String name, double price, double tax, double discount, double ceiling) {
        this.name = name;
        this.price = price * tax;
        this.discount = Math.max(discount, 0.0);
        if (this.price > ceiling) {
            this.price = ceiling;
        }
    }

    public double getNetPrice() {
        return Math.max(0.0, this.price - this.discount);
    }

    public String getName() {
        return this.name;
    }
}
