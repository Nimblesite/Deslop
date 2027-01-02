final class Meter {
    private int total;
    private int owed;
    private int scale;
    private int mask;
    private int shift;
    private int flags;

    void applyTotal(int sample) {
        this.total += Math.abs(sample);
    }

    void applyOwed(int sample) {
        this.owed -= Math.abs(sample);
    }

    void applyScale(int sample) {
        this.scale *= Math.abs(sample);
    }

    void applyMask(int sample) {
        this.mask ^= Math.abs(sample);
    }

    void applyShift(int sample) {
        this.shift <<= Math.abs(sample);
    }

    void applyFlags(int sample) {
        this.flags |= Math.abs(sample);
    }
}
