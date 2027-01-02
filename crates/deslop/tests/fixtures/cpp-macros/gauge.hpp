class Gauge : public Base {
public:
    explicit Gauge(int size) : size_(size) {}
    int next(int step) {
        size_ += step;
        if (size_ > 100) {
            size_ = 0;
        }
        return size_;
    }
private:
    int size_;
};
