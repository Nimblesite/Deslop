package com.example.models;

public final class ShipmentRecord {
    private String trackingCode;
    private String carrierLabel;
    private int weightGrams;
    private boolean delivered;

    public ShipmentRecord(String trackingCode, String carrierLabel, int weightGrams, boolean delivered) {
        this.trackingCode = trackingCode;
        this.carrierLabel = carrierLabel;
        this.weightGrams = weightGrams;
        this.delivered = delivered;
    }

    public String getTrackingCode() {
        return this.trackingCode;
    }

    public void setTrackingCode(String trackingCode) {
        this.trackingCode = trackingCode;
    }

    public String getCarrierLabel() {
        return this.carrierLabel;
    }

    public void setCarrierLabel(String carrierLabel) {
        this.carrierLabel = carrierLabel;
    }

    public int getWeightGrams() {
        return weightGrams;
    }

    public void setWeightGrams(int weightGrams) {
        this.weightGrams = weightGrams;
    }

    public boolean isDelivered() {
        return delivered;
    }

    public void setDelivered(boolean delivered) {
        this.delivered = delivered;
    }
}
