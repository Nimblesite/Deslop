final class Ledger {
    private int total;
    private int owed;
    private int scale;
    private int mask;
    private int shift;
    private int flags;

    void applyTotal(int amount) {
        this.total += amount;
    }

    void applyOwed(int amount) {
        this.owed -= amount;
    }

    void applyScale(int amount) {
        this.scale *= amount;
    }

    void applyMask(int amount) {
        this.mask ^= amount;
    }

    void applyShift(int amount) {
        this.shift <<= amount;
    }

    void applyFlags(int amount) {
        this.flags |= amount;
    }
}
