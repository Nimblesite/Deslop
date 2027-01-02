final class Meter {
    private int total;
    private int owed;
    private int scale;
    private int mask;
    private int shift;
    private int flags;

    void applyTotal(int sample) {
        this.total += sample;
    }

    void applyOwed(int sample) {
        this.owed -= sample;
    }

    void applyScale(int sample) {
        this.scale *= sample;
    }

    void applyMask(int sample) {
        this.mask ^= sample;
    }

    void applyShift(int sample) {
        this.shift <<= sample;
    }

    void applyFlags(int sample) {
        this.flags |= sample;
    }
}
