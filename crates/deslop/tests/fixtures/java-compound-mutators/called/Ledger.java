final class Ledger {
    private int total;
    private int owed;
    private int scale;
    private int mask;
    private int shift;
    private int flags;

    void applyTotal(int amount) {
        this.total += Math.abs(amount);
    }

    void applyOwed(int amount) {
        this.owed -= Math.abs(amount);
    }

    void applyScale(int amount) {
        this.scale *= Math.abs(amount);
    }

    void applyMask(int amount) {
        this.mask ^= Math.abs(amount);
    }

    void applyShift(int amount) {
        this.shift <<= Math.abs(amount);
    }

    void applyFlags(int amount) {
        this.flags |= Math.abs(amount);
    }
}
